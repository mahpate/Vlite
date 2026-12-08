#Requires -Version 7.2
# Offline tests for the ACA app-secret materialization contract (secret-materialization.ps1).
# No Azure CLI/REST call is made; state lives in a temporary directory, never $HOME.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'deploy.ps1')
. (Join-Path $PSScriptRoot 'secret-materialization.ps1')
. (Join-Path $PSScriptRoot 'secret-application.ps1')
. (Join-Path $PSScriptRoot 'archive-authority.test-helper.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

function Get-Sha256Hex([byte[]]$Bytes) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

function New-TestSecretNameObservation($Plan, $Names) {
    [ordered]@{
        schema = 'vlite.ha-secret-name-observation/1'
        statusCode = 200
        complete = $true
        deploymentId = $Plan.binding.deploymentId
        appName = $Plan.binding.appName
        environmentId = $Plan.binding.environmentId
        names = $Names
    }
}

$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
    DeploymentId = 'test-ha'; Environment = 'test-ha-env'
    SubnetId = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet'
    GatewayName = 'test-gateway'; WriterName = 'test-writer'; ReaderName = 'test-reader'
    StorageAccount = 'teststorage'; ShareName = 'test-ha-share'; WriterStorageName = 'test-ha-storage'
    Image = ('example.invalid/vlite@sha256:' + ('a' * 64)); WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1048576; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4
    ReaderTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; ReaderStartupBudgetSeconds = 100
    WriterStopBudgetMs = 1000; ReaderStopBudgetMs = 1000
    MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
    SecretGeneration = 7; ActiveKid = 'test-key'; WriterAudience = 'test-writer'; ReaderAudience = 'test-reader'
    TimeoutSeconds = 1
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
}
$groupId = '/subscriptions/test-sub/resourceGroups/test-rg'
$environmentId = "$groupId/providers/Microsoft.App/managedEnvironments/test-ha-env"
foreach ($role in @('Gateway', 'Writer', 'Reader')) {
    $config["${role}IdentityId"] = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-$($role.ToLowerInvariant())"
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$config.ControlTarget = @{
    account = 'teststorage'; container = 'test-control'; coordination_container = 'test-control-coordination'
    prefix = 'test/control/'; auth = 'managed_identity'; client_id = 'test-gateway-client'
}
$config.ArchiveTarget = @{
    account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
    prefix = 'test/tenant/'; auth = 'managed_identity'; client_id = 'test-writer-client'
}
$clientIds = @{ writer = 'test-writer-client'; reader = 'test-reader-client' }

# Builds private generation material exactly as Invoke-VLiteHaDeployment does (deploy.ps1).
function New-FixtureGenerationSecrets([hashtable]$Config, [int]$Generation, [string]$Seed) {
    $g = "g$Generation"
    $cfg = $Config.Clone()
    $cfg.SecretGeneration = $Generation
    $secrets = @{
        "gw-seed-$g" = $Seed
        "verify-$g" = '{"keys":[{"kid":"test-key","public_key":"' + ('b' * 43) + '"}]}'
        # W-AUTH (ruling B): deploy.ps1 draws the backends' startup token once per generation.
        "backend-token-$g" = New-VLiteHaBackendToken
    }
    $files = @{
        "gateway-config-$g" = New-VLiteHaGatewayConfig -Config $cfg
        "control-target-$g" = $cfg.ControlTarget
        "archive-target-$g" = $cfg.ArchiveTarget
    }
    foreach ($role in @('writer', 'reader') | Where-Object { $_ -eq 'writer' -or $cfg.EnableReaders }) {
        $backendConfig = $cfg.Clone()
        $backendConfig.Audience = $cfg["${role}Audience"]
        $files["$role-trust-$g"] = New-VLiteHaTrustConfig -Config $backendConfig
        $target = $cfg.ControlTarget.Clone(); $target.client_id = $clientIds[$role]
        if ($role -ceq 'reader') {
            $target = New-VLiteHaBoundArchiveTarget $archive.Binding.control_projection $clientIds.reader
        }
        $files["$role-control-target-$g"] = $target
        $target = $cfg.ArchiveTarget.Clone(); $target.client_id = $clientIds[$role]
        $files["$role-archive-target-$g"] = $target
    }
    $writerConfig = $cfg.Clone()
    $writerConfig.ArchiveTarget = $files["writer-archive-target-$g"]
    $files["writer-archive-policy-$g"] = New-VLiteHaWriterArchivePolicy -Config $writerConfig
    if ($cfg.EnableReaders) { $files["reader-config-$g"] = New-VLiteHaReaderApplyConfig -Config $cfg }
    foreach ($key in $files.Keys) {
        $secrets[$key] = ConvertTo-VLiteHaOrderedValue $files[$key] | ConvertTo-Json -Depth 30 -Compress
    }
    $secrets
}

function New-FixtureState([string]$Root, [hashtable]$Config, [int]$Generation, [string]$Seed) {
    $dir = Join-Path $Root (Join-Path 'azure-ha' (Join-Path 'test-sub' (Join-Path 'test-rg' $Config.DeploymentId)))
    [IO.Directory]::CreateDirectory($dir) | Out-Null
    $secrets = New-FixtureGenerationSecrets $Config $Generation $Seed
    Write-VLiteHaPrivateJson (Join-Path $dir "generation-g$Generation.json") $secrets
    Write-VLiteHaPrivateJson (Join-Path $dir 'deployment.json') @{
        Generation = $Generation; EnvironmentId = $environmentId
        WriterName = $Config.WriterName; GatewayName = $Config.GatewayName; ReaderName = $Config.ReaderName
        StorageAccount = $Config.StorageAccount; ShareName = $Config.ShareName
        WriterStorageName = $Config.WriterStorageName; InitializationAttempted = $true
        ReaderClientId = $clientIds.reader; ArchiveAuthority = $locator; ArchiveBinding = $originalRecord
    }
    @{ Directory = $dir; Secrets = $secrets }
}

$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("vlite-secret-mat-" + [Guid]::NewGuid().ToString('N'))
$seed = 'seed-' + [Guid]::NewGuid().ToString('N') + [Guid]::NewGuid().ToString('N')
try {
    $archive = New-TestArchiveAuthority $tempRoot
    $locator = ConvertTo-VLiteHaArchiveAuthority $archive.Authority 'test-ha'
    $originalRecord = (Get-VLiteHaStoreArchiveBinding $locator).record
    $fixture = New-FixtureState $tempRoot $config 7 $seed
    $dir = $fixture.Directory
    $state = Read-VLiteHaGenerationState -StateDirectory $dir -DeploymentId 'test-ha' -Generation 7
    $writerArgs = @{ ArchiveAuthority = $archive.Authority }

    # --- Source of truth: exact bytes of durable private generation state are digested.
    Assert ($state.generationSha256 -ceq (Get-Sha256Hex ([IO.File]::ReadAllBytes((Join-Path $dir 'generation-g7.json'))))) 'Generation digest must cover exact file bytes.'
    Assert ($state.deploymentSha256 -ceq (Get-Sha256Hex ([IO.File]::ReadAllBytes((Join-Path $dir 'deployment.json'))))) 'Deployment digest must cover exact file bytes.'
    Assert-Throws { Read-VLiteHaGenerationState -StateDirectory $dir -DeploymentId 'other-ha' -Generation 7 } 'secret_materialization_binding_mismatch'
    Assert-Throws { Read-VLiteHaGenerationState -StateDirectory $dir -DeploymentId 'test-ha' -Generation 8 } 'secret_materialization_generation_mismatch'
    Assert-Throws { Read-VLiteHaGenerationState -StateDirectory (Join-Path $tempRoot 'missing') -DeploymentId 'missing' -Generation 7 } 'secret_materialization_state_unavailable'

    # --- Role projection equals the template secret volume and passes template content validation.
    $expectedNames = @{
        gateway = @('control-target-g7', 'gateway-config-g7', 'gw-seed-g7', 'verify-g7')
        writer = @('archive-policy-g7', 'archive-target-g7', 'backend-trust-g7', 'control-target-g7', 'verify-g7')
        reader = @('archive-target-g7', 'backend-trust-g7', 'control-target-g7', 'reader-config-g7', 'verify-g7')
    }
    $plans = @{}
    foreach ($role in @('Gateway', 'Writer', 'Reader')) {
        $roleArgs = if ($role -ne 'Gateway') { $writerArgs } else { @{} }
        $plan = New-VLiteHaSecretMaterializationPlan -State $state -Role $role @roleArgs
        $plans[$role] = $plan
        $lower = $role.ToLowerInvariant()
        Assert ($plan.schema -ceq 'vlite.ha-secret-materialization/1') 'Plan schema differs.'
        Assert ($plan.binding.deploymentId -ceq 'test-ha' -and $plan.binding.role -ceq $lower -and
            $plan.binding.generation -eq 7 -and $plan.binding.environmentId -ceq $environmentId -and
            $plan.binding.appName -ceq $config["${role}Name"] -and
            $plan.binding.generationSha256 -ceq $state.generationSha256 -and
            $plan.binding.deploymentSha256 -ceq $state.deploymentSha256) "$role binding is incomplete."
        $names = @($plan.entries | ForEach-Object { $_.secretName })
        Assert (($names -join ',') -ceq ($expectedNames[$lower] -join ',')) "$role secret names differ: $($names -join ',')"
        $roleSecrets = @{}
        foreach ($entry in $plan.entries) {
            Assert ($entry.sha256 -ceq (Get-Sha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($fixture.Secrets[$entry.source])))) "$role $($entry.secretName) digest differs."
            $roleSecrets[$entry.secretName] = $fixture.Secrets[$entry.source]
        }
        # W-AUTH: a backend plan binds its startup token by name and projection only, outside entries and with no digest;
        # the gateway's binds none.
        if ($role -eq 'Gateway') {
            Assert (-not $plan.Contains('token')) 'The gateway plan binds a backend token.'
        } else {
            Assert ((@($plan.token.Keys) -join ',') -ceq 'secretName,path,volume,mountPath' -and $plan.token.secretName -ceq 'backend-token-g7' -and
                $plan.token.path -ceq 'backend.token' -and $plan.token.volume -ceq 'vlite-token' -and $plan.token.mountPath -ceq '/run/vlite-token' -and
                @($plan.entries | Where-Object { $_.secretName -clike 'backend-token*' }).Count -eq 0) "$role plan does not bind exactly its startup token."
            $roleSecrets[$plan.token.secretName] = $fixture.Secrets[$plan.token.secretName]
        }
        $roleConfig = $config.Clone()
        if ($role -eq 'Writer') { $roleConfig.ArchiveTarget = ($fixture.Secrets['writer-archive-target-g7'] | ConvertFrom-Json -AsHashtable) }
        $template = New-VLiteHaAppTemplate -Config $roleConfig -EnvironmentId $environmentId -Secrets $roleSecrets -Revision 'g7-test' -Role $role
        $volume = @($template.properties.template.volumes | Where-Object { $_.name -eq 'vlite-config' })[0]
        $templatePairs = @($volume.secrets | ForEach-Object { "$($_.secretRef)=$($_.path)" } | Sort-Object -CaseSensitive) -join ','
        $planPairs = @($plan.entries | ForEach-Object { "$($_.secretName)=$($_.path)" } | Sort-Object -CaseSensitive) -join ','
        Assert ($templatePairs -ceq $planPairs) "$role plan projections differ from template: $planPairs vs $templatePairs"
        if ($role -ne 'Gateway') {
            $tokenVolume = @($template.properties.template.volumes | Where-Object { $_.name -ceq $plan.token.volume })
            $tokenMount = @($template.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -ceq $plan.token.volume })
            Assert ($tokenVolume.Count -eq 1 -and @($tokenVolume[0].secrets).Count -eq 1 -and $tokenVolume[0].secrets[0].secretRef -ceq $plan.token.secretName -and
                $tokenVolume[0].secrets[0].path -ceq $plan.token.path -and $tokenMount.Count -eq 1 -and $tokenMount[0].mountPath -ceq $plan.token.mountPath) "$role plan's token binding differs from the template's."
        }
        Assert ($plan.planSha256 -match '^[0-9a-f]{64}$') "$role plan digest missing."
        Assert ((Get-VLiteHaSecretMaterializationPlanDigest $plan) -ceq $plan.planSha256) "$role plan digest is not reproducible."
        $json = ConvertTo-VLiteHaSecretMaterializationJson $plan
        foreach ($entry in $plan.entries) {
            Assert (-not $json.Contains($fixture.Secrets[$entry.source])) "$role plan leaks the value of $($entry.secretName)."
        }
        Assert (-not $json.Contains($seed)) "$role plan leaks the gateway seed."
        Assert (-not $json.Contains($fixture.Secrets['backend-token-g7'])) "$role plan leaks the backend token."
    }
    Assert (-not (@($plans.Writer.entries + $plans.Reader.entries) | Where-Object { $_.source -like 'gw-seed-*' })) 'Backends must never receive the gateway seed.'
    Assert ((@($plans.Writer.entries | Where-Object secretName -eq 'control-target-g7')[0].source) -ceq 'writer-control-target-g7') 'Writer control target must use the writer identity projection.'
    Assert ((@($plans.Gateway.entries | Where-Object secretName -eq 'control-target-g7')[0].source) -ceq 'control-target-g7') 'Gateway control target must use the gateway projection.'

    # --- Worker job and unknown roles are refused; seed material never reaches the worker.
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Worker' } 'worker_seed_material_prohibited'
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Admin' } 'secret_materialization_role_refused'

    # --- Writer archive target is verified against the store-bound tenant+generation binding.
    $writerPlan = $plans.Writer
    $responseText = [IO.File]::ReadAllText((Join-Path $archive.Dir 'response.json'))
    $recorded = $writerPlan.binding.archive
    Assert ($recorded.deploymentId -ceq 'test-ha' -and $recorded.tenantId -ceq ('a' * 32) -and $recorded.operationId -ceq ('b' * 32) -and
        $recorded.requestDigest -ceq ('c' * 64) -and $recorded.generation -eq 1 -and
        $recorded.bindingSha256 -ceq (Get-Sha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($responseText)))) 'Writer plan must record the store binding.'
    Assert ($writerPlan.binding.archiveAuthority.deploymentId -ceq 'test-ha' -and -not $writerPlan.binding.archiveAuthority.Contains('operationId') -and
        $null -eq $writerPlan.binding.archiveAuthority.sharedKeyFile) 'Writer plan must bind the authority locator to its own deployment.'
    $expectedCall = "tenant-deployment archive-target --deployment test-ha --target-file /run/vlite/control-target.json --object control.json --admin-dir $($archive.Authority.AdminDir)"
    Assert (@(Get-TestArchiveCalls $archive)[0] -ceq $expectedCall) "Store read argv differs: $(@(Get-TestArchiveCalls $archive)[0])"
    Assert (-not $plans.Gateway.binding.Contains('archive') -and $plans.Reader.binding.archive.bindingSha256 -ceq $recorded.bindingSha256) 'Both backends must bind the same archive; the gateway binds none.'
    $shared = @{} + $archive.Authority; $shared.SharedKeyFile = '/run/vlite/shared-key'
    $sharedState = $state.Clone()
    $sharedState.archiveAuthority = ConvertTo-VLiteHaArchiveAuthority $shared 'test-ha'
    New-VLiteHaSecretMaterializationPlan -State $sharedState -Role 'Writer' -ArchiveAuthority $shared | Out-Null
    Assert (@(Get-TestArchiveCalls $archive)[-1] -ceq "$expectedCall --shared-key-file /run/vlite/shared-key") 'Shared-key flag must be forwarded.'

    # Missing provenance or an unusable authority fails closed before any plan exists.
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' } 'secret_materialization_archive_unverified'
    foreach ($edit in @(
        @{ OperationId = ('b' * 32) }, @{ TenantId = ('a' * 32) }, @{ DeploymentId = 'test-ha' },
        @{ TargetFile = '' }, @{ Extra = 'x' }
    )) {
        $bad = @{} + $archive.Authority; foreach ($k in $edit.Keys) { $bad[$k] = $edit[$k] }
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' -ArchiveAuthority $bad } 'secret_materialization_archive_unverified'
    }
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Gateway' -ArchiveAuthority $archive.Authority } 'secret_materialization_role_refused'
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Reader' } 'secret_materialization_archive_unverified'
    $foreign = New-TestArchiveAuthority $tempRoot
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role Reader -ArchiveAuthority $foreign.Authority } 'secret_materialization_archive_drift'
    Assert (@(Get-TestArchiveCalls $foreign).Count -eq 0) 'No mismatched executable may be invoked.'
    foreach ($source in @('reader-control-target-g7', 'reader-archive-target-g7')) {
        $wrong = $state.Clone(); $wrong.material = $state.material.Clone()
        $s = $wrong.material[$source] | ConvertFrom-Json -AsHashtable
        $s.client_id = 'other-reader'
        $wrong.material[$source] = $s | ConvertTo-Json -Compress
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $wrong -Role Reader @writerArgs } 'secret_materialization_archive_identity_mismatch'
    }
    $wrong = $state.Clone(); $wrong.material = $state.material.Clone()
    $wrong.material['reader-control-target-g7'] = $wrong.material['reader-archive-target-g7']
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $wrong -Role Reader @writerArgs } 'secret_materialization_archive_projection_mismatch'
    $wrong = $state.Clone(); $wrong.Remove('readerClientId')
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $wrong -Role Reader @writerArgs } 'secret_materialization_archive_identity_mismatch'
    # The deployment is the private state's own, never a caller's: an invalid one refuses.
    foreach ($id in @('', '-x', 'x.', 'a/b', ('a' * 65))) {
        $other = @{} + $state; $other.deploymentId = $id
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $other -Role 'Writer' @writerArgs } 'secret_materialization_archive_unverified'
    }
    Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value 'fail'
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs } 'secret_materialization_archive_unverified'
    Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value 'ok'

    # A foreign deployment or operation, malformed or widened response is refused.
    function Set-ArchiveEdit([scriptblock]$Edit) {
        $binding = [ordered]@{} + $archive.Binding
        $binding.writer_identities = @($archive.Binding.writer_identities | ForEach-Object { [ordered]@{} + $_ })
        $binding.control_projection = [ordered]@{} + $archive.Binding.control_projection
        & $Edit $binding
        Set-TestArchiveResponse $archive $binding
    }
    foreach ($edit in @(
        { param($b) $b.deployment_id = 'other-ha' }, { param($b) $b.Remove('deployment_id') },
        { param($b) $b.operation_id = 'D' * 32 }, { param($b) $b.tenant_id = 'T' * 32 },
        { param($b) $b.request_digest = 'c' * 63 }, { param($b) $b.generation = '1' },
        { param($b) $b.writer_identities = @() }, { param($b) $b.endpoint = 'https://example.invalid' },
        { param($b) $b.Remove('prefix') },
        # The record's control projection is exact: present (null when unbound), exactly its four
        # keys, a valid location, and never one of the archive's containers.
        { param($b) $b.Remove('control_projection') }, { param($b) $b.control_projection = 'test-reader-control' },
        { param($b) $b.control_projection.endpoint = 'https://example.invalid' },
        { param($b) $b.control_projection.Remove('coordination_container') },
        { param($b) $b.control_projection.Remove('prefix') }, { param($b) $b.control_projection.container = '' },
        { param($b) $b.control_projection.coordination_container = '' },
        { param($b) $b.control_projection.container = 'test-data' },
        { param($b) $b.control_projection.coordination_container = 'test-coordination' }
    )) {
        Set-ArchiveEdit $edit
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs } 'secret_materialization_archive_unverified'
    }
    Set-ArchiveEdit { param($b) $b.writer_key = @{ reference = 'test-key-reference' } }
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role Writer @writerArgs } 'secret_materialization_encrypted_projection_unproven'
    # A writer does not consume the control projection: a create that bound none still resolves for writers,
    # and an unbound coordination container is explicit null.
    Set-ArchiveEdit { param($b) $b.control_projection = $null }
    $other = $state.Clone(); $other.archiveBinding = (Get-VLiteHaStoreArchiveBinding $locator).record
    New-VLiteHaSecretMaterializationPlan -State $other -Role 'Writer' @writerArgs | Out-Null
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $other -Role Reader @writerArgs } 'secret_materialization_archive_projection_unbound'
    Set-ArchiveEdit { param($b) $b.control_projection.coordination_container = $null }
    $other.archiveBinding = (Get-VLiteHaStoreArchiveBinding $locator).record
    New-VLiteHaSecretMaterializationPlan -State $other -Role 'Writer' @writerArgs | Out-Null
    Set-Content -LiteralPath (Join-Path $archive.Dir 'response.json') -Value 'not json'
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs } 'secret_materialization_archive_unverified'

    # The writer secret must name exactly the bound target and a bound writer identity.
    foreach ($key in @('account', 'container', 'coordination_container', 'prefix')) {
        Set-ArchiveEdit ([scriptblock]::Create("param(`$b) `$b.$key = 'other'"))
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs } 'secret_materialization_archive_mismatch'
    }
    Set-ArchiveEdit { param($b) $b.writer_identities[0].client_id = 'other-writer-client' }
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs } 'secret_materialization_archive_identity_mismatch'
    Set-ArchiveEdit { param($b) $b.writer_identities = @($b.writer_identities[0], [ordered]@{ client_id = 'second-writer'; resource_id = 'r' }) }
    $other.archiveBinding = (Get-VLiteHaStoreArchiveBinding $locator).record
    New-VLiteHaSecretMaterializationPlan -State $other -Role 'Writer' @writerArgs | Out-Null
    Set-TestArchiveResponse $archive $archive.Binding
    foreach ($edit in @(
        { param($t) $t.endpoint = 'https://example.invalid' }, { param($t) $t.auth = 'shared_key' },
        { param($t) $t.Remove('coordination_container') }
    )) {
        $altered = @{} + $state; $altered.material = @{} + $state.material
        $target = $state.material['writer-archive-target-g7'] | ConvertFrom-Json -AsHashtable
        & $edit $target
        $altered.material['writer-archive-target-g7'] = $target | ConvertTo-Json -Compress
        Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $altered -Role 'Writer' @writerArgs } 'secret_materialization_archive_mismatch'
    }

    # Restart/re-read: every later consumer re-reads the store and refuses drift.
    $archiveState = New-FixtureState (Join-Path $tempRoot 'archive') $config 7 $seed
    $archiveRead = Read-VLiteHaGenerationState -StateDirectory $archiveState.Directory -DeploymentId 'test-ha' -Generation 7
    $boundPlan = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role 'Writer' @writerArgs
    $boundReader = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role Reader @writerArgs
    $before = @(Get-TestArchiveCalls $archive).Count
    foreach ($edit in @(
        { param($b) $b.tenant_id = 'e' * 32 }, { param($b) $b.generation = 2 }, { param($b) $b.operation_id = 'd' * 32 },
        { param($b) $b.request_digest = 'f' * 64 }, { param($b) $b.writer_identities[0].resource_id = 'rebound' }
    )) {
        Set-ArchiveEdit $edit
        Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundPlan } 'secret_materialization_archive_drift'
        Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundReader } 'secret_materialization_archive_drift'
    }
    Set-ArchiveEdit { param($b) $b.prefix = 'test/other/' }
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundPlan } 'secret_materialization_archive_mismatch'
    Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value 'fail'
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundPlan } 'secret_materialization_archive_unverified'
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundReader } 'secret_materialization_archive_unverified'
    Assert (-not (Test-Path -LiteralPath (Join-Path $archiveState.Directory 'materialization-g7-reader.json'))) 'No reader intent may be written after drift or store failure.'
    Set-Content -LiteralPath (Join-Path $archive.Dir 'mode.txt') -Value 'ok'
    Assert (-not (Test-Path -LiteralPath (Join-Path $archiveState.Directory 'materialization-g7-writer.json'))) 'A drifted archive binding must not journal an intent.'
    Set-TestArchiveResponse $archive $archive.Binding
    Assert ((Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $boundPlan).result -ceq 'Recorded') 'The unchanged binding must journal.'
    $resolved = Resolve-VLiteHaSecretMaterialization -StateDirectory $archiveState.Directory -Plan $boundPlan -LiveSecretObservation (New-TestSecretNameObservation $boundPlan @())
    Assert ($resolved.result -ceq 'NotApplied') 'The unchanged binding must resolve.'
    Assert (@(Get-TestArchiveCalls $archive).Count -gt $before + 6) 'Each consumer must re-read the store binding.'
    Set-ArchiveEdit { param($b) $b.generation = 2 }
    Assert-Throws { Resolve-VLiteHaSecretMaterialization -StateDirectory $archiveState.Directory -Plan $boundPlan -LiveSecretObservation (New-TestSecretNameObservation $boundPlan @()) } 'secret_materialization_archive_drift'
    Set-TestArchiveResponse $archive $archive.Binding
    $forgedArchive = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role 'Writer' @writerArgs
    $forgedArchive.binding.archive.tenantId = 'e' * 32
    $forgedArchive.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $forgedArchive
    Assert-Throws { Resolve-VLiteHaSecretMaterialization -StateDirectory $archiveState.Directory -Plan $forgedArchive -LiveSecretObservation (New-TestSecretNameObservation $forgedArchive @()) } 'secret_materialization_archive_drift'
    $stripped = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role 'Writer' @writerArgs
    $stripped.binding.Remove('archive'); $stripped.binding.Remove('archiveAuthority')
    $stripped.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $stripped
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $stripped } 'secret_materialization_plan_invalid'
    $smuggled = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Gateway'
    $smuggled.binding.archive = $boundPlan.binding.archive
    $smuggled.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $smuggled
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $smuggled } 'secret_materialization_plan_invalid'
    # W-AUTH: every backend plan, and no gateway plan, binds exactly its startup token; any other binding refuses, and
    # the digest covers the binding.
    foreach ($edit in @(
        { param($p) $p.Remove('token') },
        { param($p) $p.token.mountPath = '/run/vlite' },
        { param($p) $p.token.mountPath = '/run/vlite/token' },
        { param($p) $p.token.volume = 'vlite-config' },
        { param($p) $p.token.path = 'trust.json' },
        { param($p) $p.token.secretName = 'backend-token-g6' },
        { param($p) $p.token.sha256 = 'f' * 64 },
        { param($p) $p.token.Remove('volume') },
        { param($p) $p.token = 'backend-token-g7' }
    )) {
        $tamperedToken = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role 'Writer' @writerArgs
        & $edit $tamperedToken
        $tamperedToken.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $tamperedToken
        Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $tamperedToken } 'secret_materialization_plan_invalid: every backend plan, and no gateway plan, binds its startup token'
    }
    $tokenGateway = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Gateway'
    $tokenGateway.token = $boundPlan.token
    $tokenGateway.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $tokenGateway
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $tokenGateway } 'secret_materialization_plan_invalid: every backend plan, and no gateway plan, binds its startup token'
    $alteredToken = New-VLiteHaSecretMaterializationPlan -State $archiveRead -Role 'Writer' @writerArgs
    $alteredToken.token.mountPath = '/run/vlite'
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $archiveState.Directory -Plan $alteredToken } 'secret_materialization_plan_digest_mismatch'

    # --- Missing/invalid source material fails closed.
    $broken = @{} + $state; $broken.material = @{} + $state.material; $broken.material.Remove('reader-config-g7')
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $broken -Role 'Reader' } 'secret_materialization_source_missing'
    $broken = @{} + $state; $broken.material = @{} + $state.material; $broken.material['verify-g7'] = ' '
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $broken -Role 'Gateway' } 'secret_materialization_source_missing'
    $badDir = Join-Path $tempRoot 'bad'
    $bad = New-FixtureState $badDir $config 7 $seed
    Remove-Item -LiteralPath (Join-Path $bad.Directory 'generation-g7.json')
    $tampered = @{} + $bad.Secrets; $tampered['Bad-Key-g7'] = 'x'
    Write-VLiteHaPrivateJson (Join-Path $bad.Directory 'generation-g7.json') $tampered
    Assert-Throws { Read-VLiteHaGenerationState -StateDirectory $bad.Directory -DeploymentId 'test-ha' -Generation 7 } 'secret_materialization_state_invalid'
    $oversized = @{} + $state; $oversized.material = @{} + $state.material; $oversized.material['gw-seed-g7'] = 'x' * 1025
    Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $oversized -Role 'Gateway' } 'secret_materialization_value_bound'
    # W-AUTH: a backend plan needs the generation's startup token in private state, by shape only; the gateway's needs none.
    foreach ($badToken in @($null, ('A' * 64), ('a' * 63), ('a' * 65), (('a' * 64) + "`n"), ('g' * 64), 7)) {
        foreach ($role in @('Writer', 'Reader')) {
            $broken = @{} + $state; $broken.material = @{} + $state.material
            if ($null -eq $badToken) { $broken.material.Remove('backend-token-g7') } else { $broken.material['backend-token-g7'] = $badToken }
            Assert-Throws { New-VLiteHaSecretMaterializationPlan -State $broken -Role $role @writerArgs } 'secret_materialization_source_missing: private generation state lacks backend-token-g7'
        }
    }
    $broken = @{} + $state; $broken.material = @{} + $state.material; $broken.material.Remove('backend-token-g7')
    Assert (-not (New-VLiteHaSecretMaterializationPlan -State $broken -Role 'Gateway').Contains('token')) 'The gateway plan depends on the backend token.'
    # The generator: 32 CSPRNG bytes as 64 lowercase hex, a fresh value each draw.
    $draws = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($draw in 1..4) {
        $drawn = New-VLiteHaBackendToken
        Assert ($drawn -is [string] -and $drawn -cmatch '\A[0-9a-f]{64}\z' -and $draws.Add($drawn)) 'New-VLiteHaBackendToken did not draw a fresh 64-hex value.'
    }
    $generatorText = (Get-Command New-VLiteHaBackendToken).Definition
    Assert ($generatorText.Contains('[Security.Cryptography.RandomNumberGenerator]::GetBytes(32)') -and
        $generatorText -cnotmatch '(?i)Get-Random|System\.Random|\[Random\]|NewGuid|Get-Date|Ticks') 'New-VLiteHaBackendToken is not the platform CSPRNG over 32 bytes.'

    # --- Create-only intent journal: replay identical, refuse conflicts, never overwrite.
    $gw = $plans.Gateway
    $intent = Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $gw
    Assert ($intent.result -ceq 'Recorded') 'First intent must be recorded.'
    $intentPath = Join-Path $dir 'materialization-g7-gateway.json'
    $intentBytes = [IO.File]::ReadAllBytes($intentPath)
    Assert (-not ([Text.Encoding]::UTF8.GetString($intentBytes).Contains($seed))) 'Intent leaks the seed.'
    $replay = Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $gw
    Assert ($replay.result -ceq 'Replayed') 'Identical intent must replay.'
    Assert ((Get-Sha256Hex ([IO.File]::ReadAllBytes($intentPath))) -ceq (Get-Sha256Hex $intentBytes)) 'Replay must not rewrite the intent.'
    $other = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Gateway'
    $other.binding.appName = 'other-gateway'
    $other.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $other
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $other } 'secret_materialization_binding_mismatch'
    $forged = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Gateway'
    $forged.entries[0].sha256 = 'f' * 64
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $forged } 'secret_materialization_plan_digest_mismatch'
    $drifted = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Reader' @writerArgs
    $drifted.binding.generationSha256 = '0' * 64
    $drifted.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $drifted
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $drifted } 'secret_materialization_state_drift'
    Assert (-not (Test-Path -LiteralPath (Join-Path $dir 'materialization-g7-reader.json'))) 'Drifted plan must not journal an intent.'
    $forgedBinding = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Reader' @writerArgs
    $forgedBinding.binding.appName = 'other-reader'
    $forgedBinding.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $forgedBinding
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $forgedBinding } 'secret_materialization_binding_mismatch'
    Assert (-not (Test-Path -LiteralPath (Join-Path $dir 'materialization-g7-reader.json'))) 'A rebound app must not journal an intent.'
    $forgedEnvironment = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Reader' @writerArgs
    $forgedEnvironment.binding.environmentId = "$environmentId/other"
    $forgedEnvironment.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $forgedEnvironment
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $forgedEnvironment } 'secret_materialization_binding_mismatch'
    Assert (-not (Test-Path -LiteralPath (Join-Path $dir 'materialization-g7-reader.json'))) 'A rebound environment must not journal an intent.'
    $forgedContent = New-VLiteHaSecretMaterializationPlan -State $state -Role 'Writer' @writerArgs
    $forgedContent.entries[0].sha256 = 'f' * 64
    $forgedContent.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $forgedContent
    Assert-Throws { Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $forgedContent } 'secret_materialization_state_drift'
    Assert (-not (Test-Path -LiteralPath (Join-Path $dir 'materialization-g7-writer.json'))) 'A forged content digest must not journal an intent.'

    # --- Unknown-outcome classification observes names only and never returns Verified.
    $writer = $plans.Writer
    Assert-Throws { Resolve-VLiteHaSecretMaterialization -StateDirectory $dir -Plan $writer -LiveSecretObservation (New-TestSecretNameObservation $writer @()) } 'intent_unrecorded'
    Write-VLiteHaSecretMaterializationIntent -StateDirectory $dir -Plan $writer | Out-Null
    $writerNames = @(Get-VLiteHaPlannedSecretNames $writer)
    $entryNames = @($writer.entries | ForEach-Object { $_.secretName })
    Assert ($writerNames -ccontains 'backend-token-g7' -and $entryNames -cnotcontains 'backend-token-g7') 'The writer''s planned names do not include its startup token outside the entries.'
    $cases = @(
        @{ Names = $null; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @('verify-g7', $null); Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @(); WrongApp = $true; Result = 'Unknown'; Reason = 'materialization_observation_binding_mismatch' }
        @{ Names = @(); Complete = $false; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @(); StatusCode = '200'; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @(); ContainsValue = $true; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @(); Result = 'NotApplied'; Action = 'ApplySamePlan' }
        @{ Names = @('verify-g6', 'backend-trust-g6'); Result = 'NotApplied'; Action = 'ApplySamePlan'; Retained = 'backend-trust-g6,verify-g6' }
        @{ Names = @('verify-g7'); Result = 'Indeterminate'; Reason = 'partial_generation_requires_new_generation' }
        # W-AUTH: the startup token is a planned name: without it the generation is partial, and it alone is too.
        @{ Names = $entryNames; Result = 'Indeterminate'; Reason = 'partial_generation_requires_new_generation' }
        @{ Names = @('backend-token-g7'); Result = 'Indeterminate'; Reason = 'partial_generation_requires_new_generation' }
        @{ Names = $writerNames; Result = 'NamesPresent'; Reason = 'runtime_projection_collection_unproven' }
        @{ Names = $writerNames + @('gw-seed-g7'); Result = 'Conflict'; Reason = 'unplanned_secret_in_generation' }
        @{ Names = $writerNames + @('admin-token'); Result = 'Conflict'; Reason = 'unplanned_secret_in_generation' }
        @{ Names = @('VERIFY-g7'); Result = 'Conflict'; Reason = 'unplanned_secret_in_generation' }
        @{ Names = @('verify-g8'); Result = 'Conflict'; Reason = 'future_generation_present' }
        @{ Names = @(); StatusCode = 404; Result = 'Absent'; Reason = 'app_absent'; Action = 'CreateSamePlan' }
        @{ Names = @('verify-g7'); StatusCode = 404; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
        @{ Names = @(); StatusCode = 404; Complete = $false; Result = 'Unknown'; Reason = 'materialization_observation_unavailable' }
    )
    foreach ($case in $cases) {
        $observation = if ($null -eq $case.Names) { $null } else { New-TestSecretNameObservation $writer $case.Names }
        if ($case.WrongApp) { $observation.appName = 'other-writer' }
        if ($case.ContainsKey('Complete')) { $observation.complete = $case.Complete }
        if ($case.ContainsKey('StatusCode')) { $observation.statusCode = $case.StatusCode }
        if ($case.ContainsKey('ContainsValue') -and $case['ContainsValue']) {
            $observation['secretValue'] = 'must-not-be-read-or-carried'
        }
        $outcome = Resolve-VLiteHaSecretMaterialization -StateDirectory $dir -Plan $writer -LiveSecretObservation $observation
        $label = "case $($case.Names -join '|')"
        Assert ($outcome.result -ceq $case.Result) "$label expected $($case.Result), received $($outcome.result)."
        if ($case.Reason) { Assert ($outcome.reason -ceq $case.Reason) "$label reason $($outcome.reason)." }
        if ($case.Action) { Assert ($outcome.action -ceq $case.Action) "$label action $($outcome.action)." }
        if ($case.Retained) { Assert ((@($outcome.retainedOtherGenerations) -join ',') -ceq $case.Retained) "$label retained set differs." }
        Assert ($outcome.result -notin @('Verified', 'Qualified', 'Applied')) "$label returned a success-shaped result."
        Assert ($outcome.planSha256 -ceq $writer.planSha256) "$label must bind the plan digest."
        if ($outcome.result -notin @('NotApplied', 'Absent')) { Assert ($outcome.action -ceq 'Stop') "$label must stop." }
    }
    Assert-Throws { Resolve-VLiteHaSecretMaterialization -StateDirectory $dir -Plan $other -LiveSecretObservation (New-TestSecretNameObservation $other @()) } 'secret_materialization_binding_mismatch'
    $absentWriter = New-TestSecretNameObservation $writer @(); $absentWriter.statusCode = 404
    $absentOutcome = Resolve-VLiteHaSecretMaterialization -StateDirectory $dir -Plan $writer -LiveSecretObservation $absentWriter
    Assert ((@($absentOutcome.missingSecretNames) -join ',') -ceq 'archive-policy-g7,archive-target-g7,backend-token-g7,backend-trust-g7,control-target-g7,verify-g7') "An absent writer's missing names are not its plan's, startup token included: $(@($absentOutcome.missingSecretNames) -join ',')"

    # --- Rotation: explicit immutable successor generations only; old names retained.
    $next = New-FixtureState (Join-Path $tempRoot 'next') $config 8 ('seed-' + [Guid]::NewGuid().ToString('N') + [Guid]::NewGuid().ToString('N'))
    $state8 = Read-VLiteHaGenerationState -StateDirectory $next.Directory -DeploymentId 'test-ha' -Generation 8
    $gw8 = New-VLiteHaSecretMaterializationPlan -State $state8 -Role 'Gateway'
    $succession = Test-VLiteHaGenerationSuccession -Previous $gw -Next $gw8
    Assert ($succession.result -ceq 'SuccessionPlanned') 'Successor generation must be accepted for planning.'
    Assert ((@($succession.retainedSecretNames) -join ',') -ceq 'control-target-g7,gateway-config-g7,gw-seed-g7,verify-g7') 'Old generation names must be retained.'
    Assert ($succession.retirement -ceq 'manual_runbook_required') 'Retirement must remain manual.'
    Assert-Throws { Test-VLiteHaGenerationSuccession -Previous $gw8 -Next $gw } 'generation_not_increasing'
    Assert-Throws { Test-VLiteHaGenerationSuccession -Previous $gw -Next $gw } 'generation_not_increasing'
    Assert-Throws { Test-VLiteHaGenerationSuccession -Previous $gw -Next (New-VLiteHaSecretMaterializationPlan -State $state8 -Role 'Writer' @writerArgs) } 'succession_binding_mismatch'
    $tamperedNext = New-VLiteHaSecretMaterializationPlan -State $state8 -Role 'Gateway'
    $tamperedNext.binding.generation = 9
    Assert-Throws { Test-VLiteHaGenerationSuccession -Previous $gw -Next $tamperedNext } 'secret_materialization_plan_digest_mismatch'
    # W-AUTH: a backend succession retains and introduces the startup token by name, like every other secret.
    $writerSuccession = Test-VLiteHaGenerationSuccession -Previous $boundPlan -Next (New-VLiteHaSecretMaterializationPlan -State $state8 -Role 'Writer' @writerArgs)
    Assert (@($writerSuccession.retainedSecretNames) -ccontains 'backend-token-g7' -and @($writerSuccession.introducedSecretNames) -ccontains 'backend-token-g8') 'A backend succession does not retain and introduce the startup tokens by name.'

    # --- Generation-bound application: lazy body for an observed-absent app, then refused; fail closed otherwise.
    $apply = New-FixtureState (Join-Path $tempRoot 'apply') $config 7 $seed
    $applyState = Read-VLiteHaGenerationState -StateDirectory $apply.Directory -DeploymentId 'test-ha' -Generation 7
    $applyPlan = New-VLiteHaSecretMaterializationPlan -State $applyState -Role 'Gateway'
    function New-ApplyBody {
        $roleSecrets = @{}
        foreach ($entry in $applyPlan.entries) { $roleSecrets[$entry.secretName] = $apply.Secrets[$entry.source] }
        $body = New-VLiteHaAppTemplate -Config $config -EnvironmentId $environmentId -Secrets $roleSecrets -Revision 'g7-apply' -Role 'Gateway'
        $body
    }
    $absent = New-TestSecretNameObservation $applyPlan @(); $absent.statusCode = 404
    $applyArgs = @{
        StateDirectory = $apply.Directory; Plan = $applyPlan; SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'
    }
    $allValues = @($apply.Secrets.Values) + @($seed)
    function Assert-NoValues($Value, [string]$Label) {
        $json = $Value | ConvertTo-Json -Depth 10 -Compress
        foreach ($secret in $allValues) { Assert (-not $json.Contains($secret)) "$Label leaks a secret value." }
    }

    # The secret-bearing body is built lazily, only after a validated Absent observation.
    $script:bodyFactoryCalls = 0
    $countingFactory = { $script:bodyFactoryCalls++; New-ApplyBody }
    function Assert-FactoryNotInvoked([string]$Label) {
        Assert ($script:bodyFactoryCalls -eq 0) "$Label must not invoke the secret-bearing body factory."
    }

    # No effect before the exact intent is journaled.
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $countingFactory -Observation $absent } 'intent_unrecorded'
    Assert-FactoryNotInvoked 'An unjournaled intent'
    Write-VLiteHaSecretMaterializationIntent -StateDirectory $apply.Directory -Plan $applyPlan | Out-Null

    # Body/target binding refusals happen before any actuation.
    $bodyCases = @(
        @{ Label = 'extra secret'; Edit = { param($b) $b.properties.configuration.secrets += @{ name = 'admin-token'; value = 'x' } } }
        @{ Label = 'missing secret'; Edit = { param($b) $b.properties.configuration.secrets = @($b.properties.configuration.secrets | Select-Object -Skip 1) } }
        @{ Label = 'changed value'; Edit = { param($b) $b.properties.configuration.secrets[0].value = 'tampered' } }
        @{ Label = 'key vault reference'; Edit = { param($b) $b.properties.configuration.secrets[0].keyVaultUrl = 'https://example.invalid/s' } }
        @{ Label = 'other generation'; Edit = { param($b) $b.properties.configuration.secrets[0].name = 'verify-g6' } }
        @{ Label = 'secret order'; Edit = { param($b) $s = $b.properties.configuration.secrets; $b.properties.configuration.secrets = @($s[1], $s[0]) + @($s | Select-Object -Skip 2) } }
        @{ Label = 'role tag'; Edit = { param($b) $b.tags.vliteHaRole = 'writer' } }
        @{ Label = 'deployment tag'; Edit = { param($b) $b.tags.vliteHaDeployment = 'other-ha' } }
        @{ Label = 'production tag'; Edit = { param($b) $b.tags.vliteHaProduction = 'true' } }
        @{ Label = 'storage tag'; Edit = { param($b) $b.tags.vliteHaStorage = 'qualified' } }
        @{ Label = 'qualification tag'; Edit = { param($b) $b.tags.vliteHaQualification = 'nonproduction-unqualified-writer-storage' } }
        @{ Label = 'environment'; Edit = { param($b) $b.properties.managedEnvironmentId = "$environmentId-other" } }
        @{ Label = 'workload profile'; Edit = { param($b) $b.properties.workloadProfileName = @{ name = 'x' } } }
        @{ Label = 'app name'; Edit = { param($b) $b.name = 'other-gateway' } }
        @{ Label = 'ingress external'; Edit = { param($b) $b.properties.configuration.ingress.external = $false } }
        @{ Label = 'ingress insecure'; Edit = { param($b) $b.properties.configuration.ingress.allowInsecure = $true } }
        @{ Label = 'ingress extra key'; Edit = { param($b) $b.properties.configuration.ingress.clientCertificateMode = 'accept' } }
        @{ Label = 'ingress port'; Edit = { param($b) $b.properties.configuration.ingress.targetPort = 9090 } }
        @{ Label = 'ingress traffic'; Edit = { param($b) $b.properties.configuration.ingress.traffic = @(@{ revisionName = 'old'; weight = 100 }) } }
        @{ Label = 'ingress port mapping'; Edit = { param($b) $b.properties.configuration.ingress.additionalPortMappings = @(@{ targetPort = 9000; external = $true }) } }
        @{ Label = 'projection path'; Edit = { param($b) $b.properties.template.volumes[0].secrets[0].path = 'other.json' } }
        @{ Label = 'projection order'; Edit = { param($b) $s = $b.properties.template.volumes[0].secrets; $b.properties.template.volumes[0].secrets = @($s[1], $s[0]) + @($s | Select-Object -Skip 2) } }
        @{ Label = 'projection extra key'; Edit = { param($b) $b.properties.template.volumes[0].secrets[0].mode = '0644' } }
        @{ Label = 'secret volume name'; Edit = { param($b) $b.properties.template.volumes[0].name = 'other-config' } }
        @{ Label = 'unplanned projection'; Edit = { param($b) $b.properties.template.volumes[0].secrets += @{ secretRef = 'admin-token'; path = 'admin' } } }
        @{ Label = 'second secret volume'; Edit = { param($b) $b.properties.template.volumes += @{ name = 'x'; storageType = 'Secret'; secrets = @() } } }
        @{ Label = 'env secretRef'; Edit = { param($b) $b.properties.template.containers[0].env = @(@{ name = 'T'; secretRef = 'admin-token' }) } }
        @{ Label = 'planned env secretRef'; Edit = { param($b) $b.properties.template.containers[0].env = @(@{ name = 'T'; secretRef = 'gw-seed-g7' }) } }
        @{ Label = 'extra env'; Edit = { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_AUTH_TOKEN'; value = 'x' } } }
        @{ Label = 'missing projection env'; Edit = { param($b) $b.properties.template.containers[0].env = @($b.properties.template.containers[0].env | Select-Object -SkipLast 1) } }
        @{ Label = 'no projection env'; Edit = { param($b) $b.properties.template.containers[0].env = @() } }
        @{ Label = 'projection env generation'; Edit = { param($b) $b.properties.template.containers[0].env[3].value = '6' } }
        @{ Label = 'projection env role'; Edit = { param($b) $b.properties.template.containers[0].env[2].value = 'writer' } }
        @{ Label = 'projection env app'; Edit = { param($b) $b.properties.template.containers[0].env[1].value = 'other-gateway' } }
        @{ Label = 'projection env deployment'; Edit = { param($b) $b.properties.template.containers[0].env[0].value = 'other-ha' } }
        @{ Label = 'projection env secretRef'; Edit = { param($b) $b.properties.template.containers[0].env[3] = @{ name = 'VLITE_HA_PROJECTION_GENERATION'; secretRef = 'gw-seed-g7' } } }
        @{ Label = 'projection env extra key'; Edit = { param($b) $b.properties.template.containers[0].env[0].secretRef = 'gw-seed-g7' } }
        @{ Label = 'projection env order'; Edit = { param($b) $e = $b.properties.template.containers[0].env; $b.properties.template.containers[0].env = @($e[1], $e[0], $e[2], $e[3]) } }
        @{ Label = 'registry secret ref'; Edit = { param($b) $b.properties.configuration.registries = @(@{ passwordSecretRef = 'admin-token' }) } }
        @{ Label = 'unplanned mount'; Edit = { param($b) $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-config'; mountPath = '/tmp/config' } } }
        @{ Label = 'mount extra key'; Edit = { param($b) $b.properties.template.containers[0].volumeMounts[0].subPath = 'signing-key' } }
        @{ Label = 'command'; Edit = { param($b) $b.properties.template.containers[0].command = @('/bin/sh', '-c') } }
        @{ Label = 'args'; Edit = { param($b) $b.properties.template.containers[0].args = @('gateway', '--config', '/tmp/gateway.json') } }
        @{ Label = 'extra arg'; Edit = { param($b) $b.properties.template.containers[0].args += '--insecure' } }
        @{ Label = 'image'; Edit = { param($b) $b.properties.template.containers[0].image = '' } }
        @{ Label = 'resources extra key'; Edit = { param($b) $b.properties.template.containers[0].resources.ephemeralStorage = '1Gi' } }
        @{ Label = 'probe exec'; Edit = { param($b) $b.properties.template.containers[0].probes[0].exec = @{ command = @('cat', '/run/vlite/signing-key') } } }
        @{ Label = 'probe header'; Edit = { param($b) $b.properties.template.containers[0].probes[1].httpGet.httpHeaders = @(@{ name = 'x'; value = 'y' }) } }
        @{ Label = 'probe path'; Edit = { param($b) $b.properties.template.containers[0].probes[2].httpGet.path = '/run/vlite/signing-key' } }
        @{ Label = 'missing probe'; Edit = { param($b) $b.properties.template.containers[0].probes = @($b.properties.template.containers[0].probes | Select-Object -Skip 1) } }
        @{ Label = 'scale secret rule'; Edit = { param($b) $b.properties.template.scale.rules = @(@{ name = 'q'; custom = @{ type = 'azure-queue'; auth = @(@{ secretRef = 'gw-seed-g7'; triggerParameter = 'connection' }) } }) } }
        @{ Label = 'scale extra key'; Edit = { param($b) $b.properties.template.scale.cooldownPeriod = 1 } }
        @{ Label = 'scale bounds'; Edit = { param($b) $b.properties.template.scale.minReplicas = -1 } }
        @{ Label = 'revision suffix'; Edit = { param($b) $b.properties.template.revisionSuffix = 'Bad--Suffix' } }
        @{ Label = 'grace period'; Edit = { param($b) $b.properties.template.terminationGracePeriodSeconds = 'x' } }
        @{ Label = 'init container'; Edit = { param($b) $b.properties.template.initContainers = @(@{ name = 'i'; image = 'x' }) } }
        # W-AUTH: the gateway gets no startup token.
        @{ Label = 'gateway token'; Edit = { param($b) $b.properties.configuration.secrets += @{ name = 'backend-token-g7'; value = ('a' * 64) }; $b.properties.template.volumes += @{ name = 'vlite-token'; storageType = 'Secret'; secrets = @(@{ secretRef = 'backend-token-g7'; path = 'backend.token' }) }; $b.properties.template.containers[0].volumeMounts += @{ volumeName = 'vlite-token'; mountPath = '/run/vlite-token' } } }
    )
    foreach ($case in $bodyCases) {
        $body = New-ApplyBody
        & $case.Edit $body
        $factory = { $body }.GetNewClosure()
        Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $factory -Observation $absent } 'secret_application_body_mismatch'
    }
    # The factory must yield exactly one body; failures withhold the factory's message.
    $twoBodies = { New-ApplyBody; New-ApplyBody }
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $twoBodies -Observation $absent } 'secret_application_body_mismatch'
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory { } -Observation $absent } 'secret_application_body_mismatch'
    $leakySecret = $apply.Secrets.Values | Select-Object -First 1
    $failingFactory = { throw "factory failed with $leakySecret" }.GetNewClosure()
    try {
        Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $failingFactory -Observation $absent | Out-Null
        throw 'A failing body factory must refuse.'
    } catch {
        Assert ("$_" -match 'secret_application_body_unavailable') "A failing body factory must refuse with body_unavailable; received $_"
        Assert (-not "$_".Contains($leakySecret)) 'A failing body factory must not leak its message.'
    }
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -Body (New-ApplyBody) -Observation $absent } 'Body'
    # Non-terminating factory errors under the default preference must not escape or reach a valid body.
    $writeErrorSecret = 'write-error-secret-' + [Guid]::NewGuid().ToString('N')
    $validBody = New-ApplyBody
    $writeErrorFactories = @(
        { Write-Error "factory failed with $writeErrorSecret"; $validBody }.GetNewClosure()
        { $ErrorActionPreference = 'Continue'; Write-Error "factory failed with $writeErrorSecret"; $validBody }.GetNewClosure()
    )
    foreach ($writeErrorFactory in $writeErrorFactories) {
        $captured = & {
            $ErrorActionPreference = 'Continue'
            try {
                Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $writeErrorFactory -Observation $absent *>&1 |
                    ForEach-Object { "STREAM: $_" }
            } catch {
                "CAUGHT: $($_.Exception.Message)"
            }
        }
        $text = @($captured) -join "`n"
        Assert ($text -match '^CAUGHT: secret_application_body_unavailable') "A Write-Error body factory must fail closed with body_unavailable; received $text"
        Assert (-not $text.Contains($writeErrorSecret)) 'A Write-Error body factory must not expose its message in output or error streams.'
    }

    $wrongTarget = @{} + $applyArgs; $wrongTarget.ResourceGroup = 'other-rg'
    Assert-Throws { Invoke-VLiteHaSecretApplication @wrongTarget -BodyFactory $countingFactory -Observation $absent } 'secret_application_target_mismatch'
    $wrongTarget = @{} + $applyArgs; $wrongTarget.SubscriptionId = 'other/sub'
    Assert-Throws { Invoke-VLiteHaSecretApplication @wrongTarget -BodyFactory $countingFactory -Observation $absent } 'secret_application_target_mismatch'
    $rebound = New-VLiteHaSecretMaterializationPlan -State $applyState -Role 'Gateway'
    $rebound.binding.appName = 'other-gateway'; $rebound.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $rebound
    $reboundArgs = @{} + $applyArgs; $reboundArgs.Plan = $rebound
    Assert-Throws { Invoke-VLiteHaSecretApplication @reboundArgs -BodyFactory $countingFactory -Observation $absent } 'secret_materialization_binding_mismatch'
    Assert-FactoryNotInvoked 'A target or plan-binding refusal'

    # Existing app without the planned names: no proven no-read write primitive.
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $countingFactory -Observation (New-TestSecretNameObservation $applyPlan @()) } 'secret_write_primitive_unproven.*direct secret-set paths read values.*returns the secret list'
    Assert-Throws { Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $countingFactory -Observation (New-TestSecretNameObservation $applyPlan @('verify-g6')) } 'secret_write_primitive_unproven'
    Assert-FactoryNotInvoked 'An existing-app observation'

    # Every other observation stops with the resolver outcome, without building the body.
    $mismatchedAbsent = New-TestSecretNameObservation $applyPlan @(); $mismatchedAbsent.statusCode = 404
    $mismatchedAbsent.appName = 'other-gateway'
    $incompleteAbsent = New-TestSecretNameObservation $applyPlan @(); $incompleteAbsent.statusCode = 404
    $incompleteAbsent.complete = $false
    $namedAbsent = New-TestSecretNameObservation $applyPlan @('verify-g7'); $namedAbsent.statusCode = 404
    foreach ($stop in @(
        @{ Observation = $null; Result = 'Unknown' }
        @{ Observation = $mismatchedAbsent; Result = 'Unknown' }
        @{ Observation = $incompleteAbsent; Result = 'Unknown' }
        @{ Observation = $namedAbsent; Result = 'Unknown' }
        @{ Observation = (New-TestSecretNameObservation $applyPlan @($applyPlan.entries | ForEach-Object { $_.secretName })); Result = 'NamesPresent' }
        @{ Observation = (New-TestSecretNameObservation $applyPlan @('verify-g7')); Result = 'Indeterminate' }
        @{ Observation = (New-TestSecretNameObservation $applyPlan @('verify-g8')); Result = 'Conflict' }
    )) {
        $outcome = Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $countingFactory -Observation $stop.Observation
        Assert ($outcome.result -ceq $stop.Result -and $outcome.action -ceq 'Stop') "Observation $($stop.Result) must stop; received $($outcome.result)/$($outcome.action)."
        Assert-FactoryNotInvoked "Observation $($stop.Result)"
    }

    # ACA ignored If-None-Match in the live ARM probe, so absence never authorizes a PUT.
    $outcome = Invoke-VLiteHaSecretApplication @applyArgs -BodyFactory $countingFactory -Observation $absent
    Assert ($script:bodyFactoryCalls -eq 1) "An Absent observation must build the body exactly once; built $($script:bodyFactoryCalls)."
    Assert ($outcome.result -ceq 'Refused' -and $outcome.action -ceq 'Stop' -and $outcome.reason -ceq 'secret_write_primitive_unproven') "An absent app must be refused without a proven create-only operation; received $($outcome.result)/$($outcome.reason)."
    Assert ($outcome.planSha256 -ceq $applyPlan.planSha256) 'Outcome must bind the plan digest.'
    Assert-NoValues $outcome 'Refused outcome'

    foreach ($role in @('Writer', 'Reader')) {
        $roleArgs = $writerArgs
        $rolePlan = New-VLiteHaSecretMaterializationPlan -State $applyState -Role $role @roleArgs
        Write-VLiteHaSecretMaterializationIntent -StateDirectory $apply.Directory -Plan $rolePlan | Out-Null
        $roleSecrets = @{}
        foreach ($entry in $rolePlan.entries) { $roleSecrets[$entry.secretName] = $apply.Secrets[$entry.source] }
        $roleSecrets[$rolePlan.token.secretName] = $apply.Secrets[$rolePlan.token.secretName]
        $roleRevision = "g7-$($role.ToLower())-apply"
        $roleFactory = { New-VLiteHaAppTemplate -Config $config -EnvironmentId $environmentId -Secrets $roleSecrets -Revision $roleRevision -Role $role }.GetNewClosure()
        $roleObservation = New-TestSecretNameObservation $rolePlan @(); $roleObservation.statusCode = 404
        $roleArgs = @{
            StateDirectory = $apply.Directory; Plan = $rolePlan; SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'
            Observation = $roleObservation
        }
        $roleOutcome = Invoke-VLiteHaSecretApplication @roleArgs -BodyFactory $roleFactory
        Assert ($roleOutcome.result -ceq 'Refused' -and $roleOutcome.reason -ceq 'secret_write_primitive_unproven') "$role template must pass validation and fail closed at the write gate."
        # W-AUTH: the gate checks the startup token by its shape only, never a digest: another 64-hex value passes it.
        $otherTokenBody = & $roleFactory
        $tokenSecret = @($otherTokenBody.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })[0]
        $tokenSecret.value = 'f' * 64
        $otherTokenFactory = { $otherTokenBody }.GetNewClosure()
        $otherTokenOutcome = Invoke-VLiteHaSecretApplication @roleArgs -BodyFactory $otherTokenFactory
        Assert ($otherTokenOutcome.result -ceq 'Refused' -and $otherTokenOutcome.reason -ceq 'secret_write_primitive_unproven') "$role body gate checks the startup token by more than its shape."
        $roleCases = @(
            { param($b) $b.properties.template.scale.rules = @(@{ name = 'q'; custom = @{ type = 'azure-queue'; auth = @(@{ secretRef = 'verify-g7'; triggerParameter = 'connection' }) } }) }
            { param($b) $b.properties.configuration.ingress.external = $true }
            { param($b) $b.properties.template.containers[0].args[0] = '/data/other.vlite' }
            # W-AUTH: the startup token is the last secret, 64 lowercase hex, projected alone by vlite-token at
            # /run/vlite-token and read only by --token-file.
            { param($b) $t = @($b.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })[0]; $t.value = 'A' * 64 }
            { param($b) $t = @($b.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })[0]; $t.value = 'a' * 63 }
            { param($b) $t = @($b.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })[0]; $t.value = ('a' * 64) + "`n" }
            # The token secret under another name, while vlite-token still projects backend-token-g7.
            { param($b) $t = @($b.properties.configuration.secrets | Where-Object { $_.name -ceq 'backend-token-g7' })[0]; $t.name = 'backend-token-g8' }
            { param($b) $b.properties.configuration.secrets = @($b.properties.configuration.secrets | Where-Object { $_.name -cne 'backend-token-g7' }) }
            { param($b) $s = @($b.properties.configuration.secrets); $b.properties.configuration.secrets = @($s[-1]) + @($s | Select-Object -SkipLast 1) }
            { param($b) $b.properties.template.volumes = @($b.properties.template.volumes | Where-Object { $_.name -cne 'vlite-token' }); $v = $b.properties.template.volumes[0]; $v.secrets += @{ secretRef = 'backend-token-g7'; path = 'backend.token' }; $b.properties.template.containers[0].volumeMounts = @($b.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -cne 'vlite-token' }) }
            { param($b) $v = @($b.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-config' })[0]; $v.secrets += @{ secretRef = 'backend-token-g7'; path = 'backend.token' } }
            { param($b) $m = @($b.properties.template.containers[0].volumeMounts | Where-Object { $_.volumeName -ceq 'vlite-token' })[0]; $m.mountPath = '/run/vlite/token' }
            { param($b) $v = @($b.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-token' })[0]; $v.secrets += @{ secretRef = 'verify-g7'; path = 'public-keys.json' } }
            { param($b) $v = @($b.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-token' })[0]; $v.secrets[0].path = 'trust.json' }
            { param($b) $a = [Collections.Generic.List[object]]::new(@($b.properties.template.containers[0].args)); $a.RemoveRange($a.IndexOf('--token-file'), 2); $b.properties.template.containers[0].args = @($a) }
            { param($b) $b.properties.template.containers[0].env += @{ name = 'VLITE_AUTH_TOKEN'; secretRef = 'backend-token-g7' } }
        )
        if ($role -ceq 'Writer') {
            $roleCases += { param($b) $b.properties.template.scale.maxReplicas = 2 }
            $roleCases += { param($b) ($b.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-data' }).mountOptions = 'uid=0,gid=0,file_mode=0777,dir_mode=0777' }
            $roleCases += { param($b) $b.tags.vliteHaQualification = 'nonproduction-unqualified-writer-storage' }
        }
        foreach ($edit in $roleCases) {
            $roleBody = & $roleFactory
            & $edit $roleBody
            $tampered = { $roleBody }.GetNewClosure()
            Assert-Throws { Invoke-VLiteHaSecretApplication @roleArgs -BodyFactory $tampered } 'secret_application_body_mismatch'
        }
    }

    # --- Not wired: the production gate and deployment remain untouched.
    $applicationSource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'secret-application.ps1')
    Assert (-not ($applicationSource -match '(?m)^[^#]*\baz\b\s')) 'Secret application must not invoke Azure CLI.'
    $applicationCode = ($applicationSource -split '\r?\n' | Where-Object { $_ -notmatch '^\s*#' }) -join "`n"
    Assert (-not ($applicationCode -match 'listSecrets|Invoke-RestMethod|Invoke-WebRequest|HttpClient|get-access-token|If-None-Match')) 'Secret application must have no live transport or unproven write precondition.'
    Assert (-not (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')).Contains('secret-application')) 'deploy.ps1 must not wire the secret application.'
    $deploySource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
    # deploy.ps1 consumes only the store-bound archive authority; plans, intents and resolution stay unwired.
    Assert ($deploySource -match 'Get-VLiteHaStoreArchiveBinding' -and $deploySource -notmatch 'New-VLiteHaSecretMaterializationPlan|Write-VLiteHaSecretMaterializationIntent|Resolve-VLiteHaSecretMaterialization|Read-VLiteHaGenerationState') 'deploy.ps1 must wire only the store-bound archive authority.'
    Assert-Throws { Assert-VLiteHaQualification $config } 'HA deployment is blocked'
    $source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'secret-materialization.ps1')
    Assert (-not ($source -match '(?m)^[^#]*\baz\b\s')) 'Materialization contract must not invoke Azure CLI.'
    Assert (-not ($source -match 'listSecrets|Invoke-RestMethod|Invoke-WebRequest')) 'Materialization contract must not read secret bytes from Azure.'
} finally {
    if (Test-Path -LiteralPath $tempRoot) { Remove-Item -LiteralPath $tempRoot -Recurse -Force }
}
'secret-materialization tests passed'
