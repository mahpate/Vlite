#Requires -Version 7.2
# Offline ACA app-secret materialization contract (design-tenant-provisioning PRD section 15,
# "ACA app-secret materialization contract and offline slice").
#
# Scope: derive a value-free, digest-bound materialization plan per role from the durable private
# generation state written by deploy.ps1, journal it create-only, and classify an unknown outcome
# from an ARM secret-NAME observation. Nothing here calls Azure, reads secret bytes back, applies
# secrets, rotates, or verifies runtime contents; deploy.ps1 uses only the archive-authority functions
# below and its Assert-VLiteHaQualification gate is unchanged. "NamesPresent" is never verification: there is no
# runtime projection-digest proof, so content verification stays blocked. The create-only applier
# for an observed-absent app lives in secret-application.ps1; an existing app is never written.
# Each backend plan additionally requires the store-bound archive authority: its archive-target secret
# must equal the per-tenant+generation binding of the create linked to this DeploymentId, re-read from
# the control-plane operation store through `vlite-server tenant-deployment archive-target --deployment`
# on every consumer. deploy.ps1 resolves the same binding (Get-VLiteHaStoreArchiveBinding) to derive
# the writer and reader archive-target secrets and checks each (Assert-VLiteHaWriterArchiveSecret,
# Assert-VLiteHaReaderArchiveSecret). The reader's control target is the same record's projection.
# W-AUTH (coordinator ruling): each backend plan also binds the backend's inert startup token by name and projection
# only, as plan.token = {secretName, path, volume, mountPath}: backend-token-g<N>, projected alone as backend.token by
# the vlite-token Secret volume at /run/vlite-token, outside the /ready witness's closed /run/vlite set. It is not an
# entry and has no digest: deploy.ps1 draws it once per generation (New-VLiteHaBackendToken) into the private
# generation state, which the plan's generationSha256 binds, and the applier checks its shape only.

$script:VLiteHaMaterializationSchema = 'vlite.ha-secret-materialization/1'
$script:VLiteHaSecretNameMax = 20  # ACA secret-name bound (aca::SECRET_NAME_MAX).
$script:VLiteHaBackendTokenPath = 'backend.token'
$script:VLiteHaBackendTokenVolume = 'vlite-token'
$script:VLiteHaBackendTokenMount = '/run/vlite-token'

# role -> (ACA secret prefix, private generation-state prefix, file under /run/vlite, UTF-8 byte bound).
# Mirrors deploy.ps1 role assembly and templates.ps1 New-VLiteHaAppTemplate projections.
$script:VLiteHaRoleProjections = @{
    gateway = @(
        ,@('verify', 'verify', 'public-keys.json', 65536)
        ,@('control-target', 'control-target', 'control-target.json', 65536)
        ,@('gw-seed', 'gw-seed', 'signing-key', 1024)
        ,@('gateway-config', 'gateway-config', 'gateway.json', 65536)
    )
    writer = @(
        ,@('verify', 'verify', 'public-keys.json', 65536)
        ,@('control-target', 'writer-control-target', 'control-target.json', 65536)
        ,@('backend-trust', 'writer-trust', 'trust.json', 65536)
        ,@('archive-target', 'writer-archive-target', 'archive-target.json', 65536)
        ,@('archive-policy', 'writer-archive-policy', 'archive-policy.json', 65536)
    )
    reader = @(
        ,@('verify', 'verify', 'public-keys.json', 65536)
        ,@('control-target', 'reader-control-target', 'control-target.json', 65536)
        ,@('backend-trust', 'reader-trust', 'trust.json', 65536)
        ,@('archive-target', 'reader-archive-target', 'archive-target.json', 65536)
        ,@('reader-config', 'reader-config', 'reader.json', 65536)
    )
}

function Get-VLiteHaSha256Hex([byte[]]$Bytes) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant()
}

function New-VLiteHaBackendToken {
    # W-AUTH: a backend's inert startup token, 32 bytes from the platform CSPRNG as 64 lowercase hexadecimal characters,
    # with no newline. Never derived from other material, and never logged or printed.
    [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32)).ToLowerInvariant()
}

function Test-VLiteHaBackendToken($Value) {
    $Value -is [string] -and [regex]::IsMatch($Value, '\A[0-9a-f]{64}\z')
}

function Get-VLiteHaPlannedSecretNames($Plan) {
    # Every ACA secret name a plan creates, one per pipeline item: its entries and, for a backend, its startup
    # token (W-AUTH). Callers collect them with @().
    foreach ($entry in @($Plan.entries)) { [string]$entry.secretName }
    if ($Plan.Contains('token')) { [string]$Plan.token.secretName }
}

function Read-VLiteHaMaterializationBytes([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) {
        throw 'secret_materialization_state_unavailable: private generation state file is missing; restore original material.'
    }
    $item = Get-Item -LiteralPath $Path -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'secret_materialization_state_unavailable: private state must be a regular file, not a link.'
    }
    , [IO.File]::ReadAllBytes($Path)
}

function ConvertFrom-VLiteHaMaterializationJson([byte[]]$Bytes) {
    try {
        $value = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) |
            ConvertFrom-Json -AsHashtable -ErrorAction Stop
    } catch {
        throw 'secret_materialization_state_invalid: private state is not valid UTF-8 JSON; contents are withheld.'
    }
    if ($value -isnot [hashtable]) { throw 'secret_materialization_state_invalid: private state must be a JSON object.' }
    $value
}

function Assert-VLiteHaMaterializationDirectory([string]$StateDirectory, [string]$DeploymentId) {
    if ([string]::IsNullOrWhiteSpace($DeploymentId)) {
        throw 'secret_materialization_binding_mismatch: DeploymentId is required.'
    }
    if (-not (Test-Path -LiteralPath $StateDirectory -PathType Container)) {
        throw 'secret_materialization_state_unavailable: private state directory is missing.'
    }
    if ((Get-Item -LiteralPath $StateDirectory -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'secret_materialization_state_unavailable: private state directory must not be a link.'
    }
    # deploy.ps1 keys private state by <subscription>/<resource-group>/<deployment>.
    if ((Split-Path -Leaf $StateDirectory) -cne $DeploymentId) {
        throw 'secret_materialization_binding_mismatch: state directory is not keyed by this DeploymentId.'
    }
}

function Read-VLiteHaGenerationState {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)][string]$DeploymentId,
        [Parameter(Mandatory)][int]$Generation
    )
    Assert-VLiteHaMaterializationDirectory $StateDirectory $DeploymentId
    $deploymentBytes = Read-VLiteHaMaterializationBytes (Join-Path $StateDirectory 'deployment.json')
    $deployment = ConvertFrom-VLiteHaMaterializationJson $deploymentBytes
    if ($deployment.Generation -isnot [long] -and $deployment.Generation -isnot [int]) {
        throw 'secret_materialization_state_invalid: deployment.json has no integer Generation.'
    }
    if ($Generation -lt 1 -or $deployment.Generation -ne $Generation) {
        throw 'secret_materialization_generation_mismatch: requested generation is not the pinned private generation; no implicit rotation.'
    }
    foreach ($key in @('EnvironmentId', 'GatewayName', 'WriterName')) {
        if ($deployment[$key] -isnot [string] -or [string]::IsNullOrWhiteSpace($deployment[$key])) {
            throw "secret_materialization_state_invalid: deployment.json lacks $key."
        }
    }
    $generationBytes = Read-VLiteHaMaterializationBytes (Join-Path $StateDirectory "generation-g$Generation.json")
    $material = ConvertFrom-VLiteHaMaterializationJson $generationBytes
    foreach ($key in @($material.Keys)) {
        if ($key -cnotmatch "^[a-z][a-z0-9-]*-g$Generation$" -or $material[$key] -isnot [string] -or
            [string]::IsNullOrWhiteSpace($material[$key])) {
            throw 'secret_materialization_state_invalid: generation material violates the immutable key/value grammar.'
        }
    }
    $readerName = if ($deployment.ReaderName -is [string]) { $deployment.ReaderName } else { '' }
    @{
        deploymentId = $DeploymentId
        generation = $Generation
        environmentId = $deployment.EnvironmentId
        appNames = @{ gateway = $deployment.GatewayName; writer = $deployment.WriterName; reader = $readerName }
        archiveAuthority = $deployment.ArchiveAuthority
        archiveBinding = $deployment.ArchiveBinding
        readerClientId = $deployment.ReaderClientId
        generationSha256 = Get-VLiteHaSha256Hex $generationBytes
        deploymentSha256 = Get-VLiteHaSha256Hex $deploymentBytes
        material = $material
    }
}

function ConvertTo-VLiteHaSecretMaterializationJson($Plan) {
    $Plan | ConvertTo-Json -Depth 10 -Compress
}

function Get-VLiteHaSecretMaterializationPlanDigest($Plan) {
    $body = [ordered]@{ schema = $Plan.schema; binding = $Plan.binding; entries = @($Plan.entries) }
    # W-AUTH: a backend plan's token binding is part of what the digest covers.
    if ($Plan.Contains('token')) { $body.token = $Plan.token }
    Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteHaSecretMaterializationJson $body)))
}

function Get-VLiteHaMaterializationRole([string]$Role) {
    $lower = "$Role".ToLowerInvariant()
    if ($lower -ceq 'worker') {
        throw 'worker_seed_material_prohibited: the worker job may only receive its own control-target projection; seed and tenant material are never materialized for it.'
    }
    if (-not $script:VLiteHaRoleProjections.ContainsKey($lower)) {
        throw 'secret_materialization_role_refused: role must be Gateway, Writer or Reader.'
    }
    $lower
}

# The writer archive-target secret is verified against the control plane's store-bound
# per-tenant+generation archive binding (src/server/tenant_provisioning/archive_target.rs), read by
# `vlite-server tenant-deployment archive-target` under the admin target-file authentication and the
# admin-directory lock. The record in the operation store is the authority; this file only compares.
# The authority locator (server binary and store flags) carries no secret and is bound into the plan, so
# every later consumer (intent, resolve, apply, collection) re-reads the store binding. The caller never
# names a tenant or operation: the store resolves them from the deployment-to-tenant link its accepted
# create recorded, and the DeploymentId is the private state's own (never an operator input here).
function ConvertTo-VLiteHaArchiveAuthority($Authority, $DeploymentId) {
    $refuse = 'secret_materialization_archive_unverified: backend plans require the store-bound archive authority (ServerPath, TargetFile, Object, AdminDir[, SharedKeyFile]).'
    if ($Authority -isnot [Collections.IDictionary]) { throw $refuse }
    $allowed = @('AdminDir', 'Object', 'ServerPath', 'SharedKeyFile', 'TargetFile')
    foreach ($key in @($Authority.Keys)) { if ($allowed -cnotcontains "$key") { throw $refuse } }
    foreach ($key in @('AdminDir', 'Object', 'ServerPath', 'TargetFile')) {
        if ($Authority[$key] -isnot [string] -or [string]::IsNullOrWhiteSpace($Authority[$key])) { throw $refuse }
    }
    $shared = $Authority['SharedKeyFile']
    if ($null -ne $shared -and ($shared -isnot [string] -or [string]::IsNullOrWhiteSpace($shared))) { throw $refuse }
    if ($DeploymentId -isnot [string] -or $DeploymentId -cnotmatch '^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$' -or
        $DeploymentId.EndsWith('.')) {
        throw $refuse
    }
    [ordered]@{
        serverPath = $Authority.ServerPath; deploymentId = $DeploymentId
        targetFile = $Authority.TargetFile; object = $Authority.Object; adminDir = $Authority.AdminDir
        sharedKeyFile = $shared
    }
}

function Get-VLiteHaStoreArchiveBinding($Locator) {
    $unverified = 'secret_materialization_archive_unverified: the store-bound archive target could not be read for this deployment; details are withheld.'
    if ($null -eq $Locator -or $Locator.serverPath -isnot [string] -or
        -not [IO.Path]::IsPathRooted($Locator.serverPath) -or
        -not (Test-Path -LiteralPath $Locator.serverPath -PathType Leaf)) {
        throw $unverified
    }
    $arguments = @('tenant-deployment', 'archive-target', '--deployment', $Locator.deploymentId,
        '--target-file', $Locator.targetFile, '--object', $Locator.object, '--admin-dir', $Locator.adminDir)
    if ($null -ne $Locator.sharedKeyFile) { $arguments += @('--shared-key-file', $Locator.sharedKeyFile) }
    $global:LASTEXITCODE = 0
    try {
        $output = @(& $Locator.serverPath @arguments 2>$null)
    } catch {
        throw $unverified
    }
    if ($LASTEXITCODE -ne 0 -or $output.Count -eq 0) { throw $unverified }
    $text = (@($output | ForEach-Object { "$_" }) -join "`n").Trim()
    try {
        $value = $text | ConvertFrom-Json -AsHashtable -ErrorAction Stop
    } catch {
        throw $unverified
    }
    $keys = { param($v) @($v.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ',' }
    if ($value -isnot [hashtable] -or (& $keys $value) -cne 'archive_target') { throw $unverified }
    $binding = $value.archive_target
    if ($binding -is [hashtable] -and $binding.Contains('writer_key')) {
        throw 'secret_materialization_encrypted_projection_unproven: the linked create requires a private writer key; the current template cannot deliver its bound environment projection.'
    }
    if ($binding -isnot [hashtable] -or (& $keys $binding) -cne
        'account,container,control_projection,coordination_container,deployment_id,generation,operation_id,prefix,request_digest,tenant_id,writer_identities') {
        throw $unverified
    }
    # The same record's reader control projection (null when the create bound none; only readers need it):
    # exactly its location keys, and never one of the archive's own containers in the same account.
    $projection = $binding.control_projection
    if ($null -ne $projection -and (
        $projection -isnot [hashtable] -or (& $keys $projection) -cne 'account,container,coordination_container,prefix' -or
        @('account', 'container', 'prefix' | Where-Object { $projection[$_] -isnot [string] -or $projection[$_] -ceq '' }).Count -or
        ($null -ne $projection.coordination_container -and
            ($projection.coordination_container -isnot [string] -or $projection.coordination_container -ceq '')) -or
        ($projection.account -ceq $binding.account -and @(@($projection.container, $projection.coordination_container) |
            Where-Object { $null -ne $_ -and $_ -cin @($binding.container, $binding.coordination_container) }).Count))) {
        throw $unverified
    }
    $identities = @($binding.writer_identities)
    if ($binding.tenant_id -isnot [string] -or $binding.tenant_id -cnotmatch '^[0-9a-f]{32}$' -or
        $binding.deployment_id -isnot [string] -or $binding.deployment_id -cne $Locator.deploymentId -or
        $binding.operation_id -isnot [string] -or $binding.operation_id -cnotmatch '^[0-9a-f]{32}$' -or
        $binding.request_digest -isnot [string] -or $binding.request_digest -cnotmatch '^[0-9a-f]{64}$' -or
        ($binding.generation -isnot [int] -and $binding.generation -isnot [long]) -or
        $binding.generation -lt 1 -or $binding.generation -gt 1000000 -or
        @('account', 'container', 'prefix' | Where-Object { $binding[$_] -isnot [string] -or $binding[$_] -ceq '' }).Count -or
        ($null -ne $binding.coordination_container -and
            ($binding.coordination_container -isnot [string] -or $binding.coordination_container -ceq '')) -or
        $binding.writer_identities -isnot [Collections.IList] -or $identities.Count -lt 1 -or
        @($identities | Where-Object {
            $_ -isnot [hashtable] -or (& $keys $_) -cne 'client_id,resource_id' -or
            $_.client_id -isnot [string] -or $_.client_id -ceq '' -or $_.resource_id -isnot [string] -or $_.resource_id -ceq ''
        }).Count) {
        throw $unverified
    }
    @{
        binding = $binding
        record = [ordered]@{
            deploymentId = $binding.deployment_id
            tenantId = $binding.tenant_id
            operationId = $binding.operation_id
            requestDigest = $binding.request_digest
            generation = [int]$binding.generation
            bindingSha256 = Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($text))
        }
    }
}

# An archive-target secret must name exactly the bound account, containers and prefix with
# managed-identity auth; no other key (e.g. an endpoint). Returns the parsed secret.
function Assert-VLiteHaArchiveSecretLocation($Binding, $Value, [string]$Mismatch) {
    try {
        $secret = $Value | ConvertFrom-Json -AsHashtable -ErrorAction Stop
    } catch {
        throw $Mismatch
    }
    if ($secret -isnot [hashtable]) { throw $Mismatch }
    $expected = @('account', 'auth', 'client_id', 'container', 'prefix')
    if ($null -ne $Binding.coordination_container) { $expected += 'coordination_container' }
    $actual = @($secret.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ','
    if ($actual -cne (@($expected | Sort-Object -CaseSensitive) -join ',') -or $secret.auth -cne 'managed_identity') {
        throw $Mismatch
    }
    foreach ($key in @('account', 'container', 'prefix', 'coordination_container')) {
        if ($null -ne $Binding[$key] -and $secret[$key] -cne $Binding[$key]) { throw $Mismatch }
    }
    $secret
}

# The writer's archive-target secret names the bound location as one of the bound writer identities.
function Assert-VLiteHaWriterArchiveSecret($Binding, $Value) {
    $secret = Assert-VLiteHaArchiveSecretLocation $Binding $Value 'secret_materialization_archive_mismatch: the writer archive-target secret does not name the store-bound archive target; contents are withheld.'
    if ($secret.client_id -isnot [string] -or
        @($Binding.writer_identities | Where-Object { $_.client_id -ceq $secret.client_id }).Count -ne 1) {
        throw 'secret_materialization_archive_identity_mismatch: the writer archive-target secret names an identity that is not a bound writer identity.'
    }
}

# The reader's archive-target secret names the same bound location as the reader's own identity,
# which is never a bound writer identity.
function Assert-VLiteHaReaderArchiveSecret($Binding, $Value, [string]$ReaderClientId) {
    $secret = Assert-VLiteHaArchiveSecretLocation $Binding $Value 'secret_materialization_archive_mismatch: the reader archive-target secret does not name the store-bound archive target; contents are withheld.'
    if ([string]::IsNullOrWhiteSpace($ReaderClientId) -or $secret.client_id -isnot [string] -or
        $secret.client_id -cne $ReaderClientId -or
        @($Binding.writer_identities | Where-Object { $_.client_id -ceq $ReaderClientId }).Count) {
        throw 'secret_materialization_archive_identity_mismatch: the reader archive-target secret names an identity other than the reader identity, or a bound writer identity.'
    }
}

function Assert-VLiteHaArchiveProvenance($Recorded, $Current) {
    $drift = 'secret_materialization_archive_drift: the deployment archive binding is missing or differs from the store; rebinding is refused.'
    if ($Recorded -isnot [Collections.IDictionary] -or $Recorded.Count -ne 6 -or
        ($Recorded.generation -isnot [int] -and $Recorded.generation -isnot [long]) -or
        $Recorded.generation -ne $Current.generation) { throw $drift }
    foreach ($key in @('deploymentId', 'tenantId', 'operationId', 'requestDigest', 'bindingSha256')) {
        if ($Recorded[$key] -isnot [string] -or $Recorded[$key] -cne $Current[$key]) { throw $drift }
    }
}

function Assert-VLiteHaArchiveLocator($Recorded, $Locator) {
    $drift = 'secret_materialization_archive_drift: the store locator differs from private deployment state.'
    if ($Recorded -isnot [Collections.IDictionary] -or $Locator -isnot [Collections.IDictionary] -or
        $Recorded.Count -ne 6 -or $Locator.Count -ne 6) { throw $drift }
    foreach ($key in @('serverPath', 'targetFile', 'object', 'adminDir', 'sharedKeyFile', 'deploymentId')) {
        if (-not $Recorded.Contains($key) -or -not $Locator.Contains($key) -or
            -not [object]::Equals($Recorded[$key], $Locator[$key])) { throw $drift }
    }
}

function Get-VLiteHaBackendArchiveRecord($State, $Role, $Locator) {
    # A plan digest is not authority to execute a different binary or select a different store.
    Assert-VLiteHaArchiveLocator $State.archiveAuthority $Locator
    $store = Get-VLiteHaStoreArchiveBinding $State.archiveAuthority
    $g = "g$($State.generation)"
    if ($Role -ceq 'writer') {
        Assert-VLiteHaWriterArchiveSecret $store.binding $State.material["writer-archive-target-$g"]
    } else {
        if ($null -eq $store.binding.control_projection) {
            throw 'secret_materialization_archive_projection_unbound: the create bound no reader control projection.'
        }
        Assert-VLiteHaReaderArchiveSecret $store.binding $State.material["reader-archive-target-$g"] $State.readerClientId
        $control = Assert-VLiteHaArchiveSecretLocation $store.binding.control_projection $State.material["reader-control-target-$g"] 'secret_materialization_archive_projection_mismatch: the reader control target differs from the store projection.'
        if ($control.client_id -isnot [string] -or $control.client_id -cne $State.readerClientId) {
            throw 'secret_materialization_archive_identity_mismatch: the control projection must use the recorded reader identity.'
        }
    }
    Assert-VLiteHaArchiveProvenance $State.archiveBinding $store.record
    $store.record
}

function New-VLiteHaSecretMaterializationPlan {
    param([Parameter(Mandatory)][hashtable]$State, [Parameter(Mandatory)][string]$Role, $ArchiveAuthority)
    $role = Get-VLiteHaMaterializationRole $Role
    $generation = [int]$State.generation
    if ($role -ceq 'gateway' -and $null -ne $ArchiveAuthority) {
        throw 'secret_materialization_role_refused: the gateway does not bind the archive authority.'
    }
    $appName = $State.appNames[$role]
    if ($appName -isnot [string] -or [string]::IsNullOrWhiteSpace($appName)) {
        throw "secret_materialization_source_missing: private deployment state has no $role app binding."
    }
    $entries = foreach ($projection in $script:VLiteHaRoleProjections[$role]) {
        $name = "$($projection[0])-g$generation"
        $source = "$($projection[1])-g$generation"
        if ($source -clike 'gw-seed-*' -and $role -cne 'gateway') {
            throw 'secret_materialization_role_refused: only the gateway may receive the signing seed.'
        }
        if ($name.Length -gt $script:VLiteHaSecretNameMax) {
            throw "secret_materialization_name_bound: $name exceeds the ACA secret-name bound."
        }
        $value = $State.material[$source]
        if ($value -isnot [string] -or [string]::IsNullOrWhiteSpace($value)) {
            throw "secret_materialization_source_missing: private generation state lacks $source."
        }
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($value)
        if ($bytes.Length -gt $projection[3]) {
            throw "secret_materialization_value_bound: $source exceeds the runtime $($projection[3])-byte bound."
        }
        [ordered]@{ secretName = $name; source = $source; path = $projection[2]; sha256 = Get-VLiteHaSha256Hex $bytes }
    }
    if ($role -cne 'gateway') {
        $locator = ConvertTo-VLiteHaArchiveAuthority $ArchiveAuthority $State.deploymentId
        $archive = Get-VLiteHaBackendArchiveRecord $State $role $locator
        # W-AUTH: the backend's startup token must be in the private generation state, by shape only.
        $tokenName = "backend-token-g$generation"
        if (-not (Test-VLiteHaBackendToken $State.material[$tokenName])) {
            throw "secret_materialization_source_missing: private generation state lacks $tokenName, the backend's startup token (W-AUTH)."
        }
    }
    $plan = [ordered]@{
        schema = $script:VLiteHaMaterializationSchema
        binding = [ordered]@{
            deploymentId = $State.deploymentId
            role = $role
            appName = $appName
            environmentId = $State.environmentId
            generation = $generation
            generationSha256 = $State.generationSha256
            deploymentSha256 = $State.deploymentSha256
        }
        entries = @($entries | Sort-Object -Property { $_.secretName } -CaseSensitive)
    }
    if ($role -cne 'gateway') {
        $plan.token = [ordered]@{ secretName = $tokenName; path = $script:VLiteHaBackendTokenPath
            volume = $script:VLiteHaBackendTokenVolume; mountPath = $script:VLiteHaBackendTokenMount }
    }
    $plan.planSha256 = $null
    if ($role -cne 'gateway') {
        $plan.binding.archiveAuthority = $locator
        $plan.binding.archive = $archive
    }
    $plan.planSha256 = Get-VLiteHaSecretMaterializationPlanDigest $plan
    $plan
}

function Assert-VLiteHaSecretMaterializationPlan($Plan) {
    if ($null -eq $Plan -or $Plan.schema -cne $script:VLiteHaMaterializationSchema -or $null -eq $Plan.binding) {
        throw 'secret_materialization_plan_invalid: unknown plan schema.'
    }
    if ($Plan.planSha256 -cne (Get-VLiteHaSecretMaterializationPlanDigest $Plan)) {
        throw 'secret_materialization_plan_digest_mismatch: plan was altered after derivation.'
    }
    $role = Get-VLiteHaMaterializationRole $Plan.binding.role
    if ($Plan.binding.role -cne $role -or
        ($Plan.binding.generation -isnot [int] -and $Plan.binding.generation -isnot [long]) -or
        [int]$Plan.binding.generation -lt 1) {
        throw 'secret_materialization_plan_invalid: role or generation binding is not canonical.'
    }
    $generation = [int]$Plan.binding.generation
    $expected = @($script:VLiteHaRoleProjections[$role] | ForEach-Object { "$($_[0])-g$generation|$($_[1])-g$generation|$($_[2])" } |
        Sort-Object -CaseSensitive) -join ','
    $actual = @($Plan.entries | ForEach-Object { "$($_.secretName)|$($_.source)|$($_.path)" } | Sort-Object -CaseSensitive) -join ','
    if ($actual -cne $expected -or @($Plan.entries | Where-Object { $_.sha256 -cnotmatch '^[0-9a-f]{64}$' }).Count) {
        throw 'secret_materialization_plan_invalid: entries differ from the role projection contract.'
    }
    $hasArchive = $Plan.binding.Contains('archiveAuthority') -or $Plan.binding.Contains('archive')
    if (($role -cne 'gateway') -ne $hasArchive -or
        ($hasArchive -and ($null -eq $Plan.binding.archiveAuthority -or $null -eq $Plan.binding.archive))) {
        throw 'secret_materialization_plan_invalid: every backend plan, and no gateway plan, must bind the archive authority.'
    }
    # W-AUTH: every backend plan, and no gateway plan, binds its startup token, exactly by name and projection.
    $token = $null
    if ($Plan.Contains('token')) { $token = $Plan.token }
    $tokenValid = $false
    if ($token -is [Collections.IDictionary]) {
        $tokenKeys = @($token.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ','
        $tokenValid = [string]::Equals($tokenKeys, 'mountPath,path,secretName,volume', [StringComparison]::Ordinal) -and
            $token.secretName -is [string] -and [string]::Equals($token.secretName, "backend-token-g$generation", [StringComparison]::Ordinal) -and
            $token.path -is [string] -and [string]::Equals($token.path, $script:VLiteHaBackendTokenPath, [StringComparison]::Ordinal) -and
            $token.volume -is [string] -and [string]::Equals($token.volume, $script:VLiteHaBackendTokenVolume, [StringComparison]::Ordinal) -and
            $token.mountPath -is [string] -and [string]::Equals($token.mountPath, $script:VLiteHaBackendTokenMount, [StringComparison]::Ordinal)
    }
    if (($role -cne 'gateway') -ne $Plan.Contains('token') -or ($role -cne 'gateway' -and -not $tokenValid)) {
        throw 'secret_materialization_plan_invalid: every backend plan, and no gateway plan, binds its startup token as backend-token-g<N>, projected alone as backend.token by vlite-token at /run/vlite-token (W-AUTH).'
    }
    $role
}

function Assert-VLiteHaMaterializationStateCurrent([string]$StateDirectory, $Plan) {
    $role = Assert-VLiteHaSecretMaterializationPlan $Plan
    $state = Read-VLiteHaGenerationState -StateDirectory $StateDirectory -DeploymentId $Plan.binding.deploymentId `
        -Generation ([int]$Plan.binding.generation)
    if ($Plan.binding.role -cne $role -or
        $Plan.binding.appName -cne $state.appNames[$role] -or
        $Plan.binding.environmentId -cne $state.environmentId) {
        throw 'secret_materialization_binding_mismatch: plan identity differs from private generation state.'
    }
    if ($state.generationSha256 -cne $Plan.binding.generationSha256 -or
        $state.deploymentSha256 -cne $Plan.binding.deploymentSha256) {
        throw 'secret_materialization_state_drift: private generation state no longer matches the plan binding.'
    }
    foreach ($entry in $Plan.entries) {
        $value = $state.material[$entry.source]
        if ($value -isnot [string] -or
            (Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($value))) -cne $entry.sha256) {
            throw 'secret_materialization_state_drift: a planned secret digest no longer matches private generation state.'
        }
    }
    if ($role -cne 'gateway') {
        # Re-read the store binding on every consumer (restart/retry) and refuse any drift from the plan.
        if ($Plan.binding.archiveAuthority.deploymentId -cne $Plan.binding.deploymentId) {
            throw 'secret_materialization_archive_drift: the store-bound archive binding no longer matches the plan.'
        }
        $current = Get-VLiteHaBackendArchiveRecord $state $role $Plan.binding.archiveAuthority
        Assert-VLiteHaArchiveProvenance $Plan.binding.archive $current
    }
}

function Get-VLiteHaMaterializationIntentPath([string]$StateDirectory, $Plan) {
    Join-Path $StateDirectory "materialization-g$([int]$Plan.binding.generation)-$($Plan.binding.role).json"
}

function Write-VLiteHaSecretMaterializationIntent {
    param([Parameter(Mandatory)][string]$StateDirectory, [Parameter(Mandatory)]$Plan)
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    $path = Get-VLiteHaMaterializationIntentPath $StateDirectory $Plan
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteHaSecretMaterializationJson $Plan))
    if (Test-Path -LiteralPath $path) {
        $existing = Read-VLiteHaMaterializationBytes $path
        if ((Get-VLiteHaSha256Hex $existing) -cne (Get-VLiteHaSha256Hex $bytes)) {
            throw 'materialization_conflict: a different intent is already journaled for this deployment/role/generation; immutable intents are never overwritten.'
        }
        return [ordered]@{ result = 'Replayed'; path = $path; planSha256 = $Plan.planSha256 }
    }
    $options = [IO.FileStreamOptions]::new()
    $options.Mode = [IO.FileMode]::CreateNew
    $options.Access = [IO.FileAccess]::Write
    $options.Share = [IO.FileShare]::None
    if (-not $IsWindows) {
        $options.UnixCreateMode = [IO.UnixFileMode]::UserRead -bor [IO.UnixFileMode]::UserWrite
    }
    $stream = [IO.FileStream]::new($path, $options)
    try {
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
    } finally { $stream.Dispose() }
    [ordered]@{ result = 'Recorded'; path = $path; planSha256 = $Plan.planSha256 }
}

function Resolve-VLiteHaSecretMaterialization {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)][AllowNull()][object]$LiveSecretObservation
    )
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    $path = Get-VLiteHaMaterializationIntentPath $StateDirectory $Plan
    if (-not (Test-Path -LiteralPath $path)) {
        throw 'intent_unrecorded: journal the materialization intent before any effect or recovery.'
    }
    $expected = [Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteHaSecretMaterializationJson $Plan))
    if ((Get-VLiteHaSha256Hex (Read-VLiteHaMaterializationBytes $path)) -cne (Get-VLiteHaSha256Hex $expected)) {
        throw 'materialization_conflict: journaled intent differs from this plan.'
    }
    $outcome = [ordered]@{
        result = $null; reason = $null; action = 'Stop'; planSha256 = $Plan.planSha256
        presentSecretNames = @(); missingSecretNames = @(); retainedOtherGenerations = @()
    }
    $names = @()
    $expectedObservationKeys = 'appName,complete,deploymentId,environmentId,names,schema,statusCode'
    $actualObservationKeys = if ($LiveSecretObservation -is [Collections.IDictionary]) {
        @($LiveSecretObservation.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ','
    } else { '' }
    $valid = $LiveSecretObservation -is [Collections.IDictionary] -and
        $actualObservationKeys -ceq $expectedObservationKeys -and
        $LiveSecretObservation.schema -ceq 'vlite.ha-secret-name-observation/1' -and
        ($LiveSecretObservation.statusCode -is [int] -or $LiveSecretObservation.statusCode -is [long]) -and
        $LiveSecretObservation.statusCode -in @(200, 404) -and
        $LiveSecretObservation.complete -ceq $true -and
        ($LiveSecretObservation.names -is [array] -or $LiveSecretObservation.names -is [Collections.IList])
    if ($valid) {
        foreach ($name in $LiveSecretObservation.names) {
            if ($name -isnot [string] -or [string]::IsNullOrWhiteSpace($name)) { $valid = $false; break }
            $names += $name
        }
    }
    if (-not $valid) {
        $outcome.result = 'Unknown'
        $outcome.reason = 'materialization_observation_unavailable'
        return $outcome
    }
    if ($LiveSecretObservation.deploymentId -cne $Plan.binding.deploymentId -or
        $LiveSecretObservation.appName -cne $Plan.binding.appName -or
        $LiveSecretObservation.environmentId -cne $Plan.binding.environmentId) {
        $outcome.result = 'Unknown'
        $outcome.reason = 'materialization_observation_binding_mismatch'
        return $outcome
    }
    if ($LiveSecretObservation.statusCode -eq 404) {
        # Exact ARM ResourceNotFound for the bound app: no existing secret can be omitted by a create.
        if ($names.Count -ne 0) {
            $outcome.result = 'Unknown'; $outcome.reason = 'materialization_observation_unavailable'
            return $outcome
        }
        $outcome.result = 'Absent'; $outcome.reason = 'app_absent'; $outcome.action = 'CreateSamePlan'
        $outcome.missingSecretNames = @(Get-VLiteHaPlannedSecretNames $Plan | Sort-Object -CaseSensitive)
        return $outcome
    }
    $generation = [int]$Plan.binding.generation
    $planNames = [Collections.Generic.HashSet[string]]::new([string[]]@(Get-VLiteHaPlannedSecretNames $Plan), [StringComparer]::Ordinal)
    $present = [Collections.Generic.List[string]]::new()
    $retained = [Collections.Generic.List[string]]::new()
    $unplanned = $false
    $future = $false
    foreach ($name in $names) {
        if ($planNames.Contains($name)) { $present.Add($name); continue }
        $match = [regex]::Match($name, '^[a-z][a-z0-9-]*-g([0-9]+)$')
        if (-not $match.Success -or [long]$match.Groups[1].Value -eq $generation) { $unplanned = $true }
        elseif ([long]$match.Groups[1].Value -gt $generation) { $future = $true }
        else { $retained.Add($name) }
    }
    $outcome.presentSecretNames = @($present | Sort-Object -CaseSensitive -Unique)
    $outcome.missingSecretNames = @($planNames | Where-Object { -not $present.Contains($_) } | Sort-Object -CaseSensitive)
    $outcome.retainedOtherGenerations = @($retained | Sort-Object -CaseSensitive -Unique)
    if ($unplanned) {
        $outcome.result = 'Conflict'; $outcome.reason = 'unplanned_secret_in_generation'
    } elseif ($future) {
        $outcome.result = 'Conflict'; $outcome.reason = 'future_generation_present'
    } elseif ($outcome.presentSecretNames.Count -eq 0) {
        $outcome.result = 'NotApplied'; $outcome.reason = 'no_planned_secret_names_observed'
        $outcome.action = 'ApplySamePlan'
    } elseif ($outcome.missingSecretNames.Count -eq 0) {
        # Names alone cannot prove content or that every active replica was observed.
        $outcome.result = 'NamesPresent'; $outcome.reason = 'runtime_projection_collection_unproven'
    } else {
        $outcome.result = 'Indeterminate'; $outcome.reason = 'partial_generation_requires_new_generation'
    }
    $outcome
}

function Test-VLiteHaGenerationSuccession {
    param([Parameter(Mandatory)]$Previous, [Parameter(Mandatory)]$Next)
    Assert-VLiteHaSecretMaterializationPlan $Previous | Out-Null
    Assert-VLiteHaSecretMaterializationPlan $Next | Out-Null
    foreach ($key in @('deploymentId', 'role', 'appName', 'environmentId')) {
        if ($Previous.binding[$key] -cne $Next.binding[$key]) {
            throw "succession_binding_mismatch: $key differs; succession is per deployment, role and app."
        }
    }
    if ([int]$Next.binding.generation -le [int]$Previous.binding.generation) {
        throw 'generation_not_increasing: an explicit, strictly greater operator-chosen generation is required.'
    }
    $old = @(Get-VLiteHaPlannedSecretNames $Previous)
    $new = @(Get-VLiteHaPlannedSecretNames $Next)
    if (@($new | Where-Object { $old -ccontains $_ }).Count) {
        throw 'succession_name_overlap: immutable secret names cannot be reused across generations.'
    }
    [ordered]@{
        result = 'SuccessionPlanned'
        previousGeneration = [int]$Previous.binding.generation
        nextGeneration = [int]$Next.binding.generation
        retainedSecretNames = @($old | Sort-Object -CaseSensitive)
        introducedSecretNames = @($new | Sort-Object -CaseSensitive)
        retirement = 'manual_runbook_required'
    }
}
