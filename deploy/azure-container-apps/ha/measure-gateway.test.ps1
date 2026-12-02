#Requires -Version 7.2
# Offline MEAS-004/005 orchestration tests. Every Azure CLI call, local fixture/analysis process,
# clock and sleep is mocked; nothing here contacts Azure, ACR, Docker or a real /measurement root.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'measure.ps1')

function Assert($Condition, [string]$Message) { if (-not $Condition) { throw $Message } }
function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) "vlite-meas-gw-test-$([guid]::NewGuid().ToString('N'))"
$null = New-Item -ItemType Directory -Path $scratch
$revision = 'a' * 40
$subscription = '00000000-1111-2222-3333-444444444444'
$base = "/subscriptions/$subscription/resourceGroups/vlite-ha-meas-t26"

function ConvertTo-Gzip([byte[]]$Bytes) {
    $stream = [IO.MemoryStream]::new()
    $zip = [IO.Compression.GZipStream]::new($stream, [IO.Compression.CompressionLevel]::Optimal, $true)
    $zip.Write($Bytes, 0, $Bytes.Length); $zip.Dispose()
    $result = $stream.ToArray(); $stream.Dispose()
    return ,$result
}
function Get-Sha([byte[]]$Bytes) { [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant() }
function New-Frame([string]$Json, [string]$Tag = 'VLITE-MEAS') {
    $compressed = ConvertTo-Gzip ([Text.Encoding]::UTF8.GetBytes($Json))
    $base64 = [Convert]::ToBase64String($compressed)
    "$Tag BEGIN $(Get-Sha $compressed) $($compressed.Length)"
    $sequence = 0
    for ($i = 0; $i -lt $base64.Length; $i += 76) {
        $sequence++
        "$Tag $sequence $($base64.Substring($i, [Math]::Min(76, $base64.Length - $i)))"
    }
    "$Tag END $sequence"
}
function Source { [ordered]@{ revision = $script:SourceRevision; dirty_paths = @($script:SourceDirty) } }
function Report([Collections.IDictionary]$Fields) {
    $document = [ordered]@{ qualification = 'proposal_evidence_only'; source = (Source) }
    foreach ($key in $Fields.Keys) { $document[$key] = $Fields[$key] }
    return ($document | ConvertTo-Json -Depth 10 -Compress)
}

$roleFiles = @{
    gateway = @('gateway.json', 'public.json', 'signing.key', 'measurement.json')
    writer = @('trust.json', 'public.json', 'backend.token', 'measurement.json')
    reader = @('trust.json', 'public.json', 'backend.token', 'measurement.json')
    driver = @('gateway.json', 'trust.json', 'public.json', 'signing.key', 'backend.token', 'directory.json', 'manifest.json',
        'load.expected.json', 'suspension.expected.json', 'measurement.json', 'load-0.token', 'suspension-0.token',
        'admin/credentials.json', 'admin/tenants.json')
}

# Builds a fixture prepare summary and per-role export files matching measure-gateway-fixture.py.
# $Tamper may edit: summary, bundles[role], exports[role], files[role], metadata[role].
function New-Fixture([long]$Started, [scriptblock]$Tamper) {
    $fixtureSha = 'f' * 64
    $state = @{ summary = $null; bundles = @{}; exports = @{}; files = @{}; metadata = @{}; text = @{} }
    foreach ($role in 'driver', 'gateway', 'writer', 'reader') {
        $state.metadata[$role] = [ordered]@{ schema = 'vlite-meas-artifacts/1'; source = (Source); fixture_sha256 = $fixtureSha; lineage = 7 }
        $files = [ordered]@{}
        foreach ($name in $roleFiles[$role]) { $files[$name] = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("SECRET-$role-$name")) }
        $state.files[$role] = $files
        $state.bundles[$role] = [ordered]@{ schema = 'vlite-meas-bundle/1'; role = $role; generation = 't26'
            bootstrap_dir = '/measurement/bootstrap'; source = (Source); files = $files }
    }
    if ($Tamper) { & $Tamper $state 'pre' }
    $receipts = [ordered]@{}
    foreach ($role in 'driver', 'gateway', 'writer', 'reader') {
        $state.files[$role]['measurement.json'] = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(
            ($state.metadata[$role] | ConvertTo-Json -Depth 5 -Compress)))
        $compressed = ConvertTo-Gzip ([Text.Encoding]::UTF8.GetBytes(($state.bundles[$role] | ConvertTo-Json -Depth 10 -Compress)))
        $payload = [Convert]::ToBase64String($compressed)
        # The driver spans multiple projections to exercise ordered reassembly.
        $size = if ($role -ceq 'driver') { [int][Math]::Ceiling($payload.Length / 3) } else { 3000 }
        $secrets = @(for ($i = 0; $i * $size -lt $payload.Length; $i++) {
            [ordered]@{ name = "m-$role-t26-$($i + 1)"; value = $payload.Substring($i * $size, [Math]::Min($size, $payload.Length - $i * $size)) }
        })
        $state.exports[$role] = [ordered]@{ schema = 'vlite-meas-secrets/1'; role = $role; generation = 't26'
            bootstrap_dir = '/measurement/bootstrap'; sha256 = (Get-Sha $compressed); compressed_bytes = $compressed.Length; secrets = $secrets }
        $receipts[$role] = [ordered]@{ file = "/measurement/exports/$role.json"; sha256 = (Get-Sha $compressed)
            compressed_bytes = $compressed.Length; projections = $secrets.Count }
    }
    $sha12 = $fixtureSha.Substring(0, 12)
    $state.summary = [ordered]@{
        schema = 'vlite-meas-fixture-prep/1'; qualification = 'proposal_evidence_only'; source = (Source)
        bootstrap_dir = '/measurement/bootstrap'; control_target_file = '/measurement/control-target.json'
        fixture_sha256 = $fixtureSha; generation = 't26'; credentials_expire_not_before_unix_ms = $Started + 7200000
        exports = $receipts
        image = [ordered]@{ context_dir = '/measurement/image'; fixture_file = '/opt/vlite-measure/fixture/database.vlite'
            base_image = "vlitemeast26.azurecr.io/gateway-measure@sha256:$('b' * 64)"
            image = "vlitemeast26.azurecr.io/gateway-measure-fixture:t26-$sha12"
            planned_build = @('az', 'acr', 'build', '--registry', 'vlitemeast26', '--platform', 'linux/amd64', '--no-logs',
                '--file', '/measurement/image/Dockerfile', '--image', "gateway-measure-fixture:t26-$sha12", '/measurement/image') }
        executed = @()
    }
    if ($Tamper) { & $Tamper $state 'post' }
    foreach ($role in 'driver', 'gateway', 'writer', 'reader') {
        $state.text["/measurement/exports/$role.json"] = $state.exports[$role] | ConvertTo-Json -Depth 10 -Compress
    }
    return $state
}

function Get-Replicas([string]$App, [int]$Count, [string]$Suffix = 'x') {
    $role = switch -Wildcard ($App) { '*-gw' { 'gateway' } '*-wr' { 'writer' } '*-rd' { 'reader' } }
    $list = @(for ($i = 1; $i -le $Count; $i++) {
        @{ name = "$App--r1-$Suffix$i"; id = "$base/providers/Microsoft.App/containerApps/$App/revisions/$App--r1/replicas/$App--r1-$Suffix$i"
            properties = @{ createdTime = '2026-11-18T00:00:00Z'
                containers = @(@{ name = $role; ready = $true; runningState = 'Running'; restartCount = 0 }) } }
    })
    return ,$list
}

function New-MutationReport([string]$Profile = 'pilot', [long]$PollMs = 100) {
    $count = if ($Profile -ceq 'full') { 20 } else { 3 }
    $deadline = if ($Profile -ceq 'full') { 30000 } else { 1000 }
    $revocations = [int][Math]::Floor($count / 2)
    [ordered]@{ schema = 'vlite-meas005/1'; stage = 'mutations'; complete = $false
        mutation_and_ingress_checks_complete = $true
        requested = [ordered]@{ mutations = $count; seed = 1; poll_interval_ms = $PollMs; observation_deadline_ms = $deadline
            labels = [ordered]@{ gateway_replicas = '2'; writer_replicas = '1'; reader_replicas = '1'
                gateway_cpu = '1'; gateway_memory = '2Gi'; writer_cpu = '1'; writer_memory = '2Gi'
                reader_cpu = '0.5'; reader_memory = '1Gi'; driver_cpu = '1'; driver_memory = '2Gi'
                routing = 'writer_only'; load = 'idle' } }
        mutations = @(for ($i = 0; $i -lt $count; $i++) {
            $kind, $status = if ($i -lt $revocations) { 'revocation', 401 }
                elseif (($i - $revocations) % 2 -eq 0) { 'suspension', 403 } else { 'resumption', 200 }
            [ordered]@{ index = $i; kind = $kind
                outcome = 'acknowledged'; generation = 2 + $i; observation_deadline_ms = $deadline
                behavior = [ordered]@{ affected_status = $status; unaffected_semantic_match = $true
                    old_generation_envelope = 'envelope_stale'; scope = 'ingress_behavior_only_not_replica_coverage' } }
        }) }
}

function Reset-Mock([string]$Measurement, [string[]]$Dirty = @()) {
    $script:SourceDirty = @($Dirty)
    $script:Now = 1800000000000L
    $script:Calls = [Collections.Generic.List[string]]::new()
    $script:BuildStatus = 'Succeeded'
    $script:LocalCalls = [Collections.Generic.List[object]]::new()
    $script:Manifests = @{}
    $script:FixturePlan = $null
    $script:RootEmpty = $true
    $script:RootEmptySequence = [Collections.Generic.List[bool]]::new()
    $script:GroupExists = $false
    $script:DeleteFails = $false
    $script:FixtureCleanupExit = 0
    $script:PrepareExit = 0
    $script:Tamper = $null
    $script:SummaryLines = $null
    $script:JobStatus = @{ 'vlite-meas-t26-pub' = 'Succeeded'; 'vlite-meas-t26-drv' = 'Succeeded' }
    # Driver statuses consumed in order before JobStatus applies; DuringGatewayCount applies while any remain.
    $script:JobStatusSequence = [Collections.Generic.List[string]]::new()
    $script:DuringGatewayCount = 0
    $script:Fixture = $null
    $script:AfterReplicaSuffix = 'x'
    $script:SourceRevision = $revision
    $script:OnCall = $null
    $script:ConsoleDownPublish = $false
    $script:QueryReadyAfter = 0
    $script:QueryCount = 0
    $script:PublishLog = New-Frame (Report ([ordered]@{ schema = 'vlite-meas-runtime/1'; operation = 'publish'; generation = 1
        control_state_published = $true; authority_mode = 'off'; read_routing = 'writer_only' }))
    $script:DriverLog = if ($Measurement -ceq 'MEAS-005') {
        $script:MutationJson = Report (New-MutationReport)
        $script:CompanionJson = Report ([ordered]@{ schema = 'vlite-meas005-driver-clock/1'; scope = 'job_local_driver_process_only'
            binding = [ordered]@{ job_name = 'vlite-meas-t26-drv'; job_execution = 'vlite-meas-t26-drv-abc12' } })
        # The companion precedes the unchanged mutation frame; console lines may carry a prefix.
        @(New-Frame $script:CompanionJson 'VLITE-CLOCK' | ForEach-Object { "2026-11-18T00:00:01Z $_" }) + @(New-Frame $script:MutationJson)
    } else {
        New-Frame (Report ([ordered]@{ schema = 'vlite-meas004/1'; order = 'ABBA'; windows = @(@{ rate = 5 }) }))
    }
    $script:ClockReceipt = [ordered]@{ schema = 'vlite-meas005-driver-clock-check/1'; operation = 'check_driver_clock'
        complete = $true; incomplete_reasons = @() }
    $script:ClockExit = 0
    $script:ClockRuntime = $null
    $script:ClockCompanion = $null
    $script:AnalysisLog = New-Frame (Report ([ordered]@{ schema = 'vlite-meas005/1'; stage = 'analysis'; complete = $true; replicas = @() }))
    $script:AnalysisExit = 0
    $script:ObserverMissing = ''
    $script:TamperInventory = $null
    $script:TamperObserver = $null
}

$script:VLiteMeasIsLinux = $true
function Get-VLiteMeasUnixMs { return $script:Now }
function Start-Sleep { param([int]$Seconds, [int]$Milliseconds) $script:Now += [long]$Seconds * 1000 + $Milliseconds }
function Test-VLiteMeasFixtureRootEmpty {
    if ($null -ne $script:RootEmptySequence -and $script:RootEmptySequence.Count -gt 0) {
        $next = $script:RootEmptySequence[0]; $script:RootEmptySequence.RemoveAt(0); return $next
    }
    return $script:RootEmpty
}
function Get-VLiteMeasFixtureFile([string]$Path) {
    $script:Calls.Add("read $Path")
    if (-not $script:Fixture.text.ContainsKey($Path)) { throw 'missing fixture file' }
    return $script:Fixture.text[$Path]
}
function Invoke-VLiteMeasLocal([string]$FilePath, [string[]]$Arguments, [hashtable]$Environment) {
    Assert ($FilePath -ceq 'python3') 'Local tool must be python3'
    Assert ($Environment.VLITE_RESOURCE_SOURCE_REVISION -ceq $revision -and $Environment.ContainsKey('VLITE_RESOURCE_SOURCE_DIRTY_PATHS')) 'Provenance env missing'
    $script:LocalCalls.Add(@{ Arguments = $Arguments; Environment = $Environment })
    if ($Arguments -contains 'prepare') {
        $planFile = $Arguments[[array]::IndexOf($Arguments, '--plan') + 1]
        $script:FixturePlan = [IO.File]::ReadAllText($planFile) | ConvertFrom-Json -AsHashtable
        $script:Fixture = New-Fixture $script:Now $script:Tamper
        if ($script:PrepareExit) { return @{ ExitCode = 1; Output = @('VLITE-MEAS FAILED 1') } }
        $lines = if ($script:SummaryLines) { & $script:SummaryLines $script:Fixture } else { @($script:Fixture.summary | ConvertTo-Json -Depth 20 -Compress) }
        return @{ ExitCode = 0; Output = $lines }
    }
    if ($Arguments -contains 'cleanup') {
        if ($script:FixtureCleanupExit) { return @{ ExitCode = 1; Output = @('VLITE-MEAS FAILED 1') } }
        return @{ ExitCode = 0; Output = @('{"schema":"vlite-meas-fixture-cleanup/1","removed":true}') }
    }
    $runtimeFile = $Arguments[[array]::IndexOf($Arguments, '--config') + 1]
    $runtime = [IO.File]::ReadAllText($runtimeFile) | ConvertFrom-Json -AsHashtable
    $script:LocalCalls[$script:LocalCalls.Count - 1].Operation = $runtime.operation
    # Both offline consumers must receive the exact verified mutation bytes, not re-serialized values.
    $mutationHex = [Convert]::ToHexString((ConvertFrom-VLiteMeasLog @($script:DriverLog)))
    if ($runtime.operation -ceq 'check_driver_clock') {
        $script:ClockRuntime = $runtime
        $script:ClockCompanion = [IO.File]::ReadAllText($runtime.clock_evidence_file)
        $mutationBytes = [IO.File]::ReadAllBytes($runtime.mutation_evidence_file)
        Assert ([Convert]::ToHexString($mutationBytes) -ceq $mutationHex) 'Clock check must receive the exact mutation evidence bytes'
        $receipt = [ordered]@{ companion_sha256 = (Get-Sha ([IO.File]::ReadAllBytes($runtime.clock_evidence_file)))
            mutation_evidence_sha256 = (Get-Sha $mutationBytes); job_name = $runtime.job_name; job_execution = $runtime.job_execution }
        foreach ($key in $script:ClockReceipt.Keys) { $receipt[$key] = $script:ClockReceipt[$key] }
        return @{ ExitCode = $script:ClockExit; Output = @(New-Frame (Report $receipt)) }
    }
    $script:AnalyzeRuntime = $runtime
    $script:AnalyzeNative = [IO.File]::ReadAllText($script:AnalyzeRuntime.native_config) | ConvertFrom-Json -AsHashtable
    Assert ([Convert]::ToHexString([IO.File]::ReadAllBytes($script:AnalyzeNative.mutation_evidence_file)) -ceq $mutationHex) 'Analysis must receive the exact mutation evidence bytes'
    return @{ ExitCode = $script:AnalysisExit; Output = @($script:AnalysisLog) }
}
function Invoke-VLiteMeasAz {
    param([string[]]$Arguments, [switch]$Raw)
    $line = $Arguments -join ' '
    $script:Calls.Add($line)
    Assert ($Arguments[-2] -ceq '--subscription' -and $Arguments[-1] -ceq $subscription) "Missing subscription: $line"
    Assert ($line -notmatch '<[a-z0-9-]+(:[a-z0-9-]+)?>') "Unresolved placeholder: $line"
    if ($script:OnCall) { & $script:OnCall $line }
    function Value([string]$Flag) { $Arguments[[array]::IndexOf($Arguments, $Flag) + 1] }
    switch -Regex ($line) {
        '^group exists' { return $script:GroupExists }
        'check-name' { return @{ nameAvailable = $true } }
        '^group delete' { if ($script:DeleteFails) { throw 'delete failed' }; return }
        '^acr run' {
            return @{ status = $script:BuildStatus }
        }
        '^acr build' { return }
        '^acr repository show .*gateway-measure-fixture:' { return @{ digest = "sha256:$('c' * 64)" } }
        '^acr repository show' { return @{ digest = "sha256:$('b' * 64)" } }
        '^identity create' {
            $name = Value '--name'
            $role = $name.Split('-')[3]
            return @{ id = "$base/providers/Microsoft.ManagedIdentity/userAssignedIdentities/$name"
                principalId = "principal-$role-9f8e7d"; clientId = "client-$role-1a2b3c" }
        }
        '^containerapp env create' {
            return @{ id = "$base/providers/Microsoft.App/managedEnvironments/vlite-meas-t26-env"
                properties = @{ defaultDomain = 'calm-sea-1.westus2.azurecontainerapps.io'
                    appLogsConfiguration = @{ logAnalyticsConfiguration = @{ customerId = 'workspace-55aa66bb' } } } }
        }
        '^containerapp (job )?create' {
            $name = Value '--name'
            $script:Manifests[$name] = [IO.File]::ReadAllText((Value '--yaml')) | ConvertFrom-Json -AsHashtable
            return @{ id = "x/$name" }
        }
        '^containerapp job start' { return @{ name = "$(Value '--name')-abc12" } }
        '^containerapp job execution show' {
            $job = Value '--name'
            if ($job -ceq 'vlite-meas-t26-drv' -and $script:JobStatusSequence.Count) {
                $next = $script:JobStatusSequence[0]; $script:JobStatusSequence.RemoveAt(0)
                return @{ properties = @{ status = $next } }
            }
            return @{ properties = @{ status = $script:JobStatus[$job] } }
        }
        '^containerapp job logs show' {
            if ($script:ConsoleDownPublish -and (Value '--name') -ceq 'vlite-meas-t26-pub') { throw 'console unavailable for completed execution' }
            if ((Value '--name') -ceq 'vlite-meas-t26-pub') { return $script:PublishLog }
            return $script:DriverLog
        }
        '^containerapp replica list' {
            $app = Value '--name'
            $count = if ($app -like '*-gw') { 2 } else { 1 }
            $before = @($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' }).Count -eq 0
            if (-not $before -and $app -like '*-gw' -and $script:DuringGatewayCount -and $script:JobStatusSequence.Count) {
                $count = $script:DuringGatewayCount
            }
            $suffix = if ($before) { 'x' } else { $script:AfterReplicaSuffix }
            $replicas = Get-Replicas $app $count $suffix
            if ($script:TamperInventory) { $replicas = @(& $script:TamperInventory $replicas $before) }
            return ,$replicas
        }
        '^containerapp logs show' {
            $replica = Value '--replica'
            if ($replica -ceq $script:ObserverMissing) { return @() }
            $role = if ($replica -like '*-gw--*') { 'gateway' } else { 'backend' }
            $observed = [ordered]@{ schema = 'vlite-meas005-observer/1'; replica = $replica; role = $role
                app = (Value '--name'); revision = (Value '--revision')
                owns_serving_child = $true; terminated_early = $false; interrupted = $false; events = @() }
            if ($script:TamperObserver) { & $script:TamperObserver $observed }
            return New-Frame (Report $observed)
        }
        '^monitor log-analytics query' {
            $script:QueryCount++
            # Models Log Analytics ingestion lag: rows appear only after QueryReadyAfter empty polls.
            if ($script:QueryReadyAfter -gt 0 -and $script:QueryCount -gt $script:QueryReadyAfter) {
                return @($script:PublishLog | ForEach-Object { @{ Log_s = $_ } })
            }
            throw 'no rows'
        }
        default { return @{ id = 'ok' } }
    }
}

function Invoke-Live([string]$Measurement, [hashtable]$Extra = @{}) {
    $out = Join-Path $scratch ([guid]::NewGuid().ToString('N'))
    $options = @{ Id = 't26'; SourceRevision = $revision; OutDir = $out; SubscriptionId = $subscription
        Measurements = @($Measurement); FixtureServer = '/opt/vlite/bin/vlite-server' }
    if ($Measurement -ceq 'MEAS-005') { $options.ControlProgram = '/opt/vlite/bin/ha-meas005' }
    foreach ($key in $Extra.Keys) { $options[$key] = $Extra[$key] }
    $config = Test-VLiteMeasParameters $options
    $config.DirtyPaths = ($script:SourceDirty -join "`n")
    $result = @{ Error = $null; Out = $out; Summary = $null }
    try { $null = Invoke-VLiteMeasGateway $config 6>$null 3>$null } catch { $result.Error = $_.Exception.Message }
    $summaryFile = Join-Path $out 'summary.json'
    if (Test-Path -LiteralPath $summaryFile) {
        $result.SummaryText = [IO.File]::ReadAllText($summaryFile)
        $result.Summary = $result.SummaryText | ConvertFrom-Json -AsHashtable
    }
    return $result
}

function Assert-Cleaned($Result, [string]$Label) {
    Assert ($script:Calls -contains "group delete --name vlite-ha-meas-t26 --yes --no-wait --subscription $subscription") "$Label`: group not deleted"
    Assert ($Result.Summary.cleanupStatus -ceq 'Deleted') "$Label`: cleanup status"
    if ($script:LocalCalls.Count) {
        Assert (@($script:LocalCalls | Where-Object { $_.Arguments -contains 'cleanup' }).Count -ge 1) "$Label`: fixture cleanup missing"
    }
}

function Assert-FixtureRefusal([string]$Label, [scriptblock]$Tamper, [string]$Reason, [scriptblock]$Setup = $null) {
    Reset-Mock 'MEAS-004'
    $script:Tamper = $Tamper
    if ($Setup) { & $Setup }
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -ceq 'MEAS-004 failed at ValidateFixture; diagnostics withheld.') "$Label`: unexpected error $($result.Error)"
    Assert ($result.Summary.failureReason -ceq $Reason) "$Label`: reason $($result.Summary.failureReason)"
    Assert (-not ($script:Calls | Where-Object { $_ -like 'acr build*gateway-measure-fixture*' -or $_ -like 'containerapp create*' -or $_ -like 'containerapp job create*' })) "$Label`: continued after refusal"
    Assert ($result.Summary.fixtureCleanup -ceq 'Removed') "$Label`: fixture not cleaned"
    Assert-Cleaned $result $Label
    Assert (-not $result.SummaryText.Contains('SECRET-')) "$Label`: summary leaked fixture material"
}

try {
    # ---- Plan: offline, non-mutating, verifiable. ----
    function az { throw 'az must not be called' }
    function git { throw 'git must not be called' }
    $saved = ${function:Invoke-VLiteMeasAz}
    $savedLocal = ${function:Invoke-VLiteMeasLocal}
    function Invoke-VLiteMeasAz { throw 'Azure must not be called in Plan' }
    function Invoke-VLiteMeasLocal { throw 'Local processes must not run in Plan' }
    $script:VLiteMeasIsLinux = $false  # -Plan is host-independent
    foreach ($measurement in 'MEAS-004', 'MEAS-005') {
        $out = Join-Path $scratch "plan-$measurement"
        $steps = @(Invoke-VLiteMeas -Options @{ Id = 't26'; SourceRevision = $revision; OutDir = $out; Plan = $true
            Measurements = @($measurement) } 6>$null)
        Assert (-not (Test-Path -LiteralPath $out)) 'Plan must not create OutDir'
        $order = ($steps | ForEach-Object { $_.Step }) | Select-Object -Unique
        $expected = @('CheckGroup', 'CheckRegistryName', 'CheckStorageName', 'CreateGroup', 'CreateRegistry', 'BuildMeasureImage',
            'ShowMeasureImage', 'CreateIdentity', 'GrantPull', 'CreateStorage', 'CreateControlContainer', 'GrantControl',
            'CreateEnvironment', 'PrepareFixture', 'BuildFixtureImage', 'ShowFixtureImage', 'CreatePublishJob', 'StartPublish',
            'PollPublish', 'ReadPublish', 'QueryPublish', 'CreateApp', 'CreateDriverJob', 'CleanupFixture', 'InventoryBefore',
            'StartDriver', 'PollDriver', 'ReadDriver', 'QueryDriver', 'InventoryAfter')
        if ($measurement -ceq 'MEAS-005') { $expected += @('CheckDriverClock', 'ReadObserver', 'QueryObserver', 'Analyze') }
        $expected += @('DeleteGroup', 'WaitDeleted')
        Assert (($order -join ',') -ceq ($expected -join ',')) "$measurement plan order differs: $($order -join ',')"
        $apps = @($steps | Where-Object Step -ceq 'CreateApp' | ForEach-Object Role)
        $expectedApps = if ($measurement -ceq 'MEAS-005') { 'writer,reader,gateway' } else { 'writer,gateway' }
        Assert (($apps -join ',') -ceq $expectedApps) "$measurement app set differs"
        Assert (@($steps | Where-Object Step -ceq 'PrepareFixture').Count -eq 1) 'Exactly one bootstrap must be planned'
        $measureBuild = $steps | Where-Object Step -ceq 'BuildMeasureImage'
        $taskPath = $measureBuild.Arguments[[array]::IndexOf($measureBuild.Arguments, '--file') + 1]
        $context = $measureBuild.Arguments[-3]
        Assert (-not [IO.Path]::IsPathRooted($taskPath) -and (Test-Path -LiteralPath (Join-Path $context $taskPath) -PathType Leaf)) 'ACR must resolve the task file inside the uploaded source'
        $taskYaml = [IO.File]::ReadAllText((Join-Path $context $taskPath))
        Assert ($taskYaml.Contains('DOCKER_BUILDKIT=1') -and $taskYaml.Contains('--target gateway-measure') -and
            $taskYaml.Contains('gateway-measure:{{.Values.revision}}') -and $measureBuild.Arguments -ccontains "revision=$revision") 'Build and push must use the pinned source tag'
        $text = $steps | ConvertTo-Json -Depth 30
        foreach ($needle in '<subscription>', '<projections:driver>', '<client-id:gateway>', 'vlite-ha-meas-t26', 'vliteMeasurementOwner=ha-harness') {
            Assert ($text.Contains($needle)) "$measurement plan lacks $needle"
        }
        Assert (-not ($text -match 'SECRET-|principal-[a-z]+-9f8e|client-[a-z]+-1a2b')) 'Plan must contain placeholders only'
        foreach ($step in $steps | Where-Object Tool -ceq 'az') {
            Assert ($step.Arguments[-2] -ceq '--subscription') "$($step.Step) lacks subscription"
            Assert ($step.Arguments -notcontains 'containerapp' -or $step.Arguments -notcontains 'exec') 'exec is not used'
        }
        $build = ($steps | Where-Object Step -ceq 'BuildFixtureImage').Arguments
        Assert (($build[0..11] -join ' ') -ceq 'acr build --registry vlitemeast26 --platform linux/amd64 --no-logs --file /measurement/image/Dockerfile --image gateway-measure-fixture:t26-<fixture-sha12> /measurement/image') 'Fixture build must follow the helper plan'
        $fixturePlan = ($steps | Where-Object Step -ceq 'PrepareFixture').Manifest
        Assert ((@($fixturePlan.Keys) -join ',') -ceq 'server,writer_url,audience,control_target,control_object,generation,registry,base_image,fixture_repository,poll_interval_ms,revocations,max_replicas') 'Fixture plan keys differ'
        Assert ($fixturePlan.max_replicas -is [int] -and $fixturePlan.max_replicas -eq 2) 'Fixed-two fixture plan pins runtime max 2'
        Assert ($fixturePlan.writer_url -ceq 'https://vlite-meas-t26-wr.internal.<default-domain>') 'Fixture writer URL differs'
        foreach ($create in $steps | Where-Object { $_.Step -cin 'CreateApp', 'CreatePublishJob', 'CreateDriverJob' }) {
            $manifest = $create.Manifest
            $names = @($manifest.properties.configuration.secrets | ForEach-Object { $_.name })
            Assert (@($names | Where-Object { $_ -like '<projections:*' -and $_ -cne "<projections:$($create.Role)>" }).Count -eq 0) "$($create.Step) mixes role projections"
            $identities = @($manifest.identity.userAssignedIdentities.Keys)
            Assert ($identities.Count -eq 1 -and $identities[0] -like "*/vlite-meas-t26-$($create.Role)-id") "$($create.Step) identity differs"
            Assert ($manifest.properties.configuration.registries[0].identity -ceq $identities[0]) 'Registry identity differs'
            $script = $manifest.properties.template.containers[0].args[0]
            Assert ($script.Contains('cp -L /run/vlite-meas/*') -and $script.Contains('umask 077')) 'Container script must copy private secrets'
            if ($create.Role -cin 'writer', 'reader') {
                Assert ($names -contains 'cfg-copy' -and $script.Contains('cfg-copy')) 'Backends copy the exact fixture'
                $run = ($manifest.properties.configuration.secrets | Where-Object name -ceq 'cfg-run').value | ConvertFrom-Json -AsHashtable
                Assert ($run.database_file -ceq "/measurement/$($create.Role)/database.vlite") 'Backend database path differs'
            } else { Assert ($names -notcontains 'cfg-copy') 'Only backends copy the fixture' }
            if ($create.Step -ceq 'CreateApp') {
                $scale = $manifest.properties.template.scale
                $count = if ($create.Role -ceq 'gateway') { 2 } else { 1 }
                Assert ($scale.minReplicas -eq $count -and $scale.maxReplicas -eq $count) 'Apps use fixed replica counts'
                Assert ($manifest.properties.configuration.ingress.external -eq $false) 'Apps use internal ingress only'
            } else {
                Assert ($manifest.properties.configuration.replicaRetryLimit -eq 0 -and
                    $manifest.properties.configuration.manualTriggerConfig.parallelism -eq 1) 'Jobs are never retried'
            }
        }
        $driver = ($steps | Where-Object Step -ceq 'CreateDriverJob').Manifest.properties.configuration.secrets
        $native = ($driver | Where-Object name -ceq 'cfg-native').value | ConvertFrom-Json -AsHashtable
        if ($measurement -ceq 'MEAS-004') {
            Assert ($fixturePlan.poll_interval_ms -eq 1000 -and $fixturePlan.revocations -eq 10) 'MEAS-004 fixture defaults changed'
            Assert (($native.rates -join ',') -ceq '5' -and $native.requested.trial -ceq 'fixed-two') 'MEAS-004 pilot settings differ'
            Assert ($native.direct_url -ceq 'https://vlite-meas-t26-wr.internal.<default-domain>') 'Direct URL differs'
        } else {
            Assert ($native.poll_interval_ms -eq 100 -and $native.observation_deadline_ms -eq 1000 -and
                $native.mutations -eq 3 -and $native.seed -eq 1 -and $fixturePlan.poll_interval_ms -eq 100 -and
                $fixturePlan.revocations -eq 1) 'MEAS-005 pilot settings differ'
            $observe = ((($steps | Where-Object { $_.Step -ceq 'CreateApp' -and $_.Role -ceq 'gateway' }).Manifest.properties.configuration.secrets |
                Where-Object name -ceq 'cfg-run').value | ConvertFrom-Json -AsHashtable)
            Assert ($observe.operation -ceq 'observe' -and $observe.observe_interval_ms -eq 50 -and $observe.duration_secs -eq 1200 -and
                -not $observe.Contains('database_file') -and -not $observe.Contains('clock_reference')) 'Gateway observer config differs'
        }
    }
    # ---- Opt-in scale trial plan: offline shape only, never evidence of scale-out. ----
    $trialOptions = @{ Id = 't26'; SourceRevision = $revision; OutDir = (Join-Path $scratch 'plan-trial'); Plan = $true; Measurements = @('MEAS-004') }
    $defaultJson = ConvertTo-Json @(Invoke-VLiteMeas -Options $trialOptions.Clone() 6>$null) -Depth 40
    $fixedJson = ConvertTo-Json @(Invoke-VLiteMeas -Options ($trialOptions.Clone() + @{ GatewayTrial = 'fixed-two' }) 6>$null) -Depth 40
    # Each plan stamps its own one-day expiry at second resolution, so two plans built a moment apart can
    # straddle a second. Mask exactly that stamp, asserted to occur once per plan so that a future second
    # timestamp cannot hide a difference, and compare everything else exactly.
    $expiry = 'vliteMeasurementExpires=\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ'
    Assert ([regex]::Matches($defaultJson, $expiry).Count -eq 1 -and [regex]::Matches($fixedJson, $expiry).Count -eq 1) 'Each plan must stamp exactly one expiry'
    Assert (($defaultJson -creplace $expiry, 'vliteMeasurementExpires=<expiry>') -ceq
        ($fixedJson -creplace $expiry, 'vliteMeasurementExpires=<expiry>')) 'Explicit fixed-two must equal the default plan'
    Assert (-not $defaultJson.Contains('http_concurrency') -and -not $defaultJson.Contains('InventoryDuring') -and
        -not $defaultJson.Contains('http-concurrency')) 'Default plan has no scale trial'
    $scaleSteps = @(Invoke-VLiteMeas -Options ($trialOptions.Clone() + @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '10' }) 6>$null)
    $scaleFixture = ($scaleSteps | Where-Object Step -ceq 'PrepareFixture').Manifest
    Assert ($scaleFixture.max_replicas -is [int] -and $scaleFixture.max_replicas -eq 4) 'Scale fixture plan carries runtime max 4'
    $scaleApps = @($scaleSteps | Where-Object Step -ceq 'CreateApp')
    Assert ($scaleApps.Count -eq 2) 'Scale trial creates the writer and gateway only'
    foreach ($create in $scaleApps) {
        $scale = $create.Manifest.properties.template.scale
        if ($create.Role -ceq 'gateway') {
            $rules = @($scale.rules)
            Assert ($scale.minReplicas -eq 2 -and $scale.maxReplicas -eq 4 -and $rules.Count -eq 1 -and
                $rules[0].name -ceq 'http-concurrency' -and $rules[0].http.metadata.concurrentRequests -ceq '10' -and
                @($rules[0].http.metadata.Keys).Count -eq 1) 'Scale gateway uses 2..4 replicas and one HTTP concurrency rule'
        } else {
            Assert ($scale.minReplicas -eq 1 -and $scale.maxReplicas -eq 1 -and -not $scale.Contains('rules')) 'Scale trial keeps the writer fixed'
        }
    }
    $scaleNative = (($scaleSteps | Where-Object Step -ceq 'CreateDriverJob').Manifest.properties.configuration.secrets |
        Where-Object name -ceq 'cfg-native').value | ConvertFrom-Json -AsHashtable
    Assert ($scaleNative.requested.trial -ceq 'scale' -and $scaleNative.requested.runtime_max_replicas -ceq '4' -and
        $scaleNative.requested.http_concurrency -ceq '10' -and $scaleNative.requested.routing -ceq 'writer_only' -and
        @($scaleNative.requested.Keys).Count -eq 6) 'Scale labels differ'
    $order = [Collections.Generic.List[string]]::new(); foreach ($step in $scaleSteps) { $order.Add($step.Step) }
    Assert (@($scaleSteps | Where-Object Step -ceq 'InventoryDuring').Count -eq 2 -and
        $order.IndexOf('InventoryDuring') -gt $order.IndexOf('PollDriver') -and
        $order.LastIndexOf('InventoryDuring') -lt $order.IndexOf('InventoryAfter')) 'Scale plan samples inventory while the driver runs'
    foreach ($threshold in '25', '50', '100') {
        $steps = @(Invoke-VLiteMeas -Options ($trialOptions.Clone() + @{ GatewayTrial = 'scale'; GatewayScaleThreshold = $threshold }) 6>$null)
        $gw = ($steps | Where-Object { $_.Step -ceq 'CreateApp' -and $_.Role -ceq 'gateway' }).Manifest.properties.template.scale
        Assert ($gw.rules[0].http.metadata.concurrentRequests -ceq $threshold) "Scale threshold $threshold differs"
    }
    $full = @(Invoke-VLiteMeas -Options @{ Id = 't26'; SourceRevision = $revision; OutDir = (Join-Path $scratch 'plan-full'); Plan = $true
        Measurements = @('MEAS-004'); GatewayProfile = 'full' } 6>$null)
    $native = (($full | Where-Object Step -ceq 'CreateDriverJob').Manifest.properties.configuration.secrets | Where-Object name -ceq 'cfg-native').value | ConvertFrom-Json -AsHashtable
    Assert (($native.rates -join ',') -ceq '50,200,800,1600' -and $native.duration_secs -eq 180 -and $native.max_in_flight -eq 256) 'Full MEAS-004 settings differ from the contract'
    foreach ($poll in 1, 100, 250, 500, 1000, 2000, 5000) {
        $steps = @(Invoke-VLiteMeas -Options @{ Id = "sweep$poll"; SourceRevision = $revision; Plan = $true
            OutDir = (Join-Path $scratch "sweep-$poll"); Measurements = @('MEAS-005')
            GatewayProfile = 'full'; GatewayPollMs = "$poll" } 6>$null)
        $fixturePlan = ($steps | Where-Object Step -ceq 'PrepareFixture').Manifest
        $native = (($steps | Where-Object Step -ceq 'CreateDriverJob').Manifest.properties.configuration.secrets |
            Where-Object name -ceq 'cfg-native').value | ConvertFrom-Json -AsHashtable
        Assert ($fixturePlan.poll_interval_ms -eq $poll -and $fixturePlan.revocations -eq 10 -and
            $native.poll_interval_ms -eq $poll -and $native.observation_deadline_ms -eq 30000 -and
            $native.mutations -eq 20) "Sweep $poll does not share effective settings"
    }
    foreach ($measurement in 'MEAS-004', 'MEAS-005') {
        $steps = @(Invoke-VLiteMeas -Options @{ Id = 't26'; SourceRevision = $revision; Plan = $true
            OutDir = (Join-Path $scratch "existing-$measurement"); Measurements = @($measurement)
            TargetResourceGroup = 'vlite-ha-test-20261126' } 6>$null)
        $order = ($steps | ForEach-Object { $_.Step }) | Select-Object -Unique
        $expected = @('CheckGroup', 'CheckRegistryName', 'CheckStorageName', 'ListResources', 'ListAssignments', 'CheckManagedGroup',
            'CreateRegistry', 'BuildMeasureImage', 'ShowMeasureImage', 'CreateIdentity', 'GrantPull', 'CreateStorage',
            'CreateControlContainer', 'GrantControl', 'CreateWorkspace', 'WorkspaceKeys', 'CreateEnvironmentRest', 'ShowEnvironment',
            'PrepareFixture', 'BuildFixtureImage', 'ShowFixtureImage', 'CreatePublishJob', 'StartPublish', 'PollPublish', 'ReadPublish',
            'QueryPublish', 'CreateApp', 'CreateDriverJob', 'CleanupFixture', 'InventoryBefore', 'StartDriver', 'PollDriver',
            'ReadDriver', 'QueryDriver', 'InventoryAfter')
        if ($measurement -ceq 'MEAS-005') { $expected += @('CheckDriverClock', 'ReadObserver', 'QueryObserver', 'Analyze') }
        $expected += @('DeleteAssignment', 'DeleteResource', 'DeleteWorkspace')
        Assert (($order -join ',') -ceq ($expected -join ',')) "Existing $measurement plan order differs: $($order -join ',')"
        $flat = @($steps | Where-Object Tool -ceq 'az' | ForEach-Object { $_.Arguments -join ' ' })
        Assert (-not ($flat | Where-Object { $_ -like 'group create*' -or $_ -like 'group delete*' -or $_ -like 'containerapp env create*' })) 'Existing mode never creates or deletes a group, nor lets the CLI auto-create a workspace'
        Assert (-not ($flat | Where-Object { $_ -match 'vlite-ha-meas-t26|workspace-vlitehatest|vlite-ha-qual-env|vlite-ha-test-env|vlitehaqualvnet' })) 'Existing mode names only run-owned resources'
        $tagged = 'vliteMeasurement=t26', 'vliteMeasurementOwner=ha-harness'
        foreach ($create in $steps | Where-Object { $_.Step -cin 'CreateRegistry', 'CreateIdentity', 'CreateStorage', 'CreateWorkspace' }) {
            $at = [array]::IndexOf($create.Arguments, '--tags')
            Assert ($at -gt 0 -and $create.Arguments[$at + 1] -ceq $tagged[0] -and $create.Arguments[$at + 2] -ceq $tagged[1] -and
                $create.Arguments[$at + 3] -cmatch '\AvliteMeasurementExpires=\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ\z') "$($create.Step) lacks run tags"
            Assert ($create.Arguments[-2] -ceq '--subscription') "$($create.Step) lacks subscription"
        }
        $expiries = @($steps | ForEach-Object { $_.Arguments } | Where-Object { $_ -like 'vliteMeasurementExpires=*' } | Select-Object -Unique)
        Assert ($expiries.Count -eq 1) 'Every create shares one expiry'
        foreach ($create in $steps | Where-Object { $_.Step -cin 'CreateApp', 'CreatePublishJob', 'CreateDriverJob', 'CreateEnvironmentRest' }) {
            $map = $create.Manifest.tags
            Assert ($map.vliteMeasurement -ceq 't26' -and $map.vliteMeasurementOwner -ceq 'ha-harness' -and
                "vliteMeasurementExpires=$($map.vliteMeasurementExpires)" -ceq $expiries[0]) "$($create.Step) manifest lacks run tags"
        }
        $env = $steps | Where-Object Step -ceq 'CreateEnvironmentRest'
        Assert (($env.Arguments[0..3] -join ' ') -ceq 'rest --method put --uri' -and
            $env.Arguments[4] -ceq 'https://management.azure.com/subscriptions/<subscription>/resourceGroups/vlite-ha-test-20261126/providers/Microsoft.App/managedEnvironments/vlite-meas-t26-env?api-version=2024-03-01' -and
            $env.Arguments[6] -ceq '@<env-body>') 'Environment is created by an exact ARM PUT from a private body file'
        $logs = $env.Manifest.properties.appLogsConfiguration.logAnalyticsConfiguration
        Assert ($logs.customerId -ceq '<workspace-id>' -and $logs.sharedKey -ceq '<withheld>' -and
            $env.Manifest.properties.workloadProfiles[0].workloadProfileType -ceq 'Consumption') 'Planned environment body withholds the workspace key'
        Assert ((($steps | Where-Object Step -ceq 'CheckManagedGroup').Arguments[0..3] -join ' ') -ceq
            'group exists --name ME_vlite-meas-t26-env_vlite-ha-test-20261126_westus2') 'Managed infrastructure group is checked'
        Assert (((($steps | Where-Object Step -ceq 'DeleteWorkspace').Arguments)[0..9] -join ' ') -ceq
            'monitor log-analytics workspace delete --resource-group vlite-ha-test-20261126 --workspace-name vlite-meas-t26-law --force --yes') 'Workspace delete is exact and unrecoverable'
        foreach ($step in $steps | Where-Object Tool -ceq 'az') { Assert ($step.Arguments[-2] -ceq '--subscription') "$($step.Step) lacks subscription" }
    }

    # ---- Option refusals. ----
    $opts = @{ Id = 't26'; SourceRevision = $revision; OutDir = (Join-Path $scratch 'opts'); Plan = $true }
    foreach ($bad in @(
        @{ Measurements = @('MEAS-004'); Tiers = @(1) }, @{ Measurements = @('MEAS-005'); Records = '5' },
        @{ Measurements = @('MEAS-004'); Image = 'x/y:1' }, @{ Measurements = @('MEAS-004'); KeepOnFailure = $true },
        @{ Measurements = @('MEAS-004'); ControlProgram = '/x/y' }, @{ Measurements = @('MEAS-005'); GatewayProfile = 'huge' },
        @{ Measurements = @('MEAS-005'); FixtureServer = 'relative/server' }, @{ Measurements = @('MEAS-005'); FixtureServer = '/a/../b' },
        @{ Measurements = @('MEAS-007'); FixtureServer = '/a/b' }, @{ Measurements = @('MEAS-002'); GatewayProfile = 'pilot' },
        @{ Measurements = @('MEAS-004', 'MEAS-005') }, @{ Measurements = @('MEAS-004'); Samples = '5' },
        @{ Measurements = @('MEAS-004'); GatewayPollMs = '100' }, @{ Measurements = @('MEAS-006'); GatewayPollMs = '100' },
        @{ Measurements = @('MEAS-004'); ClockReferenceUrl = 'https://time.example.internal/clock' },
        @{ Measurements = @('MEAS-005'); ClockReferenceUrl = 'https://time.example.internal/clock?token=private' },
        @{ Measurements = @('MEAS-005'); ClockReferenceUrl = 'https://user:pass@time.example.internal/clock' },
        @{ Measurements = @('MEAS-005'); ClockReferenceUrl = 'https://time.example.internal/other' },
        @{ Measurements = @('MEAS-002'); GatewayPollMs = '100' }, @{ Measurements = @('MEAS-007'); GatewayPollMs = '100' },
        @{ Measurements = @('MEAS-005'); GatewayPollMs = '' }, @{ Measurements = @('MEAS-005'); GatewayPollMs = '0' },
        @{ Measurements = @('MEAS-005'); GatewayPollMs = '5001' }, @{ Measurements = @('MEAS-005'); GatewayPollMs = '1.5' },
        @{ Measurements = @('MEAS-005'); GatewayPollMs = 'true' },
        @{ Measurements = @('MEAS-002'); TargetResourceGroup = 'vlite-ha-test-20261126' },
        @{ Measurements = @('MEAS-004'); TargetResourceGroup = 'other-rg' },
        @{ Measurements = @('MEAS-004'); TargetResourceGroup = 'VLITE-HA-TEST-20261126' },
        @{ Measurements = @('MEAS-004'); TargetResourceGroup = '' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'bogus' }, @{ Measurements = @('MEAS-004'); GatewayTrial = '' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'Scale'; GatewayScaleThreshold = '10' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'scale' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'scale'; GatewayScaleThreshold = '30' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'scale'; GatewayScaleThreshold = '1.5' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'scale'; GatewayScaleThreshold = '010' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'scale'; GatewayScaleThreshold = '' },
        @{ Measurements = @('MEAS-004'); GatewayTrial = 'fixed-two'; GatewayScaleThreshold = '10' },
        @{ Measurements = @('MEAS-004'); GatewayScaleThreshold = '10' },
        @{ Measurements = @('MEAS-005'); GatewayTrial = 'scale'; GatewayScaleThreshold = '10' },
        @{ Measurements = @('MEAS-005'); GatewayTrial = 'fixed-two' }, @{ Measurements = @('MEAS-005'); GatewayScaleThreshold = '10' },
        @{ Measurements = @('MEAS-007'); GatewayTrial = 'scale' }, @{ Measurements = @('MEAS-002'); GatewayScaleThreshold = '10' }
    )) {
        $candidate = $opts.Clone(); foreach ($key in $bad.Keys) { $candidate[$key] = $bad[$key] }
        $failed = $false
        try { $null = Test-VLiteMeasParameters $candidate } catch { $failed = $true }
        Assert $failed "Expected refusal for $($bad | ConvertTo-Json -Compress)"
    }
    $planned = Test-VLiteMeasParameters ($opts.Clone() + @{ Measurements = @('MEAS-004') })
    Assert ($planned.ExistingGroup -eq $false -and $planned.ResourceGroup -ceq 'vlite-ha-meas-t26') 'Default mode owns a new group'
    $existing = Test-VLiteMeasParameters ($opts.Clone() + @{ Measurements = @('MEAS-004'); TargetResourceGroup = 'vlite-ha-test-20261126' })
    Assert ($existing.ExistingGroup -eq $true -and $existing.ResourceGroup -ceq 'vlite-ha-test-20261126' -and
        $existing.Workspace -ceq 'vlite-meas-t26-law') 'Existing-group mode targets only the authorized group'
    $live = @{ Id = 't26'; SourceRevision = $revision; OutDir = (Join-Path $scratch 'opts'); SubscriptionId = $subscription }
    Assert-Throws { Test-VLiteMeasParameters ($live + @{ Measurements = @('MEAS-004'); FixtureServer = '/a/b' }) } 'Linux/WSL'
    $script:VLiteMeasIsLinux = $true
    Assert-Throws { Test-VLiteMeasParameters ($live + @{ Measurements = @('MEAS-004') }) } 'FixtureServer is required'
    Assert-Throws { Test-VLiteMeasParameters ($live + @{ Measurements = @('MEAS-005'); FixtureServer = '/a/b' }) } 'ControlProgram is required'
    $liveExisting = Test-VLiteMeasParameters ($live + @{ Measurements = @('MEAS-004'); FixtureServer = '/a/b'
            TargetResourceGroup = 'vlite-ha-test-20261126' })
    Assert ($liveExisting.ExistingGroup -eq $true -and -not $liveExisting.Plan) 'Live existing-group mode is accepted for the authorized group'

    # ---- Existing-group preflight: baseline snapshot and collision refusals (offline, mocked). ----
    $rgBase = "/subscriptions/$subscription/resourceGroups/vlite-ha-test-20261126/providers"
    $originals = @("$rgBase/Microsoft.App/containerApps/vlite-ha-test-20261126",
        "$rgBase/Microsoft.App/managedEnvironments/vlite-ha-test-env-20261126",
        "$rgBase/Microsoft.App/managedEnvironments/vlite-ha-qual-env-20261128",
        "$rgBase/Microsoft.Network/virtualNetworks/vlitehaqualvnet1128",
        "$rgBase/Microsoft.Network/networkSecurityGroups/NRMS-b6nepfafdkujkvlitehaqualvnet1128",
        "$rgBase/Microsoft.Network/networkSecurityGroups/NRMS-zflor2ukn6vm4vlitehaqualvnet1128-aca-infra",
        "$rgBase/Microsoft.OperationalInsights/workspaces/workspace-vlitehatest202611267IQS")
    $preArgs = @{ CheckGroup = @('group', 'exists', '--name', 'vlite-ha-test-20261126')
        ListResources = @('resource', 'list', '--resource-group', 'vlite-ha-test-20261126')
        ListAssignments = @('role', 'assignment', 'list', '--all')
        CheckManagedGroup = @('group', 'exists', '--name', $existing.ManagedGroup) }
    function Invoke-VLiteMeasAz {
        param([string[]]$Arguments, [switch]$Raw)
        $line = $Arguments -join ' '
        $script:PreCalls.Add($line)
        if ($line -ceq 'group exists --name vlite-ha-test-20261126') { return $script:Pre.Group }
        if ($line -clike 'group exists --name ME_*') { return $script:Pre.Managed }
        if ($line -clike 'resource list *') { return ,$script:Pre.Resources }
        if ($line -clike 'role assignment list *') { return ,$script:Pre.Assignments }
        throw "Unexpected preflight call: $line"
    }
    function Reset-Pre {
        $script:PreCalls = [Collections.Generic.List[string]]::new()
        $script:Pre = @{ Group = $true; Managed = $false
            Resources = @($originals | ForEach-Object { @{ id = $_; name = $_.Split('/')[-1] } })
            Assignments = @(@{ id = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/0f0f" }) }
    }
    function Assert-PreRefusal([string]$Pattern, [scriptblock]$Setup) {
        Reset-Pre; & $Setup
        Assert-Throws { Read-VLiteMeasGatewayBaseline $existing $subscription $preArgs } $Pattern
    }

    Assert ($existing.ManagedGroup -ceq 'ME_vlite-meas-t26-env_vlite-ha-test-20261126_westus2') 'Managed group name is derived from the run environment'
    $runIds = @(Get-VLiteMeasGatewayRunResourceIds $existing $subscription)
    Assert ($runIds.Count -eq 12 -and @($runIds | Select-Object -Unique).Count -eq 12) "MEAS-004 run owns 12 distinct resources: $($runIds.Count)"
    Assert (-not ($runIds | Where-Object { -not $_.StartsWith("$rgBase/", [StringComparison]::Ordinal) -or $_ -cnotmatch '/vlite-?meas-?t26' })) 'Run IDs are run-named and inside the authorized group'
    Assert (-not ($runIds | Where-Object { $_ -in $originals })) 'Run IDs never name an original resource'
    Assert ($runIds[0] -clike '*/containerApps/*' -and $runIds[-1] -clike '*/registries/vlitemeast26') 'Run IDs are ordered dependants first'
    $meas005 = Test-VLiteMeasParameters ($opts.Clone() + @{ Measurements = @('MEAS-005'); TargetResourceGroup = 'vlite-ha-test-20261126' })
    Assert (@(Get-VLiteMeasGatewayRunResourceIds $meas005 $subscription | Where-Object { $_ -clike '*/containerApps/vlite-meas-t26-rd' }).Count -eq 1) 'MEAS-005 run IDs include the reader app'

    Reset-Pre
    $baseline = Read-VLiteMeasGatewayBaseline $existing $subscription $preArgs
    Assert (($script:PreCalls -join '|') -ceq ('group exists --name vlite-ha-test-20261126|resource list --resource-group vlite-ha-test-20261126|' +
        'role assignment list --all|group exists --name ME_vlite-meas-t26-env_vlite-ha-test-20261126_westus2')) "Preflight call order: $($script:PreCalls -join '|')"
    Assert ((@($baseline.Keys | Sort-Object) -join ',') -ceq 'Assignments,Resources') 'Baseline carries only resource and assignment IDs'
    Assert ($baseline.Resources.Count -eq 7 -and $baseline.Assignments.Count -eq 1) 'Baseline snapshots all listed IDs'
    Assert ($baseline.Resources.Contains($originals[0].ToUpperInvariant())) 'Baseline ID comparison is case-insensitive'
    Reset-Pre; $script:Pre.Assignments = @()
    Assert ((Read-VLiteMeasGatewayBaseline $existing $subscription $preArgs).Assignments.Count -eq 0) 'An empty assignment baseline is accepted'

    Assert-PreRefusal 'absent; refusing to create it' { $script:Pre.Group = $false }
    Assert ($script:PreCalls.Count -eq 1) 'Absent group stops before listing'
    Assert-PreRefusal 'did not return a boolean' { $script:Pre.Group = 'true' }
    Assert-PreRefusal 'resource listing is not a list' { $script:Pre.Resources = @{ id = $originals[0] } }
    Assert-PreRefusal 'resource listing is not a list' { $script:Pre.Resources = $null }
    Assert-PreRefusal 'role assignment listing is not a list' { $script:Pre.Assignments = 'none' }
    Assert-PreRefusal 'resource listing has a missing' { $script:Pre.Resources += @{ name = 'unnamed' } }
    Assert-PreRefusal 'resource listing has a missing' { $script:Pre.Resources += @{ id = 'relative/id' } }
    Assert-PreRefusal 'resource listing has a missing' { $script:Pre.Resources += @{ id = $originals[3].ToUpperInvariant() } }
    Assert-PreRefusal 'role assignment listing has a missing' { $script:Pre.Assignments += 'flat-string' }
    foreach ($runId in $runIds) {
        Assert-PreRefusal 'already exists in the shared group; refusing to adopt' { $script:Pre.Resources += @{ id = $runId.ToUpperInvariant() } }
        Assert (-not ($script:PreCalls | Where-Object { $_ -clike 'group exists --name ME_*' })) "Collision on $runId stops before the managed-group check"
    }
    Assert-PreRefusal 'managed infrastructure group already exists' { $script:Pre.Managed = $true }
    Assert-PreRefusal 'did not return a boolean' { $script:Pre.Managed = $null }
    Assert (-not (Get-Command Read-VLiteMeasGatewayBaseline).Parameters.ContainsKey('Plan')) 'Preflight has no mutating mode'

    # ---- Existing-group environment: tagged workspace, private body file, bounded provisioning poll. ----
    $wsId = "$rgBase/Microsoft.OperationalInsights/workspaces/vlite-meas-t26-law"
    $envId = "$rgBase/Microsoft.App/managedEnvironments/vlite-meas-t26-env"
    $customer = '11111111-2222-3333-4444-555555555555'
    $lawKey = 'SECRET-LAWKEY/abc=='
    $bodyDir = Join-Path $scratch 'env-body'
    $null = New-Item -ItemType Directory -Path $bodyDir
    $bodyFile = Join-Path $bodyDir 'env-body.json'
    $envArgs = @{ CreateWorkspace = @('monitor', 'log-analytics', 'workspace', 'create', '--workspace-name', 'vlite-meas-t26-law')
        WorkspaceKeys = @('monitor', 'log-analytics', 'workspace', 'get-shared-keys', '--workspace-name', 'vlite-meas-t26-law')
        CreateEnvironmentRest = @('rest', '--method', 'put', '--uri', "https://management.azure.com$envId", '--body', "@$bodyFile")
        ShowEnvironment = @('containerapp', 'env', 'show', '--name', 'vlite-meas-t26-env') }
    function Invoke-VLiteMeasAz {
        param([string[]]$Arguments, [switch]$Raw)
        $line = $Arguments -join ' '
        $script:EnvCalls.Add($line)
        $e = $script:Env
        if ($line -clike 'monitor log-analytics workspace create *') { return ,$e.Workspace }
        if ($line -clike 'monitor log-analytics workspace get-shared-keys *') { return $e.Keys }
        if ($line -clike 'rest --method put *') {
            $file = $Arguments[[array]::IndexOf($Arguments, '--body') + 1].Substring(1)
            $e.BodySeen = [IO.File]::ReadAllText($file) | ConvertFrom-Json -AsHashtable
            if (-not $IsWindows) { $e.BodyMode = [string][IO.File]::GetUnixFileMode($file) }
            if ($e.PutFails) { throw 'Azure CLI measurement command failed; diagnostics withheld.' }
            return $e.Put
        }
        if ($line -clike 'containerapp env show *') {
            $state = if ($e.States.Count -gt 1) { $e.States[0]; $e.States.RemoveAt(0) } else { $e.States[0] }
            return @{ id = $e.ShownId; properties = @{ provisioningState = $state; defaultDomain = 'happy.westus2.azurecontainerapps.io'
                    appLogsConfiguration = @{ logAnalyticsConfiguration = @{ customerId = $e.ShownCustomer } } } }
        }
        throw "Unexpected environment call: $line"
    }
    function Reset-Env {
        $script:Now = 1800000000000L
        $script:EnvCalls = [Collections.Generic.List[string]]::new()
        Remove-Item -LiteralPath $bodyFile -Force -ErrorAction SilentlyContinue
        $script:Env = @{ Workspace = @{ id = $wsId; customerId = $customer; provisioningState = 'Succeeded' }
            Keys = @{ primarySharedKey = $lawKey; secondarySharedKey = 'SECRET-SECOND' }
            Put = @{ id = $envId; properties = @{ provisioningState = 'Waiting' } }; PutFails = $false
            States = [Collections.Generic.List[string]]@('InitializationInProgress', 'InfrastructureSetupInProgress', 'Succeeded')
            ShownId = $envId; ShownCustomer = $customer; BodySeen = $null; BodyMode = $null }
    }
    function New-Env { New-VLiteMeasGatewayEnvironment $existing $subscription $bodyFile $envArgs }
    function Assert-EnvRefusal([string]$Pattern, [scriptblock]$Setup) {
        Reset-Env; & $Setup
        Assert-Throws { New-Env } $Pattern
        Assert (-not (Test-Path -LiteralPath $bodyFile)) "Body file is removed after refusal /$Pattern/"
        Assert (-not (($script:EnvCalls -join '|').Contains($lawKey))) 'Workspace key never reaches argv'
    }

    Reset-Env
    $environment = New-Env
    Assert ([string]$environment.id -ceq $envId -and $environment.properties.provisioningState -ceq 'Succeeded') 'Environment helper returns the provisioned environment'
    Assert (($script:EnvCalls | ForEach-Object { ($_ -split ' ')[0..3] -join ' ' }) -join '|' -ceq
        ('monitor log-analytics workspace create|monitor log-analytics workspace get-shared-keys|rest --method put --uri|' +
        'containerapp env show --name|containerapp env show --name|containerapp env show --name')) "Environment call order: $($script:EnvCalls -join '|')"
    Assert ($script:Env.BodySeen.properties.appLogsConfiguration.logAnalyticsConfiguration.sharedKey -ceq $lawKey -and
        $script:Env.BodySeen.properties.appLogsConfiguration.logAnalyticsConfiguration.customerId -ceq $customer) 'PUT body carries the run workspace and key'
    Assert ($script:Env.BodySeen.tags.vliteMeasurement -ceq 't26' -and $script:Env.BodySeen.tags.vliteMeasurementOwner -ceq 'ha-harness') 'PUT body is run-tagged'
    Assert ($IsWindows -or $script:Env.BodyMode -ceq 'UserRead, UserWrite') "Body file is owner-only: $($script:Env.BodyMode)"
    Assert (-not (Test-Path -LiteralPath $bodyFile)) 'Body file is removed after success'
    Assert (-not (($script:EnvCalls -join '|').Contains($lawKey))) 'Workspace key never reaches argv'
    Assert ($script:Now -eq 1800000020000L) "Provisioning poll sleeps between states: $script:Now"
    Assert (-not ((ConvertTo-Json $environment -Depth 10).Contains($lawKey))) 'Returned environment does not carry the key'

    Assert-EnvRefusal 'workspace' { $script:Env.Workspace = @{ id = $wsId; provisioningState = 'Succeeded' } }
    Assert (-not ($script:EnvCalls | Where-Object { $_ -clike 'rest *' -or $_ -clike '*get-shared-keys*' })) 'Workspace refusal stops before keys and PUT'
    Assert-EnvRefusal 'workspace' { $script:Env.Workspace.customerId = 'not-a-guid' }
    Assert-EnvRefusal 'workspace' { $script:Env.Workspace.id = "$rgBase/Microsoft.OperationalInsights/workspaces/workspace-vlitehatest202611267IQS" }
    Assert-EnvRefusal 'workspace' { $script:Env.Workspace.provisioningState = 'Creating' }
    Assert-EnvRefusal 'workspace' { $script:Env.Workspace = @($script:Env.Workspace) }
    Assert-EnvRefusal 'shared key' { $script:Env.Keys = @{ secondarySharedKey = 'SECRET-SECOND' } }
    Assert-EnvRefusal 'shared key' { $script:Env.Keys.primarySharedKey = '' }
    Assert (-not ($script:EnvCalls | Where-Object { $_ -clike 'rest *' })) 'Key refusal stops before PUT'
    Assert-EnvRefusal 'command failed' { $script:Env.PutFails = $true }
    Assert ($script:Env.BodySeen) 'Failed PUT still saw the body before removal'
    Assert-EnvRefusal 'foreign' { $script:Env.Put.id = "$rgBase/Microsoft.App/managedEnvironments/vlite-ha-test-env-20261126" }
    Assert (-not ($script:EnvCalls | Where-Object { $_ -clike 'containerapp env show *' })) 'Foreign PUT result stops before polling'
    foreach ($terminal in 'Failed', 'Canceled', 'UpgradeFailed', 'ScheduledForDelete') {
        Assert-EnvRefusal 'did not provision' { $script:Env.States = [Collections.Generic.List[string]]@('Waiting', $terminal) }
    }
    Assert-EnvRefusal 'provisioning state' { $script:Env.States = [Collections.Generic.List[string]]@('') }
    Assert-EnvRefusal 'foreign' { $script:Env.ShownId = "$rgBase/Microsoft.App/managedEnvironments/other" }
    Assert-EnvRefusal 'workspace' { $script:Env.ShownCustomer = '99999999-2222-3333-4444-555555555555' }
    Assert-EnvRefusal 'Timed out' { $script:Env.States = [Collections.Generic.List[string]]@('InfrastructureSetupInProgress') }
    Assert ($script:Now -ge 1800000900000L -and $script:Now -le 1800000910000L) "Provisioning poll is bounded at 900 s: $script:Now"
    Reset-Env
    Set-Content -LiteralPath $bodyFile -Value 'foreign'
    Assert-Throws { New-Env } '.'
    Assert ((Get-Content -LiteralPath $bodyFile -Raw).Trim() -ceq 'foreign') 'A preexisting body file is neither overwritten nor removed'
    Assert (-not ($script:EnvCalls | Where-Object { $_ -clike 'rest *' })) 'Preexisting body file stops before PUT'
    Remove-Item -LiteralPath $bodyFile -Force

    # ---- Existing-group cleanup: delete only this run's grants and resources, then prove the baseline. ----
    $grantScopes = @("$rgBase/Microsoft.ContainerRegistry/registries/vlitemeast26", "$rgBase/Microsoft.Storage/storageAccounts/vlitemeast26")
    $principalIds = @('p-driver', 'p-gateway', 'p-writer')
    $baselineGrant = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/0f0f"
    $cleanArgs = @{ ListResources = $preArgs.ListResources; ListAssignments = $preArgs.ListAssignments
        CheckManagedGroup = $preArgs.CheckManagedGroup
        DeleteAssignment = @('role', 'assignment', 'delete', '--ids', '<assignment-id>')
        DeleteResource = @('resource', 'delete', '--ids', '<resource-id>')
        DeleteWorkspace = @('monitor', 'log-analytics', 'workspace', 'delete', '--workspace-name', 'vlite-meas-t26-law', '--force', '--yes') }
    function Invoke-VLiteMeasAz {
        param([string[]]$Arguments, [switch]$Raw)
        $line = $Arguments -join ' '
        $script:CleanCalls.Add($line)
        $g = $script:Rg
        if ($line -clike 'resource list *') {
            if ($null -ne $g.ResourceListing) { return ,$g.ResourceListing }
            return ,@($g.Resources | ForEach-Object { @{ id = $_ } })
        }
        if ($line -clike 'role assignment list *') { return ,@($g.Assignments | ForEach-Object { $_ }) }
        if ($line -clike 'group exists --name ME_*') {
            if ($g.ManagedPolls -gt 0) { $g.ManagedPolls--; return $true }
            return $false
        }
        if ($line -clike 'role assignment delete --ids *') {
            $id = $Arguments[4]
            if ($g.FailDelete -contains $id) { throw 'Azure CLI measurement command failed; diagnostics withheld.' }
            $g.Assignments = @($g.Assignments | Where-Object { $_.id -ine $id })
            return
        }
        if ($line -clike 'resource delete --ids *') {
            $id = $Arguments[3]
            if ($g.FailDelete -contains $id) { throw 'Azure CLI measurement command failed; diagnostics withheld.' }
            if ($g.Sticky -notcontains $id) { $g.Resources = @($g.Resources | Where-Object { $_ -ine $id }) }
            return
        }
        if ($line -clike 'monitor log-analytics workspace delete *') { $g.Resources = @($g.Resources | Where-Object { $_ -ine $wsId }); return }
        throw "Unexpected cleanup call: $line"
    }
    function Reset-Rg {
        $script:Now = 1800000000000L
        $script:CleanCalls = [Collections.Generic.List[string]]::new()
        $grants = [Collections.Generic.List[object]]::new()
        $grants.Add(@{ id = $baselineGrant; principalId = 'p-driver' })
        foreach ($principal in $principalIds) {
            foreach ($scope in $grantScopes) {
                $grants.Add(@{ id = "$scope/providers/Microsoft.Authorization/roleAssignments/$principal-$($scope.Split('/')[-2])"; principalId = $principal })
            }
        }
        $grants.Add(@{ id = "/subscriptions/$subscription/providers/Microsoft.Authorization/roleAssignments/stranger"; principalId = 'p-stranger' })
        $script:Rg = @{ Resources = @($originals + $runIds); Assignments = $grants.ToArray(); ManagedPolls = 1
            FailDelete = @(); Sticky = @(); ResourceListing = $null }
        $script:CleanBaseline = @{ Resources = [Collections.Generic.HashSet[string]]::new([string[]]$originals, [StringComparer]::OrdinalIgnoreCase)
            Assignments = [Collections.Generic.HashSet[string]]::new([string[]]@($baselineGrant), [StringComparer]::OrdinalIgnoreCase) }
    }
    function Remove-Run { Remove-VLiteMeasGatewayRunResources $existing $subscription $script:CleanBaseline $principalIds $cleanArgs }
    function Get-Deletes { @($script:CleanCalls | Where-Object { $_ -clike '* delete *' }) }

    Reset-Rg
    Remove-Run
    $deletes = Get-Deletes
    $grantDeletes = @($deletes | Where-Object { $_ -clike 'role assignment delete *' })
    Assert ($grantDeletes.Count -eq 6) "Cleanup deletes the run's six grants: $($grantDeletes -join '|')"
    Assert (-not ($deletes | Where-Object { $_.Contains($baselineGrant) })) 'Cleanup never deletes a baseline grant, even one held by a run principal'
    Assert (-not ($deletes | Where-Object { $_.Contains('stranger') })) 'Cleanup never deletes a grant held by a foreign principal'
    Assert ([array]::IndexOf(@($deletes), $grantDeletes[-1]) -eq 5) 'Grants are deleted before resources'
    $resourceDeletes = @($deletes | Where-Object { $_ -cnotlike 'role assignment delete *' })
    $expectedDeletes = @($runIds | ForEach-Object { if ($_ -ceq $wsId) { $cleanArgs.DeleteWorkspace -join ' ' } else { "resource delete --ids $_" } })
    Assert (($resourceDeletes -join '|') -ceq ($expectedDeletes -join '|')) "Run resources are deleted in dependency order: $($resourceDeletes -join '|')"
    Assert (-not ($deletes | Where-Object { $_ -ceq "resource delete --ids $wsId" })) 'The workspace is force-deleted, never soft-deleted through ARM'
    Assert (-not ($deletes | Where-Object { $line = $_; $originals | Where-Object { $line.Contains($_) } })) 'Cleanup never deletes an original resource'
    Assert ((@($script:Rg.Resources) -join '|') -ceq ($originals -join '|')) 'The shared group is restored to its baseline'
    Assert (@($script:Rg.Assignments).Count -eq 2) 'Only the baseline and foreign grants remain'
    Assert ($script:Rg.ManagedPolls -eq 0 -and $script:Now -gt 1800000000000L) 'Cleanup waits until the managed group is gone'

    Reset-Rg
    $script:Rg.Resources = @($originals + @($runIds | Where-Object { $_ -clike '*/registries/*' -or $_ -clike '*/userAssignedIdentities/vlite-meas-t26-gw*' }))
    $script:Rg.Assignments = @($script:Rg.Assignments | Where-Object { $_.principalId -cnotin @('p-driver', 'p-writer') -or $_.id -ceq $baselineGrant })
    $script:Rg.ManagedPolls = 0
    Remove-Run
    $gatewayGrantDeletes = @($grantScopes | ForEach-Object { "role assignment delete --ids $_/providers/Microsoft.Authorization/roleAssignments/p-gateway-$($_.Split('/')[-2])" })
    Assert ((@(Get-Deletes) -join '|') -ceq (($gatewayGrantDeletes + @($runIds | Where-Object { $_ -clike '*/userAssignedIdentities/vlite-meas-t26-gw*' -or $_ -clike '*/registries/*' } |
                    ForEach-Object { "resource delete --ids $_" })) -join '|')) "A partial run deletes only what exists: $((Get-Deletes) -join '|')"
    Assert ((@($script:Rg.Resources) -join '|') -ceq ($originals -join '|')) 'A partial run restores the baseline'

    function Assert-CleanRefusal([string]$Pattern, [scriptblock]$Setup) {
        Reset-Rg; & $Setup
        Assert-Throws { Remove-Run } $Pattern
        Assert (-not (Get-Deletes | Where-Object { $line = $_; $originals | Where-Object { $line.Contains($_) } })) "Refusal /$Pattern/ never deletes an original"
    }
    $foreignId = "$rgBase/Microsoft.Storage/storageAccounts/someoneelse"
    Assert-CleanRefusal 'not created by this run' { $script:Rg.Resources += $foreignId }
    Assert (-not (Get-Deletes | Where-Object { $_.Contains('someoneelse') })) 'A foreign resource is never deleted'
    Assert ((@($script:Rg.Resources) -join '|') -ceq (($originals + $foreignId) -join '|')) 'Run resources are still removed beside a foreign resource'
    Assert-CleanRefusal 'baseline resource is missing' { $script:Rg.Resources = @($script:Rg.Resources | Where-Object { $_ -cne $originals[3] }) }
    Assert-CleanRefusal 'could not be deleted' { $script:Rg.FailDelete = @($envId) }
    Assert ((Get-Deletes | Where-Object { $_ -clike '*/registries/vlitemeast26' }).Count -eq 1) 'One failed delete does not stop deleting the rest'
    Assert (-not ($script:CleanCalls | Select-Object -Skip 1 | Where-Object { $_ -clike 'group exists *' })) 'A failed delete is reported without waiting'
    Assert-CleanRefusal 'could not be deleted' { $script:Rg.FailDelete = @($script:Rg.Assignments[1].id) }
    Assert-CleanRefusal 'Timed out' { $script:Rg.Sticky = @($runIds[0]) }
    Assert ($script:Now -ge 1800000900000L -and $script:Now -le 1800000915000L) "Baseline poll is bounded at 900 s: $script:Now"
    Assert-CleanRefusal 'Timed out' { $script:Rg.ManagedPolls = 1000 }
    Assert-CleanRefusal 'resource listing is not a list' { $script:Rg.ResourceListing = @{ id = $originals[0] } }
    Assert (-not (Get-Deletes)) 'An unverifiable listing stops before any delete'
    Assert-CleanRefusal 'principal' { $script:Rg.Assignments = @($script:Rg.Assignments) + @(@{ id = "$($grantScopes[0])/providers/Microsoft.Authorization/roleAssignments/odd" }) }
    Assert (-not (Get-Deletes)) 'An unverifiable grant stops before any delete'
    Reset-Rg
    Assert-Throws { Remove-VLiteMeasGatewayRunResources $existing $subscription $script:CleanBaseline @('p-driver', '') $cleanArgs } 'principal'
    Assert (-not (Get-Deletes)) 'An empty principal never matches grants'
    Set-Item function:Invoke-VLiteMeasAz $saved
    Set-Item function:Invoke-VLiteMeasLocal $savedLocal

    # ---- Live MEAS-004 orchestration with mocks. ----
    Reset-Mock 'MEAS-004'
    $script:BuildStatus = 'Failed'
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.failedStep -ceq 'BuildMeasureImage' -and $result.Summary.failureReason -ceq 'GatewayImageBuild') 'Unsuccessful task cannot supply an image'
    Assert (-not ($script:Calls | Where-Object { $_ -like 'acr repository show*' -or $_ -like 'containerapp *' })) 'Stop provisioning after failed task'
    Assert-Cleaned $result 'gateway-build-failure'

    Reset-Mock 'MEAS-004'
    $result = Invoke-Live 'MEAS-004'
    Assert (-not $result.Error) "MEAS-004 run failed: $($result.Error)"
    Assert ($result.Summary.status -ceq 'Succeeded' -and $result.Summary.measurementStatus -ceq 'Collected') 'MEAS-004 summary status'
    Assert ($result.Summary.qualification -ceq 'proposal_evidence_only' -and -not $result.SummaryText.Contains('passed')) 'No qualification claim'
    Assert ($result.Summary.fixtureCleanup -ceq 'RemovedAfterDistribution' -and $result.Summary.inventory.fixed) 'Fixture cleanup / inventory'
    Assert ($result.Summary.credentialsExpireNotBeforeUnixMs -eq 1800000000000 + 7200000) 'Expiry recorded'
    Assert (Test-Path (Join-Path $result.Out 'MEAS-004-load.json')) 'Load evidence saved'
    Assert-Cleaned $result 'MEAS-004'
    Assert (@($script:LocalCalls | Where-Object { $_.Arguments -contains 'prepare' }).Count -eq 1) 'Exactly one bootstrap'
    Assert ($script:FixturePlan.server -ceq '/opt/vlite/bin/vlite-server' -and
        $script:FixturePlan.writer_url -ceq 'https://vlite-meas-t26-wr.internal.calm-sea-1.westus2.azurecontainerapps.io' -and
        $script:FixturePlan.base_image -ceq "vlitemeast26.azurecr.io/gateway-measure@sha256:$('b' * 64)" -and
        $script:FixturePlan.max_replicas -eq 2) 'Fixture plan uses live values'
    $prepareIndex = $script:Calls.IndexOf(($script:Calls | Where-Object { $_ -like 'containerapp env create*' }))
    $measureBuildIndex = $script:Calls.IndexOf(($script:Calls | Where-Object { $_ -like 'acr run*gateway-build.yaml*' }))
    $buildIndex = $script:Calls.IndexOf(($script:Calls | Where-Object { $_ -like 'acr build*gateway-measure-fixture*' }))
    $publishIndex = $script:Calls.IndexOf(($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-pub*' }))
    $appIndex = $script:Calls.IndexOf(($script:Calls | Where-Object { $_ -like 'containerapp create --name vlite-meas-t26-wr*' }))
    Assert ($measureBuildIndex -ge 0 -and $measureBuildIndex -lt $prepareIndex -and
        $prepareIndex -lt $buildIndex -and $buildIndex -lt $publishIndex -and $publishIndex -lt $appIndex) 'Build after bootstrap, publish before apps'
    Assert ($script:Calls -contains "acr build --registry vlitemeast26 --platform linux/amd64 --no-logs --file /measurement/image/Dockerfile --image gateway-measure-fixture:t26-ffffffffffff /measurement/image --resource-group vlite-ha-meas-t26 --subscription $subscription") 'Exact fixture build'
    Assert (@($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-pub*' }).Count -eq 1) 'Publish once'
    foreach ($name in 'vlite-meas-t26-pub', 'vlite-meas-t26-drv', 'vlite-meas-t26-gw', 'vlite-meas-t26-wr') {
        $manifest = $script:Manifests[$name]
        Assert $manifest "Missing manifest $name"
        $role = switch -Wildcard ($name) { '*-gw' { 'gateway' } '*-wr' { 'writer' } default { 'driver' } }
        $secrets = $manifest.properties.configuration.secrets
        $projectionNames = @($secrets | Where-Object { $_.name -like 'm-*' } | ForEach-Object name)
        Assert ($projectionNames.Count -ge 1 -and @($projectionNames | Where-Object { $_ -notlike "m-$role-t26-*" }).Count -eq 0) "$name has foreign projections"
        Assert ($manifest.properties.template.containers[0].image -ceq "vlitemeast26.azurecr.io/gateway-measure-fixture@sha256:$('c' * 64)") "$name image is not the exact fixture image"
        $target = ($secrets | Where-Object name -ceq 'control-target').value | ConvertFrom-Json -AsHashtable
        Assert ($target.client_id -ceq "client-$role-1a2b3c" -and $target.auth -ceq 'managed_identity' -and $target.prefix -ceq 'meas-t26/') "$name control target differs"
        $restore = ($secrets | Where-Object name -ceq 'cfg-restore').value | ConvertFrom-Json -AsHashtable
        Assert ($restore.sha256 -ceq $script:Fixture.exports[$role].sha256 -and $restore.generation -ceq 't26' -and
            ($restore.projection_files -join ',') -ceq (($projectionNames | ForEach-Object { "/measurement/in/$_" }) -join ',')) "$name restore config differs"
        # Decode delivered projections: backends never receive signing/admin/driver material.
        $payload = -join @($secrets | Where-Object { $_.name -like 'm-*' } | ForEach-Object value)
        $bundle = ConvertFrom-VLiteMeasJsonBytes (Expand-VLiteMeasGzip ([Convert]::FromBase64String($payload)) 2097152)
        Assert ($bundle.role -ceq $role) "$name delivered a foreign bundle"
        if ($role -ceq 'writer') { Assert (-not ($bundle.files.Keys | Where-Object { $_ -like 'admin/*' -or $_ -ceq 'signing.key' })) 'Writer received driver/signing files' }
        $env = $manifest.properties.template.containers[0].env
        Assert (($env | Where-Object name -ceq 'VLITE_RESOURCE_SOURCE_REVISION').value -ceq $revision) "$name provenance env"
    }
    Assert (-not ($script:Manifests.Values | ForEach-Object { $_ | ConvertTo-Json -Depth 30 } | Where-Object { $_ -match $subscription -and $_ -match 'principal-' })) 'Manifests do not carry principal IDs'
    Assert (-not $result.SummaryText.Contains('client-') -and -not $result.SummaryText.Contains($subscription) -and
        -not $result.SummaryText.Contains('workspace-55aa')) 'Summary leaks private identifiers'
    Assert (-not (Get-ChildItem -LiteralPath $result.Out -Recurse -File | Where-Object { [IO.File]::ReadAllText($_.FullName).Contains('SECRET-') })) 'OutDir contains fixture material'
    Assert (-not (Test-Path (Join-Path $result.Out 'MEAS-004-replicas.json')) -and
        -not ($result.Summary.evidence | Where-Object kind -ceq 'replicas')) 'Fixed-two trial records no replica samples'

    # ---- Live opt-in scale trial: replica samples are recorded; scale-out is never claimed. ----
    Reset-Mock 'MEAS-004'
    $script:JobStatusSequence.AddRange([string[]]@('Running', 'Running'))
    $script:DuringGatewayCount = 3
    $result = Invoke-Live 'MEAS-004' @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '10' }
    Assert (-not $result.Error) "Scale trial run failed: $($result.Error)"
    Assert ($result.Summary.status -ceq 'Succeeded' -and $result.Summary.qualification -ceq 'proposal_evidence_only' -and
        -not $result.SummaryText.Contains('scale_out')) 'Scale trial summary makes no scale claim'
    $replicaFile = Join-Path $result.Out 'MEAS-004-replicas.json'
    Assert (Test-Path -LiteralPath $replicaFile) 'Replica samples saved'
    $replicaEvidence = [IO.File]::ReadAllText($replicaFile) | ConvertFrom-Json -AsHashtable
    Assert ($replicaEvidence.schema -ceq 'vlite-meas004-replicas/1' -and $replicaEvidence.qualification -ceq 'proposal_evidence_only' -and
        $replicaEvidence.trial -ceq 'scale' -and $replicaEvidence.http_concurrency -eq 10 -and $replicaEvidence.runtime_max_replicas -eq 4 -and
        $replicaEvidence.scale_out -ceq 'unknown' -and $replicaEvidence.Contains('replica_seconds') -and
        $null -eq $replicaEvidence.replica_seconds) 'Replica evidence makes no scale-out claim'
    $sampled = @($replicaEvidence.samples)
    Assert ($sampled.Count -eq 2 -and $sampled[0].counts.gateway -eq 3 -and $sampled[1].counts.gateway -eq 2 -and
        $sampled[0].counts.writer -eq 1 -and $sampled[0].ready -is [bool] -and
        $sampled[0].at_unix_ms -lt $sampled[1].at_unix_ms) 'Replica samples follow the running driver'
    $listed = @($result.Summary.evidence | Where-Object kind -ceq 'replicas')
    Assert ($listed.Count -eq 1 -and $listed[0].file -ceq 'MEAS-004-replicas.json') 'Replica evidence is listed'
    Assert ($script:Manifests['vlite-meas-t26-gw'].properties.template.scale.maxReplicas -eq 4 -and
        $script:Manifests['vlite-meas-t26-wr'].properties.template.scale.maxReplicas -eq 1 -and
        $script:FixturePlan.max_replicas -eq 4) 'Live scale manifests and fixture plan'
    Assert (Test-Path (Join-Path $result.Out 'MEAS-004-load.json')) 'Scale trial keeps load evidence'
    Assert-Cleaned $result 'MEAS-004-scale'

    # A duplicate replica identity sampled while the scale driver runs fails the run and still cleans up.
    Reset-Mock 'MEAS-004'
    $script:JobStatusSequence.Add('Running')
    $script:TamperInventory = { param($replicas, $before) if (-not $before -and $script:JobStatusSequence.Count -eq 0 -and
            @($script:Calls | Where-Object { $_ -like 'containerapp job execution show --name vlite-meas-t26-drv*' }).Count -eq 1) {
            $replicas[0]; $replicas[0] } else { $replicas } }
    $result = Invoke-Live 'MEAS-004' @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '25' }
    Assert ($result.Summary.status -ceq 'Failed' -and $result.Summary.failureReason -ceq 'Inventory' -and
        -not (Test-Path (Join-Path $result.Out 'MEAS-004-replicas.json'))) 'Mid-run duplicate replica identity must fail the scale trial'
    Assert-Cleaned $result 'MEAS-004-scale-duplicate'

    # ARM marks replica containers and restart counts optional; a replica still provisioning or
    # terminating mid-run is a settling, not-ready sample, never a failure or a ready replica.
    Reset-Mock 'MEAS-004'
    $script:JobStatusSequence.AddRange([string[]]@('Running', 'Running'))
    $script:DuringGatewayCount = 4
    $script:TamperInventory = { param($replicas, $before)
        if (-not $before -and $replicas.Count -eq 4) {
            $replicas[2].properties.Remove('containers')
            $replicas[3].properties.containers[0].Remove('restartCount')
            $replicas[3].properties.containers[0].ready = $true
        }
        $replicas
    }
    $result = Invoke-Live 'MEAS-004' @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '10' }
    Assert (-not $result.Error -and $result.Summary.status -ceq 'Succeeded') "Settling mid-run replicas must not fail the scale trial: $($result.Error)"
    $replicaEvidence = [IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-004-replicas.json')) | ConvertFrom-Json -AsHashtable
    $sampled = @($replicaEvidence.samples)
    Assert ($sampled.Count -eq 2 -and $sampled[0].counts.gateway -eq 4 -and $sampled[0].settling.gateway -eq 2 -and
        $sampled[0].settling.writer -eq 0 -and $sampled[0].ready -eq $false -and
        $sampled[1].counts.gateway -eq 2 -and $sampled[1].settling.gateway -eq 0) 'Settling replicas are counted and never ready'
    Assert ($replicaEvidence.scale_out -ceq 'unknown' -and $null -eq $replicaEvidence.replica_seconds) 'Settling samples make no scale-out claim'
    Assert-Cleaned $result 'MEAS-004-scale-settling'

    # Settling tolerance is sampling-only: identity, foreign container and malformed counts still fail mid-run.
    foreach ($duringCase in
        @('ContainerIdentity', { param($replicas, $before) if (-not $before) { $replicas[0].properties.containers[0].name = 'foreign' }; $replicas }),
        @('RestartCount', { param($replicas, $before) if (-not $before) { $replicas[0].properties.containers[0].restartCount = -1 }; $replicas }),
        @('RestartCount', { param($replicas, $before) if (-not $before) { $replicas[0].properties.containers[0].restartCount = '0' }; $replicas }),
        @('ContainerCount', { param($replicas, $before) if (-not $before) { $replicas[0].properties.containers += $replicas[0].properties.containers[0] }; $replicas }),
        @('Identity', { param($replicas, $before) if (-not $before) { $replicas[0].id = $replicas[0].id.Replace('/containerApps/', '/foreignApps/') }; $replicas })) {
        Reset-Mock 'MEAS-004'
        $script:JobStatusSequence.Add('Running')
        $script:TamperInventory = $duringCase[1]
        $result = Invoke-Live 'MEAS-004' @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '10' }
        $diagnostic = $result.Summary.failureDiagnostic
        Assert ($result.Summary.status -ceq 'Failed' -and $result.Summary.failedStep -ceq 'PollDriver' -and
            $result.Summary.failureReason -ceq 'Inventory' -and $diagnostic.category -ceq 'Inventory' -and
            $diagnostic.reason -ceq $duringCase[0] -and
            -not (Test-Path (Join-Path $result.Out 'MEAS-004-replicas.json'))) "Mid-run malformed or foreign replica must fail the scale trial ($($duringCase[0]))"
        Assert (($diagnostic.Keys | Sort-Object) -join ',' -ceq 'category,consoleEvidence,jobExitCode,logAnalyticsAttempts,logAnalyticsEvidence,reason') 'Inventory diagnostic shape differs'
        Assert (-not $result.SummaryText.Contains('foreign')) 'Inventory diagnostic leaked replica text'
        Assert-Cleaned $result 'MEAS-004-scale-malformed'
    }

    # Before the driver starts, a settling replica is still not a fixed inventory.
    Reset-Mock 'MEAS-004'
    $script:TamperInventory = { param($replicas, $before) if ($before) { $replicas[0].properties.Remove('containers') }; $replicas }
    $result = Invoke-Live 'MEAS-004' @{ GatewayTrial = 'scale'; GatewayScaleThreshold = '10' }
    Assert ($result.Summary.failedStep -ceq 'InventoryBefore' -and $result.Summary.failureReason -ceq 'Inventory' -and
        $result.Summary.failureDiagnostic.reason -ceq 'ContainerCount' -and
        -not ($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' })) 'Settling replica before the driver must stop the run'
    Assert-Cleaned $result 'MEAS-004-scale-before-settling'

    # ---- Live MEAS-005 orchestration with observers and offline analysis. ----
    Reset-Mock 'MEAS-005'
    $clockReferenceUrl = 'https://time.example.internal/clock'
    $result = Invoke-Live 'MEAS-005' @{ ClockReferenceUrl = $clockReferenceUrl }
    Assert (-not $result.Error) "MEAS-005 run failed: $($result.Error)"
    Assert ($result.Summary.measurementStatus -ceq 'Incomplete' -and $result.Summary.incompleteReasons -contains 'ClockCalibrationUnavailable') 'MEAS-005 timing stays incomplete without clocks'
    Assert (@($result.Summary.evidence | Where-Object kind -ceq 'observer').Count -eq 4) 'Four observer reports collected'
    Assert (Test-Path (Join-Path $result.Out 'MEAS-005-analysis.json')) 'Analysis saved'
    Assert ($script:AnalyzeRuntime.control_program -ceq '/opt/vlite/bin/ha-meas005' -and $script:AnalyzeRuntime.operation -ceq 'analyze' -and
        $script:AnalyzeNative.fixed_inventory_confirmed -eq $true -and $script:AnalyzeNative.replicas.Count -eq 4) 'Analyze config differs'
    Assert ($script:Now -ge 1800000000000 + 1260000) 'Observers waited for their bounded window'
    Assert ($script:ClockRuntime.operation -ceq 'check_driver_clock' -and $script:ClockRuntime.role -ceq 'driver' -and
        $script:ClockRuntime.job_name -ceq 'vlite-meas-t26-drv' -and $script:ClockRuntime.job_execution -ceq 'vlite-meas-t26-drv-abc12' -and
        $script:ClockRuntime.source_revision -ceq $revision -and -not $script:ClockRuntime.Contains('native_config')) 'Clock check must bind the started driver execution'
    Assert ($script:ClockCompanion -ceq $script:CompanionJson) 'Clock check must receive the exact VLITE-CLOCK payload'
    Assert ([IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-005-driver-clock.json')) -ceq $script:CompanionJson -and
        (Test-Path (Join-Path $result.Out 'MEAS-005-driver-clock-check.json')) -and
        @($result.Summary.evidence | Where-Object { $_.kind -cin @('driver-clock', 'driver-clock-check') }).Count -eq 2) 'Driver clock evidence saved'
    Assert (-not ($result.Summary.incompleteReasons | Where-Object { $_ -like 'DriverClock*' })) 'A complete job-local check adds no clock reason'
    Assert ([IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-005-mutations.json')) -ceq $script:MutationJson) 'Mutation evidence unchanged by the companion'
    $clockIndex = @($script:LocalCalls | ForEach-Object { $_.Operation }).IndexOf('check_driver_clock')
    Assert ($clockIndex -ge 0 -and $clockIndex -lt @($script:LocalCalls | ForEach-Object { $_.Operation }).IndexOf('analyze')) 'Clock check runs once before analysis'
    Assert (@($script:LocalCalls | Where-Object { $_.Operation -ceq 'check_driver_clock' }).Count -eq 1) 'Clock check runs once'
    $observerCalls = @($script:Calls | Where-Object { $_ -like 'containerapp logs show*' })
    Assert ($observerCalls.Count -eq 4 -and ($observerCalls | Where-Object { $_ -like '*--replica vlite-meas-t26-rd--r1-x1*--container reader*' })) 'Replica-specific observer collection'
    $reader = $script:Manifests['vlite-meas-t26-rd']
    Assert ((($reader.properties.configuration.secrets | Where-Object name -ceq 'cfg-run').value | ConvertFrom-Json -AsHashtable).operation -ceq 'observe') 'Reader runs observer'
    $observerConfig = (($script:Manifests['vlite-meas-t26-gw'].properties.configuration.secrets |
        Where-Object name -ceq 'cfg-run').value | ConvertFrom-Json -AsHashtable)
    $evidenceUrlLeaks = @(Get-ChildItem -LiteralPath $result.Out -Recurse -File |
        Where-Object { [IO.File]::ReadAllText($_.FullName).Contains($clockReferenceUrl) })
    Assert ($observerConfig.clock_reference.url -ceq $clockReferenceUrl -and
        $evidenceUrlLeaks.Count -eq 0) 'Clock reference must reach observer config without entering evidence'
    $mutate = (($script:Manifests['vlite-meas-t26-drv'].properties.configuration.secrets | Where-Object name -ceq 'cfg-native').value | ConvertFrom-Json -AsHashtable)
    Assert ($mutate.target_file -ceq '/measurement/control-target.json' -and $mutate.server -ceq '/usr/local/bin/vlite-server' -and $mutate.mode -ceq 'run') 'Mutate config differs'
    Assert-Cleaned $result 'MEAS-005'

    Reset-Mock 'MEAS-005'
    $script:MutationJson = Report (New-MutationReport 'full' 250)
    $script:DriverLog = New-Frame $script:MutationJson
    $result = Invoke-Live 'MEAS-005' @{ GatewayProfile = 'full'; GatewayPollMs = '250' }
    Assert (-not $result.Error -and $result.Summary.profile -ceq 'full' -and
        -not ($result.Summary.incompleteReasons -contains 'MutationChecksIncomplete')) 'Valid full-profile mutation checks must be accepted'
    Assert ([IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-005-mutations.json')) -ceq $script:MutationJson) 'Full-profile evidence is preserved unchanged'
    Assert-Cleaned $result 'MEAS-005-full'

    Reset-Mock 'MEAS-005'
    $report = New-MutationReport
    $report.complete = $true
    $report.mutations[0].generation = 18446744073709551613uL
    $report.mutations[1].generation = 18446744073709551614uL
    $report.mutations[2].generation = [ulong]::MaxValue
    $script:MutationJson = Report $report
    $script:DriverLog = New-Frame $script:MutationJson
    $result = Invoke-Live 'MEAS-005'
    Assert (-not $result.Error) 'Valid complete checks and adjacent u64 generations must be accepted'
    Assert-Cleaned $result 'MEAS-005-complete'

    # Driver clock evidence is job-local and advisory: problems add incomplete reasons, never failures or retries.
    # Each case: reason, whether the offline check runs, and the setup.
    $clockCases = @(
        @('DriverClockContinuityUnavailable', $false, { $script:DriverLog = New-Frame $script:MutationJson }),
        @('DriverClockContinuityIncomplete', $true, {
            $script:ClockExit = 2; $script:ClockReceipt.complete = $false; $script:ClockReceipt.incomplete_reasons = @('monitor_unavailable') }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockExit = 1 }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockExit = 2 }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.complete = 'true' }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.schema = 'vlite-meas005-driver-clock/1' }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.operation = 'analyze' }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.job_execution = 'vlite-meas-t26-drv-other1' }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.mutation_evidence_sha256 = 'e' * 64 }),
        @('DriverClockEvidenceRejected', $true, { $script:ClockReceipt.companion_sha256 = 'e' * 64 }),
        @('DriverClockEvidenceRejected', $false, { $script:DriverLog = @($script:DriverLog | Select-Object -Skip 1) }),
        @('DriverClockEvidenceRejected', $false, { $script:DriverLog = @(New-Frame $script:CompanionJson 'VLITE-CLOCK') + @($script:DriverLog) }),
        @('DriverClockEvidenceRejected', $false, {
            $script:DriverLog = @(New-Frame (Report ([ordered]@{ schema = 'vlite-meas005-observer/1' })) 'VLITE-CLOCK') + @(New-Frame $script:MutationJson) }))
    foreach ($case in $clockCases) {
        $reason, $checked, $setup = $case
        Reset-Mock 'MEAS-005'
        & $setup
        $result = Invoke-Live 'MEAS-005'
        Assert (-not $result.Error -and $result.Summary.status -ceq 'Succeeded') "$reason`: clock evidence must not fail the run: $($result.Error)"
        Assert ($result.Summary.incompleteReasons -contains $reason -and
            $result.Summary.incompleteReasons -contains 'ClockCalibrationUnavailable') "$reason`: missing incomplete reason"
        Assert (@($result.Summary.incompleteReasons | Where-Object { $_ -like 'DriverClock*' }).Count -eq 1) "$reason`: one clock reason"
        Assert (Test-Path (Join-Path $result.Out 'MEAS-005-analysis.json')) "$reason`: analysis still runs"
        Assert ([IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-005-mutations.json')) -ceq $script:MutationJson) "$reason`: mutation evidence changed"
        Assert (@($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' }).Count -eq 1) "$reason`: driver must never be retried"
        $saved = @($result.Summary.evidence | Where-Object { $_.kind -like 'driver-clock*' }).Count
        Assert ($saved -eq $(if ($reason -ceq 'DriverClockContinuityIncomplete') { 2 } else { 0 })) "$reason`: unverified clock evidence saved"
        Assert (($null -ne $script:ClockRuntime) -eq $checked) "$reason`: clock check invocation differs"
    }

    foreach ($field in 'app', 'revision') {
        Reset-Mock 'MEAS-005'
        $script:TamperObserver = { param($report) $report[$field] = 'foreign' }.GetNewClosure()
        $result = Invoke-Live 'MEAS-005'
        Assert ($result.Summary.incompleteReasons -contains 'ObserverReportMissing' -and
            $result.Summary.incompleteReasons -contains 'AnalysisNotRun') "Foreign observer $field was accepted"
    }

    Reset-Mock 'MEAS-005'
    $script:TamperInventory = { param($replicas, $before)
        if (-not $before) {
            [array]::Reverse($replicas)
            foreach ($replica in $replicas) { $replica.properties.containers[0].ready = $false }
        }
        $replicas
    }
    $result = Invoke-Live 'MEAS-005'
    Assert ($result.Summary.inventory.fixed -and -not $result.Error) 'Reordered inventory and intentionally stopped observers must preserve fixed identity'

    foreach ($badCount in $null, '', '0', $false, -1, 0.5) {
        Reset-Mock 'MEAS-005'
        $script:TamperInventory = { param($replicas, $before)
            $replicas[0].properties.containers[0].restartCount = $badCount
            $replicas
        }.GetNewClosure()
        $result = Invoke-Live 'MEAS-005'
        Assert ($result.Summary.failureReason -ceq 'Inventory') 'Missing or malformed restart count was accepted'
        Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' })) 'Invalid inventory must stop before driver writes'
    }

    foreach ($inventoryTamper in
        { param($replicas, $before) $replicas[0].id = ''; $replicas },
        { param($replicas, $before) $replicas[0].id = $replicas[0].id.Replace('/containerApps/', '/foreignApps/'); $replicas },
        { param($replicas, $before) $replicas[0].properties.containers[0].name = 'foreign'; $replicas },
        { param($replicas, $before) $replicas[0]; $replicas[0] }) {
        Reset-Mock 'MEAS-005'
        $script:TamperInventory = $inventoryTamper
        $result = Invoke-Live 'MEAS-005'
        Assert ($result.Summary.failureReason -ceq 'Inventory') 'Missing, foreign or duplicate identity was accepted'
    }

    foreach ($mutationTamper in @(
        { param($r) $r.complete = $true; $r.mutations = @(); $r.Remove('requested') },
        { param($r) $r.complete = $true; $r.mutations = @() },
        { param($r) $r.mutation_and_ingress_checks_complete = 'false' },
        { param($r) $r.Remove('mutations') },
        { param($r) $r.mutations = @($r.mutations[0]) },
        { param($r) $r.requested.mutations = 20 },
        { param($r) $r.requested.seed = 2 },
        { param($r) $r.requested.poll_interval_ms = 1000 },
        { param($r) $r.requested.observation_deadline_ms = 30000 },
        { param($r) $r.requested.labels.routing = 'reader_preferred' },
        { param($r) $r.requested.labels.Remove('reader_cpu') },
        { param($r) $r.mutations[0].outcome = 'unknown_do_not_retry'; $r.mutations[0].generation = $null },
        { param($r) $r.mutations[0].generation = $null },
        { param($r) $r.mutations[0].generation = '2' },
        { param($r) $r.mutations[1].generation = 2 },
        { param($r) $r.mutations[1].index = 0 },
        { param($r) $r.mutations[1].kind = 'revocation' },
        { param($r) $r.mutations[0].behavior = $null },
        { param($r) $r.mutations[1].behavior.affected_status = 200 },
        { param($r) $r.mutations[1].behavior.unaffected_semantic_match = 'true' },
        { param($r) $r.mutations[1].behavior.unaffected_semantic_match = $false },
        { param($r) $r.mutations[1].behavior.old_generation_envelope = 'accepted' },
        { param($r) $r.mutations[1].behavior.scope = 'per_replica_coverage' },
        { param($r) $r.mutations[1].observation_deadline_ms = 30000 }
    )) {
        Reset-Mock 'MEAS-005'
        $report = New-MutationReport
        & $mutationTamper $report
        $script:DriverLog = New-Frame (Report $report)
        $result = Invoke-Live 'MEAS-005'
        Assert ($result.Summary.failedStep -ceq 'ReadDriver' -and $result.Summary.failureReason -ceq 'MutationEvidence') 'Invalid successful mutation evidence must fail closed'
        Assert (-not (Test-Path (Join-Path $result.Out 'MEAS-005-mutations.json')) -and
            @($result.Summary.evidence | Where-Object kind -ceq 'mutations').Count -eq 0) 'Rejected mutation evidence must not be saved'
        Assert (-not ($script:LocalCalls | Where-Object { $_.Operation -cin @('analyze', 'check_driver_clock') })) 'Rejected mutation evidence must not reach offline consumers'
        Assert-Cleaned $result 'invalid-mutations'
    }

    # A failed driver can preserve a valid prefix, including no attempted mutations, without claiming completion.
    foreach ($partial in @(
        @(),
        @([ordered]@{ index = 0; kind = 'revocation'; outcome = 'unknown_do_not_retry'; generation = $null }),
        @([ordered]@{ index = 0; kind = 'revocation'; outcome = 'not_attempted_signing_read_failed'; generation = $null }),
        @((New-MutationReport).mutations[0]),
        @([ordered]@{ index = 0; kind = 'revocation'; outcome = 'acknowledged'; generation = 2
            behavior = $null; observation_deadline_ms = 1000 })
    )) {
        Reset-Mock 'MEAS-005'
        $script:JobStatus['vlite-meas-t26-drv'] = 'Failed'
        $report = New-MutationReport
        $report.mutation_and_ingress_checks_complete = $false
        $report.mutations = @($partial)
        $script:MutationJson = Report $report
        $script:DriverLog = New-Frame $script:MutationJson
        if ($partial.Count) { $script:ObserverMissing = 'vlite-meas-t26-gw--r1-x2' }
        $result = Invoke-Live 'MEAS-005'
        Assert (-not $result.Error -and $result.Summary.measurementStatus -ceq 'Incomplete') 'Incomplete mutation evidence is recorded, not failed'
        $reasons = @('MutationChecksIncomplete', 'AnalysisNotRun')
        if ($partial.Count) { $reasons += 'ObserverReportMissing' }
        foreach ($reason in $reasons) {
            Assert ($result.Summary.incompleteReasons -contains $reason) "Missing incomplete reason $reason"
        }
        Assert ([IO.File]::ReadAllText((Join-Path $result.Out 'MEAS-005-mutations.json')) -ceq $script:MutationJson) 'Partial mutation evidence is preserved unchanged'
        Assert (-not ($script:LocalCalls | Where-Object { $_.Operation -ceq 'analyze' })) 'Analysis must not run without mutations or with missing observers'
    }

    Reset-Mock 'MEAS-005'
    $script:JobStatus['vlite-meas-t26-drv'] = 'Failed'  # status disagrees with complete mutation checks
    $result = Invoke-Live 'MEAS-005'
    Assert ($result.Error -ceq 'MEAS-005 failed at ReadDriver; diagnostics withheld.' -and $result.Summary.failureReason -ceq 'MutationEvidence') 'Inconsistent mutation evidence fails closed'
    Assert-Cleaned $result 'mutation-mismatch'

    Reset-Mock 'MEAS-004'
    $script:AfterReplicaSuffix = 'y'
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.measurementStatus -ceq 'Incomplete' -and $result.Summary.incompleteReasons -contains 'InventoryChanged' -and
        -not $result.Summary.inventory.fixed) 'Replacement replicas make the trial incomplete'

    foreach ($lineageValue in 1uL, 9223372036854775807uL, 9223372036854775808uL, [ulong]::MaxValue) {
        Reset-Mock 'MEAS-004'
        $script:Tamper = {
            param($s, $p)
            if ($p -ceq 'pre') {
                foreach ($role in $s.metadata.Keys) { $s.metadata[$role].lineage = $lineageValue }
            }
        }.GetNewClosure()
        $result = Invoke-Live 'MEAS-004'
        Assert (-not $result.Error -and $result.Summary.measurementStatus -ceq 'Collected') "Valid u64 lineage $lineageValue was refused: $($result.Error)"
        Assert-Cleaned $result 'unsigned-lineage'
    }

    # ---- Fixture lineage/path/digest/role/expiry refusals. ----
    Assert-FixtureRefusal 'export-sha' { param($s, $p) if ($p -ceq 'post') { $s.summary.exports.gateway.sha256 = 'e' * 64 } } 'FixtureExport'
    Assert-FixtureRefusal 'export-path' { param($s, $p) if ($p -ceq 'post') { $s.summary.exports.writer.file = '/tmp/writer.json' } } 'FixtureSummary'
    Assert-FixtureRefusal 'bundle-role' { param($s, $p) if ($p -ceq 'pre') { $s.bundles.writer.role = 'reader' } } 'FixtureExport'
    Assert-FixtureRefusal 'role-file' { param($s, $p) if ($p -ceq 'pre') { $s.files.writer['admin/credentials.json'] = 'eA==' } } 'FixtureRole'
    Assert-FixtureRefusal 'database-file' { param($s, $p) if ($p -ceq 'pre') { $s.files.reader['database.vlite'] = 'eA==' } } 'FixtureRole'
    Assert-FixtureRefusal 'generation' { param($s, $p) if ($p -ceq 'pre') { $s.bundles.gateway.generation = 'other' } } 'FixtureExport'
    Assert-FixtureRefusal 'export-generation' { param($s, $p) if ($p -ceq 'post') { $s.exports.reader.generation = 'other' } } 'FixtureExport'
    Assert-FixtureRefusal 'projection-name' { param($s, $p) if ($p -ceq 'post') { $s.exports.driver.secrets[0].name = 'm-driver-t26-9' } } 'FixtureExport'
    Assert-FixtureRefusal 'source' { param($s, $p) if ($p -ceq 'pre') { $s.bundles.driver.source = [ordered]@{ revision = 'b' * 40; dirty_paths = @() } } } 'FixtureExport'
    Assert-FixtureRefusal 'fixture-digest' { param($s, $p) if ($p -ceq 'pre') { $s.metadata.writer.fixture_sha256 = 'd' * 64 } } 'FixtureLineage'
    Assert-FixtureRefusal 'lineage' { param($s, $p) if ($p -ceq 'pre') { $s.metadata.reader.lineage = 8 } } 'FixtureLineage'
    Assert-FixtureRefusal 'adjacent-unsigned-lineages' {
        param($s, $p)
        if ($p -ceq 'pre') {
            foreach ($role in $s.metadata.Keys) { $s.metadata[$role].lineage = [ulong]::MaxValue }
            $s.metadata.reader.lineage = 18446744073709551614uL
        }
    } 'FixtureLineage'
    foreach ($lineageValue in @($null, $true, '7', 1.5, 0, -1, [bigint]::Parse('18446744073709551616'))) {
        Assert-FixtureRefusal 'invalid-lineage' {
            param($s, $p)
            if ($p -ceq 'pre') {
                foreach ($role in $s.metadata.Keys) { $s.metadata[$role].lineage = $lineageValue }
            }
        }.GetNewClosure() 'FixtureLineage'
    }
    Assert-FixtureRefusal 'expiry-late' { param($s, $p) if ($p -ceq 'post') { $s.summary.credentials_expire_not_before_unix_ms += 1 } } 'FixtureExpiry'
    Assert-FixtureRefusal 'expiry-early' { param($s, $p) if ($p -ceq 'post') { $s.summary.credentials_expire_not_before_unix_ms -= 5000 } } 'FixtureExpiry'
    Assert-FixtureRefusal 'planned-build' { param($s, $p) if ($p -ceq 'post') { $s.summary.image.planned_build[4] = 'otherregistry' } } 'FixtureBuild'
    Assert-FixtureRefusal 'base-image' { param($s, $p) if ($p -ceq 'post') { $s.summary.image.base_image = 'vlitemeast26.azurecr.io/other@sha256:' + ('b' * 64) } } 'FixtureBuild'
    Assert-FixtureRefusal 'executed' { param($s, $p) if ($p -ceq 'post') { $s.summary.executed = @('az acr build') } } 'FixtureSummary'
    Assert-FixtureRefusal 'extra-key' { param($s, $p) if ($p -ceq 'post') { $s.summary.extra = 1 } } 'FixtureSummary'
    Assert-FixtureRefusal 'summary-source' { param($s, $p) if ($p -ceq 'post') { $s.summary.source.dirty_paths = @('M x') } } 'FixtureSummary'
    Assert-FixtureRefusal 'two-lines' $null 'FixtureSummary' { $script:SummaryLines = { param($f) @('{}', ($f.summary | ConvertTo-Json -Depth 20 -Compress)) } }

    # ---- Dirty provenance flows through the fixture verification exactly. ----
    Reset-Mock 'MEAS-004' @(' M deploy/x.ps1', '?? new file.txt')
    $result = Invoke-Live 'MEAS-004' @{ AllowDirty = $true }
    Assert (-not $result.Error -and $result.Summary.dirty) "Dirty provenance run failed: $($result.Error)"
    $env = $script:Manifests['vlite-meas-t26-gw'].properties.template.containers[0].env
    Assert (($env | Where-Object name -ceq 'VLITE_RESOURCE_SOURCE_DIRTY_PATHS').value -ceq " M deploy/x.ps1`n?? new file.txt") 'Dirty paths env differs'

    # ---- Credential window is a hard bound. ----
    foreach ($elapsed in 782700L, 782701L) {
        Reset-Mock 'MEAS-005'
        $script:OnCall = { param($line)
            if ($line -like 'containerapp job create --name vlite-meas-t26-drv*') { $script:Now += $elapsed }
        }
        $result = Invoke-Live 'MEAS-005'
        if ($elapsed -eq 782700L) {
            Assert (-not $result.Error) 'Exact conservative pilot observer window should pass'
        } else {
            Assert ($result.Summary.failureReason -ceq 'ObserverWindow' -and
                $result.Summary.failedStep -ceq 'StartDriver') 'Insufficient observer lifetime must stop before mutation'
            Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' })) 'Driver started after conservative observer window elapsed'
        }
        Assert-Cleaned $result 'observer-window'
    }

    Reset-Mock 'MEAS-004'
    $script:OnCall = { param($line) if ($line -like 'acr build*gateway-measure-fixture*') { $script:Now += 7100000 } }
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -ceq 'MEAS-004 failed at CreatePublishJob; diagnostics withheld.' -and $result.Summary.failureReason -ceq 'CredentialWindow') 'Expiry margin refuses publication'
    Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp job create*' })) 'No job created past the credential window'
    Assert-Cleaned $result 'credential-window'

    Reset-Mock 'MEAS-004'
    $script:OnCall = { param($line) if ($line -like 'containerapp replica list*') { $script:Now += 3500000 } }
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.failureReason -ceq 'CredentialWindow' -and $result.Summary.failedStep -ceq 'StartDriver') 'Driver needs a full job timeout before expiry'
    Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' })) 'Driver not started past the window'

    # ---- Failure paths: static errors and cleanup always attempted. ----
    Reset-Mock 'MEAS-004'
    $script:PrepareExit = 1
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -ceq 'MEAS-004 failed at PrepareFixture; diagnostics withheld.' -and $result.Summary.failureReason -ceq 'FixturePrepare') 'Prepare failure static'
    Assert ($result.Summary.fixtureCleanup -ceq 'Removed') 'Prepare failure still cleans fixture'
    Assert-Cleaned $result 'prepare-failure'

    Reset-Mock 'MEAS-004'
    $script:RootEmpty = $false
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -match '/measurement fixture root must' -and -not $result.Summary) 'Non-empty root refused before any work'
    Assert (-not $script:LocalCalls.Count -and -not ($script:Calls | Where-Object { $_ -like 'group create*' -or $_ -like 'group delete*' })) 'Foreign root never touched or cleaned'

    Reset-Mock 'MEAS-004'
    $script:RootEmptySequence.AddRange([bool[]]@($true, $false))
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -ceq 'MEAS-004 failed at PrepareFixture; diagnostics withheld.' -and $result.Summary.failureReason -ceq 'FixtureRoot') 'Root populated during provisioning is refused before prepare'
    Assert (-not $script:LocalCalls.Count -and $result.Summary.fixtureCleanup -cne 'Removed') 'Late foreign root is neither prepared nor cleaned'
    Assert-Cleaned $result 'late-root'

    Reset-Mock 'MEAS-004'
    $script:GroupExists = $true
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -match 'already exists' -and -not ($script:Calls | Where-Object { $_ -like 'group delete*' })) 'Existing group is never reused or deleted'

    Reset-Mock 'MEAS-004'
    $script:JobStatus['vlite-meas-t26-pub'] = 'Failed'
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.failureReason -ceq 'PublishReceipt' -and $result.Summary.failedStep -ceq 'ReadPublish') 'Publish failure detected'
    Assert (@($script:Calls | Where-Object { $_ -like 'containerapp job start*' }).Count -eq 1) 'Publish is never retried'
    Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp create*' })) 'No apps after failed publish'
    Assert-Cleaned $result 'publish-failure'

    # Evidence that appears in Log Analytics late is still collected, and a read that never succeeds
    # is bounded and leaves a static diagnostic (no raw errors or log text) in the failed summary.
    Assert (($script:VLiteMeasLogAttempts - 1) * $script:VLiteMeasLogIntervalSecs -ge 600) 'Log Analytics wait must cover documented ingestion delay'
    Reset-Mock 'MEAS-004'
    $script:ConsoleDownPublish = $true
    $script:QueryReadyAfter = 30
    $result = Invoke-Live 'MEAS-004'
    Assert (-not $result.Error -and $result.Summary.status -ceq 'Succeeded' -and $null -eq $result.Summary.failureDiagnostic) "Late Log Analytics evidence not collected: $($result.Error)"
    Assert (@($script:Calls | Where-Object { $_ -like 'monitor log-analytics query*' }).Count -eq 31) 'Collector must stop polling once evidence arrives'
    Assert-Cleaned $result 'late-evidence'

    Reset-Mock 'MEAS-004'
    $script:ConsoleDownPublish = $true
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.failedStep -ceq 'ReadPublish' -and $result.Summary.failureReason -ceq 'PublishEvidence') 'Unavailable publish evidence fails the read step'
    $diagnostic = $result.Summary.failureDiagnostic
    Assert (($diagnostic.Keys | Sort-Object) -join ',' -ceq 'category,consoleEvidence,jobExitCode,logAnalyticsAttempts,logAnalyticsEvidence,reason') 'Failure diagnostic shape differs'
    Assert ($diagnostic.category -ceq 'EvidenceUnavailable' -and $diagnostic.reason -ceq 'RetrievalFailed' -and $null -eq $diagnostic.jobExitCode -and
        $diagnostic.consoleEvidence -ceq 'Unavailable' -and $diagnostic.logAnalyticsEvidence -ceq 'Unavailable') 'Failure diagnostic codes differ'
    Assert ($diagnostic.logAnalyticsAttempts -eq $script:VLiteMeasLogAttempts -and $script:QueryCount -eq $script:VLiteMeasLogAttempts) 'Log Analytics polling must be bounded by the attempt limit'
    Assert (-not ($script:Calls | Where-Object { $_ -like 'containerapp job start --name vlite-meas-t26-drv*' })) 'Driver must not start without publish evidence'
    Assert (-not $result.SummaryText.Contains('no rows') -and -not $result.SummaryText.Contains('console unavailable')) 'Diagnostic leaked raw error text'
    Assert-Cleaned $result 'evidence-unavailable'

    Reset-Mock 'MEAS-004'
    $script:PublishLog = @('VLITE-MEAS FAILED 7')
    $result = Invoke-Live 'MEAS-004'
    $diagnostic = $result.Summary.failureDiagnostic
    Assert ($result.Summary.failureReason -ceq 'PublishEvidence' -and $diagnostic.category -ceq 'JobFailed' -and $diagnostic.jobExitCode -eq 7 -and
        $diagnostic.consoleEvidence -ceq 'JobFailed' -and $diagnostic.logAnalyticsAttempts -eq 0) 'Probe failure marker is reported as JobFailed with its exit code'
    Assert-Cleaned $result 'publish-marker'

    Reset-Mock 'MEAS-004'
    $script:DriverLog = New-Frame (Report ([ordered]@{ schema = 'vlite-meas004/1'; order = 'ABBA'; windows = @(@{ note = 'client-driver-1a2b3c' }) }))
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Summary.failureReason -ceq 'PrivateIdentifier' -and -not (Test-Path (Join-Path $result.Out 'MEAS-004-load.json'))) 'Evidence with private identifiers is refused'

    Reset-Mock 'MEAS-004'
    $script:DeleteFails = $true
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -ceq 'MEASUREMENT CLEANUP FAILED: delete tagged resource group vlite-ha-meas-t26 manually.') 'Delete failure reported separately'
    Assert ($result.Summary.cleanupStatus -ceq 'Failed' -and $result.Summary.cleanupFailedStep -ceq 'DeleteGroup' -and
        $result.Summary.status -ceq 'Succeeded') 'Delete failure recorded separately from measurement'

    Reset-Mock 'MEAS-004'
    $script:FixtureCleanupExit = 1
    $result = Invoke-Live 'MEAS-004'
    Assert ($result.Error -match 'FIXTURE CLEANUP FAILED' -and $result.Summary.fixtureCleanup -ceq 'Failed') 'Fixture cleanup failure is loud'
    Assert ($script:Calls -contains "group delete --name vlite-ha-meas-t26 --yes --no-wait --subscription $subscription") 'Group still deleted'

    # ---- Live existing-group orchestration: the shared group is modeled statefully; other calls reach the main mock. ----
    $mainMock = ${function:Invoke-VLiteMeasAz}
    $savedBase = $base
    $base = "/subscriptions/$subscription/resourceGroups/vlite-ha-test-20261126"
    $orchKey = 'SECRET-ORCHKEY/xyz=='
    $orchCustomer = '22222222-3333-4444-5555-666666666666'
    $existingExtra = @{ TargetResourceGroup = 'vlite-ha-test-20261126' }
    function Invoke-VLiteMeasAz {
        param([string[]]$Arguments, [switch]$Raw)
        $line = $Arguments -join ' '
        $g = $script:Shared
        function Value([string]$Flag) { $Arguments[[array]::IndexOf($Arguments, $Flag) + 1] }
        function Track([string]$Id) { if ($g.Resources -notcontains $Id) { $g.Resources = @($g.Resources) + $Id } }
        function Drop([string]$Id) {
            if ($g.Sticky -contains $Id) { return }
            $g.Resources = @($g.Resources | Where-Object { $_ -ine $Id })
            if ($Id -ieq $envId) { $g.Managed = $false; $g.ManagedLinger = 1 }
        }
        $created = switch -Regex ($line) {
            '^acr create ' { "$base/providers/Microsoft.ContainerRegistry/registries/$(Value '--name')" }
            '^identity create ' { "$base/providers/Microsoft.ManagedIdentity/userAssignedIdentities/$(Value '--name')" }
            '^storage account create ' { "$base/providers/Microsoft.Storage/storageAccounts/$(Value '--name')" }
            '^containerapp create ' { "$base/providers/Microsoft.App/containerApps/$(Value '--name')" }
            '^containerapp job create ' { "$base/providers/Microsoft.App/jobs/$(Value '--name')" }
        }
        if ($created) { $result = & $mainMock -Arguments $Arguments; Track $created; return $result }
        if ($line -clike 'role assignment create *') {
            $g.Assignments = @($g.Assignments) + @(@{ id = "$(Value '--scope')/providers/Microsoft.Authorization/roleAssignments/run-$(@($g.Assignments).Count)"
                    principalId = (Value '--assignee-object-id') })
            return & $mainMock -Arguments $Arguments
        }
        if ($line -cnotmatch '^(group exists|resource (list|delete)|role assignment (list|delete)|monitor log-analytics workspace|rest --method put|containerapp env show) ') {
            & $mainMock -Arguments $Arguments -Raw:$Raw
            return
        }
        $script:Calls.Add($line)
        Assert ($Arguments[-2] -ceq '--subscription' -and $Arguments[-1] -ceq $subscription) "Missing subscription: $line"
        Assert ($line -notmatch '<[a-z0-9-]+(:[a-z0-9-]+)?>') "Unresolved placeholder: $line"
        switch -Regex ($line) {
            '^group exists --name vlite-ha-test-20261126 ' { return $g.Group }
            '^group exists --name ME_' {
                if ($g.ManagedLinger -gt 0) { $g.ManagedLinger--; return $true }
                return $g.Managed
            }
            '^resource list ' { return ,@($g.Resources | ForEach-Object { @{ id = $_ } }) }
            '^role assignment list ' { return ,@($g.Assignments | ForEach-Object { $_ }) }
            '^role assignment delete ' { $id = Value '--ids'; $g.Assignments = @($g.Assignments | Where-Object { $_.id -ine $id }); return }
            '^resource delete ' { Drop (Value '--ids'); return }
            '^monitor log-analytics workspace create ' {
                Track $wsId
                return @{ id = $wsId; customerId = $orchCustomer; provisioningState = 'Succeeded' }
            }
            '^monitor log-analytics workspace get-shared-keys ' { return @{ primarySharedKey = $orchKey } }
            '^monitor log-analytics workspace delete ' { Drop $wsId; return }
            '^rest --method put ' {
                Assert ((Value '--uri') -ceq "https://management.azure.com$envId`?api-version=2024-03-01") "Environment PUT targets a foreign URI: $line"
                $g.BodyPath = (Value '--body').Substring(1)
                $g.Body = [IO.File]::ReadAllText($g.BodyPath) | ConvertFrom-Json -AsHashtable
                Track $envId; $g.Managed = $true
                return @{ id = $envId; properties = @{ provisioningState = 'Waiting' } }
            }
            '^containerapp env show ' {
                $state = if ($g.EnvStates.Count -gt 1) { $g.EnvStates[0]; $g.EnvStates.RemoveAt(0) } else { $g.EnvStates[0] }
                return @{ id = $envId; properties = @{ provisioningState = $state; defaultDomain = 'calm-sea-1.westus2.azurecontainerapps.io'
                        appLogsConfiguration = @{ logAnalyticsConfiguration = @{ customerId = $orchCustomer } } } }
            }
            default { throw "Unexpected shared-group call: $line" }
        }
    }
    function Reset-Shared([string]$Measurement = 'MEAS-004') {
        Reset-Mock $Measurement
        $script:Shared = @{ Group = $true; Managed = $false; ManagedLinger = 0; Sticky = @(); BodyPath = $null; Body = $null
            Resources = @($originals); Assignments = @(@{ id = $baselineGrant; principalId = 'p-baseline' })
            EnvStates = [Collections.Generic.List[string]]@('InfrastructureSetupInProgress', 'Succeeded') }
    }
    $mutatingCall = '^(acr (create|run|build)|identity create|storage (account create|container-rm)|containerapp (create|job create|job start)|monitor log-analytics workspace (create|delete)|rest |role assignment (create|delete)|resource delete|group (create|delete))'
    function Assert-NoSharedGroupMutation([string]$Label) {
        Assert (-not ($script:Calls | Where-Object { $_ -clike 'group create *' -or $_ -clike 'group delete *' })) "$Label`: the shared group was created or deleted"
        Assert (-not ($script:Calls | Where-Object { $line = $_; $line -clike '* delete *' -and ($originals | Where-Object { $line.Contains($_) }) })) "$Label`: an original resource was deleted"
        Assert (-not ($script:Calls | Where-Object { $_.Contains('vlite-ha-meas-t26') })) "$Label`: a call targeted the dedicated-group name"
        Assert (-not (($script:Calls -join '|').Contains($orchKey))) "$Label`: the workspace key reached argv"
    }
    function Assert-Restored($Result, [string]$Label) {
        Assert ($Result.Summary.cleanupStatus -ceq 'Restored' -and $null -eq $Result.Summary.cleanupFailedStep) "$Label`: cleanup status $($Result.Summary.cleanupStatus)"
        Assert ((@($script:Shared.Resources) -join '|') -ceq ($originals -join '|')) "$Label`: shared group not restored: $(@($script:Shared.Resources) -join '|')"
        Assert ((@($script:Shared.Assignments | ForEach-Object { $_.id }) -join '|') -ceq $baselineGrant) "$Label`: run grants remain"
        Assert (-not $script:Shared.Managed -and $script:Shared.ManagedLinger -eq 0) "$Label`: managed group remains"
        Assert-NoSharedGroupMutation $Label
        Assert (-not $Result.SummaryText.Contains($orchKey)) "$Label`: summary leaked the workspace key"
        if ($script:LocalCalls.Count) {
            Assert (@($script:LocalCalls | Where-Object { $_.Arguments -contains 'cleanup' }).Count -ge 1) "$Label`: fixture cleanup missing"
        }
    }

    foreach ($measurement in 'MEAS-004', 'MEAS-005') {
        Reset-Shared $measurement
        $result = Invoke-Live $measurement $existingExtra
        Assert (-not $result.Error) "Existing-group $measurement run failed: $($result.Error)"
        Assert ($result.Summary.status -ceq 'Succeeded' -and $result.Summary.resourceGroup -ceq 'vlite-ha-test-20261126') "Existing-group $measurement summary"
        Assert ((@($script:Calls)[0..3] -join '|') -ceq ("group exists --name vlite-ha-test-20261126 --subscription $subscription|" +
            "resource list --resource-group vlite-ha-test-20261126 --subscription $subscription|role assignment list --all --subscription $subscription|" +
            "group exists --name ME_vlite-meas-t26-env_vlite-ha-test-20261126_westus2 --subscription $subscription")) "$measurement baseline precedes everything: $(@($script:Calls)[0..3] -join '|')"
        $runGrants = @($script:Calls | Where-Object { $_ -clike 'role assignment create *' }).Count
        Assert ($runGrants -gt 0 -and @($script:Calls | Where-Object { $_ -clike 'role assignment delete *' }).Count -eq $runGrants) "$measurement deletes exactly its own grants"
        Assert (@($script:Calls | Where-Object { $_ -clike 'rest --method put *' }).Count -eq 1 -and
            -not ($script:Calls | Where-Object { $_ -clike 'containerapp env create *' })) "$measurement creates its environment only through the body-file PUT"
        Assert ($script:Shared.Body.tags.vliteMeasurement -ceq 't26' -and
            $script:Shared.Body.properties.appLogsConfiguration.logAnalyticsConfiguration.sharedKey -ceq $orchKey) "$measurement PUT body is tagged and bound to the run workspace"
        Assert (-not (Test-Path -LiteralPath $script:Shared.BodyPath)) "$measurement environment body file is removed"
        Assert (@($script:Calls | Where-Object { $_ -clike 'group exists --name ME_*' }).Count -ge 3) "$measurement waits for the managed group to disappear"
        Assert ($script:Calls -contains "monitor log-analytics workspace delete --resource-group vlite-ha-test-20261126 --workspace-name vlite-meas-t26-law --force --yes --subscription $subscription") "$measurement force-deletes its workspace"
        Assert-Restored $result "existing-$measurement"
    }

    Reset-Shared
    $script:Shared.Group = $false
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -match 'absent; refusing to create it' -and $null -eq $result.Summary) 'An absent shared group is refused, never created'
    Assert (-not ($script:Calls | Where-Object { $_ -cmatch $mutatingCall })) 'Absent group stops before any mutation'

    foreach ($runId in $runIds) {
        Reset-Shared
        $script:Shared.Resources = @($originals) + $runId
        $result = Invoke-Live 'MEAS-004' $existingExtra
        Assert ($result.Error -match 'already exists in the shared group' -and $null -eq $result.Summary) "Collision on $runId is refused: $($result.Error)"
        Assert (-not ($script:Calls | Where-Object { $_ -cmatch $mutatingCall })) "Collision on $runId stops before any create or delete"
    }
    Reset-Shared
    $script:Shared.Managed = $true
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -match 'managed infrastructure group already exists') 'A preexisting managed group is refused'
    Assert (-not ($script:Calls | Where-Object { $_ -cmatch $mutatingCall })) 'Managed-group collision stops before any mutation'

    Reset-Shared
    $script:BuildStatus = 'Failed'
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Summary.failedStep -ceq 'BuildMeasureImage' -and -not ($script:Calls | Where-Object { $_ -clike 'identity create *' })) 'Early failure precedes identities'
    Assert ($script:Calls -contains "resource delete --ids $($runIds[-1]) --subscription $subscription") 'Early failure deletes the run registry'
    Assert-Restored $result 'existing-early-failure'

    Reset-Shared
    $script:Shared.EnvStates = [Collections.Generic.List[string]]@('InfrastructureSetupInProgress', 'Failed')
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -ceq 'MEAS-004 failed at CreateEnvironment; diagnostics withheld.') "Environment failure is reported: $($result.Error)"
    Assert (-not ($script:Calls | Where-Object { $_ -clike 'containerapp create *' -or $_ -clike 'containerapp job create *' })) 'No apps after a failed environment'
    Assert ($script:Calls -contains "resource delete --ids $envId --subscription $subscription") 'A failed environment is still deleted'
    Assert-Restored $result 'existing-environment-failure'

    Reset-Shared
    $foreignLeft = "$rgBase/Microsoft.Storage/storageAccounts/someoneelse"
    $script:OnCall = { param($line) if ($line -clike 'containerapp job start --name vlite-meas-t26-drv*') { $script:Shared.Resources = @($script:Shared.Resources) + $foreignLeft } }
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -ceq 'MEASUREMENT CLEANUP FAILED: delete resources tagged vliteMeasurement=t26 in vlite-ha-test-20261126 manually; never delete the group.') "Foreign leftover is loud: $($result.Error)"
    Assert ($result.Summary.status -ceq 'Succeeded' -and $result.Summary.cleanupStatus -ceq 'Failed' -and
        $result.Summary.cleanupFailedStep -ceq 'RemoveRunResources') 'Foreign leftover is recorded separately from the measurement'
    Assert ((@($script:Shared.Resources) -join '|') -ceq (($originals + $foreignLeft) -join '|')) 'Run resources are removed and the foreign one is left in place'
    Assert (-not ($script:Calls | Where-Object { $_ -clike '* delete *' -and $_.Contains('someoneelse') })) 'A foreign resource is never deleted'
    Assert-NoSharedGroupMutation 'existing-foreign'

    Reset-Shared
    $script:Shared.Sticky = @($runIds[0])
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -clike 'MEASUREMENT CLEANUP FAILED: delete resources tagged vliteMeasurement=t26 *' -and
        $result.Summary.cleanupStatus -ceq 'Failed' -and $result.Summary.cleanupFailedStep -ceq 'RemoveRunResources') 'A stuck run resource fails cleanup after the bounded wait'
    Assert-NoSharedGroupMutation 'existing-timeout'

    Reset-Shared
    $script:FixtureCleanupExit = 1
    $result = Invoke-Live 'MEAS-004' $existingExtra
    Assert ($result.Error -match 'FIXTURE CLEANUP FAILED' -and $result.Summary.cleanupStatus -ceq 'Restored') 'Fixture cleanup failure is loud and the shared group is still restored'
    Assert ((@($script:Shared.Resources) -join '|') -ceq ($originals -join '|')) 'Shared group restored after a fixture cleanup failure'

    $base = $savedBase
    Set-Item function:Invoke-VLiteMeasAz $mainMock
    Write-Output 'Gateway measurement orchestration offline tests passed.'
} finally {
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
