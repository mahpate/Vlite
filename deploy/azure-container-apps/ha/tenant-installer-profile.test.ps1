#Requires -Version 7.2
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'tenant-installer-profile.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Json($Value) { ConvertTo-Json -InputObject $Value -Depth 20 -Compress }

function Refuses([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { $null = & $Action } catch { $failure = $_.Exception.Message }
    Assert ($failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
}

Refuses { Invoke-VLiteHaTenantAppNames -ServerPath 'vlite-server' -Arguments @() } 'trusted local vlite-server'

$script:calls = [Collections.Generic.List[object]]::new()
$script:replyEdit = $null
$user = 'user:11111111111111111111111111111111'
$key = '12345678-1234-4234-8234-123456789abc'
$otherKey = '12345678-1234-4234-8234-123456789abd'
$operation = '4f45fe64ed14eceaad0152bd54e6d216'
$reference = "s68757e46f6f4c315-g1@$operation"
$appName = 'writer-b8ef1005ee1b0a40'
$scope = '/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers'
$envId = "$scope/Microsoft.App/managedEnvironments/tenant-env"
$storageId = "$envId/storages/tenant-a-data"
$writerId = "$scope/Microsoft.App/containerApps/$appName"
$params = @{
    ServerPath = Join-Path $PSScriptRoot 'vlite-server.exe'
    Principal = $user; CreateKey = $key; TenantName = 'Contoso'; MaxVectors = '1000'; Dimensions = '3'
    Image = 'example.azurecr.io/vlite@sha256:' + ('a' * 64); ImagePlatform = 'linux/amd64'
    Location = 'westus2'; EnvironmentId = $envId; StorageId = $storageId
    FileAccount = 'tenantsmb'; FileShare = 'tenant-a-share'
    DeploymentId = 'tenant-a'; ArchiveGeneration = '1'; ArchiveAccount = 'tenantarchive'
    ArchiveContainer = 'archive'; CoordinationContainer = 'coordination'; ArchivePrefix = 'tenants/tenant-a/'
    ControlAccount = 'tenantarchive'; ControlContainer = 'control-projection'
    ControlCoordinationContainer = 'control-coordination'; ControlPrefix = 'tenants/tenant-a/control/'
    WriterIdentityId = "$scope/Microsoft.ManagedIdentity/userAssignedIdentities/tenant-a"
    WriterClientId = 'aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee'
}

# Recorded app-names replies use independent SHA-256 vectors for the two dashboard
# principals and a second key, not the builder's hashing or name functions.
function Invoke-VLiteHaTenantAppNames([string]$ServerPath, [string[]]$Arguments) {
    $script:calls.Add(@{ path = $ServerPath; argv = $Arguments })
    $reply = switch ("$($Arguments[7])|$($Arguments[3])") {
        "$user|$key" { [ordered]@{ principal = $user; operation_id = $operation; apps = @{ writer = $appName }; seed_key_reference = $reference } }
        "admin_token|$key" { [ordered]@{ principal = 'admin_token'; operation_id = '759f0e134a992c669853206386126dec'; apps = @{ writer = 'writer-0a122a57700e56c7' }; seed_key_reference = 'sfb89a594723dd6a6-g1@759f0e134a992c669853206386126dec' } }
        "$user|$otherKey" { [ordered]@{ principal = $user; operation_id = 'a8b7231693290a11f60e107d250f41b8'; apps = @{ writer = 'writer-16166f708eb605e2' }; seed_key_reference = 's8d379a1e7816ce6f-g1@a8b7231693290a11f60e107d250f41b8' } }
        default { throw 'Unexpected app-names argv.' }
    }
    if ($script:replyEdit) { & $script:replyEdit $reply }
    $reply
}

$plan = New-VLiteHaTenantInstallerProfile @params
Assert ($script:calls.Count -eq 1 -and $script:calls[0].path -ceq $params.ServerPath -and
    ($script:calls[0].argv -join ' ') -ceq "tenant-deployment app-names --key $key --labels writer --principal $user") 'Expected one offline CLI call for the explicit dashboard principal.'
$submit = $plan.Submission
$request = $submit.request
$form = $plan.Dashboard
$profile = $form.writer | ConvertFrom-Json -AsHashtable
$owned, $verified = $profile.resources
Assert ($profile.resources.Count -eq 2 -and $owned.id -ceq $writerId -and $owned.ownership -ceq 'owned' -and
    $owned.body.name -ceq $appName -and $owned.body.properties.environmentId -ceq $envId -and
    $owned.body.properties.configuration.activeRevisionsMode -ceq 'Single' -and
    -not $owned.body.properties.configuration.ingress.external) 'Expected one internal, operation-bound writer in the storage environment.'
Assert ($verified.id -ceq $storageId -and $verified.ownership -ceq 'verified' -and
    (Json $verified.body) -ceq '{"properties":{"azureFile":{"accountName":"tenantsmb","shareName":"tenant-a-share","accessMode":"ReadWrite"}}}') 'Expected a non-secret SMB storage readback subset.'
Assert ((Json $profile.seed_configuration) -ceq "{`"dimensions`":3,`"encryption`":{`"mode`":`"secret_reference`",`"secretRef`":`"$reference`"}}") 'Expected the operation-bound seed configuration.'

$template = $owned.body.properties.template
$main = $template.containers[0]
$init = $template.initContainers[0]
$keyEnv = '[{"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"s68757e46f6f4c315-g1"}]'
$expectedArgv = '/data/vectors.vlite --serve-mode writer --bind 0.0.0.0:8080 --allow-remote --gateway-trust-file /run/vlite/trust.json --token-file /run/vlite-token/backend.token --durability full --authority-target-file /run/vlite/archive-target.json --archive-policy-file /run/vlite/archive-policy.json'
Assert ($template.containers.Count -eq 1 -and $main.name -ceq 'vlite' -and
    (Json $main.command) -ceq '["/usr/local/bin/vlite-server"]' -and
    (Json $main.args) -ceq (Json ($expectedArgv -csplit ' ')) -and
    $main.image -ceq $params.Image -and (Json $main.env) -ceq $keyEnv) 'Main launch drifted from aca::seed_launch_args(true).'
Assert ($template.initContainers.Count -eq 1 -and $init.Count -eq 7 -and $init.name -ceq 'seed-install' -and
    $init.image -ceq $main.image -and (Json $init.command) -ceq (Json $main.command) -and
    (Json $init.args) -ceq (Json @('tenant-deployment', 'seed-install', '--operation', $operation)) -and
    (Json $init.env) -ceq $keyEnv -and (Json $init.resources) -ceq (Json $main.resources)) 'Init drifted from aca::seed_install_init.'
Assert ((Json $main.volumeMounts) -ceq '[{"volumeName":"vlite-data","mountPath":"/data"},{"volumeName":"vlite-token","mountPath":"/run/vlite-token"},{"volumeName":"vlite-runtime","mountPath":"/run/vlite"}]' -and
    (Json $init.volumeMounts) -ceq '[{"volumeName":"vlite-data","mountPath":"/data"},{"volumeName":"seed-install","mountPath":"/run/vlite-seed"}]') 'Main and init must share only the /data mount; token and bundle are separate.'
Assert ($template.volumes.Count -eq 4 -and (Json $template.volumes[0..2]) -ceq ('[{"name":"vlite-data","storageType":"AzureFile","storageName":"tenant-a-data","mountOptions":"uid=10001,gid=10001,file_mode=0600,dir_mode=0700"},' +
    '{"name":"seed-install","storageType":"Secret","secrets":[{"secretRef":"bf89ad9a52ea90908-g1","path":"bundle.json"}]},' +
    '{"name":"vlite-token","storageType":"Secret","secrets":[{"secretRef":"tc99cc275528a3089-g1","path":"backend.token"}]}]')) 'Expected the verified storage child and generated bundle and token volumes.'
$runtime = $template.volumes[3]
Assert ($runtime.name -ceq 'vlite-runtime' -and $runtime.storageType -ceq 'Secret' -and
    ($runtime.secrets.path -join ',') -ceq 'trust.json,public-keys.json,control-target.json,archive-target.json,archive-policy.json' -and
    ($runtime.secrets.secretRef -join ',') -ceq 'r3a8769073487bc72-g1,re6a40a15cbbc9f12-g1,rff47a38743710e79-g1,rfa19d843f24eac59-g1,r851dd6fafc97d328-g1') 'Expected a main-only operation-bound runtime.'
Assert (-not $owned.body.properties.configuration.Contains('secrets') -and $form.writer -cnotmatch '"value"|"accountKey"|VLITE_AUTH_TOKEN') 'Profile contains extra secret material.'
Assert (-not $owned.body.properties.configuration.Contains('registries')) 'A registry must not appear by default.'

$synchronous = New-VLiteHaTenantInstallerProfile @params -ArchiveBeforeAck
$syncProfile = $synchronous.Dashboard.writer | ConvertFrom-Json -AsHashtable
$syncTemplate = $syncProfile.resources[0].body.properties.template
Assert ((Json $syncTemplate.containers[0].args) -ceq (Json (($expectedArgv + ' --archive-before-ack') -csplit ' ')) -and
    (Json $syncTemplate.initContainers) -ceq (Json $template.initContainers)) 'Only the encrypted main writer may opt in to archive-before-ack.'

$hash = Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($form.writer)))
Assert ($plan.Principal -ceq $user -and $plan.OperationId -ceq $operation -and
    $submit.idempotency_key -ceq $key -and $form.archiveRequestId -ceq $key -and
    $request.kind -ceq 'create' -and $request.name -ceq 'Contoso' -and $request.max_vectors -eq 1000 -and
    $request.writer_profile -ceq $hash.Hash.ToLowerInvariant() -and
    $request.writer_profile -ceq '378f3cbc8c64b1e64ad91df1ba7687f02c8c491c83dfe4a97b20f99288d88e57' -and
    $request.initialization -ceq 'f47759c8ab98ab18e8e4ec62a359342097106147b22eee50871ab614bfd21686' -and
    (Json $submit.contents) -ceq (Json @($form.writer, '{"mode":"empty"}')) -and
    ($request.resources -join "`n") -ceq "$writerId`n$storageId" -and $form.resources -ceq "$writerId`n$storageId" -and
    (Json $request.secret_versions) -ceq (Json @($reference)) -and $form.secrets -ceq $reference) 'Create inputs drifted from the exact profile, inventory, empty initialization, or sole key version.'
Assert ((Json ($form.archiveTarget | ConvertFrom-Json -AsHashtable)) -ceq (Json $request.archive_target) -and
    $request.archive_target.writer_identities[0].resource_id -ceq $params.WriterIdentityId -and
    $request.archive_target.writer_identities[0].client_id -ceq $params.WriterClientId -and
    $request.archive_target.coordination_container -ceq 'coordination') 'Dashboard and REST must use the same archive binding.'
$projection = '{"account":"tenantarchive","container":"control-projection","coordination_container":"control-coordination","prefix":"tenants/tenant-a/control/"}'
Assert ((Json $request.archive_target.control_projection) -ceq $projection -and
    $form.archiveTarget.Contains("`"control_projection`":$projection", [StringComparison]::Ordinal) -and
    $form.archiveTarget -cnotmatch 'secret|key|token|sig=') 'Dashboard and REST must carry the same non-secret control projection.'
Assert ((Get-Command New-VLiteHaTenantInstallerProfile).Parameters['ControlAccount'].Attributes.Where({ $_ -is [Parameter] }).Mandatory -and
    (Get-Command New-VLiteHaTenantInstallerProfile).Parameters['ControlContainer'].Attributes.Where({ $_ -is [Parameter] }).Mandatory -and
    (Get-Command New-VLiteHaTenantInstallerProfile).Parameters['ControlPrefix'].Attributes.Where({ $_ -is [Parameter] }).Mandatory -and
    -not (Get-Command New-VLiteHaTenantInstallerProfile).Parameters['ControlCoordinationContainer'].Attributes.Where({ $_ -is [Parameter] }).Mandatory) 'The control projection target is required; its coordination container is optional.'
Assert ((Json (New-VLiteHaTenantInstallerProfile @params)) -ceq (Json $plan)) 'The same inputs must give identical retained text and digests.'
$privateParams = $params.Clone(); $privateParams.ImageRegistryServer = 'example.azurecr.io'
$private = New-VLiteHaTenantInstallerProfile @privateParams
$privateBody = ($private.Submission.contents[0] | ConvertFrom-Json -AsHashtable).resources[0].body
$privateConfig = $privateBody.properties.configuration
Assert ($privateConfig.registries.Count -eq 1 -and
    (Json $privateConfig.registries[0]) -ceq (Json ([ordered]@{ server = 'example.azurecr.io'; identity = $params.WriterIdentityId })) -and
    $privateBody.identity.userAssignedIdentities.Count -eq 1 -and
    $privateBody.identity.userAssignedIdentities.Contains($params.WriterIdentityId) -and
    $privateBody.properties.template.initContainers[0].image -ceq $params.Image -and
    $private.Submission.request.writer_profile -ceq (Get-VLiteHaTenantTextDigest $private.Submission.contents[0]) -and
    (Json (New-VLiteHaTenantInstallerProfile @privateParams)) -ceq (Json $private)) 'Private writer must bind only its identity, including init, deterministically.'
$explicitSmb = $params.Clone(); $explicitSmb.WriterStorageType = 'AzureFile'
Assert ((Json (New-VLiteHaTenantInstallerProfile @explicitSmb)) -ceq (Json $plan)) 'AzureFile (SMB) must remain the default shape.'

$noCoordination = $params.Clone(); $null = $noCoordination.Remove('ControlCoordinationContainer')
$elsewhere = $params.Clone(); $elsewhere.ControlAccount = 'tenantcontrol'; $elsewhere.ControlContainer = 'archive'; $elsewhere.ControlCoordinationContainer = 'coordination'
Assert ((Json (New-VLiteHaTenantInstallerProfile @noCoordination).Submission.request.archive_target.control_projection) -ceq
        '{"account":"tenantarchive","container":"control-projection","prefix":"tenants/tenant-a/control/"}' -and
    (Json (New-VLiteHaTenantInstallerProfile @elsewhere).Submission.request.archive_target.control_projection) -ceq
        '{"account":"tenantcontrol","container":"archive","coordination_container":"coordination","prefix":"tenants/tenant-a/control/"}') 'An absent coordination container is omitted; the same names in another account are isolated.'

$nfsParams = $params.Clone(); $nfsParams.WriterStorageType = 'NfsAzureFile'
$nfs = New-VLiteHaTenantInstallerProfile @nfsParams
$nfsProfile = $nfs.Dashboard.writer | ConvertFrom-Json -AsHashtable
$nfsTemplate = $nfsProfile.resources[0].body.properties.template
Assert ((Json $nfsTemplate.volumes[0]) -ceq '{"name":"vlite-data","storageType":"NfsAzureFile","storageName":"tenant-a-data"}' -and
    (Json $nfsTemplate.volumes[1..3]) -ceq (Json $template.volumes[1..3]) -and
    (Json $nfsTemplate.containers[0].volumeMounts) -ceq (Json $main.volumeMounts) -and
    (Json $nfsTemplate.initContainers[0].volumeMounts) -ceq (Json $init.volumeMounts)) 'NFS mode must mount exactly the verified storage child at /data, with no SMB options.'
Assert ($nfsProfile.resources[1].id -ceq $storageId -and $nfsProfile.resources[1].ownership -ceq 'verified' -and
    (Json $nfsProfile.resources[1].body) -ceq '{"properties":{"nfsAzureFile":{"server":"tenantsmb.file.core.windows.net","shareName":"/tenantsmb/tenant-a-share","accessMode":"ReadWrite"}}}' -and
    $nfs.Dashboard.writer -cnotmatch 'mountOptions|azureFile"|"AzureFile"|uid=|file_mode') 'NFS mode must verify the NFS storage child in place of the SMB azureFile subset.'
Assert ($nfs.Submission.request.writer_profile -cne $request.writer_profile -and
    ($nfs.Submission.request.resources -join "`n") -ceq "$writerId`n$storageId" -and
    (Json $nfs.Submission.request.secret_versions) -ceq (Json $request.secret_versions) -and
    (Json $nfs.Submission.request.archive_target) -ceq (Json $request.archive_target) -and
    -not $nfsProfile.resources[0].body.properties.configuration.Contains('secrets')) 'NFS mode changes only the storage binding and its digest.'

foreach ($change in @(
    @{ Principal = 'admin_token'; Operation = '759f0e134a992c669853206386126dec'; Bundle = 'b3d66a9c24f361d05-g1'; Token = 'tae9f0e44fb1d7318-g1' },
    @{ CreateKey = $otherKey; Operation = 'a8b7231693290a11f60e107d250f41b8'; Bundle = 'b5e39010e641ac960-g1'; Token = 'tac00421754964eb6-g1' }
)) {
    $changed = $params.Clone()
    foreach ($field in @('Principal', 'CreateKey')) { if ($change.ContainsKey($field)) { $changed[$field] = $change[$field] } }
    $null = $changed.Remove('MaxVectors')
    $other = New-VLiteHaTenantInstallerProfile @changed
    $otherProfile = $other.Dashboard.writer | ConvertFrom-Json -AsHashtable
    $otherTemplate = $otherProfile.resources[0].body.properties.template
    Assert ($other.OperationId -ceq $change.Operation -and $otherTemplate.initContainers[0].args[3] -ceq $change.Operation -and
        $otherTemplate.volumes[1].secrets[0].secretRef -ceq $change.Bundle -and
        $otherTemplate.volumes[2].secrets[0].secretRef -ceq $change.Token -and
        -not @($otherTemplate.volumes[3].secrets.secretRef).Where({ $_ -cin $runtime.secrets.secretRef }).Count -and
        $other.Submission.request.resources[0] -cne $writerId -and $other.Dashboard.secrets -cne $reference -and
        $other.Submission.request.writer_profile -cne $request.writer_profile -and
        -not $other.Submission.request.Contains('max_vectors')) 'A changed principal or key must rebind the entire installer plan.'
}

$count = $script:calls.Count
foreach ($case in @(
    @('Principal', 'cli:tenant-deployment', 'Principal'),
    @('Principal', 'actual-bearer-token', 'Principal'),
    @('CreateKey', $key.ToUpperInvariant(), 'CreateKey'),
    @('CreateKey', $key.Replace('-4234-', '-1234-'), 'CreateKey'),
    @('EnvironmentId', $envId.Replace('tenant-env', 'vlite-env'), 'EnvironmentId'),
    @('StorageId', $storageId.Replace('tenant-env', 'other-env'), 'StorageId'),
    @('StorageId', "$envId/storages/vlite-data", 'StorageId'),
    @('StorageId', "${storageId}?x=y", 'StorageId'),
    @('WriterClientId', [guid]::Empty.ToString(), 'WriterClientId'),
    @('Image', 'example.azurecr.io/vlite:latest', 'Image'),
    @('ImageRegistryServer', '', 'ImageRegistryServer'),
    @('ImageRegistryServer', $null, 'ImageRegistryServer'),
    @('ImageRegistryServer', 'EXAMPLE.azurecr.io', 'ImageRegistryServer'),
    @('ImageRegistryServer', 'example.example.com', 'ImageRegistryServer'),
    @('ImageRegistryServer', 'abcd.azurecr.io', 'ImageRegistryServer'),
    @('ImageRegistryServer', (('a' * 51) + '.azurecr.io'), 'ImageRegistryServer'),
    @('ImageRegistryServer', 'other01.azurecr.io', 'ImageRegistryServer'),
    @('ImageRegistryServer', 'example.azurecr.io/', 'ImageRegistryServer'),
    @('ImageRegistryServer', "example.azurecr.io$([char]0xad)", 'ImageRegistryServer'),
    @('ImagePlatform', 'windows/amd64', 'ImagePlatform'),
    @('Dimensions', '65537', 'Dimensions'),
    @('Dimensions', '1.5', 'Dimensions'),
    @('MaxVectors', '9007199254740992', 'MaxVectors'),
    @('ArchivePrefix', 'tenant/../escape/', 'prefix'),
    @('CoordinationContainer', 'archive', 'CoordinationContainer'),
    @('WriterStorageType', 'nfsazurefile', 'WriterStorageType'),
    @('WriterStorageType', 'NfsAzureFile ', 'WriterStorageType'),
    @('WriterStorageType', "NfsAzureFile$([char]0x200b)", 'WriterStorageType'),
    @('WriterStorageType', 'Nfs', 'WriterStorageType'),
    @('ControlAccount', 'TenantArchive', 'ControlAccount'),
    @('ControlContainer', 'x', 'ControlContainer'),
    @('ControlCoordinationContainer', 'control-projection', 'ControlCoordinationContainer must differ from ControlContainer'),
    @('ControlPrefix', '../escape/', 'Control prefix'),
    @('ControlPrefix', '/tenants/', 'Control prefix'),
    @('ControlContainer', 'archive', 'isolated from the archive'),
    @('ControlContainer', 'coordination', 'isolated from the archive'),
    @('ControlCoordinationContainer', 'archive', 'isolated from the archive'),
    @('ControlCoordinationContainer', 'coordination', 'isolated from the archive'),
    @('SecretVersions', @('other-secret'), 'SecretVersions'),
    @('TrustFile', 'trust.json', 'TrustFile')
    @('ImageRegistryPassword', 'not-a-secret', 'ImageRegistryPassword')
)) {
    $changed = $params.Clone()
    $changed[$case[0]] = $case[1]
    Refuses { New-VLiteHaTenantInstallerProfile @changed } $case[2]
}
Assert ($script:calls.Count -eq $count) 'Invalid inputs must be refused before invoking the CLI.'
$foreignImage = $privateParams.Clone()
$foreignImage.Image = 'example.azurecr.io.evil/vlite@sha256:' + ('a' * 64)
Refuses { New-VLiteHaTenantInstallerProfile @foreignImage } 'ImageRegistryServer'
$emptyRepo = $privateParams.Clone()
$emptyRepo.Image = 'example.azurecr.io/@sha256:' + ('a' * 64)
Refuses { New-VLiteHaTenantInstallerProfile @emptyRepo } 'ImageRegistryServer'
Assert ($script:calls.Count -eq $count) 'A foreign image or missing repository must be refused before invoking the CLI.'

foreach ($edit in @(
    { param($r) $r.principal = 'cli:tenant-deployment' },
    { param($r) $r.operation_id = 'a8b7231693290a11f60e107d250f41b8' },
    { param($r) $r.apps.writer = 'writer-16166f708eb605e2' },
    { param($r) $r.seed_key_reference = $r.seed_key_reference.Replace('-g1', '-g2') },
    { param($r) $r.apps['reader'] = 'reader-0a122a57700e56c7' },
    { param($r) $r['token'] = 'unexpected' },
    { param($r) $r.principal = "$user$([char]0x200b)" },
    { param($r) $r.principal = @($user) },
    { param($r) $r.operation_id = "$([char]0xfeff)$operation" },
    { param($r) $r.operation_id = $operation.ToUpperInvariant() },
    { param($r) $r.operation_id = @($operation) },
    { param($r) $r.apps.writer = "$appName$([char]0x200d)" },
    { param($r) $r.apps.writer = @($appName) },
    { param($r) $r.apps = @($r.apps) },
    { param($r) $r.seed_key_reference = $reference.Replace('-g1@', "-g1$([char]0xad)@") },
    { param($r) $r.seed_key_reference = @($reference) },
    { param($r) $v = $r.apps.writer; $r.apps.Remove('writer'); $r.apps['Writer'] = $v },
    { param($r) $v = $r.apps.writer; $r.apps.Remove('writer'); $r.apps["writer$([char]0x200b)"] = $v },
    { param($r) $v = $r.principal; $r.Remove('principal'); $r['Principal'] = $v },
    { param($r) $v = $r.principal; $r.Remove('principal'); $r["principal$([char]0x200b)"] = $v }
)) {
    $script:replyEdit = $edit
    Refuses { New-VLiteHaTenantInstallerProfile @params } 'app-names returned a mismatched'
}
$script:replyEdit = { throw 'recorded CLI failure' }
Refuses { New-VLiteHaTenantInstallerProfile @params } 'recorded CLI failure'

$script:replyEdit = $null
$slotWriter = [ordered]@{ ArchiveBeforeAck = [switch]$true }
foreach ($entry in $params.GetEnumerator()) { $slotWriter.Add($entry.Key, $entry.Value) }
$slotWriter.TenantName = 'West US slot A'
$slot = @{
    Writer = $slotWriter
    ReaderRequestId = $otherKey
    ReaderIdentityId = "$scope/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a"
    ReaderClientId = 'bbbbbbbb-bbbb-4ccc-8ddd-eeeeeeeeeeee'
    EnvironmentDefaultDomain = 'blue-1.westus2.azurecontainerapps.io'
    MinReplicas = '1'; MaxReplicas = 16; CapacityBytes = '1073741824'
}
$writerBefore = Json $slotWriter
$expectedWriter = New-VLiteHaTenantInstallerProfile @slotWriter
$count = $script:calls.Count
$dedicated = @(New-VLiteHaDedicatedTenantProfile @slot)
Assert ($dedicated.Count -eq 1 -and $script:calls.Count -eq ($count + 1)) 'Expected one slot and one offline writer app-names call.'
$slotJson = ConvertTo-Json -InputObject $dedicated[0] -Depth 32 -Compress
$decoded = $slotJson | ConvertFrom-Json -AsHashtable
Assert ($decoded.Count -eq 3 -and $decoded.principal -ceq $user -and
    (Json $decoded.writer) -ceq (Json $expectedWriter.Submission) -and
    $decoded.writer.request.name -ceq 'West US slot A' -and $decoded.writer.request.max_vectors -eq 1000) 'The slot must retain precisely the bound writer submission, slot label and ceiling.'
Assert ((Json $decoded.reader) -ceq (Json ([ordered]@{
    request_id = $otherKey
    identity = [ordered]@{ resource_id = $slot.ReaderIdentityId; client_id = $slot.ReaderClientId }
    environment_default_domain = $slot.EnvironmentDefaultDomain
    min_replicas = 1; max_replicas = 16; capacity_bytes = 1073741824
}))) 'Expected only the reader settings, with integer JSON numbers.'
Assert ((Json $slotWriter) -ceq $writerBefore) 'The writer dictionary must remain unchanged.'

$count = $script:calls.Count
foreach ($case in @(
    @('ReaderRequestId', $key, 'distinct'),
    @('ReaderRequestId', $otherKey.ToUpperInvariant(), 'ReaderRequestId'),
    @('ReaderRequestId', $otherKey.Replace('-4234-', '-5234-'), 'ReaderRequestId'),
    @('ReaderClientId', $slotWriter.WriterClientId, 'distinct'),
    @('ReaderClientId', [guid]::Empty.ToString(), 'ReaderClientId'),
    @('ReaderClientId', $slot.ReaderClientId.ToUpperInvariant(), 'ReaderClientId'),
    @('ReaderIdentityId', $slotWriter.WriterIdentityId.ToUpperInvariant(), 'distinct'),
    @('ReaderIdentityId', $slot.ReaderIdentityId.Replace('/rg-1/', '/rg-other/'), 'resource group'),
    @('ReaderIdentityId', $slot.ReaderIdentityId.Replace('/userAssignedIdentities/', '/containerApps/'), 'ReaderIdentityId'),
    @('EnvironmentDefaultDomain', 'blue-1.westus3.azurecontainerapps.io', 'EnvironmentDefaultDomain'),
    @('EnvironmentDefaultDomain', 'blue-1.internal.westus2.azurecontainerapps.io', 'EnvironmentDefaultDomain'),
    @('EnvironmentDefaultDomain', '-blue.westus2.azurecontainerapps.io', 'EnvironmentDefaultDomain'),
    @('MinReplicas', '01', 'MinReplicas'),
    @('MinReplicas', 0, 'MinReplicas'),
    @('MinReplicas', 1.0, 'MinReplicas'),
    @('MaxReplicas', 17, 'MaxReplicas'),
    @('CapacityBytes', '9e3', 'CapacityBytes'),
    @('CapacityBytes', 1073741825, 'CapacityBytes'),
    @('CapacityBytes', 9007199254740992, 'CapacityBytes'),
    @('CapacityBytes', 0, 'CapacityBytes')
)) {
    $changed = $slot.Clone()
    $changed[$case[0]] = $case[1]
    Refuses { New-VLiteHaDedicatedTenantProfile @changed } $case[2]
}
$changed = $slot.Clone()
$changed.MinReplicas = 2
$changed.MaxReplicas = 1
Refuses { New-VLiteHaDedicatedTenantProfile @changed } 'MinReplicas must not exceed MaxReplicas'

foreach ($case in @(
    @{ Edit = { param($w) $w.Remove('ArchiveBeforeAck') }; Pattern = 'ArchiveBeforeAck' },
    @{ Edit = { param($w) $w.ArchiveBeforeAck = $false }; Pattern = 'ArchiveBeforeAck' },
    @{ Edit = { param($w) $w.ArchiveBeforeAck = 'true' }; Pattern = 'ArchiveBeforeAck' },
    @{ Edit = { param($w)
        $w.DeploymentId = 'tenant_a'
        $w.ArchivePrefix = 'tenants/tenant_a/archive/'
        $w.ControlPrefix = 'tenants/tenant_a/control/'
    }; Pattern = 'DeploymentId' },
    @{ Edit = { param($w) $w.ArchivePrefix = 'tenants/tenant-ab/' }; Pattern = 'prefix' },
    @{ Edit = { param($w) $w.ControlPrefix = 'tenants/tenant-b/control/' }; Pattern = 'prefix' },
    @{ Edit = { param($w) $w.ControlPrefix = 'tenants/tenant-a/../control/' }; Pattern = 'prefix' },
    @{ Edit = { param($w) $w.ControlContainer = $w.ArchiveContainer }; Pattern = 'isolated from the archive' },
    @{ Edit = { param($w) $w.WriterIdentityId = $w.WriterIdentityId.Replace('/rg-1/', '/rg-other/') }; Pattern = 'resource group' }
)) {
    $changed = $slot.Clone()
    $changed.Writer = @{} + $slotWriter
    & $case.Edit $changed.Writer
    Refuses { New-VLiteHaDedicatedTenantProfile @changed } $case.Pattern
}
Assert ($script:calls.Count -eq $count) 'Invalid dedicated slot inputs must be refused before invoking the CLI.'
$script:replyEdit = { param($r) $r.apps.writer = 'writer-unbound' }
Refuses { New-VLiteHaDedicatedTenantProfile @slot } 'app-names returned a mismatched'
$script:replyEdit = { throw 'recorded CLI failure' }

Write-Host 'tenant-installer-profile tests passed'
