#Requires -Version 7.2
# Generation-bound ACA app-secret application safety gate (design-tenant-provisioning PRD,
# "ACA app-secret materialization contract"). No write primitive is currently safe.
#
# A live ARM probe found ACA does not honor If-None-Match: * on an existing app: a repeated PUT
# returned 201 and updated it. A pre-read 404 therefore cannot make a subsequent PUT create-only.
# This module validates the plan-bound body and refuses every write; it has no transport.
#
# Refused (fail closed): writing an EXISTING app. A live probe confirmed that JSON Merge PATCH
# replaces an explicitly supplied secret array, but did not prove concurrency or recovery safety.
# The Azure CLI update path reads every secret value.
# In the inspected Azure CLI 2.93.0 / Container Apps extension 1.3.0b5, `az containerapp secret set`
# also calls listSecrets, carries existing values into create_or_update, and returns the secret list.
# ARM PATCH/PUT semantics for omitted secrets are unproven, and no qualified no-read writer exists.
#
# This file has no live transport, never reads secret values back, logs, persists or returns the body.
# It returns no success-shaped result. deploy.ps1 does not reference it and
# Assert-VLiteHaQualification still refuses unconditionally.
. (Join-Path $PSScriptRoot 'secret-observation.ps1')

function Assert-VLiteHaSecretApplicationTarget {
    param([string]$StateDirectory, $Plan, [string]$SubscriptionId, [string]$ResourceGroup)
    $refuse = 'secret_application_target_mismatch: explicit Azure target differs from the plan or private state path.'
    if ($SubscriptionId -cnotmatch '^[A-Za-z0-9._()-]{1,90}$' -or $ResourceGroup -cnotmatch '^[A-Za-z0-9._()-]{1,90}$' -or
        $Plan.binding.appName -cnotmatch '^[a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?$') {
        throw $refuse
    }
    $full = [IO.Path]::GetFullPath($StateDirectory)
    $parent = Split-Path -Parent $full
    $comparison = if ($IsWindows) { [StringComparison]::OrdinalIgnoreCase } else { [StringComparison]::Ordinal }
    if (-not [string]::Equals((Split-Path -Leaf $full), $Plan.binding.deploymentId, [StringComparison]::Ordinal) -or
        -not [string]::Equals((Split-Path -Leaf $parent), $ResourceGroup, $comparison) -or
        -not [string]::Equals((Split-Path -Leaf (Split-Path -Parent $parent)), $SubscriptionId, $comparison) -or
        -not [string]::Equals((Split-Path -Leaf (Split-Path -Parent (Split-Path -Parent $parent))), 'azure-ha', $comparison) -or
        -not $Plan.binding.environmentId.StartsWith("/subscriptions/$SubscriptionId/resourceGroups/$ResourceGroup/",
            [StringComparison]::OrdinalIgnoreCase)) {
        throw $refuse
    }
}

function Test-VLiteHaSecretApplicationKeys {
    param($Value, [string[]]$Expected)
    if ($Value -isnot [Collections.IDictionary]) { return $false }
    $actual = @($Value.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ','
    $expectedKeys = @($Expected | Sort-Object -CaseSensitive) -join ','
    $actual -ceq $expectedKeys
}

function Test-VLiteHaSecretProjectionEnv($Plan, $Entries) {
    # Exactly the four non-secret projection-witness bindings, in template order, with plain
    # values bound to the plan (no secretRef, nothing else).
    $expected = @(
        , @('VLITE_HA_PROJECTION_DEPLOYMENT_ID', [string]$Plan.binding.deploymentId)
        , @('VLITE_HA_PROJECTION_APP_NAME', [string]$Plan.binding.appName)
        , @('VLITE_HA_PROJECTION_ROLE', [string]$Plan.binding.role)
        , @('VLITE_HA_PROJECTION_GENERATION', [string][int]$Plan.binding.generation)
    )
    $actual = @($Entries)
    if ($Entries -isnot [Collections.IList] -or $actual.Count -ne $expected.Count) { return $false }
    for ($i = 0; $i -lt $expected.Count; $i++) {
        if (-not (Test-VLiteHaSecretApplicationKeys $actual[$i] @('name', 'value')) -or
            $actual[$i].name -cne $expected[$i][0] -or $actual[$i].value -isnot [string] -or
            $actual[$i].value -cne $expected[$i][1]) {
            return $false
        }
    }
    $true
}

function Assert-VLiteHaSecretApplicationBody {
    param($Plan, $Body)
    $refuse = 'secret_application_body_mismatch: request body is not bound exactly to the plan; contents are withheld.'
    if (-not (Test-VLiteHaSecretApplicationKeys $Body @('name', 'location', 'tags', 'identity', 'properties')) -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.properties @('configuration', 'managedEnvironmentId', 'workloadProfileName', 'template')) -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.properties.configuration @('activeRevisionsMode', 'ingress', 'secrets')) -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.properties.template @(
            'containers', 'revisionSuffix', 'scale', 'terminationGracePeriodSeconds', 'volumes'
        )) -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.identity @('type', 'userAssignedIdentities'))) {
        throw $refuse
    }
    $tagKeys = @($Body.tags.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ','
    if ($tagKeys -cne 'vliteHaDeployment,vliteHaProduction,vliteHaRole,vliteHaStorage' -and
        $tagKeys -cne 'vliteHaDeployment,vliteHaProduction,vliteHaQualification,vliteHaRole,vliteHaStorage') {
        throw $refuse
    }
    if ($Body.name -cne $Plan.binding.appName -or
        $Body.tags.vliteHaDeployment -cne $Plan.binding.deploymentId -or
        $Body.tags.vliteHaRole -cne $Plan.binding.role -or
        $Body.properties.managedEnvironmentId -isnot [string] -or
        -not [StringComparer]::OrdinalIgnoreCase.Equals($Body.properties.managedEnvironmentId, $Plan.binding.environmentId) -or
        $Body.location -isnot [string] -or [string]::IsNullOrWhiteSpace($Body.location) -or
        $Body.properties.configuration.activeRevisionsMode -cne 'Single' -or
        $Body.identity.type -cne 'UserAssigned' -or
        $Body.identity.userAssignedIdentities -isnot [Collections.IDictionary] -or
        $Body.identity.userAssignedIdentities.Count -ne 1) {
        throw $refuse
    }
    foreach ($identity in $Body.identity.userAssignedIdentities.GetEnumerator()) {
        if ($identity.Key -isnot [string] -or $identity.Key -notmatch '^/subscriptions/[^/]+/resourceGroups/[^/]+/providers/Microsoft\.ManagedIdentity/userAssignedIdentities/[^/]+$' -or
            -not (Test-VLiteHaSecretApplicationKeys $identity.Value @())) {
            throw $refuse
        }
    }
    foreach ($tag in $Body.tags.GetEnumerator()) {
        if ($tag.Value -isnot [string]) { throw $refuse }
    }
    $planned = @{}
    foreach ($entry in $Plan.entries) { $planned[$entry.secretName] = $entry }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($secret in @($Body.properties.configuration.secrets)) {
        if ($secret -isnot [Collections.IDictionary] -or
            (@($secret.Keys | ForEach-Object { "$_" } | Sort-Object -CaseSensitive) -join ',') -cne 'name,value' -or
            $secret.name -isnot [string] -or $secret.value -isnot [string] -or
            -not $planned.ContainsKey($secret.name) -or -not $seen.Add($secret.name) -or
            (Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($secret.value))) -cne $planned[$secret.name].sha256) {
            throw $refuse
        }
    }
    if ($seen.Count -ne $planned.Count) { throw $refuse }
    if ($Body.properties.template.containers.Count -ne 1 -or
        $Body.properties.template.containers[0].name -cne 'vlite' -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.properties.template.containers[0] @(
            'args', 'command', 'env', 'image', 'name', 'probes', 'resources', 'volumeMounts'
        )) -or
        -not (Test-VLiteHaSecretProjectionEnv $Plan $Body.properties.template.containers[0].env)) {
        throw $refuse
    }
    $role = [string]$Plan.binding.role
    $expectedDataType = switch ($role) {
        'gateway' { $null }
        'writer' { 'AzureFile' }
        'reader' { 'EmptyDir' }
        default { throw $refuse }
    }
    $expectedVolumeCount = if ($null -eq $expectedDataType) { 1 } else { 2 }
    if (@($Body.properties.template.volumes).Count -ne $expectedVolumeCount) { throw $refuse }
    $secretVolumes = @($Body.properties.template.volumes | Where-Object {
        $_ -is [Collections.IDictionary] -and ($_.storageType -ieq 'Secret' -or $_.Contains('secrets'))
    })
    if ($secretVolumes.Count -ne 1 -or $secretVolumes[0].storageType -cne 'Secret' -or
        $secretVolumes[0].name -cne 'vlite-config' -or
        -not (Test-VLiteHaSecretApplicationKeys $secretVolumes[0] @('name', 'secrets', 'storageType'))) {
        throw $refuse
    }
    $pairs = @(@($secretVolumes[0].secrets) | ForEach-Object {
        if ($_ -isnot [Collections.IDictionary]) { throw $refuse }
        "$($_.secretRef)=$($_.path)"
    } | Sort-Object -CaseSensitive) -join ','
    $expectedPairs = @($Plan.entries | ForEach-Object { "$($_.secretName)=$($_.path)" } | Sort-Object -CaseSensitive) -join ','
    if ($pairs -cne $expectedPairs) { throw $refuse }
    $dataVolumes = @($Body.properties.template.volumes | Where-Object { $_.name -ceq 'vlite-data' })
    if ($null -eq $expectedDataType) {
        if ($dataVolumes.Count -ne 0) { throw $refuse }
    } elseif ($dataVolumes.Count -ne 1 -or $dataVolumes[0].storageType -cne $expectedDataType) {
        throw $refuse
    } elseif ($expectedDataType -ceq 'AzureFile' -and
        (-not (Test-VLiteHaSecretApplicationKeys $dataVolumes[0] @('mountOptions', 'name', 'storageName', 'storageType')) -or
            $dataVolumes[0].storageName -isnot [string] -or [string]::IsNullOrWhiteSpace($dataVolumes[0].storageName))) {
        throw $refuse
    } elseif ($expectedDataType -ceq 'EmptyDir' -and
        -not (Test-VLiteHaSecretApplicationKeys $dataVolumes[0] @('name', 'storageType'))) {
        throw $refuse
    }
    $expectedMounts = @('vlite-config=/run/vlite')
    if ($null -ne $expectedDataType) { $expectedMounts += 'vlite-data=/data' }
    $actualMounts = @($Body.properties.template.containers[0].volumeMounts | ForEach-Object {
        if (-not (Test-VLiteHaSecretApplicationKeys $_ @('mountPath', 'volumeName'))) { throw $refuse }
        "$($_.volumeName)=$($_.mountPath)"
    } | Sort-Object -CaseSensitive)
    if (($actualMounts -join ',') -cne (@($expectedMounts | Sort-Object -CaseSensitive) -join ',')) {
        throw $refuse
    }
}

function Invoke-VLiteHaSecretApplication {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)]$Plan,
        [Parameter(Mandatory)]$Body,
        [Parameter(Mandatory)][string]$SubscriptionId,
        [Parameter(Mandatory)][string]$ResourceGroup,
        [Parameter(Mandatory)][AllowNull()][object]$Observation
    )
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    Assert-VLiteHaSecretApplicationTarget $StateDirectory $Plan $SubscriptionId $ResourceGroup
    Assert-VLiteHaSecretApplicationBody $Plan $Body
    $resolved = Resolve-VLiteHaSecretMaterialization -StateDirectory $StateDirectory -Plan $Plan -LiveSecretObservation $Observation
    if ($resolved.result -ceq 'NotApplied') {
        throw 'secret_write_primitive_unproven: no qualified no-read writer exists (CLI update and direct secret-set paths read values; the secret-set path returns the secret list; explicit-array ARM PATCH replacement was observed but concurrency fencing, old-revision safety and unknown-outcome recovery remain unproven; omitted-secret semantics are unverified).'
    }
    if ($resolved.result -cne 'Absent') {
        $resolved.action = 'Stop'
        return $resolved
    }
    [ordered]@{
        result = 'Refused'; reason = 'secret_write_primitive_unproven'; action = 'Stop'
        planSha256 = $Plan.planSha256; statusCode = $null
    }
}
