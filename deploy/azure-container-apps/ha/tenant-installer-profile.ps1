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
Optionally supply ImageRegistryServer for a private ACR pulled by the writer identity.
Supply the intended storage child and its account/share: AzureFile (SMB, ReadWrite,
the default) or, with -WriterStorageType NfsAzureFile, an NFS Azure Files child whose
expected readback is server <account>.file.core.windows.net and share /<account>/<share>.
Supply the nonsecret reader control projection target (archive_target.rs grammar:
account, container, optional coordination container, prefix); in the archive's
account it may share no container with the archive.
The profile declares the expected ARM subset; it does not read or verify Azure.

Use the returned Dashboard fields as text in the dashboard create form, under the
same principal. Submission is the equivalent REST body, not a CLI create request.
The result declares the key, bundle, startup token and five writer runtime file
references. Only the locked administrator supplies their values during delivery.
This does not qualify storage or establish that the writer can start or be routed.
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
        [AllowEmptyString()][string]$ImageRegistryServer,
        [switch]$ArchiveBeforeAck,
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
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[a-z0-9]{3,24}\z')][string]$ControlAccount,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z')][string]$ControlContainer,
        [ValidatePattern('(?-i)\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z')][string]$ControlCoordinationContainer,
        [Parameter(Mandatory)][string]$ControlPrefix,
        [ValidatePattern('(?-i)\A(?:AzureFile|NfsAzureFile)\z')][string]$WriterStorageType = 'AzureFile',
        [Parameter(Mandatory)][string]$WriterIdentityId,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')][string]$WriterClientId
    )

    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    if ($PSBoundParameters.ContainsKey('ImageRegistryServer')) {
        Assert-VLiteHaImageRegistry $ImageRegistryServer $Image
    }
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
    Assert-VLiteHaBlobPrefix $ControlPrefix 'Control'
    if ($ControlCoordinationContainer -ceq $ControlContainer) {
        throw 'ControlCoordinationContainer must differ from ControlContainer.'
    }
    # archive_target.rs projection_valid: in the archive's account, the control
    # projection shares no container with the archive.
    $archiveContainers = @($ArchiveContainer, $CoordinationContainer).Where({ $_ })
    if ($ControlAccount -ceq $ArchiveAccount -and
        @($ControlContainer, $ControlCoordinationContainer).Where({ $_ -and $_ -cin $archiveContainers }).Count) {
        throw 'The control projection must be isolated from the archive: in the same account it may share no container.'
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
    if ([guid]$WriterClientId -eq [guid]::Empty) {
        throw 'WriterClientId must not be the all-zero GUID.'
    }

    $names = Invoke-VLiteHaTenantAppNames -ServerPath $ServerPath -Arguments @(
        'tenant-deployment', 'app-names', '--key', $CreateKey, '--labels', 'writer', '--principal', $Principal
    )
    # Check the offline CLI's full binding against the server's UTF-8/NUL domains before using it.
    $operation = (Get-VLiteHaTenantTextDigest "vlite.tenant-operation/1`0$Principal`0$CreateKey").Substring(0, 32)
    $appName = 'writer-' + (Get-VLiteHaTenantTextDigest "vlite.app-name/1`0$operation`0writer").Substring(0, 16)
    $keyName = 's' + (Get-VLiteHaTenantTextDigest "vlite.seed-key/1`0$operation").Substring(0, 16) + '-g1'
    $keyReference = "$keyName@$operation"
    # Ordinal only: PowerShell's -ceq is culture-aware and ignores invisible characters.
    $same = { param($Value, [string]$Expected) $Value -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal) }
    $exactKeys = {
        param($Map, [string[]]$Expected)
        $Map -is [Collections.IDictionary] -and $Map.Count -eq $Expected.Count -and
            @($Map.Keys).Where({ $actual = $_; -not @($Expected).Where({ & $same $actual $_ }).Count }).Count -eq 0
    }
    if (-not (& $exactKeys $names @('apps', 'operation_id', 'principal', 'seed_key_reference')) -or
        -not (& $same $names['principal'] $Principal) -or
        -not (& $same $names['operation_id'] $operation) -or
        -not (& $same $names['seed_key_reference'] $keyReference) -or
        -not (& $exactKeys $names['apps'] @('writer')) -or
        -not (& $same $names['apps']['writer'] $appName)) {
        throw 'vlite-server app-names returned a mismatched principal, operation, writer name or seed key reference.'
    }
    $bundleName = 'b' + (Get-VLiteHaTenantTextDigest "vlite.seed-bundle/1`0$operation").Substring(0, 16) + '-g1'
    $tokenName = 't' + (Get-VLiteHaTenantTextDigest "vlite.seed-token/1`0$operation").Substring(0, 16) + '-g1'
    $writerId = "$appScope/containerApps/$($names.apps.writer)"
    $data = New-VLiteHaWriterDataVolume @{ WriterStorageName = $storageName; WriterStorageType = $WriterStorageType }
    $dataVolume = [ordered]@{ name = $data.name; storageType = $data.storageType; storageName = $data.storageName }
    if ($WriterStorageType -ceq 'AzureFile') { $dataVolume.mountOptions = $data.mountOptions }
    $storageReadback = if ($WriterStorageType -ceq 'NfsAzureFile') {
        [ordered]@{ nfsAzureFile = [ordered]@{ server = "$FileAccount.file.core.windows.net"; shareName = "/$FileAccount/$FileShare"; accessMode = 'ReadWrite' } }
    } else {
        [ordered]@{ azureFile = [ordered]@{ accountName = $FileAccount; shareName = $FileShare; accessMode = 'ReadWrite' } }
    }
    $dataMount = [ordered]@{ volumeName = $data.name; mountPath = '/data' }
    $tokenMount = $script:VLiteHaBackendTokenMount
    $tokenVolume = $script:VLiteHaBackendTokenVolume
    $tokenFile = $script:VLiteHaBackendTokenPath
    $runtimeFiles = foreach ($file in 'trust.json', 'public-keys.json', 'control-target.json', 'archive-target.json', 'archive-policy.json') {
        $name = 'r' + (Get-VLiteHaTenantTextDigest "vlite.seed-runtime/1`0$operation`0$file").Substring(0, 16) + '-g1'
        [ordered]@{ secretRef = $name; path = $file }
    }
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
                    volumeMounts = @(
                        $dataMount
                        [ordered]@{ volumeName = $tokenVolume; mountPath = $tokenMount }
                        [ordered]@{ volumeName = 'vlite-runtime'; mountPath = '/run/vlite' }
                    )
                })
                initContainers = @([ordered]@{
                    name = 'seed-install'; image = $Image; command = $command; resources = $compute; env = $keyEnv
                    args = @('tenant-deployment', 'seed-install', '--operation', $operation)
                    volumeMounts = @($dataMount, [ordered]@{ volumeName = 'seed-install'; mountPath = '/run/vlite-seed' })
                })
                volumes = @(
                    $dataVolume
                    [ordered]@{ name = 'seed-install'; storageType = 'Secret'; secrets = @([ordered]@{ secretRef = $bundleName; path = 'bundle.json' }) }
                    [ordered]@{ name = $tokenVolume; storageType = 'Secret'; secrets = @([ordered]@{ secretRef = $tokenName; path = $tokenFile }) }
                    [ordered]@{ name = 'vlite-runtime'; storageType = 'Secret'; secrets = $runtimeFiles }
                )
            }
        }
    }
    if ($ArchiveBeforeAck) {
        $writer.properties.template.containers[0].args += '--archive-before-ack'
    }
    if ($PSBoundParameters.ContainsKey('ImageRegistryServer')) {
        Add-VLiteHaImageRegistry @{ ImageRegistryServer = $ImageRegistryServer } $writer.properties.configuration $WriterIdentityId
    }
    $profile = [ordered]@{
        resources = @(
            [ordered]@{ id = $writerId; ownership = 'owned'; body = $writer }
            [ordered]@{ id = $StorageId; ownership = 'verified'; body = [ordered]@{ properties = $storageReadback } }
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
    $projection = [ordered]@{ account = $ControlAccount; container = $ControlContainer }
    if ($ControlCoordinationContainer) { $projection.coordination_container = $ControlCoordinationContainer }
    $projection.prefix = $ControlPrefix
    $archive.control_projection = $projection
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

function New-VLiteHaDedicatedTenantProfile {
    <#
    .SYNOPSIS
    Builds one nonsecret preallocated slot for the controller's dedicated_aca_profiles.
    .DESCRIPTION
    Writer contains the installer profile parameters, with ArchiveBeforeAck explicitly
    enabled. TenantName is the slot display label; the administrator enters the
    actual tenant name later. Optional MaxVectors is an operator ceiling.
    This declares bindings only; it does not contact Azure or authorize ARM actions.
    #>
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory)][Collections.IDictionary]$Writer,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z')][string]$ReaderRequestId,
        [Parameter(Mandatory)][string]$ReaderIdentityId,
        [Parameter(Mandatory)][ValidatePattern('(?-i)\A[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}\z')][string]$ReaderClientId,
        [Parameter(Mandatory)][string]$EnvironmentDefaultDomain,
        [Parameter(Mandatory)][object]$MinReplicas,
        [Parameter(Mandatory)][object]$MaxReplicas,
        [Parameter(Mandatory)][object]$CapacityBytes
    )

    $writerParams = [hashtable]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($parameterName in $Writer.psbase.Keys) {
        if ($parameterName -isnot [string] -or $writerParams.ContainsKey($parameterName)) {
            throw 'Writer requires unique parameter names as string keys.'
        }
        $writerParams.Add($parameterName, $Writer[$parameterName])
    }
    Assert-VLiteHaFlag $writerParams 'ArchiveBeforeAck' -Required

    if ([string]::Equals($ReaderRequestId, [string]$writerParams['CreateKey'], [StringComparison]::Ordinal)) {
        throw 'ReaderRequestId and Writer.CreateKey must be distinct.'
    }
    if ([guid]$ReaderClientId -eq [guid]::Empty) {
        throw 'ReaderClientId must not be the all-zero GUID.'
    }
    if ([string]::Equals($ReaderClientId, [string]$writerParams['WriterClientId'], [StringComparison]::Ordinal)) {
        throw 'ReaderClientId and Writer.WriterClientId must be distinct.'
    }

    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $scope = "/subscriptions/$guid/resourcegroups/[a-z0-9_.()-]{1,90}(?<!\.)/providers"
    $identityPattern = "\A(?<scope>$scope)/microsoft\.managedidentity/userassignedidentities/[a-z0-9][a-z0-9_-]{2,127}\z"
    $readerScope = [regex]::Match($ReaderIdentityId.ToLowerInvariant(), $identityPattern)
    if ($ReaderIdentityId -cnotmatch '\A[\x21-\x7e]+\z' -or -not $readerScope.Success) {
        throw 'ReaderIdentityId must be a user-assigned managed identity resource ID.'
    }
    $environment = [regex]::Match(([string]$writerParams['EnvironmentId']).ToLowerInvariant(), "\A(?<scope>$scope)/")
    $writerIdentityId = [string]$writerParams['WriterIdentityId']
    $writerScope = [regex]::Match($writerIdentityId.ToLowerInvariant(), $identityPattern)
    if (-not $environment.Success -or -not $writerScope.Success -or
        -not [string]::Equals($environment.Groups['scope'].Value, $readerScope.Groups['scope'].Value, [StringComparison]::Ordinal) -or
        -not [string]::Equals($environment.Groups['scope'].Value, $writerScope.Groups['scope'].Value, [StringComparison]::Ordinal)) {
        throw 'ReaderIdentityId and Writer.WriterIdentityId must be in the dedicated environment resource group.'
    }
    if ([string]::Equals($ReaderIdentityId, $writerIdentityId, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'ReaderIdentityId and Writer.WriterIdentityId must be distinct.'
    }

    $label = '[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?'
    $domain = [regex]::Match($EnvironmentDefaultDomain, "\A$label\.(?<region>[a-z][a-z0-9]{0,62})\.azurecontainerapps\.io\z")
    if (-not $domain.Success -or
        -not [string]::Equals($domain.Groups['region'].Value, [string]$writerParams['Location'], [StringComparison]::Ordinal)) {
        throw 'EnvironmentDefaultDomain must be an ACA environment default domain in the writer region.'
    }

    $limits = @{ MinReplicas = 16; MaxReplicas = 16; CapacityBytes = 1073741824 }
    $numbers = @{ MinReplicas = $MinReplicas; MaxReplicas = $MaxReplicas; CapacityBytes = $CapacityBytes }
    foreach ($field in 'MinReplicas', 'MaxReplicas', 'CapacityBytes') {
        $value = $numbers[$field]
        if (($value -isnot [string] -and ($value -is [Enum] -or [Type]::GetTypeCode($value.GetType()) -notin
            @('Byte', 'SByte', 'Int16', 'UInt16', 'Int32', 'UInt32', 'Int64', 'UInt64'))) -or
            [string]$value -cnotmatch '\A[1-9][0-9]{0,15}\z') {
            throw "$field must be a canonical positive integer."
        }
        Assert-VLiteHaInteger $numbers $field 1 $limits[$field]
    }
    if ([int]$MinReplicas -gt [int]$MaxReplicas) {
        throw 'MinReplicas must not exceed MaxReplicas.'
    }

    if ($writerParams['DeploymentId'] -isnot [string] -or
        $writerParams['DeploymentId'] -cnotmatch '\A[a-z0-9][a-z0-9-]{0,62}\z') {
        throw 'Writer.DeploymentId must match the HA projection grammar: ^[a-z0-9][a-z0-9-]{0,62}$.'
    }
    $namespace = "tenants/$($writerParams['DeploymentId'])/"
    foreach ($field in 'ArchivePrefix', 'ControlPrefix') {
        if (-not ([string]$writerParams[$field]).StartsWith($namespace, [StringComparison]::Ordinal)) {
            throw "Writer.$field must use the preallocated tenants/<DeploymentId>/ prefix."
        }
    }
    $built = New-VLiteHaTenantInstallerProfile @writerParams
    [ordered]@{
        principal = $built.Principal
        writer = $built.Submission
        reader = [ordered]@{
            request_id = $ReaderRequestId
            identity = [ordered]@{ resource_id = $ReaderIdentityId; client_id = $ReaderClientId }
            environment_default_domain = $EnvironmentDefaultDomain
            min_replicas = [int]$MinReplicas
            max_replicas = [int]$MaxReplicas
            capacity_bytes = [long]$CapacityBytes
        }
    }
}
