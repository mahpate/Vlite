#Requires -Version 7.2

. (Join-Path $PSScriptRoot 'templates.ps1')
. (Join-Path $PSScriptRoot 'secret-materialization.ps1')

function Get-VLiteHaTenantTextDigest([string]$Text) {
    Get-VLiteHaSha256Hex ([Text.Encoding]::UTF8.GetBytes($Text))
}

function Invoke-VLiteHaTenantAppNames([string]$ServerPath, [string[]]$Arguments) {
    if (-not [IO.Path]::IsPathFullyQualified($ServerPath) -or
        [IO.Path]::GetFileName($ServerPath) -notin @('vlite-server', 'vlite-server.exe') -or
        -not (Test-Path -LiteralPath $ServerPath -PathType Leaf)) {
        throw 'ServerPath must name the trusted local vlite-server executable by absolute path.'
    }
    $failure = 'The offline vlite-server app-names command failed; no profile was built.'
    try {
        $output = @(& $ServerPath @Arguments 2>$null)
        $ok = $?
    } catch { throw $failure }
    if (-not $ok -or $output.Count -eq 0) { throw $failure }
    try { ($output -join "`n") | ConvertFrom-Json -AsHashtable -ErrorAction Stop } catch { throw $failure }
}

<#
.SYNOPSIS
Builds the non-secret profile and create inputs for one dashboard tenant writer.
.DESCRIPTION
Pass the signed-in administrator's principal (user:<32 lowercase hex> or admin_token,
not the token itself) and the lowercase v4 UUID to use in Planned request UUID.
Supply a trusted local server executable and a digest already verified to be for the
Linux writer image. ImagePlatform is an operator assertion, not image verification.
Supply the intended AzureFile (SMB, ReadWrite) storage child and its account/share.
The profile declares the expected ARM subset; it does not read or verify Azure.

Use the returned Dashboard fields as text in the dashboard create form, under the
same principal. Submission is the equivalent REST body, not a CLI create request.
The result declares only the key, bundle and startup-token references supported by
installer key delivery. It supplies no gateway trust or archive runtime files, no
storage qualification, and does not establish that the writer can start or be routed.
#>
function New-VLiteHaTenantInstallerProfile {
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory)][string]$ServerPath,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A(?:user:[0-9a-f]{32}|admin_token)\z')][string]$Principal,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z')][string]$CreateKey,
        [Parameter(Mandatory)][string]$TenantName,
        [ValidatePattern('\A[1-9][0-9]{0,15}\z')][string]$MaxVectors,
        [Parameter(Mandatory)][string]$Dimensions,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\Alinux/amd64\z')][string]$ImagePlatform,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[a-z0-9][a-z0-9./:_-]*@sha256:[0-9a-f]{64}\z')][string]$Image,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[a-z0-9]+\z')][string]$Location,
        [Parameter(Mandatory)][string]$EnvironmentId,
        [Parameter(Mandatory)][string]$StorageId,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[a-z0-9]{3,24}\z')][string]$FileAccount,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z')][string]$FileShare,
        [Parameter(Mandatory)][ValidatePattern('\A[a-zA-Z0-9][a-zA-Z0-9_.-]{0,63}(?<!\.)\z')][string]$DeploymentId,
        [Parameter(Mandatory)][string]$ArchiveGeneration,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[a-z0-9]{3,24}\z')][string]$ArchiveAccount,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z')][string]$ArchiveContainer,
        [ValidatePattern('(?-i)\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z')][string]$CoordinationContainer,
        [Parameter(Mandatory)][string]$ArchivePrefix,
        [Parameter(Mandatory)][string]$WriterIdentityId,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')][string]$WriterClientId
    )

    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    if ($TenantName -match '\p{Cc}' -or $utf8.GetByteCount($TenantName) -gt 64) {
        throw 'TenantName must be 1..64 UTF-8 bytes without control characters.'
    }
    Assert-VLiteHaInteger @{ Dimensions = $Dimensions } 'Dimensions' 1 65536
    Assert-VLiteHaInteger @{ ArchiveGeneration = $ArchiveGeneration } 'ArchiveGeneration' 1 1000000
    if ($PSBoundParameters.ContainsKey('MaxVectors')) {
        Assert-VLiteHaInteger @{ MaxVectors = $MaxVectors } 'MaxVectors' 1 9007199254740991
    }
    Assert-VLiteHaBlobPrefix $ArchivePrefix 'Archive'
    if ($CoordinationContainer -ceq $ArchiveContainer) {
        throw 'CoordinationContainer must differ from ArchiveContainer.'
    }

    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $group = '[a-z0-9_.()-]{1,90}(?<!\.)'
    $scope = "/subscriptions/$guid/resourceGroups/$group/providers"
    $resourceName = '[a-z0-9](?:[a-z0-9_.-]{0,62}[a-z0-9])?'
    if ($EnvironmentId -notmatch "\A(?<scope>$scope/Microsoft\.App)/managedEnvironments/(?<name>$resourceName)\z" -or
        $Matches.name -in $script:VLiteHaSingletonNames) {
        throw 'EnvironmentId must name a dedicated Microsoft.App managed environment.'
    }
    $appScope = $Matches.scope
    if ($StorageId -notmatch "\A$([regex]::Escape($EnvironmentId))/storages/(?<name>$resourceName)\z" -or
        $Matches.name -in $script:VLiteHaSingletonNames) {
        throw 'StorageId must name a dedicated storage child of EnvironmentId.'
    }
    $storageName = $Matches.name
    if ($WriterIdentityId -notmatch "\A$scope/Microsoft\.ManagedIdentity/userAssignedIdentities/[a-z0-9][a-z0-9_-]{2,127}\z") {
        throw 'WriterIdentityId must be a user-assigned managed identity resource ID.'
    }

    $names = Invoke-VLiteHaTenantAppNames -ServerPath $ServerPath -Arguments @(
        'tenant-deployment', 'app-names', '--key', $CreateKey, '--labels', 'writer', '--principal', $Principal
    )
    # Check the offline CLI's full binding against the server's UTF-8/NUL domains before using it.
    $operation = (Get-VLiteHaTenantTextDigest "vlite.tenant-operation/1`0$Principal`0$CreateKey").Substring(0, 32)
    $appName = 'writer-' + (Get-VLiteHaTenantTextDigest "vlite.app-name/1`0$operation`0writer").Substring(0, 16)
    $keyName = 's' + (Get-VLiteHaTenantTextDigest "vlite.seed-key/1`0$operation").Substring(0, 16) + '-g1'
    $keyReference = "$keyName@$operation"
    if ($names -isnot [Collections.IDictionary] -or $names.Count -ne 4 -or
        (@($names.Keys | Sort-Object -CaseSensitive) -join ',') -cne 'apps,operation_id,principal,seed_key_reference' -or
        $names.principal -isnot [string] -or $names.principal -cne $Principal -or
        $names.operation_id -isnot [string] -or $names.operation_id -cne $operation -or
        $names.seed_key_reference -isnot [string] -or $names.seed_key_reference -cne $keyReference -or
        $names.apps -isnot [Collections.IDictionary] -or $names.apps.Count -ne 1 -or
        (@($names.apps.Keys) -join ',') -cne 'writer' -or
        $names.apps.writer -isnot [string] -or $names.apps.writer -cne $appName) {
        throw 'vlite-server app-names returned a mismatched principal, operation, writer name or seed key reference.'
    }
    $bundleName = 'b' + (Get-VLiteHaTenantTextDigest "vlite.seed-bundle/1`0$operation").Substring(0, 16) + '-g1'
    $tokenName = 't' + (Get-VLiteHaTenantTextDigest "vlite.seed-token/1`0$operation").Substring(0, 16) + '-g1'
    $writerId = "$appScope/containerApps/$($names.apps.writer)"
    $data = New-VLiteHaWriterDataVolume @{ WriterStorageName = $storageName }
    $dataMount = [ordered]@{ volumeName = $data.name; mountPath = '/data' }
    $tokenMount = $script:VLiteHaBackendTokenMount
    $tokenVolume = $script:VLiteHaBackendTokenVolume
    $tokenFile = $script:VLiteHaBackendTokenPath
    $keyEnv = @([ordered]@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keyName })
    $command = @('/usr/local/bin/vlite-server')
    $compute = [ordered]@{ cpu = 0.5; memory = '1Gi' }
    $writer = [ordered]@{
        name = $names.apps.writer
        location = $Location
        identity = [ordered]@{ type = 'UserAssigned'; userAssignedIdentities = @{ $WriterIdentityId = @{} } }
        properties = [ordered]@{
            environmentId = $EnvironmentId
            configuration = [ordered]@{
                activeRevisionsMode = 'Single'
                ingress = [ordered]@{ external = $false; targetPort = 8080; transport = 'http'; allowInsecure = $false }
            }
            template = [ordered]@{
                scale = [ordered]@{ minReplicas = 1; maxReplicas = 1 }
                containers = @([ordered]@{
                    name = 'vlite'; image = $Image; command = $command; resources = $compute; env = $keyEnv
                    args = @('/data/vectors.vlite', '--serve-mode', 'writer', '--bind', '0.0.0.0:8080', '--allow-remote',
                        '--gateway-trust-file', '/run/vlite/trust.json', '--token-file', "$tokenMount/$tokenFile",
                        '--durability', 'full', '--authority-target-file', '/run/vlite/archive-target.json',
                        '--archive-policy-file', '/run/vlite/archive-policy.json')
                    volumeMounts = @($dataMount, [ordered]@{ volumeName = $tokenVolume; mountPath = $tokenMount })
                })
                initContainers = @([ordered]@{
                    name = 'seed-install'; image = $Image; command = $command; resources = $compute; env = $keyEnv
                    args = @('tenant-deployment', 'seed-install', '--operation', $operation)
                    volumeMounts = @($dataMount, [ordered]@{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' })
                })
                volumes = @(
                    [ordered]@{ name = $data.name; storageType = $data.storageType; storageName = $data.storageName; mountOptions = $data.mountOptions }
                    [ordered]@{ name = 'seed-install'; storageType = 'Secret'; secrets = @([ordered]@{ secretRef = $bundleName; path = 'bundle.json' }) }
                    [ordered]@{ name = $tokenVolume; storageType = 'Secret'; secrets = @([ordered]@{ secretRef = $tokenName; path = $tokenFile }) }
                )
            }
        }
    }
    $profile = [ordered]@{
        resources = @(
            [ordered]@{ id = $writerId; ownership = 'owned'; body = $writer }
            [ordered]@{ id = $StorageId; ownership = 'verified'; body = [ordered]@{
                properties = [ordered]@{ azureFile = [ordered]@{ accountName = $FileAccount; shareName = $FileShare; accessMode = 'ReadWrite' } }
            } }
        )
        seed_configuration = [ordered]@{
            dimensions = [int]$Dimensions
            encryption = [ordered]@{ mode = 'secret_reference'; secretRef = $names.seed_key_reference }
        }
    }
    $archive = [ordered]@{
        deployment_id = $DeploymentId; generation = [int]$ArchiveGeneration; account = $ArchiveAccount
        container = $ArchiveContainer; prefix = $ArchivePrefix
        writer_identities = @([ordered]@{ resource_id = $WriterIdentityId; client_id = $WriterClientId })
    }
    if ($CoordinationContainer) { $archive.coordination_container = $CoordinationContainer }
    $profileText = ConvertTo-Json -InputObject $profile -Depth 20 -Compress
    $initialization = '{"mode":"empty"}'
    $request = [ordered]@{
        kind = 'create'; name = $TenantName
        writer_profile = Get-VLiteHaTenantTextDigest $profileText
        initialization = Get-VLiteHaTenantTextDigest $initialization
        resources = @($profile.resources.id)
        secret_versions = @($names.seed_key_reference)
        archive_target = $archive
    }
    if ($MaxVectors) { $request.max_vectors = [long]$MaxVectors }
    [ordered]@{
        Principal = $Principal
        OperationId = $operation
        Dashboard = [ordered]@{
            name = $TenantName; maxVectors = $MaxVectors; writer = $profileText; initialization = $initialization
            resources = $request.resources -join "`n"; secrets = $names.seed_key_reference
            archiveRequestId = $CreateKey; archiveTarget = ConvertTo-Json -InputObject $archive -Depth 6 -Compress
        }
        Submission = [ordered]@{ idempotency_key = $CreateKey; request = $request; contents = @($profileText, $initialization) }
    }
}
