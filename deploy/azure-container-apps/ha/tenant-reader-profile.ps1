#Requires -Version 7.2

. (Join-Path $PSScriptRoot 'templates.ps1')

function New-VLiteHaTenantReaderProfile {
    <#
    .SYNOPSIS
    Builds the retained reader inputs for a new writer-only HA tenant, offline.
    .DESCRIPTION
    Supply the record-bound Archive and ControlProjection as dictionaries with
    account, container, prefix and optional coordination_container. Supply every
    WriterIdentities entry as a dictionary with resource_id and client_id.
    GatewayVerificationBundle is a parsed public bundle, not a path or a signer.
    For a scale request supply a fresh RequestId and the original reader's
    ReaderCreateOperation. Only the replica bounds may change.
    IncludeSubmission also returns Submission, the request object the dashboard
    POSTs to Path for this request: RequestId as the idempotency key (so,
    submitted as Principal, the server's operation is OperationId), the
    set_readers fleet with each document's SHA-256, and the two documents. It
    builds the body only; it sends nothing and approves nothing.
    With IncludeSubmission, supply ApprovalArchiveGeneration from the writer's
    archive binding to also prepare a separate ApprovalDraft for operator review.
    This is not the reader secret generation.
    Supply either an explicit private Endpoint or EnvironmentDefaultDomain to derive
    the ACA internal endpoint from the operation-bound app name. These and the
    identity bindings are declarations, not verified here.
    Optionally supply ImageRegistryServer for a private ACR pulled by the reader identity.
    #>
    [CmdletBinding(PositionalBinding = $false)]
    param(
        [Parameter(Mandatory)][string]$TenantId,
        [Parameter(Mandatory)][string]$Principal,
        [Parameter(Mandatory)][string]$RequestId,
        [object]$ReaderCreateOperation,
        [Parameter(Mandatory)][string]$EnvironmentId,
        [Parameter(Mandatory)][string]$Location,
        [object]$Endpoint,
        [object]$EnvironmentDefaultDomain,
        [Parameter(Mandatory)][string]$Image,
        [AllowEmptyString()][string]$ImageRegistryServer,
        [Parameter(Mandatory)][string]$ProjectionDeploymentId,
        [Parameter(Mandatory)][object]$Generation,
        [Parameter(Mandatory)][object]$MinReplicas,
        [Parameter(Mandatory)][object]$MaxReplicas,
        [Parameter(Mandatory)][object]$Cpu,
        [Parameter(Mandatory)][string]$Memory,
        [Parameter(Mandatory)][object]$CapacityBytes,
        [Parameter(Mandatory)][object]$StalenessBoundMs,
        [Parameter(Mandatory)][object]$ReaderPollIntervalMs,
        [Parameter(Mandatory)][System.Collections.IDictionary]$Archive,
        [Parameter(Mandatory)][System.Collections.IDictionary]$ControlProjection,
        [Parameter(Mandatory)][string]$ReaderIdentityResourceId,
        [Parameter(Mandatory)][string]$ReaderIdentityClientId,
        [Parameter(Mandatory)][System.Collections.IDictionary[]]$WriterIdentities,
        [Parameter(Mandatory)][System.Collections.IDictionary]$GatewayVerificationBundle,
        [string]$ReadRouting = 'writer_only',
        [switch]$IncludeSubmission,
        [object]$ApprovalArchiveGeneration
    )

    function Assert-Syntax($Value, [string]$Pattern, [string]$Field) {
        if ($Value -isnot [string] -or $Value -cnotmatch $Pattern) {
            throw "Invalid reader profile field: $Field."
        }
    }

    function Assert-Keys($Value, [string[]]$Required, [string[]]$Optional = @()) {
        if ($Value -isnot [System.Collections.IDictionary]) { throw 'Expected a reader profile dictionary.' }
        $allowed = [Collections.Generic.HashSet[string]]::new([string[]]($Required + $Optional), [StringComparer]::Ordinal)
        $present = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($key in $Value.psbase.Keys) {
            if ($key -isnot [string] -or -not $allowed.Contains($key) -or -not $present.Add($key)) {
                throw 'Unexpected reader profile dictionary field.'
            }
        }
        foreach ($key in $Required) {
            if (-not $present.Contains($key)) { throw "Missing reader profile field: $key." }
        }
    }

    function Get-Unsigned($Value, [uint64]$Limit, [string]$Field) {
        if (($Value -isnot [byte] -and $Value -isnot [sbyte] -and
             $Value -isnot [int16] -and $Value -isnot [uint16] -and
             $Value -isnot [int32] -and $Value -isnot [uint32] -and
             $Value -isnot [int64] -and $Value -isnot [uint64]) -or $Value -lt 1 -or $Value -gt $Limit) {
            throw "$Field must be a positive integer within the supported bound."
        }
        [uint64]$Value
    }

    function Get-Digest([string[]]$Parts) {
        $bytes = [Text.Encoding]::UTF8.GetBytes([string]::Join([char]0, $Parts))
        [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
    }

    $guid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
    $armScope = "/subscriptions/$guid/resourcegroups/[a-z0-9_.()-]{0,89}[a-z0-9_()-]/providers"
    $identityPattern = "\A$armScope/microsoft\.managedidentity/userassignedidentities/[a-z0-9][a-z0-9_-]{2,127}\z"
    function Assert-Identity([string]$ResourceId, [string]$ClientId) {
        Assert-Syntax $ResourceId '\A[\x21-\x7e]+\z' 'identity resource_id'
        Assert-Syntax $ResourceId.ToLowerInvariant() $identityPattern 'identity resource_id'
        Assert-Syntax $ClientId "\A$guid\z" 'identity client_id'
        if ([guid]$ClientId -eq [guid]::Empty) {
            throw 'The managed identity client_id must not be the all-zero GUID.'
        }
    }

    Assert-Syntax $TenantId '\A[0-9a-f]{32}\z' 'TenantId'
    Assert-Syntax $Principal '\A(?:admin_token|user:[0-9a-f]{32})\z' 'Principal'
    Assert-Syntax $RequestId '\A[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\z' 'RequestId'
    Assert-Syntax $ReadRouting '\Awriter_only\z' 'ReadRouting'
    Assert-Syntax $EnvironmentId '\A[\x21-\x7e]+\z' 'EnvironmentId'
    Assert-Syntax $EnvironmentId.ToLowerInvariant() "\A$armScope/microsoft\.app/managedenvironments/[a-z0-9](?:[a-z0-9_.-]{0,62}[a-z0-9])?\z" 'EnvironmentId'
    Assert-Syntax $Location '\A[a-z][a-z0-9]{0,63}\z' 'Location'
    $component = '[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*'
    $imagePattern = "\A$component(?::(?<registryPort>[1-9][0-9]{0,4})(?=/))?(?:/$component)*@sha256:[0-9a-f]{64}\z"
    $pinned = [regex]::Match($Image, $imagePattern)
    if (-not $pinned.Success -or [int]$pinned.Groups['registryPort'].Value -gt 65535) {
        throw 'Image must be a repository pinned by a lowercase sha256 digest.'
    }
    if ($PSBoundParameters.ContainsKey('ImageRegistryServer')) {
        Assert-VLiteHaImageRegistry $ImageRegistryServer $Image
    }
    Assert-Syntax $ProjectionDeploymentId '\A[a-z0-9][a-z0-9-]{0,62}\z' 'ProjectionDeploymentId'
    Assert-Syntax $Memory '\A(?!0(?:\.0{1,9})?(?:Mi|Gi)\z)(?:0|[1-9][0-9]{0,8})(?:\.[0-9]{1,9})?(?:Mi|Gi)\z' 'Memory'

    $label = '[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?'
    $internal = $PSBoundParameters.ContainsKey('EnvironmentDefaultDomain')
    if ($internal -eq $PSBoundParameters.ContainsKey('Endpoint')) {
        throw 'Supply exactly one of Endpoint and EnvironmentDefaultDomain.'
    }
    if ($internal) {
        Assert-Syntax $Location '\A[a-z][a-z0-9]{0,62}\z' 'Location'
        Assert-Syntax $EnvironmentDefaultDomain "\A$label\.$Location\.azurecontainerapps\.io\z" 'EnvironmentDefaultDomain'
    } else {
        if ($Endpoint -isnot [string]) {
            throw 'Endpoint must be an explicit, non-generated private HTTPS origin.'
        }
        $explicitOrigin = [regex]::Match($Endpoint, "\Ahttps://(?<dns>$label(?:\.$label)+)(?::(?<port>[1-9][0-9]{0,4}))?\z")
        $dns = $explicitOrigin.Groups['dns'].Value
        $port = $explicitOrigin.Groups['port'].Value
        if (-not $explicitOrigin.Success -or $dns.Length -gt 253 -or ($dns.Split('.')[-1] -cnotmatch '[a-z]') -or
            $dns -ceq 'azurecontainerapps.io' -or $dns.EndsWith('.azurecontainerapps.io', [StringComparison]::Ordinal) -or
            ($port -and ([int]$port -eq 443 -or [int]$port -gt 65535))) {
            throw 'Endpoint must be an explicit, non-generated private HTTPS origin.'
        }
    }

    $Generation = Get-Unsigned $Generation 9999 'Generation' # archive-target-g<N> must fit 20 characters.
    if ($PSBoundParameters.ContainsKey('ApprovalArchiveGeneration')) {
        if (-not $IncludeSubmission) { throw 'ApprovalArchiveGeneration requires IncludeSubmission.' }
        $ApprovalArchiveGeneration = Get-Unsigned $ApprovalArchiveGeneration 1000000 'ApprovalArchiveGeneration'
    }
    $generationText = $Generation.ToString([Globalization.CultureInfo]::InvariantCulture)
    $MinReplicas = Get-Unsigned $MinReplicas ([uint32]::MaxValue) 'MinReplicas'
    $MaxReplicas = Get-Unsigned $MaxReplicas ([uint32]::MaxValue) 'MaxReplicas'
    if ($MinReplicas -gt $MaxReplicas) { throw 'MinReplicas must not exceed MaxReplicas.' }
    if ($Cpu -isnot [ValueType] -or $Cpu -is [bool] -or $Cpu -is [char] -or $Cpu -is [Enum] -or
        $Cpu -isnot [IConvertible] -or
        [Type]::GetTypeCode($Cpu.GetType()) -notin @('Byte', 'SByte', 'Int16', 'UInt16', 'Int32', 'UInt32', 'Int64', 'UInt64', 'Single', 'Double', 'Decimal') -or
        -not [double]::IsFinite([double]$Cpu) -or [double]$Cpu -le 0) {
        throw 'Cpu must be a finite positive number.'
    }
    $CapacityBytes = Get-Unsigned $CapacityBytes 1073741824 'CapacityBytes'
    $StalenessBoundMs = Get-Unsigned $StalenessBoundMs 3600000 'StalenessBoundMs'
    $ReaderPollIntervalMs = Get-Unsigned $ReaderPollIntervalMs ($StalenessBoundMs - 1) 'ReaderPollIntervalMs'

    Assert-Identity $ReaderIdentityResourceId $ReaderIdentityClientId
    if ($WriterIdentities.Count -lt 1 -or $WriterIdentities.Count -gt 16) {
        throw 'Supply one to sixteen distinct writer identities.'
    }
    $resourcesSeen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $clientsSeen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    [void]$resourcesSeen.Add($ReaderIdentityResourceId)
    [void]$clientsSeen.Add($ReaderIdentityClientId)
    foreach ($writer in $WriterIdentities) {
        Assert-Keys $writer @('resource_id', 'client_id')
        if ($writer.resource_id -isnot [string] -or $writer.client_id -isnot [string]) {
            throw 'Writer identity fields must be strings.'
        }
        Assert-Identity $writer.resource_id $writer.client_id
        if (-not $resourcesSeen.Add($writer.resource_id) -or -not $clientsSeen.Add($writer.client_id)) {
            throw 'Reader and writer identities must be distinct by both ARM resource ID and client ID.'
        }
    }

    function Get-StorageTarget($Target) {
        Assert-Keys $Target @('account', 'container', 'prefix') @('coordination_container')
        Assert-Syntax $Target.account '\A[a-z0-9]{3,24}\z' 'storage account'
        $containerPattern = '\A(?!.*--)[a-z0-9][a-z0-9-]{1,61}[a-z0-9]\z'
        Assert-Syntax $Target.container $containerPattern 'storage container'
        Assert-Syntax $Target.prefix '\A(?=.{1,200}\z)(?:(?!\.{1,2}/)[a-z0-9._-]+/)+\z' 'storage prefix'
        $result = [ordered]@{
            account = $Target.account
            auth = 'managed_identity'
            client_id = $ReaderIdentityClientId
            container = $Target.container
        }
        if ($Target.Keys -ccontains 'coordination_container') {
            Assert-Syntax $Target.coordination_container $containerPattern 'coordination_container'
            if ($Target.coordination_container -ceq $Target.container) {
                throw 'The coordination container must differ from the storage container.'
            }
            $result.coordination_container = $Target.coordination_container
        }
        # Create binds storage before the server allocates a tenant ID.
        # For a preallocated namespace require the exact deployment segment;
        # the controller still compares both locations to the create record.
        if ($Target.prefix.Split('/') -cnotcontains $TenantId -and
            -not $Target.prefix.StartsWith("tenants/$ProjectionDeploymentId/", [StringComparison]::Ordinal)) {
            foreach ($name in @($result.container, $result['coordination_container'])) {
                if ($null -ne $name -and $name.Split('-') -cnotcontains $TenantId) {
                    throw 'A storage target must scope its prefix to the deployment or its prefix or containers to the tenant ID.'
                }
            }
        }
        $result.prefix = $Target.prefix
        $result
    }

    $archiveTarget = Get-StorageTarget $Archive
    $controlTarget = Get-StorageTarget $ControlProjection
    if ($archiveTarget.account -ceq $controlTarget.account) {
        $archiveContainers = @($archiveTarget.container, $archiveTarget['coordination_container'])
        foreach ($name in @($controlTarget.container, $controlTarget['coordination_container'])) {
            if ($null -ne $name -and $archiveContainers -ccontains $name) {
                throw 'The control projection must not share an archive container.'
            }
        }
    }

    Assert-Keys $GatewayVerificationBundle @('schema_version', 'delivery_generation', 'keys')
    $schema = Get-Unsigned $GatewayVerificationBundle.schema_version 1 'public bundle schema_version'
    $delivery = Get-Unsigned $GatewayVerificationBundle.delivery_generation ([uint64]::MaxValue) 'public bundle delivery_generation'
    $keys = $GatewayVerificationBundle['keys']
    if ($keys -isnot [Collections.IList] -or $keys.Count -lt 1 -or $keys.Count -gt 2) {
        throw 'The public verification bundle must contain one or two keys in an array.'
    }
    $kids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $publicKeys = @(foreach ($key in $keys) {
        Assert-Keys $key @('kid', 'public_key')
        Assert-Syntax $key.kid '\A[a-z0-9_-]{1,64}\z' 'public bundle kid'
        # 32 bytes encoded as unpadded base64url, with zero trailing bits.
        Assert-Syntax $key.public_key '\A[A-Za-z0-9_-]{42}[AEIMQUYcgkosw048]\z' 'public bundle public_key'
        if (-not $kids.Add($key.kid)) { throw 'Duplicate public verification key ID.' }
        [ordered]@{ kid = $key.kid; public_key = $key.public_key }
    })

    $operationId = (Get-Digest @('vlite.tenant-operation/1', $Principal, $RequestId)).Substring(0, 32)
    $origin = $operationId
    if ($PSBoundParameters.ContainsKey('ReaderCreateOperation')) {
        Assert-Syntax $ReaderCreateOperation '\A[0-9a-f]{32}\z' 'ReaderCreateOperation'
        if ([string]::Equals($ReaderCreateOperation, $operationId, [StringComparison]::Ordinal)) {
            throw 'Scaling requires a new request UUID.'
        }
        $origin = $ReaderCreateOperation
    }
    $appName = 'reader-' + (Get-Digest @('vlite.app-name/1', $origin, 'reader')).Substring(0, 16)
    $readerEndpoint = $Endpoint
    $environmentBody = [ordered]@{ location = $Location }
    $profileSchema = 'vlite.reader-profile/1'
    if ($internal) {
        $readerEndpoint = "https://$appName.internal.$EnvironmentDefaultDomain"
        $environmentBody.properties = [ordered]@{ defaultDomain = $EnvironmentDefaultDomain }
        $profileSchema = 'vlite.reader-profile/1-aca-internal'
    }
    $readerAppId = ($EnvironmentId.Split('/')[0..6] -join '/') + "/containerApps/$appName"
    $keySecretRef = 'k' + (Get-Digest @('vlite.reader-key/1', $origin, $TenantId, $readerAppId.ToLowerInvariant())).Substring(0, 16) + '-g1'
    $audience = "backend-$TenantId"
    $mount = '/run/vlite'
    $tokenMount = '/run/vlite-token'
    $apply = "$mount/reader.json"
    $trust = "$mount/trust.json"
    $target = "$mount/archive-target.json"
    $bundle = "$mount/public-keys.json"
    $control = "$mount/control-target.json"
    $projections = [ordered]@{
        'archive-target' = 'archive-target.json'
        'backend-trust' = 'trust.json'
        'control-target' = 'control-target.json'
        'reader-config' = 'reader.json'
        verify = 'public-keys.json'
    }
    $assigned = [ordered]@{}
    $assigned[$ReaderIdentityResourceId] = [ordered]@{}
    $body = [ordered]@{
        identity = [ordered]@{ type = 'UserAssigned'; userAssignedIdentities = $assigned }
        location = $Location
        properties = [ordered]@{
            configuration = [ordered]@{
                activeRevisionsMode = 'Single'
                ingress = [ordered]@{ allowInsecure = $false; external = $false; targetPort = 8080 }
            }
            managedEnvironmentId = $EnvironmentId
            template = [ordered]@{
                containers = @([ordered]@{
                    args = @('/data/reader-a/database.vlite', '--serve-mode', 'reader', '--bind', '0.0.0.0:8080',
                        '--allow-remote', '--gateway-trust-file', $trust, '--token-file', "$tokenMount/backend.token",
                        '--reader-apply-file', $apply)
                    env = @(
                        [ordered]@{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = $ProjectionDeploymentId }
                        [ordered]@{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = $appName }
                        [ordered]@{ name = 'VLITE_HA_PROJECTION_ROLE'; value = 'reader' }
                        [ordered]@{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = $generationText }
                        [ordered]@{ name = 'VLITE_ENCRYPTION_KEY_HEX'; secretRef = $keySecretRef }
                    )
                    image = $Image
                    name = 'vlite'
                    resources = [ordered]@{ cpu = [double]$Cpu; memory = $Memory }
                    volumeMounts = @(
                        [ordered]@{ mountPath = $mount; volumeName = 'vlite-config' }
                        [ordered]@{ mountPath = $tokenMount; volumeName = 'vlite-token' }
                        [ordered]@{ mountPath = '/data'; volumeName = 'vlite-data' }
                    )
                })
                scale = [ordered]@{ maxReplicas = $MaxReplicas; minReplicas = $MinReplicas }
                volumes = @(
                    [ordered]@{
                        name = 'vlite-config'
                        secrets = @(foreach ($name in $projections.Keys) {
                            [ordered]@{ path = $projections[$name]; secretRef = "$name-g$generationText" }
                        })
                        storageType = 'Secret'
                    }
                    [ordered]@{
                        name = 'vlite-token'
                        secrets = @([ordered]@{ path = 'backend.token'; secretRef = "backend-token-g$generationText" })
                        storageType = 'Secret'
                    }
                    [ordered]@{ name = 'vlite-data'; storageType = 'EmptyDir' }
                )
            }
        }
    }
    if ($PSBoundParameters.ContainsKey('ImageRegistryServer')) {
        Add-VLiteHaImageRegistry @{ ImageRegistryServer = $ImageRegistryServer } $body.properties.configuration $ReaderIdentityResourceId
    }
    $profile = [ordered]@{
        audience = $audience
        endpoint = $readerEndpoint
        environment_id = $EnvironmentId
        files = @(
            [ordered]@{ content = [ordered]@{
                capacity_bytes = $CapacityBytes
                follower_dir = '/data'
                isolated_pins = $true
                poll_interval_ms = $ReaderPollIntervalMs
                staleness_bound_ms = $StalenessBoundMs
                target_file = $target
            }; kind = 'reader_apply'; path = $apply }
            [ordered]@{ content = [ordered]@{
                audience = $audience
                control_projection = [ordered]@{
                    store = [ordered]@{ object = 'control/projection.json'; target_file = $control }
                    tenant = $TenantId
                }
                max_lifetime_ms = 60000
                poll_interval_ms = 1000
                public_key_bundle_file = $bundle
                readiness_propagation_ms = 5000
                s_ctl_ms = 10000
                skew_ms = 1000
            }; kind = 'gateway_trust'; path = $trust }
            [ordered]@{ content = $archiveTarget; kind = 'storage_target'; path = $target }
            [ordered]@{ content = [ordered]@{
                delivery_generation = $delivery; keys = $publicKeys; schema_version = $schema
            }; kind = 'public_key_bundle'; path = $bundle }
            [ordered]@{ content = $controlTarget; kind = 'storage_target'; path = $control }
        )
        reader_app_id = $readerAppId
        resources = @(
            [ordered]@{ body = $environmentBody; id = $EnvironmentId; ownership = 'verified' }
            [ordered]@{ body = $body; id = $readerAppId; ownership = 'owned' }
        )
        schema = $profileSchema
        tenant_id = $TenantId
    }
    $scaling = [ordered]@{
        max_replicas = $MaxReplicas
        min_replicas = $MinReplicas
        reader_app_id = $readerAppId
        schema = 'vlite.reader-scaling/1'
    }
    $output = [ordered]@{
        ReaderProfile = ConvertTo-Json -InputObject $profile -Depth 20 -Compress -ErrorAction Stop
        ScalingRule = ConvertTo-Json -InputObject $scaling -Depth 20 -Compress -ErrorAction Stop
        OperationId = $operationId
        ReaderAppId = $readerAppId
        KeySecretRef = $keySecretRef
    }
    if ($IncludeSubmission) {
        $output.Submission = [ordered]@{
            idempotency_key = $RequestId
            request = [ordered]@{
                kind = 'set_readers'
                tenant_id = $TenantId
                fleet = [ordered]@{
                    state = 'present'
                    min_replicas = $MinReplicas
                    max_replicas = $MaxReplicas
                    reader_profile = Get-Digest @($output.ReaderProfile)
                    scaling_rule = Get-Digest @($output.ScalingRule)
                    read_routing = $ReadRouting
                }
            }
            contents = @($output.ReaderProfile, $output.ScalingRule)
        }
        $output.Path = "/v1/admin/tenant-deployments/$TenantId/readers"
        if ($PSBoundParameters.ContainsKey('ApprovalArchiveGeneration')) {
            # The resolver hashes compact, key-sorted JSON, not the file wrapper.
            # Each content dictionary above is already in that order.
            $digests = [ordered]@{}
            foreach ($file in $profile.files) {
                $text = ConvertTo-Json -InputObject $file.content -Depth 20 -Compress -ErrorAction Stop
                $digests[$file.path] = Get-Digest @($text)
            }
            $deliveryHashes = [ordered]@{}
            foreach ($secret in $body.properties.template.volumes[0].secrets) {
                $deliveryHashes[$secret.secretRef] = $digests["$mount/$($secret.path)"]
            }
            $output.ApprovalDraft = [ordered]@{
                deployment_id = $ProjectionDeploymentId
                generation = $ApprovalArchiveGeneration
                approval = [ordered]@{
                    reader_profile = $output.Submission.request.fleet.reader_profile
                    scaling_rule = $output.Submission.request.fleet.scaling_rule
                    tenant_id = $TenantId
                    reader_app_id = $readerAppId
                    environment_id = $EnvironmentId
                    endpoint = $readerEndpoint
                    audience = $audience
                    token_secret_ref = "backend-token-g$generationText"
                    key_secret_ref = $keySecretRef
                    delivery = $deliveryHashes
                    identity = [ordered]@{ resource_id = $ReaderIdentityResourceId; client_id = $ReaderIdentityClientId }
                }
            }
        }
    }
    [pscustomobject]$output
}
