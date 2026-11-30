#Requires -Version 7.2
# Offline ACA app-secret materialization contract (design-tenant-provisioning PRD section 15,
# "ACA app-secret materialization contract and offline slice").
#
# Scope: derive a value-free, digest-bound materialization plan per role from the durable private
# generation state written by deploy.ps1, journal it create-only, and classify an unknown outcome
# from an ARM secret-NAME observation. Nothing here calls Azure, reads secret bytes back, applies
# secrets, rotates, or verifies runtime contents; deploy.ps1 does not reference this file and its
# Assert-VLiteHaQualification gate is unchanged. "NamesPresent" is never verification: there is no
# runtime projection-digest proof, so content verification stays blocked. The create-only applier
# for an observed-absent app lives in secret-application.ps1; an existing app is never written.

$script:VLiteHaMaterializationSchema = 'vlite.ha-secret-materialization/1'
$script:VLiteHaSecretNameMax = 20  # ACA secret-name bound (aca::SECRET_NAME_MAX).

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

function New-VLiteHaSecretMaterializationPlan {
    param([Parameter(Mandatory)][hashtable]$State, [Parameter(Mandatory)][string]$Role)
    $role = Get-VLiteHaMaterializationRole $Role
    $generation = [int]$State.generation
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
        planSha256 = $null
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
        $outcome.missingSecretNames = @($Plan.entries | ForEach-Object { $_.secretName } | Sort-Object -CaseSensitive)
        return $outcome
    }
    $generation = [int]$Plan.binding.generation
    $planNames = [Collections.Generic.HashSet[string]]::new([string[]]@($Plan.entries | ForEach-Object { $_.secretName }),
        [StringComparer]::Ordinal)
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
    $old = @($Previous.entries | ForEach-Object { $_.secretName })
    $new = @($Next.entries | ForEach-Object { $_.secretName })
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
