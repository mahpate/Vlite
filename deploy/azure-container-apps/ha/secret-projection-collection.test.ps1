#Requires -Version 7.2
# Offline tests for the plan-bound per-replica /ready secret-projection collector
# (secret-projection-collection.ps1). Every ARM and ACA exec call goes to an in-memory mock
# transport; nothing here calls Azure. Private state lives in a temporary directory.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'deploy.ps1')
. (Join-Path $PSScriptRoot 'secret-projection-collection.ps1')
. (Join-Path $PSScriptRoot 'archive-authority.test-helper.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    $result = $null
    try { $result = & $Action } catch { $failure = $_.Exception.Message }
    Assert ($null -eq $result) "A refusal must not return evidence; received: $($result | ConvertTo-Json -Compress -Depth 5)"
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
    $script:LastFailure = $failure
}

$subscription = '82506e98-9fdb-41f5-ab67-031005041a26'
$group = 'vlite-ha-test-20261126'
$environmentId = "/subscriptions/$subscription/resourceGroups/$group/providers/Microsoft.App/managedEnvironments/vlite-ha-qual-env"
$appName = 'test-writer'
$appPath = "/subscriptions/$subscription/resourceGroups/$group/providers/Microsoft.App/containerApps/$appName"
$revision = "$appName--g7"
$host_ = 'westus3.azurecontainerapps.dev'
$image = 'registry.example.invalid/vlite-api@sha256:' + ('a' * 64)
$archivePrefix = [Guid]::NewGuid().ToString('N') + '/'
$material = @{
    'verify-g7' = 'test-only-verify-' + [Guid]::NewGuid().ToString('N')
    'writer-control-target-g7' = 'test-only-control-' + [Guid]::NewGuid().ToString('N')
    'writer-trust-g7' = 'test-only-trust-' + [Guid]::NewGuid().ToString('N')
    'writer-archive-target-g7' = '{"account":"teststorage","auth":"managed_identity","client_id":"test-writer-client","container":"test-data","coordination_container":"test-coordination","prefix":"test-only-archive-' + $archivePrefix + '"}'
    'writer-archive-policy-g7' = 'test-only-policy-' + [Guid]::NewGuid().ToString('N')
    'reader-control-target-g7' = '{"account":"teststorage","auth":"managed_identity","client_id":"test-reader-client","container":"test-reader-control","coordination_container":"test-reader-control-coordination","prefix":"test/tenant/"}'
    'reader-trust-g7' = 'test-only-rtrust-' + [Guid]::NewGuid().ToString('N')
    'reader-archive-target-g7' = '{"account":"teststorage","auth":"managed_identity","client_id":"test-reader-client","container":"test-data","coordination_container":"test-coordination","prefix":"test-only-archive-' + $archivePrefix + '"}'
    'reader-config-g7' = 'test-only-rconfig-' + [Guid]::NewGuid().ToString('N')
    'gw-seed-g7' = 'test-only-seed-' + [Guid]::NewGuid().ToString('N')
    'control-target-g7' = 'test-only-gcontrol-' + [Guid]::NewGuid().ToString('N')
    'gateway-config-g7' = 'test-only-gconfig-' + [Guid]::NewGuid().ToString('N')
    # W-AUTH: the backends' startup token, drawn as deploy.ps1 draws it; the collector must never print it either.
    'backend-token-g7' = (New-VLiteHaBackendToken)
}

$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ('vlite-projection-collect-' + [Guid]::NewGuid().ToString('N'))
$stateDir = Join-Path $tempRoot (Join-Path 'azure-ha' (Join-Path $subscription (Join-Path $group 'test-ha')))
[IO.Directory]::CreateDirectory($stateDir) | Out-Null
[IO.File]::WriteAllText((Join-Path $stateDir 'generation-g7.json'), ($material | ConvertTo-Json -Compress))

function Assert-NoMaterial([string]$Text) {
    foreach ($value in $material.Values) {
        Assert (-not $Text.Contains($value)) 'Collector output must never contain secret material.'
    }
}

try {
    $archive = New-TestArchiveAuthority $tempRoot
    $archive.Binding.prefix = "test-only-archive-$archivePrefix"
    Set-TestArchiveResponse $archive $archive.Binding
    $locator = ConvertTo-VLiteHaArchiveAuthority $archive.Authority 'test-ha'
    [IO.File]::WriteAllText((Join-Path $stateDir 'deployment.json'), (@{
        Generation = 7; EnvironmentId = $environmentId
        GatewayName = 'test-gateway'; WriterName = 'test-writer'; ReaderName = 'test-reader'
        ReaderClientId = 'test-reader-client'; ArchiveAuthority = $locator; ArchiveBinding = (Get-VLiteHaStoreArchiveBinding $locator).record
    } | ConvertTo-Json -Compress))
    $state = Read-VLiteHaGenerationState -StateDirectory $stateDir -DeploymentId 'test-ha' -Generation 7
    $writerArgs = @{ ArchiveAuthority = $archive.Authority }
    $plan = New-VLiteHaSecretMaterializationPlan -State $state -Role Writer @writerArgs
    $readerPlan = New-VLiteHaSecretMaterializationPlan -State $state -Role Reader @writerArgs
    $gatewayPlan = New-VLiteHaSecretMaterializationPlan -State $state -Role Gateway
    $expected = Get-VLiteHaSecretProjectionDigest $plan

    function New-Report([hashtable]$Overrides = @{}, $Plan = $plan) {
        $digest = Get-VLiteHaSecretProjectionDigest $Plan
        $report = [ordered]@{
            schema = 'vlite.ha-secret-projection/1'
            deployment_id = $Plan.binding.deploymentId
            app_name = $Plan.binding.appName
            role = $Plan.binding.role
            generation = [int]$Plan.binding.generation
            files = @($digest.files)
            projection_sha256 = $digest.sha256
        }
        foreach ($key in $Overrides.Keys) { $report[$key] = $Overrides[$key] }
        $report | ConvertTo-Json -Compress -Depth 5
    }

    function New-Frame([byte]$Proxy, [byte[]]$Rest) { , ([byte[]](@($Proxy) + $Rest)) }
    function New-StdoutFrames([string]$Text) {
        $bytes = [Text.Encoding]::UTF8.GetBytes($Text)
        $half = [int]($bytes.Length / 2)
        # Split across two forward/stdout frames to exercise reassembly, behind one proxy info frame.
        , @(
            (New-Frame 1 ([Text.Encoding]::UTF8.GetBytes('Successfully connected'))),
            (New-Frame 0 ([byte[]](@([byte]1) + $bytes[0..($half - 1)]))),
            (New-Frame 0 ([byte[]](@([byte]1) + $bytes[$half..($bytes.Length - 1)])))
        )
    }
    function New-ProbeFrames([string]$Json) { New-StdoutFrames "vlite.ha-ready-probe/1 $Json`r`n" }

    function New-Replica([string]$Name, [hashtable]$Overrides = @{}, [hashtable]$ContainerOverrides = @{}) {
        $container = [ordered]@{
            name = 'vlite'; ready = $true; started = $true; restartCount = 0; runningState = 'Running'
            containerId = "containerd://$Name"
            logStreamEndpoint = "https://$host_/subscriptions/$subscription/resourceGroups/$group/containerApps/$appName/revisions/$revision/replicas/$Name/containers/vlite/logstream"
        }
        foreach ($key in $ContainerOverrides.Keys) { $container[$key] = $ContainerOverrides[$key] }
        $properties = [ordered]@{ createdTime = '2026-11-29T00:00:00Z'; runningState = 'Running'; containers = @($container); initContainers = @() }
        foreach ($key in $Overrides.Keys) { $properties[$key] = $Overrides[$key] }
        [ordered]@{ id = "$appPath/revisions/$revision/replicas/$Name"; name = $Name; properties = $properties }
    }

    function New-World {
        $script:World = @{
            app = [ordered]@{
                id = $appPath; name = $appName
                tags = [ordered]@{ vliteHaDeployment = 'test-ha'; vliteHaRole = 'writer'; vliteHaProduction = 'false' }
                properties = [ordered]@{
                    provisioningState = 'Succeeded'; environmentId = $environmentId; managedEnvironmentId = $environmentId
                    latestRevisionName = $revision; latestReadyRevisionName = $revision
                    configuration = [ordered]@{ activeRevisionsMode = 'Single'; secrets = @(@{ name = 'verify-g7' }) }
                    template = [ordered]@{ containers = @([ordered]@{
                        name = 'vlite'; image = $image
                        env = @(
                            @{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = 'test-ha' }
                            @{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = $appName }
                            @{ name = 'VLITE_HA_PROJECTION_ROLE'; value = 'writer' }
                            @{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = '7' }
                        )
                    }) }
                }
            }
            revisions = @(
                [ordered]@{ name = $revision; properties = [ordered]@{
                    active = $true; replicas = 2; healthState = 'Healthy'; provisioningState = 'Provisioned'; runningState = 'Running'
                    template = [ordered]@{ containers = @([ordered]@{ name = 'vlite'; image = $image }) }
                } }
                [ordered]@{ name = "$appName--g6"; properties = [ordered]@{
                    active = $false; replicas = 0; healthState = 'None'; provisioningState = 'Provisioned'; runningState = 'Stopped'
                } }
            )
            replicas = @((New-Replica "$revision-aaaa1"), (New-Replica "$revision-bbbb2"))
            exec = @{}
            afterExec = $null
            token = 'test-only-exec-token'
        }
        foreach ($replica in $script:World.replicas) { $script:World.exec[$replica.name] = New-ProbeFrames (New-Report) }
        $script:Calls = [Collections.Generic.List[string]]::new()
    }

    $script:MockTransport = @{
        Get = {
            param([string]$Path)
            $script:Calls.Add("GET $Path")
            $query = '?api-version=2026-07-01'
            $body = switch ($Path) {
                "$appPath$query" { $script:World.app }
                "$appPath/revisions$query" { [ordered]@{ value = @($script:World.revisions) } }
                "$appPath/revisions/$revision/replicas$query" { [ordered]@{ value = @($script:World.replicas) } }
                default { throw "unexpected GET $Path" }
            }
            @{ StatusCode = 200; Body = ($body | ConvertTo-Json -Depth 20 -Compress) }
        }
        ExecToken = {
            param([string]$Path)
            $script:Calls.Add("POST $Path")
            @{ StatusCode = 200; Body = (@{ properties = @{ token = $script:World.token; expires = '2026-11-30T00:00:00Z' } } | ConvertTo-Json -Compress) }
        }
        Exec = {
            param([Uri]$Uri, [string]$Token)
            $script:Calls.Add("EXEC $($Uri.AbsoluteUri)")
            if ($Token -cne $script:World.token) { throw 'mock: wrong exec token' }
            $replica = ($Uri.AbsolutePath -split '/')[10]
            $frames = $script:World.exec[$replica]
            if ($frames -is [scriptblock]) { $frames = & $frames }
            if ($script:World.afterExec) { & $script:World.afterExec $replica }
            , $frames
        }
    }

    function Invoke-Collect($Plan = $plan, $Dir = $stateDir, $Sub = $subscription, $Rg = $group, $Img = $image) {
        Invoke-VLiteHaSecretProjectionCollection -StateDirectory $Dir -Plan $Plan -SubscriptionId $Sub `
            -ResourceGroup $Rg -ExpectedImage $Img -Transport $script:MockTransport
    }

    # --- Acceptance: every Running replica of the single latest ready revision answers the plan.
    New-World
    $result = Invoke-Collect
    Assert ($result.result -ceq 'CollectedNotQualified' -and $result.action -ceq 'Stop') 'Collected evidence must stop, unqualified.'
    Assert ($result.qualified -ceq $false -and $result.reason -ceq 'qualification_not_claimed') 'Collected evidence must not claim qualification.'
    Assert ($result.schema -ceq 'vlite.ha-secret-projection-collection/1') 'Evidence must carry its schema.'
    Assert ($result.planSha256 -ceq $plan.planSha256 -and $result.projectionSha256 -ceq $expected.sha256) 'Evidence must bind plan and projection digests.'
    Assert ($result.deploymentId -ceq 'test-ha' -and $result.appName -ceq $appName -and $result.role -ceq 'writer' -and $result.generation -eq 7) 'Evidence must bind the plan identity.'
    Assert ($result.revisionName -ceq $revision -and $result.replicaCount -eq 2) 'Evidence must bind the revision and replica count.'
    Assert ((@($result.replicas) -join ',') -ceq "$revision-aaaa1,$revision-bbbb2") 'Evidence must list every collected replica in byte order.'
    Assert ($result.image -ceq $image) 'Evidence must bind the exact digest-pinned image that both the app and the active revision run.'
    $keys = 'action,appName,deploymentId,environmentId,generation,image,planSha256,projectionSha256,qualified,reason,replicaCount,replicas,result,revisionName,role,schema,subscriptionId,resourceGroup'
    Assert ((@($result.Keys | Sort-Object -CaseSensitive) -join ',') -ceq (@($keys -split ',' | Sort-Object -CaseSensitive) -join ',')) "Evidence must contain only the value-free envelope; got $(@($result.Keys) -join ',')."
    $json = $result | ConvertTo-Json -Depth 5 -Compress
    Assert-NoMaterial $json
    Assert (-not $json.Contains($script:World.token)) 'Evidence must never contain the exec token.'
    Assert (-not ($result.result -cmatch 'Verified|(?<!Not)Qualified|Applied')) 'Evidence must never claim verification, qualification or application.'
    $query = '?api-version=2026-07-01'
    $exec = "wss://$host_/subscriptions/$subscription/resourceGroups/$group/containerApps/$appName/revisions/$revision/replicas"
    $expectedCalls = @(
        "GET $appPath$query", "GET $appPath/revisions$query", "GET $appPath/revisions/$revision/replicas$query"
        "POST $appPath/getAuthToken$query"
        "EXEC $exec/$revision-aaaa1/containers/vlite/exec?command=%2Fusr%2Flocal%2Fbin%2Fvlite-ready-probe"
        "EXEC $exec/$revision-bbbb2/containers/vlite/exec?command=%2Fusr%2Flocal%2Fbin%2Fvlite-ready-probe"
        "GET $appPath$query", "GET $appPath/revisions$query", "GET $appPath/revisions/$revision/replicas$query"
    )
    Assert (($script:Calls -join "`n") -ceq ($expectedCalls -join "`n")) "Collector must make exactly the read-only calls in order; got:`n$($script:Calls -join "`n")"

    # Reader roles collect too; one replica is enough when complete. The mock world is rebuilt
    # for the reader app's own names.
    $savedApp, $savedRev, $savedPath = $appName, $revision, $appPath
    $appName = 'test-reader'; $revision = 'test-reader--g7'; $appPath = $appPath -replace 'test-writer$', 'test-reader'
    New-World
    $script:World.app.tags.vliteHaRole = 'reader'
    $script:World.app.properties.template.containers[0].env[2].value = 'reader'
    $script:World.replicas = @($script:World.replicas[0]); $script:World.revisions[0].properties.replicas = 1
    $script:World.exec["$revision-aaaa1"] = New-ProbeFrames (New-Report @{} $readerPlan)
    $readerResult = Invoke-Collect $readerPlan
    Assert ($readerResult.role -ceq 'reader' -and $readerResult.replicaCount -eq 1 -and $readerResult.action -ceq 'Stop') 'Reader collection must bind the reader plan.'
    $appName, $revision, $appPath = $savedApp, $savedRev, $savedPath

    # --- Refusals before any network call: target, state path, plan, role and state drift.
    foreach ($case in @(
        @{ Name = 'non-GUID subscription'; Run = { Invoke-Collect -Sub 'test-sub' }; Pattern = 'secret_projection_collection_target_mismatch' }
        @{ Name = 'other subscription'; Run = { Invoke-Collect -Sub '00000000-0000-0000-0000-000000000000' }; Pattern = 'target_mismatch' }
        @{ Name = 'other resource group'; Run = { Invoke-Collect -Rg 'other-rg' }; Pattern = 'target_mismatch' }
        @{ Name = 'gateway plan'; Run = { Invoke-Collect $gatewayPlan }; Pattern = 'secret_projection_collection_role_refused' }
        @{ Name = 'missing state'; Run = { Invoke-Collect -Dir (Join-Path $tempRoot 'missing/test-ha') }; Pattern = 'secret_materialization_state_unavailable' }
        # Image identity must be an immutable registry digest; a mutable tag is not source identity.
        @{ Name = 'tag image'; Run = { Invoke-Collect -Img 'registry.example.invalid/vlite-api:latest' }; Pattern = 'secret_projection_collection_image_refused' }
        @{ Name = 'tag plus digest'; Run = { Invoke-Collect -Img ('registry.example.invalid/vlite-api:v1@sha256:' + ('a' * 64)) }; Pattern = 'image_refused' }
        @{ Name = 'uppercase digest'; Run = { Invoke-Collect -Img ('registry.example.invalid/vlite-api@sha256:' + ('A' * 64)) }; Pattern = 'image_refused' }
        @{ Name = 'short digest'; Run = { Invoke-Collect -Img ('registry.example.invalid/vlite-api@sha256:' + ('a' * 63)) }; Pattern = 'image_refused' }
        @{ Name = 'other algorithm'; Run = { Invoke-Collect -Img ('registry.example.invalid/vlite-api@sha512:' + ('a' * 128)) }; Pattern = 'image_refused' }
        @{ Name = 'no registry'; Run = { Invoke-Collect -Img ('vlite-api@sha256:' + ('a' * 64)) }; Pattern = 'image_refused' }
        @{ Name = 'padded'; Run = { Invoke-Collect -Img " $image" }; Pattern = 'image_refused' }
        @{ Name = 'empty'; Run = { Invoke-Collect -Img '' }; Pattern = 'image_refused' }
    )) {
        New-World
        Assert-Throws $case.Run $case.Pattern
        Assert ($script:Calls.Count -eq 0) "$($case.Name) must be refused before any network call."
    }
    New-World
    $tampered = New-VLiteHaSecretMaterializationPlan -State $state -Role Writer @writerArgs
    $tampered.entries[0].sha256 = 'f' * 64
    Assert-Throws { Invoke-Collect $tampered } 'secret_materialization_plan_digest_mismatch'
    Assert ($script:Calls.Count -eq 0) 'A tampered plan must be refused before any network call.'
    New-World
    $driftState = $state.Clone(); $driftState.material = $state.material.Clone()
    $driftState.material['writer-trust-g7'] = 'test-only-other-trust'
    $driftPlan = New-VLiteHaSecretMaterializationPlan -State $driftState -Role Writer @writerArgs
    Assert-Throws { Invoke-Collect $driftPlan } 'secret_materialization_state_drift'
    Assert ($script:Calls.Count -eq 0) 'A plan that differs from private state must be refused before any network call.'
    New-World
    $archive.Binding.generation = 2; Set-TestArchiveResponse $archive $archive.Binding
    Assert-Throws { Invoke-Collect $plan } 'secret_materialization_archive_drift'
    Assert ($script:Calls.Count -eq 0) 'A drifted store archive binding must be refused before any network call.'
    $archive.Binding.generation = 1; Set-TestArchiveResponse $archive $archive.Binding
    New-World
    Assert-Throws { Invoke-VLiteHaSecretProjectionCollection -StateDirectory $stateDir -Plan $plan -SubscriptionId $subscription -ResourceGroup $group -ExpectedImage $image -Transport @{ Get = {} } } 'secret_projection_collection_transport_invalid'

    # --- App binding and revision-mode refusals (fail closed, no exec).
    foreach ($case in @(
        @{ Mutate = { $script:World.app.id = "$appPath-other" }; Pattern = 'secret_projection_collection_binding_mismatch' }
        @{ Mutate = { $script:World.app.properties.environmentId = '/other'; $script:World.app.properties.managedEnvironmentId = '/other' }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.app.tags.vliteHaDeployment = 'other-ha' }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.app.tags.vliteHaRole = 'reader' }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.app.properties.provisioningState = 'InProgress' }; Pattern = 'secret_projection_collection_not_settled' }
        @{ Mutate = { $script:World.app.properties.configuration.activeRevisionsMode = 'Multiple' }; Pattern = 'secret_projection_collection_revision_mode_refused' }
        @{ Mutate = { $script:World.app.properties.latestRevisionName = "$appName--g8" }; Pattern = 'not_settled' }
        @{ Mutate = { $script:World.app.properties.latestReadyRevisionName = '' }; Pattern = 'not_settled' }
        @{ Mutate = { $script:World.app.properties.template.containers += @{ name = 'sidecar' } }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.app.properties.template.containers[0].env[3].value = '8' }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.app.properties.template.containers[0].env = @() }; Pattern = 'binding_mismatch' }
        # Image identity: the app template and the active revision template must both run exactly the pinned digest.
        @{ Mutate = { $script:World.app.properties.template.containers[0].image = 'registry.example.invalid/vlite-api@sha256:' + ('b' * 64) }; Pattern = 'secret_projection_collection_image_mismatch' }
        @{ Mutate = { $script:World.app.properties.template.containers[0].image = 'registry.example.invalid/vlite-api:latest' }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.app.properties.template.containers[0].image = 'REGISTRY.example.invalid/vlite-api@sha256:' + ('a' * 64) }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.app.properties.template.containers[0].Remove('image') }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.revisions[0].properties.template.containers[0].image = 'registry.example.invalid/vlite-api@sha256:' + ('b' * 64) }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.revisions[0].properties.Remove('template') }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.revisions[0].properties.template.containers[0].name = 'other' }; Pattern = 'image_mismatch' }
        @{ Mutate = { $script:World.revisions[0].properties.template.containers += [ordered]@{ name = 'sidecar'; image = $image } }; Pattern = 'image_mismatch' }
        # Revision list: exactly one active revision, the latest ready one, healthy and running.
        @{ Mutate = { $script:World.revisions[1].properties.active = $true }; Pattern = 'revision' }
        @{ Mutate = { $script:World.revisions[1].properties.replicas = 1 }; Pattern = 'revision' }
        @{ Mutate = { $script:World.revisions[0].properties.healthState = 'Unhealthy' }; Pattern = 'not_settled' }
        @{ Mutate = { $script:World.revisions[0].properties.runningState = 'Activating' }; Pattern = 'not_settled' }
        @{ Mutate = { $script:World.revisions[0].properties.provisioningState = 'Provisioning' }; Pattern = 'not_settled' }
        @{ Mutate = { $script:World.revisions = @($script:World.revisions[1]) }; Pattern = 'revision' }
        @{ Mutate = { $script:World.revisions[0].properties.replicas = 0 }; Pattern = 'replica' }
        # Replica list: a nonempty, complete set of Running replicas with one ready vlite container.
        @{ Mutate = { $script:World.replicas = @(); $script:World.revisions[0].properties.replicas = 0 }; Pattern = 'replica' }
        @{ Mutate = { $script:World.replicas = @($script:World.replicas[0]) }; Pattern = 'secret_projection_collection_replica_set_incomplete' }
        @{ Mutate = { $script:World.replicas += New-Replica "$revision-cccc3" }; Pattern = 'replica_set_incomplete' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{ runningState = 'NotRunning' } }; Pattern = 'secret_projection_collection_replica_not_running' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{ runningState = 'Unknown' } }; Pattern = 'replica_not_running' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ ready = $false } }; Pattern = 'replica_not_running' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ runningState = 'Waiting' } }; Pattern = 'replica_not_running' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ started = $false } }; Pattern = 'replica_not_running' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{ initContainers = @(@{ name = 'init' }) } }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ name = 'other' } }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "other--g7-bbbb2" }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-aaaa1" }; Pattern = 'binding_mismatch' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ logStreamEndpoint = 'https://evil.example/subscriptions/x' } }; Pattern = 'secret_projection_collection_endpoint_refused' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ logStreamEndpoint = "http://$host_/subscriptions/$subscription/resourceGroups/$group/containerApps/$appName/revisions/$revision/replicas/$revision-bbbb2/containers/vlite/logstream" } }; Pattern = 'endpoint_refused' }
        @{ Mutate = { $script:World.replicas[1] = New-Replica "$revision-bbbb2" @{} @{ logStreamEndpoint = "https://$host_/subscriptions/$subscription/resourceGroups/$group/containerApps/$appName/revisions/$revision/replicas/$revision-aaaa1/containers/vlite/logstream" } }; Pattern = 'endpoint_refused' }
    )) {
        New-World
        & $case.Mutate
        Assert-Throws { Invoke-Collect } $case.Pattern
        Assert (-not ($script:Calls | Where-Object { $_ -clike 'EXEC *' -or $_ -clike 'POST *' })) "Refusal /$($case.Pattern)/ must happen before exec auth."
        Assert-NoMaterial $script:LastFailure
    }

    # --- ARM transport anomalies fail closed.
    foreach ($case in @(
        @{ Get = { param($Path) $script:Calls.Add("GET $Path"); @{ StatusCode = 404; Body = '{"error":{"code":"ResourceNotFound"}}' } }; Pattern = 'secret_projection_collection_unavailable' }
        @{ Get = { param($Path) $script:Calls.Add("GET $Path"); @{ StatusCode = 200; Body = '{' } }; Pattern = 'secret_projection_collection_incomplete' }
        @{ Get = { param($Path) $script:Calls.Add("GET $Path"); @{ StatusCode = 200; Body = ('"' + ('x' * 1048577) + '"') } }; Pattern = 'incomplete' }
        @{ Get = { param($Path) throw 'socket reset' }; Pattern = 'unavailable' }
    )) {
        New-World
        $transport = $script:MockTransport.Clone(); $transport.Get = $case.Get
        Assert-Throws { Invoke-VLiteHaSecretProjectionCollection -StateDirectory $stateDir -Plan $plan -SubscriptionId $subscription -ResourceGroup $group -ExpectedImage $image -Transport $transport } $case.Pattern
    }
    New-World
    $transport = $script:MockTransport.Clone()
    $transport.Get = {
        param($Path)
        $response = & $script:MockTransport.Get $Path
        if ($Path -clike '*/replicas?*') {
            $body = $response.Body | ConvertFrom-Json -AsHashtable; $body.nextLink = "https://management.azure.com$appPath/next"
            $response.Body = $body | ConvertTo-Json -Depth 20 -Compress
        }
        $response
    }
    Assert-Throws { Invoke-VLiteHaSecretProjectionCollection -StateDirectory $stateDir -Plan $plan -SubscriptionId $subscription -ResourceGroup $group -ExpectedImage $image -Transport $transport } 'incomplete'
    New-World
    $transport = $script:MockTransport.Clone()
    $transport.ExecToken = { param($Path) $script:Calls.Add("POST $Path"); @{ StatusCode = 200; Body = '{"properties":{}}' } }
    Assert-Throws { Invoke-VLiteHaSecretProjectionCollection -StateDirectory $stateDir -Plan $plan -SubscriptionId $subscription -ResourceGroup $group -ExpectedImage $image -Transport $transport } 'unavailable'
    Assert (-not ($script:Calls | Where-Object { $_ -clike 'EXEC *' })) 'No exec without an exec token.'

    # --- Exec output refusals: only one clean probe line of stdout is accepted.
    $line = "vlite.ha-ready-probe/1 $(New-Report)"
    $lineBytes = [Text.Encoding]::UTF8.GetBytes($line)
    foreach ($case in @(
        @{ Frames = { , @() }; Pattern = 'secret_projection_collection_exec_failed' }
        @{ Frames = { , @(, (New-Frame 2 ([Text.Encoding]::UTF8.GetBytes('container not found')))) }; Pattern = 'exec_failed' }
        @{ Frames = { , @(, (New-Frame 0 ([byte[]](@([byte]2) + [Text.Encoding]::UTF8.GetBytes('ready_probe_not_ready'))))) }; Pattern = 'exec_failed' }
        @{ Frames = { , @((New-Frame 0 ([byte[]](@([byte]1) + $lineBytes))), (New-Frame 0 ([byte[]](@([byte]2) + [byte[]](0x78))))) }; Pattern = 'exec_failed' }
        @{ Frames = { , @(, (New-Frame 0 ([byte[]](@([byte]3) + $lineBytes)))) }; Pattern = 'exec_failed' }
        @{ Frames = { , @(, (New-Frame 7 $lineBytes)) }; Pattern = 'exec_failed' }
        @{ Frames = { , @(, [byte[]]@()) }; Pattern = 'exec_failed' }
        @{ Frames = { New-StdoutFrames '' }; Pattern = 'secret_projection_collection_report_invalid' }
        @{ Frames = { New-StdoutFrames "noise`n$line`n" }; Pattern = 'report_invalid' }
        @{ Frames = { New-StdoutFrames "$line`n$line`n" }; Pattern = 'report_invalid' }
        @{ Frames = { New-StdoutFrames "vlite.ha-ready-probe/2 $(New-Report)`n" }; Pattern = 'report_invalid' }
        @{ Frames = { New-StdoutFrames "vlite.ha-ready-probe/1 {`n" }; Pattern = 'report_invalid' }
        @{ Frames = { New-StdoutFrames "vlite.ha-ready-probe/1 [1]`n" }; Pattern = 'report_invalid' }
        @{ Frames = { New-StdoutFrames ("vlite.ha-ready-probe/1 " + (New-Report @{ files = @('x' * 5000) }) + "`n") }; Pattern = 'report_invalid' }
        @{ Frames = { , @(, (New-Frame 0 ([byte[]](@([byte]1) + [byte[]](0xff, 0xfe))))) }; Pattern = 'report_invalid' }
        @{ Frames = { New-ProbeFrames (New-Report @{ projection_sha256 = 'c' * 64 }) }; Pattern = 'secret_projection_digest_mismatch' }
        @{ Frames = { New-ProbeFrames (New-Report @{ generation = 8 }) }; Pattern = 'secret_projection_binding_mismatch' }
        @{ Frames = { New-ProbeFrames (New-Report @{ app_name = 'test-reader' }) }; Pattern = 'secret_projection_binding_mismatch' }
        @{ Frames = { New-ProbeFrames (New-Report @{ value = 'test-only' }) }; Pattern = 'secret_projection_report_invalid' }
        @{ Frames = { New-ProbeFrames ((New-Report) -replace '^\{', '{"role":"writer",') }; Pattern = 'report_invalid' }
        @{ Frames = { throw 'websocket closed' }; Pattern = 'exec_failed' }
    )) {
        New-World
        $script:World.exec["$revision-bbbb2"] = $case.Frames
        Assert-Throws { Invoke-Collect } $case.Pattern
        Assert-NoMaterial $script:LastFailure
        Assert (-not $script:LastFailure.Contains('test-only-exec-token')) 'Refusals must not echo the exec token.'
    }

    # --- Re-list: the revision and the exact replica set must be unchanged after collection.
    foreach ($case in @(
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas += New-Replica "$revision-cccc3"; $script:World.revisions[0].properties.replicas = 3 } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas[0] = New-Replica "$revision-aaaa1" @{} @{ restartCount = 1 } } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas[0] = New-Replica "$revision-aaaa1" @{ createdTime = '2026-11-29T01:00:00Z' } } } }
        # Same instant, different text: only exact string fidelity (no date coercion) sees the change.
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas[0] = New-Replica "$revision-aaaa1" @{ createdTime = '2026-11-29T00:00:00+00:00' } } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas[1] = New-Replica "$revision-dddd4"; } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.app.properties.latestRevisionName = "$appName--g8" } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.replicas[0] = New-Replica "$revision-aaaa1" @{ runningState = 'NotRunning' } } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.app.properties.template.containers[0].image = 'registry.example.invalid/vlite-api@sha256:' + ('b' * 64) } } }
        @{ After = { param($r) if ($r -like '*bbbb2') { $script:World.revisions[0].properties.template.containers[0].image = 'registry.example.invalid/vlite-api@sha256:' + ('b' * 64) } } }
    )) {
        New-World
        $script:World.afterExec = $case.After
        Assert-Throws { Invoke-Collect } 'secret_projection_collection_(set_changed|not_settled|replica_not_running|replica_set_incomplete|binding_mismatch|image_mismatch)'
    }

    # --- Read-only and not wired: no write verbs, no secret reads, deploy and the gate unchanged.
    $source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'secret-projection-collection.ps1')
    $code = ($source -split '\r?\n' | Where-Object { $_ -notmatch '^\s*#' }) -join "`n"
    Assert (-not ($code -match '(?i)listSecrets|HttpMethod\]::(Put|Patch|Delete)|''(PUT|PATCH|DELETE)''|containerapp (update|secret|create)|Invoke-WebRequest|Invoke-RestMethod')) 'Collector must use only read-only ARM operations plus exec auth.'
    Assert ($code.Contains('/getAuthToken') -and ([regex]::Matches($code, 'HttpMethod\]::Post').Count -eq 1)) 'The only POST must be the ACA exec auth token.'
    Assert ($code.Contains("StringContent]::new('{}', [Text.Encoding]::UTF8, 'application/json')")) 'The ACA exec auth POST must send a JSON object body.'
    Assert ($code.Contains('{"Width":121, "Height":40}') -and $code.Contains('ClientWebSocket')) 'ACA exec must send the validated resize frame before reading command output.'

    # --- Regression: a non-generic Task whose runtime type is Task<VoidTaskResult> (as live
    # ClientWebSocket.ConnectAsync/SendAsync return) makes .GetAwaiter().GetResult() emit a
    # VoidTaskResult object. Those leaked into the live Exec output ahead of the byte[][] frames,
    # so the probe marker was never accepted. The leak shape must stay refused (no silent
    # filtering), and every awaited result in the live transport must be captured, not emitted.
    $leak = @(& { [IO.MemoryStream]::new().FlushAsync().GetAwaiter().GetResult() })
    Assert ($leak.Count -eq 1 -and $leak[0].GetType().FullName -ceq 'System.Threading.Tasks.VoidTaskResult') 'Test premise: an unassigned GetResult() on a VoidTaskResult task emits an object.'
    New-World
    $script:World.exec["$revision-bbbb2"] = {
        $stream = [IO.MemoryStream]::new()
        $stream.FlushAsync().GetAwaiter().GetResult(); $stream.FlushAsync().GetAwaiter().GetResult()
        New-ProbeFrames (New-Report)
    }
    Assert-Throws { Invoke-Collect } 'secret_projection_collection_exec_failed'
    $transportAst = (Get-Command New-VLiteHaSecretProjectionCollectionTransport).ScriptBlock.Ast
    $awaits = @($transportAst.FindAll({ param($n) $n -is [Management.Automation.Language.InvokeMemberExpressionAst] -and $n.Member.Value -ceq 'GetResult' }, $true))
    Assert ($awaits.Count -ge 5) "Transport must await its ARM and exec tasks synchronously; found $($awaits.Count)."
    foreach ($await in $awaits) {
        $node = $await.Parent
        while ($node -isnot [Management.Automation.Language.AssignmentStatementAst] -and
            $node -isnot [Management.Automation.Language.NamedBlockAst] -and $node -isnot [Management.Automation.Language.StatementBlockAst]) {
            $node = $node.Parent
        }
        Assert ($node -is [Management.Automation.Language.AssignmentStatementAst]) "Awaited result must be assigned, not emitted to the output stream: $($await.Extent.Text.Split("`n")[0])"
    }
    Assert (-not (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')).Contains('secret-projection-collection')) 'deploy.ps1 must not wire the collector.'
    $gate = @{
        EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
        SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
        DeploymentId = 'test-ha'; Environment = 'test-ha-env'
    }
    Assert-Throws { Assert-VLiteHaQualification $gate } 'HA deployment is blocked'

    # --- PowerShell 7.2 compatibility: no 7.5-only ConvertFrom-Json -DateKind; the strict parser
    # keeps strings exact, keeps -AsHashtable shapes, and refuses duplicates and malformed JSON.
    Assert ($code -notmatch '(?i)-DateKind|ConvertFrom-Json') 'Collector must parse JSON without ConvertFrom-Json, whose date handling differs before PowerShell 7.5.'
    $requires = [regex]::Match($source, '(?m)^#Requires -Version (\d+)\.(\d+)')
    Assert ($requires.Success -and [version]"$($requires.Groups[1].Value).$($requires.Groups[2].Value)" -le [version]'7.2') 'Collector must keep supporting PowerShell 7.2.'
    $parsed = ConvertFrom-VLiteHaCollectionJson '{"t":"2026-11-29T00:00:00Z","o":"2026-11-29T00:00:00+00:00","n":7,"big":9999999999,"f":1.5,"b":true,"z":null,"a":[{"x":"y"}],"one":["s"],"e":[],"Mixed":1}' 'refused'
    Assert ($parsed -is [Collections.IDictionary] -and $parsed.t -is [string] -and $parsed.t -ceq '2026-11-29T00:00:00Z' -and $parsed.o -ceq '2026-11-29T00:00:00+00:00') 'Date-shaped JSON strings must stay exact strings.'
    Assert ($parsed.n -is [int] -and $parsed.n -eq 7 -and $parsed.big -is [long] -and $parsed.f -is [double] -and $parsed.b -is [bool] -and $parsed.b -and $null -eq $parsed.z -and $parsed.Contains('z')) 'Scalars must keep ConvertFrom-Json types.'
    Assert ($parsed.a -is [object[]] -and $parsed.a.Count -eq 1 -and $parsed.a[0] -is [Collections.IDictionary] -and $parsed.a[0].x -ceq 'y') 'Arrays of objects must survive.'
    Assert ($parsed.one -is [object[]] -and $parsed.one.Count -eq 1 -and $parsed.e -is [object[]] -and $parsed.e.Count -eq 0) 'Single-item and empty arrays must stay arrays.'
    Assert ($parsed.mixed -eq 1) 'Keys must be case-insensitive like ConvertFrom-Json -AsHashtable.'
    foreach ($bad in @('{"k":1,"k":2}', '{"a":{"k":1,"k":2}}', '{"a":[{"k":1,"k":2}]}', '{"K":1,"k":2}', '[1]', '"s"', '{', '{"a":1,}', '{"a":1}/*c*/', '', '{"a":1} {"b":2}')) {
        Assert-Throws { ConvertFrom-VLiteHaCollectionJson $bad 'test_refused' } '^test_refused$'
    }

    $dockerfile = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../../../Dockerfile')
    Assert ($dockerfile -match 'COPY --from=build /out/vlite-ready-probe /usr/local/bin/vlite-ready-probe') 'The runtime image must carry the loopback probe.'
} finally {
    Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Output 'All secret projection collection tests passed.'
