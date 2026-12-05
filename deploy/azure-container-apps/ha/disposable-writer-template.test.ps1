#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'deploy.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}
function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
    Assert ($script:calls.Count -eq 0) 'Refusal dispatched an external operation.'
    $script:checks++
}
$script:checks = 0
$script:calls = [Collections.Generic.List[string]]::new()
function Invoke-VLiteAz([string[]]$Arguments) {
    $script:calls.Add(($Arguments -join ' '))
    throw 'Unexpected Azure dispatch.'
}
function az {
    $script:calls.Add('direct az')
    throw 'Real Azure CLI is forbidden.'
}

$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true
    SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
    DeploymentId = 'test-ha'; Environment = 'test-ha-env'
    SubnetId = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.Network/virtualNetworks/test-vnet/subnets/test-subnet'
    GatewayName = 'test-gateway'; WriterName = 'test-writer'
    StorageAccount = 'teststorage'; ShareName = 'test-ha-share'; WriterStorageName = 'test-ha-storage'
    Image = ('example.invalid/vlite@sha256:' + ('a' * 64)); WorkloadProfileName = 'Consumption'
    GatewayMinReplicas = 2; GatewayMaxReplicas = 4; GatewayHttpConcurrency = 5
    SCtlMs = 5000; PollIntervalMs = 100; EnvelopeLifetimeMs = 1000; MaxLifetimeMs = 1000
    SkewMs = 100; ReadinessPropagationMs = 1000; DrainTimeoutMs = 1000; SafetyMarginMs = 1000
    GatewayTerminationGracePeriodSeconds = 4; WriterTerminationGracePeriodSeconds = 4
    GatewayStartupBudgetSeconds = 100; WriterStartupBudgetSeconds = 100; WriterStopBudgetMs = 1000
    MaxRequestBytes = 1024; MaxInFlight = 10; UpstreamTimeoutMs = 1000; MaxBuckets = 10
    SecretGeneration = 7; ActiveKid = 'test-key'; WriterAudience = 'test-writer'
    ControlTargetFile = '/run/vlite/control-target.json'; ControlObject = 'control.json'
    SigningKeyFile = '/run/vlite/signing-key'; PublicKeyBundleFile = '/run/vlite/public-keys.json'
}
$groupId = '/subscriptions/test-sub/resourceGroups/test-rg'
$environmentId = "$groupId/providers/Microsoft.App/managedEnvironments/test-ha-env"
foreach ($role in @('Gateway', 'Writer')) {
    $config["${role}IdentityId"] = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-$($role.ToLowerInvariant())"
    $config["${role}Cpu"] = 0.25
    $config["${role}Memory"] = '0.5Gi'
}
$config.ArchiveTarget = @{
    account = 'teststorage'; container = 'test-data'; coordination_container = 'test-coordination'
    prefix = 'test/tenant/'; auth = 'managed_identity'; client_id = 'test-writer-client'
}
function New-TestSecrets([hashtable]$Candidate) {
    $trust = $Candidate.Clone(); $trust.Audience = $Candidate.WriterAudience
    $secrets = @{
        'verify-g7' = '{"test_only":"public-bundle"}'
        'control-target-g7' = '{"test_only":"control"}'
        'backend-trust-g7' = (ConvertTo-TestJson (New-VLiteHaTrustConfig $trust))
        'archive-target-g7' = (ConvertTo-TestJson $Candidate.ArchiveTarget)
        'archive-policy-g7' = (ConvertTo-TestJson (New-VLiteHaWriterArchivePolicy $Candidate))
    }
    # Section 8: a disposable-v1 writer also gets its measured capacity file, the generator's exact text.
    if ($Candidate['WriterProfile'] -ceq 'disposable-v1') { $secrets['writer-image-capacity-g7'] = $script:capacityFile }
    $secrets
}
# A capacity file in the generator's form (s8-capacity.ps1 ConvertTo-VLiteS8CapacityFile): compact JSON and a newline.
$script:capacityFile = '{"schema":"vlite.writer-image-capacity/1","writer_profile":"disposable-v1","measurement_profile_id":"test-only-template",' +
    '"measurement_sha256":"' + ('a' * 64) + '","platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","binary_sha256":"' + ('b' * 64) + '"},' +
    '"budget_bytes":1073741824,"overhead_bytes":4194304,"free_reserve_bytes":134217728,"restore_envelope":{"max_database_bytes":67108864,' +
    '"max_bundle_bytes":16777216,"max_replay_segment_bytes":8388608,"max_restored_bytes":100663296,"additional_peak_bytes":268435456,' +
    '"additional_peak_inodes":64}}' + "`n"
function New-TestWriter([hashtable]$Candidate) {
    New-VLiteHaWriterTemplate $Candidate $environmentId (New-TestSecrets $Candidate) 'rev7'
}
function ConvertTo-TestJson($Value) {
    ConvertTo-VLiteHaOrderedValue $Value | ConvertTo-Json -Depth 50 -Compress
}

$legacy = New-TestWriter $config
$legacyJson = ConvertTo-TestJson $legacy
$sha = [Security.Cryptography.SHA256]::Create()
try { $legacyHash = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($legacyJson))).Replace('-', '').ToLowerInvariant() }
finally { $sha.Dispose() }
Write-Host "Legacy baseline SHA256: $legacyHash"
Assert ($legacyHash -ceq '717f14ad5152b2ca4a0d5d090ba3dc4b8c0d92ab9e28ebf36ce2636a69140e8f') 'Legacy rendering differs from the pre-change baseline.'
$explicitLegacy = $config.Clone(); $explicitLegacy.WriterProfile = 'legacy'
Assert ((ConvertTo-TestJson (New-TestWriter $explicitLegacy)) -ceq $legacyJson) 'Explicit legacy changed output.'
$legacyInit = $config.Clone(); $legacyInit.InitializeTenant = $true; $legacyInit.Dimensions = 8; $legacyInit.CreateFormat = 4
Assert ((New-TestWriter $legacyInit).properties.template.containers[0].args -contains '--create-if-missing') 'Legacy initialization changed.'
$noAck = $config.Clone(); $noAck.Remove('AllowUnqualifiedWriterStorage')
Assert-Throws { New-TestWriter $noAck } 'AllowUnqualifiedWriterStorage'

$clean = $config.Clone()
foreach ($key in @('ShareName', 'WriterStorageName', 'AllowUnqualifiedWriterStorage')) { $clean.Remove($key) }
$clean.WriterProfile = 'disposable-v1'
$clean.WriterImageRoot = '/data/writer-images'
$clean.AuthorityTarget = $clean.ArchiveTarget.Clone()
$clean.WriterMaxUnarchivedCommits = 10
$clean.WriterMaxUnarchivedBytes = 1048576
$writer = New-TestWriter $clean
$json = ConvertTo-TestJson $writer
$container = $writer.properties.template.containers[0]
Assert ($json -notmatch 'AzureFile|Nfs|storageName|shareName|accountKey|mountOptions|shared_key|connectionString|/data/vectors\.vlite') 'Disposable manifest contains forbidden Files/key/legacy material.'
Assert ($writer.properties.template.volumes.Count -eq 2) 'Unexpected volume.'
$data = @($writer.properties.template.volumes | Where-Object name -eq 'vlite-data')[0]
Assert ($data.storageType -ceq 'EmptyDir' -and $data.Count -eq 2) 'Writer data must be private EmptyDir.'
$dataMounts = @($container.volumeMounts | Where-Object volumeName -CEQ 'vlite-data')
Assert ($dataMounts.Count -eq 1 -and $dataMounts[0].mountPath -ceq '/data') 'Disposable EmptyDir must mount at /data, not WriterImageRoot.'
foreach ($pair in @(@('--writer-profile', 'disposable-v1'), @('--writer-image-root', $clean.WriterImageRoot),
        @('--writer-image-capacity-file', '/run/vlite/writer-image-capacity.json'))) {
    $indices = @(0..($container.args.Count - 1) | Where-Object { $container.args[$_] -ceq $pair[0] })
    Assert ($indices.Count -eq 1 -and $container.args[$indices[0] + 1] -ceq $pair[1]) "Frozen CLI mismatch: $($pair[0])"
}
Assert ($container.args[0].StartsWith('--') -and $container.args -notcontains '--create-if-missing') 'Disposable args contain legacy initialization or positional database.'
Assert (($container.args -join '|') -ceq (
    '--writer-profile|disposable-v1|--writer-image-root|/data/writer-images|' +
    '--writer-image-capacity-file|/run/vlite/writer-image-capacity.json|--serve-mode|writer|' +
    '--bind|0.0.0.0:8080|--allow-remote|--gateway-trust-file|/run/vlite/trust.json|--durability|full|' +
    '--authority-target-file|/run/vlite/archive-target.json|--archive-policy-file|/run/vlite/archive-policy.json'
)) 'Disposable argument contract differs.'
Assert ($container.args -contains 'full') 'Full durability lost.'
Assert ($writer.properties.template.scale.minReplicas -eq 1 -and $writer.properties.template.scale.maxReplicas -eq 1) 'Writer must remain 1/1.'
Assert (-not $writer.properties.configuration.ingress.external) 'Writer ingress became public.'
Assert ($writer.properties.configuration.ingress.traffic[0].weight -eq 100) 'Revision routing changed.'
Assert ($container.image -ceq $config.Image -and $writer.identity.userAssignedIdentities.ContainsKey($config.WriterIdentityId)) 'Pinned image or managed identity lost.'
Assert (($container.probes.type -join ',') -ceq 'Startup,Readiness,Liveness') 'Probe roles changed.'
Assert (($container.probes.httpGet.path -join ',') -ceq '/ready,/ready,/health') 'Probe endpoints changed.'
Assert ($container.env.Count -eq 4 -and @($container.env | Where-Object { $_.name -match 'KEY|TOKEN|PASSWORD|CONNECTION' }).Count -eq 0) 'Key-bearing env emitted.'
Assert ($writer.tags.vliteHaProduction -ceq 'false' -and $writer.tags.vliteHaStorage -ceq 'unqualified-disposable-local') 'Tags claim qualification or Files.'
$projection = @($writer.properties.template.volumes | Where-Object storageType -eq 'Secret')[0]
Assert (($projection.secrets.path | Sort-Object) -join ',' -ceq 'archive-policy.json,archive-target.json,control-target.json,public-keys.json,trust.json,writer-image-capacity.json') 'Secret projection allowlist changed.'
# Section 8: the capacity file is projected byte for byte, and its secret is the disposable writer's alone.
$capacitySecret = @($writer.properties.configuration.secrets | Where-Object name -CEQ 'writer-image-capacity-g7')
Assert ($capacitySecret.Count -eq 1 -and $capacitySecret[0].value -ceq $script:capacityFile -and
    @($projection.secrets | Where-Object { $_.secretRef -ceq 'writer-image-capacity-g7' -and $_.path -ceq 'writer-image-capacity.json' }).Count -eq 1) 'The capacity file is not projected as writer-image-capacity.json from its own secret.'
Assert (@($legacy.properties.configuration.secrets | Where-Object { $_.name -like 'writer-image-capacity*' }).Count -eq 0 -and
    $legacy.properties.template.containers[0].args -notcontains '--writer-image-capacity-file') 'A legacy writer gained the capacity file.'
# D3 ruling 1: the S8 harness's w0 set is this set at generation 1, file for file (s8-secrets.ps1).
. (Join-Path $PSScriptRoot 's8-secrets.ps1')
$templateNames = [string[]]@($writer.properties.configuration.secrets | ForEach-Object { $_.name -replace '-g7\z', '-g1' })
[Array]::Sort($templateNames, [StringComparer]::Ordinal)
Assert (($templateNames -join ',') -ceq ($script:VLiteS8SecretNames.w0 -join ',')) "The S8 harness's w0 secret set is not the disposable writer's: $($script:VLiteS8SecretNames.w0 -join ',')"
foreach ($entry in @($projection.secrets)) {
    $name = $entry.secretRef -replace '-g7\z', '-g1'
    Assert ($script:VLiteS8SecretFiles[$name] -ceq $entry.path) "The S8 harness projects $name to another file than $($entry.path)."
}
# The /ready secret-projection witness plans each role's files in src/server/secret_projection.rs role_files, as
# written there, and answers 503 for any file it did not plan. templates.ps1 must project exactly those sets,
# the disposable-v1 writer's capacity profile included ("writer+capacity", --writer-image-capacity-file), and
# secret-materialization.ps1 must plan the legacy ones.
$roleFilesSource = Join-Path (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..' '..' '..')).Path 'src/server/secret_projection.rs'
$roleFiles = [regex]::Match((Get-Content -Raw -LiteralPath $roleFilesSource), '(?s)\nfn role_files\(.*?\r?\n\}\r?\n').Value
$planned = @{}
foreach ($arm in [regex]::Matches($roleFiles, '(?s)\(?"([a-z]+)"(?:,\s*(true|false)\))?\s*=>\s*Some\(&\[(.*?)\]\)')) {
    $key = $arm.Groups[1].Value + $(if ($arm.Groups[2].Value -ceq 'true') { '+capacity' } else { '' })
    $names = [string[]]@([regex]::Matches($arm.Groups[3].Value, '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value })
    $ordered = [string[]]$names.Clone(); [Array]::Sort($ordered, [StringComparer]::Ordinal)
    Assert (($names -join ',') -ceq ($ordered -join ',')) "secret_projection.rs role_files lists the $key files out of byte order."
    Assert (-not $planned.ContainsKey($key)) "secret_projection.rs role_files lists the $key files twice."
    $planned[$key] = $names -join ','
}
function Get-TestProjectedFiles($Template) {
    $paths = [string[]]@(@($Template.properties.template.volumes | Where-Object storageType -CEQ 'Secret')[0].secrets |
        ForEach-Object { $_.path })
    [Array]::Sort($paths, [StringComparer]::Ordinal)
    $paths -join ','
}
$gatewaySecrets = @{
    'verify-g7' = '{"test_only":"public-bundle"}'; 'control-target-g7' = '{"test_only":"control"}'
    'gw-seed-g7' = 'TEST-ONLY-PRIVATE-SEED'; 'gateway-config-g7' = (ConvertTo-TestJson (New-VLiteHaGatewayConfig $config))
}
$readers = $config.Clone()
$readerKeys = @{
    EnableReaders = $true; ReaderName = 'test-reader'; ReaderAudience = 'test-reader'
    ReaderIdentityId = "$groupId/providers/Microsoft.ManagedIdentity/userAssignedIdentities/test-reader"
    ReaderCpu = 0.25; ReaderMemory = '0.5Gi'; ReaderMinReplicas = 1; ReaderMaxReplicas = 3; ReaderHttpConcurrency = 5
    ReaderCapacityBytes = 1048576; ReaderStalenessBoundMs = 10000; ReaderPollIntervalMs = 100
    ReaderTerminationGracePeriodSeconds = 4; ReaderStartupBudgetSeconds = 100; ReaderStopBudgetMs = 1000
    ReaderTargetFile = '/run/vlite/archive-target.json'; FollowerDir = '/data'
}
foreach ($key in $readerKeys.Keys) { $readers[$key] = $readerKeys[$key] }
$readerTrust = $readers.Clone(); $readerTrust.Audience = $readers.ReaderAudience
$readerSecrets = @{
    'verify-g7' = '{"test_only":"public-bundle"}'; 'control-target-g7' = '{"test_only":"control"}'
    'backend-trust-g7' = (ConvertTo-TestJson (New-VLiteHaTrustConfig $readerTrust)); 'archive-target-g7' = '{"test_only":"archive"}'
    'reader-config-g7' = (ConvertTo-TestJson (New-VLiteHaReaderApplyConfig $readers))
}
$rendered = @{
    'gateway' = Get-TestProjectedFiles (New-VLiteHaGatewayTemplate $config $environmentId $gatewaySecrets 'rev7')
    'writer' = Get-TestProjectedFiles $legacy
    'writer+capacity' = Get-TestProjectedFiles $writer
    'reader' = Get-TestProjectedFiles (New-VLiteHaReaderTemplate $readers $environmentId $readerSecrets 'rev7')
}
foreach ($key in @($rendered.Keys | Sort-Object)) {
    Assert ($planned[$key] -ceq $rendered[$key]) "templates.ps1 projects the $key files [$($rendered[$key])], but secret_projection.rs role_files plans [$($planned[$key])]."
}
$plannedKeys = [string[]]@($planned.Keys); [Array]::Sort($plannedKeys, [StringComparer]::Ordinal)
Assert (($plannedKeys -join ',') -ceq 'gateway,reader,writer,writer+capacity') "secret_projection.rs role_files plans other sets than templates.ps1 projects: $($plannedKeys -join ',')."
Assert ($script:VLiteHaRoleProjections.Count -eq 3) 'secret-materialization.ps1 plans other roles than gateway, writer and reader.'
foreach ($role in @('gateway', 'writer', 'reader')) {
    $paths = [string[]]@($script:VLiteHaRoleProjections[$role] | ForEach-Object { $_[2] })
    [Array]::Sort($paths, [StringComparer]::Ordinal)
    Assert (($paths -join ',') -ceq $planned[$role]) "secret-materialization.ps1 plans the $role files [$($paths -join ',')], but secret_projection.rs role_files plans [$($planned[$role])]."
}
$missing = New-TestSecrets $clean; $missing.Remove('writer-image-capacity-g7')
Assert-Throws { New-VLiteHaWriterTemplate $clean $environmentId $missing 'rev7' } 'writer-image-capacity-g7'
$blank = New-TestSecrets $clean; $blank['writer-image-capacity-g7'] = ' '
Assert-Throws { New-VLiteHaWriterTemplate $clean $environmentId $blank 'rev7' } 'writer-image-capacity-g7'
$legacyExtra = New-TestSecrets $config; $legacyExtra['writer-image-capacity-g7'] = $script:capacityFile
Assert-Throws { New-VLiteHaWriterTemplate $config $environmentId $legacyExtra 'rev7' } 'extra secrets'
$largest = New-TestSecrets $clean; $largest['writer-image-capacity-g7'] = $script:capacityFile.Substring(0, $script:capacityFile.Length - 1).PadRight(16383) + "`n"
Assert ([Text.Encoding]::UTF8.GetByteCount($largest['writer-image-capacity-g7']) -eq 16384 -and
    (New-VLiteHaWriterTemplate $clean $environmentId $largest 'rev7').name -ceq 'test-writer') 'A 16384-byte capacity file was refused.'
$oversize = New-TestSecrets $clean; $oversize['writer-image-capacity-g7'] = $largest['writer-image-capacity-g7'] + ' '
Assert-Throws { New-VLiteHaWriterTemplate $clean $environmentId $oversize 'rev7' } '16384-byte'
$policy = New-VLiteHaWriterArchivePolicy $clean
Assert ($policy.disposable_writer.max_unarchived_commits -eq 10 -and $policy.disposable_writer.max_unarchived_bytes -eq 1048576 -and $policy.disposable_writer.Count -eq 2) 'S3 explicit caps missing.'
Assert (-not $policy.retention_enabled -and $policy.drill_every -eq 0) 'Disposable defaults must disable retention and drills.'
$bad = $clean.Clone(); $bad.WriterBackupRetentionEnabled = $true
Assert-Throws { New-TestWriter $bad } "'disposable_writer needs retention_enabled false'"
Assert-Throws { New-VLiteHaWriterArchivePolicy $bad } "'disposable_writer needs retention_enabled false'"
$bad = $clean.Clone(); $bad.WriterBackupDrillEvery = 5
Assert-Throws { New-TestWriter $bad } "'disposable_writer needs drill_every 0'"
Assert-Throws { New-VLiteHaWriterArchivePolicy $bad } "'disposable_writer needs drill_every 0'"
$disabled = $clean.Clone(); $disabled.WriterBackupRetentionEnabled = $false; $disabled.WriterBackupDrillEvery = 0
$disabledWriter = New-TestWriter $disabled
$disabledPolicy = $disabledWriter.properties.configuration.secrets |
    Where-Object name -CEQ 'archive-policy-g7' | ForEach-Object { $_.value | ConvertFrom-Json }
Assert ($disabledPolicy.drill_every -eq 0 -and -not $disabledPolicy.retention_enabled) 'Explicit disabled policy did not render.'
foreach ($drill in @(0, 5, 24, 100)) {
    foreach ($profile in @($null, 'legacy')) {
        $allowed = $config.Clone(); $allowed.WriterBackupRetentionEnabled = $true; $allowed.WriterBackupDrillEvery = $drill
        if ($null -ne $profile) { $allowed.WriterProfile = $profile }
        $allowedWriter = New-TestWriter $allowed
        $allowedPolicy = $allowedWriter.properties.configuration.secrets |
            Where-Object name -CEQ 'archive-policy-g7' | ForEach-Object { $_.value | ConvertFrom-Json }
        Assert ($allowedPolicy.retention_enabled -and $allowedPolicy.drill_every -eq $drill) 'Legacy retention or drill rendering changed.'
    }
}
foreach ($root in @('/data/Images_2-test', '/data/a')) {
    $valid = $clean.Clone(); $valid.WriterImageRoot = $root
    $validContainer = (New-TestWriter $valid).properties.template.containers[0]
    $rootIndex = [array]::IndexOf($validContainer.args, '--writer-image-root')
    Assert ($rootIndex -ge 0 -and $validContainer.args[$rootIndex + 1] -ceq $root) 'Explicit root was changed.'
    Assert (@($validContainer.volumeMounts | Where-Object { $_.volumeName -ceq 'vlite-data' -and $_.mountPath -ceq '/data' }).Count -eq 1) 'Custom root changed the /data mount.'
}

$forbidden = @(
    'ShareName', 'WriterShareName', 'WriterStorageName', 'AllowUnqualifiedWriterStorage',
    'StorageBinding', 'WriterStorageBinding', 'StorageName', 'AzureFile', 'AzureFiles', 'Nfs',
    'FileShare', 'FileShareName', 'AzureFileShareName', 'AzureFilesShareName', 'AzureFilesStorageName',
    'AccountKey', 'StorageAccountKey', 'WriterStorageAccountKey', 'SharedKey', 'SharedKeyFile',
    'WriterSharedKeyFile', 'ConnectionString', 'StorageConnectionString',
    'MountOptions', 'WriterMountOptions', 'DatabasePath', 'WriterDatabasePath', 'DbPath',
    'StorageKey', 'AccessKey', 'SasToken', 'WriterDataPath', 'FileAccountName', 'FilesStorageAccount', 'StorageType'
)
foreach ($key in $forbidden) {
    foreach ($value in @('TEST-ONLY-FORBIDDEN', $null, $false)) {
        $bad = $clean.Clone(); $bad[$key] = $value
        Assert-Throws { New-TestWriter $bad } ([regex]::Escape($key))
    }
}
foreach ($key in @('WriterProfile', 'WriterImageRoot', 'WriterMaxUnarchivedCommits', 'WriterMaxUnarchivedBytes', 'AuthorityTarget')) {
    $bad = $clean.Clone(); $bad.Remove($key)
    Assert-Throws { New-TestWriter $bad } 'profile|WriterProfile|WriterImageRoot|WriterMaxUnarchived|AuthorityTarget'
}
foreach ($profile in @('Disposable-v1', 'disposable-v2', '', ' disposable-v1', $null, @('disposable-v1'), 1)) {
    $bad = $clean.Clone(); $bad.WriterProfile = $profile
    Assert-Throws { New-TestWriter $bad } 'WriterProfile'
}
foreach ($root in @(
    'relative', '/', '/run', '/run/vlite/images', '/writer/../images', '/writer//images', '/writer images', @('/writer'),
    '/data', '/data/', '/data/images/nested', '/writer-images', '/other/images', '/database/images',
    '/Data/images', '/data/../images', '/data//images', '/data/images/', '/data/image.name',
    '/data/image name', '/data/images\child', "/data/images`n"
)) {
    $bad = $clean.Clone(); $bad.WriterImageRoot = $root
    Assert-Throws { New-TestWriter $bad } 'WriterImageRoot'
}
foreach ($key in @('WriterMaxUnarchivedCommits', 'WriterMaxUnarchivedBytes')) {
    foreach ($value in @(-1, 1.5, '1.0', $null, $true, '18446744073709551616')) {
        $bad = $clean.Clone(); $bad[$key] = $value
        Assert-Throws { New-TestWriter $bad } $key
    }
}
foreach ($field in @('account', 'container', 'coordination_container', 'prefix', 'auth', 'client_id')) {
    $bad = $clean.Clone(); $bad.AuthorityTarget = $clean.AuthorityTarget.Clone(); $bad.AuthorityTarget[$field] = 'mismatch'
    Assert-Throws { New-TestWriter $bad } 'AuthorityTarget|ArchiveTarget'
}
$bad = $clean.Clone(); $bad.ArchiveTarget = $clean.ArchiveTarget.Clone(); $bad.ArchiveTarget.account_key = 'TEST-ONLY-KEY'
Assert-Throws { New-TestWriter $bad } 'ArchiveTarget'
$bad = $clean.Clone(); $bad.AuthorityTarget = $clean.AuthorityTarget.Clone(); $bad.AuthorityTarget.extra = 'unsupported'
Assert-Throws { New-TestWriter $bad } 'AuthorityTarget'
$bad = $clean.Clone(); $bad.InitializeTenant = $true; $bad.Dimensions = 8; $bad.CreateFormat = 4
Assert-Throws { New-TestWriter $bad } 'InitializeTenant'
$bad = $clean.Clone(); $bad.ReadRouting = 'reader'
Assert-Throws { New-TestWriter $bad } 'ReadRouting'
$bad = $clean.Clone(); $bad.Image = 'example.invalid/vlite:latest'
Assert-Throws { New-TestWriter $bad } 'Image'
$extra = New-TestSecrets $clean; $extra['storage-key-g7'] = 'TEST-ONLY-KEY'
Assert-Throws { New-VLiteHaWriterTemplate $clean $environmentId $extra 'rev7' } 'extra secrets'
$wrong = New-TestSecrets $clean
$wrong['archive-policy-g7'] = (New-VLiteHaWriterArchivePolicy $config | ConvertTo-Json -Depth 30 -Compress)
Assert-Throws { New-VLiteHaWriterTemplate $clean $environmentId $wrong 'rev7' } 'archive policy'
$zero = $clean.Clone(); $zero.WriterMaxUnarchivedCommits = 0; $zero.WriterMaxUnarchivedBytes = 0
Assert ((New-TestWriter $zero).name -ceq 'test-writer') 'Explicit zero caps must be allowed.'
$max = $clean.Clone(); $max.WriterMaxUnarchivedCommits = [ulong]::MaxValue; $max.WriterMaxUnarchivedBytes = [ulong]::MaxValue
Assert ((New-TestWriter $max).name -ceq 'test-writer') 'u64 caps must be supported.'

Assert-Throws { Assert-VLiteHaQualification $clean } 'HA deployment is blocked'
Assert-Throws { Invoke-VLiteHaDeployment $clean } 'Required HA input: ShareName'
Assert ($script:calls.Count -eq 0) 'Offline rendering dispatched Azure.'
Write-Host "Disposable writer template tests passed ($script:checks refusals; zero Azure dispatches)."
