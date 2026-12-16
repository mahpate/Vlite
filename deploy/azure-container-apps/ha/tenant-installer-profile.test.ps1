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
Assert ((Json $main.volumeMounts) -ceq '[{"volumeName":"vlite-data","mountPath":"/data"},{"volumeName":"vlite-token","mountPath":"/run/vlite-token"}]' -and
    (Json $init.volumeMounts) -ceq '[{"volumeName":"vlite-data","mountPath":"/data"},{"volumeName":"seed-install","mountPath":"/run/vlite-seed"}]') 'Main and init must share only the /data mount; token and bundle are separate.'
Assert ((Json $template.volumes) -ceq ('[{"name":"vlite-data","storageType":"AzureFile","storageName":"tenant-a-data","mountOptions":"uid=10001,gid=10001,file_mode=0600,dir_mode=0700"},' +
    '{"name":"seed-install","storageType":"Secret","secrets":[{"secretRef":"bf89ad9a52ea90908-g1","path":"bundle.json"}]},' +
    '{"name":"vlite-token","storageType":"Secret","secrets":[{"secretRef":"tc99cc275528a3089-g1","path":"backend.token"}]}]')) 'Expected exactly the verified storage child and the generated bundle and token volumes.'
Assert (-not $owned.body.properties.configuration.Contains('secrets') -and $form.writer -cnotmatch '"value"|"accountKey"|VLITE_AUTH_TOKEN') 'Profile contains extra secret material.'

$hash = Get-FileHash -InputStream ([IO.MemoryStream]::new([Text.Encoding]::UTF8.GetBytes($form.writer)))
Assert ($plan.Principal -ceq $user -and $plan.OperationId -ceq $operation -and
    $submit.idempotency_key -ceq $key -and $form.archiveRequestId -ceq $key -and
    $request.kind -ceq 'create' -and $request.name -ceq 'Contoso' -and $request.max_vectors -eq 1000 -and
    $request.writer_profile -ceq $hash.Hash.ToLowerInvariant() -and
    $request.initialization -ceq 'f47759c8ab98ab18e8e4ec62a359342097106147b22eee50871ab614bfd21686' -and
    (Json $submit.contents) -ceq (Json @($form.writer, '{"mode":"empty"}')) -and
    ($request.resources -join "`n") -ceq "$writerId`n$storageId" -and $form.resources -ceq "$writerId`n$storageId" -and
    (Json $request.secret_versions) -ceq (Json @($reference)) -and $form.secrets -ceq $reference) 'Create inputs drifted from the exact profile, inventory, empty initialization, or sole key version.'
Assert ((Json ($form.archiveTarget | ConvertFrom-Json -AsHashtable)) -ceq (Json $request.archive_target) -and
    $request.archive_target.writer_identities[0].resource_id -ceq $params.WriterIdentityId -and
    $request.archive_target.writer_identities[0].client_id -ceq $params.WriterClientId -and
    $request.archive_target.coordination_container -ceq 'coordination') 'Dashboard and REST must use the same archive binding.'
Assert ((Json (New-VLiteHaTenantInstallerProfile @params)) -ceq (Json $plan)) 'The same inputs must give identical retained text and digests.'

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
    @('Image', 'example.azurecr.io/vlite:latest', 'Image'),
    @('ImagePlatform', 'windows/amd64', 'ImagePlatform'),
    @('Dimensions', '65537', 'Dimensions'),
    @('Dimensions', '1.5', 'Dimensions'),
    @('MaxVectors', '9007199254740992', 'MaxVectors'),
    @('ArchivePrefix', 'tenant/../escape/', 'prefix'),
    @('CoordinationContainer', 'archive', 'CoordinationContainer'),
    @('WriterStorageType', 'NfsAzureFile', 'WriterStorageType'),
    @('SecretVersions', @('other-secret'), 'SecretVersions'),
    @('TrustFile', 'trust.json', 'TrustFile')
)) {
    $changed = $params.Clone()
    $changed[$case[0]] = $case[1]
    Refuses { New-VLiteHaTenantInstallerProfile @changed } $case[2]
}
Assert ($script:calls.Count -eq $count) 'Invalid inputs must be refused before invoking the CLI.'

foreach ($edit in @(
    { param($r) $r.principal = 'cli:tenant-deployment' },
    { param($r) $r.operation_id = 'a8b7231693290a11f60e107d250f41b8' },
    { param($r) $r.apps.writer = 'writer-16166f708eb605e2' },
    { param($r) $r.seed_key_reference = $r.seed_key_reference.Replace('-g1', '-g2') },
    { param($r) $r.apps['reader'] = 'reader-0a122a57700e56c7' },
    { param($r) $r['token'] = 'unexpected' }
)) {
    $script:replyEdit = $edit
    Refuses { New-VLiteHaTenantInstallerProfile @params } 'app-names returned a mismatched'
}
$script:replyEdit = { throw 'recorded CLI failure' }
Refuses { New-VLiteHaTenantInstallerProfile @params } 'recorded CLI failure'

Write-Host 'tenant-installer-profile tests passed'
