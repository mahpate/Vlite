#Requires -Version 7.2
# Generation-bound ACA app-secret application safety gate (design-tenant-provisioning PRD,
# "ACA app-secret materialization contract"). No write primitive is currently safe.
#
# A live ARM probe found ACA does not honor If-None-Match: * on an existing app: a repeated PUT
# returned 201 and updated it. A pre-read 404 therefore cannot make a subsequent PUT create-only.
# This module builds the plan-bound body lazily, only after a validated Absent observation,
# checks it against the trusted New-VLiteHaAppTemplate shape and refuses every write; it has no transport.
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

function Test-VLiteHaSecretApplicationStrings($Value, [string[]]$Expected) {
    $actual = @($Value)
    if ($Value -isnot [Collections.IList] -or $actual.Count -ne $Expected.Count) { return $false }
    for ($i = 0; $i -lt $Expected.Count; $i++) {
        if ($actual[$i] -isnot [string] -or $actual[$i] -cne $Expected[$i]) { return $false }
    }
    $true
}

function Test-VLiteHaSecretApplicationCount($Value, [int]$Minimum) {
    ($Value -is [int] -or $Value -is [long]) -and $Value -ge $Minimum
}

function Test-VLiteHaSecretApplicationArgs([string]$Role, $Arguments) {
    # Exactly the role argument vectors New-VLiteHaAppTemplate (templates.ps1) emits. W-AUTH: each backend's one admin
    # token source is --token-file at its startup token, right after its trust file.
    switch ($Role) {
        'gateway' { return Test-VLiteHaSecretApplicationStrings $Arguments @('gateway', '--config', '/run/vlite/gateway.json') }
        'reader' {
            return Test-VLiteHaSecretApplicationStrings $Arguments @('/data/reader-a/database.vlite', '--serve-mode', 'reader',
                '--bind', '0.0.0.0:8080', '--allow-remote', '--gateway-trust-file', '/run/vlite/trust.json',
                '--token-file', '/run/vlite-token/backend.token', '--reader-apply-file', '/run/vlite/reader.json')
        }
    }
    $base = @('/data/vectors.vlite', '--serve-mode', 'writer', '--bind', '0.0.0.0:8080',
        '--allow-remote', '--gateway-trust-file', '/run/vlite/trust.json', '--token-file', '/run/vlite-token/backend.token',
        '--durability', 'full', '--authority-target-file', '/run/vlite/archive-target.json',
        '--archive-policy-file', '/run/vlite/archive-policy.json')
    $actual = @($Arguments)
    if ($Arguments -isnot [Collections.IList] -or ($actual.Count -ne $base.Count -and $actual.Count -ne $base.Count + 4)) { return $false }
    if (-not (Test-VLiteHaSecretApplicationStrings @($actual | Select-Object -First $base.Count) $base)) { return $false }
    if ($actual.Count -eq $base.Count) { return $true }
    $create = @($actual | Select-Object -Skip $base.Count)
    @($create | Where-Object { $_ -isnot [string] }).Count -eq 0 -and
        $create[0] -ceq '--create-if-missing' -and $create[1] -cmatch '^[1-9][0-9]{0,5}$' -and
        $create[2] -ceq '--create-format' -and $create[3] -cmatch '^[a-z0-9][a-z0-9._-]{0,31}$'
}

function Test-VLiteHaSecretApplicationProbes($Probes) {
    $expected = @(@('Startup', '/ready'), @('Readiness', '/ready'), @('Liveness', '/health'))
    $actual = @($Probes)
    if ($Probes -isnot [Collections.IList] -or $actual.Count -ne $expected.Count) { return $false }
    for ($i = 0; $i -lt $expected.Count; $i++) {
        $probe = $actual[$i]
        if (-not (Test-VLiteHaSecretApplicationKeys $probe @(
                'failureThreshold', 'httpGet', 'periodSeconds', 'successThreshold', 'timeoutSeconds', 'type')) -or
            $probe.type -cne $expected[$i][0] -or
            -not (Test-VLiteHaSecretApplicationKeys $probe.httpGet @('path', 'port')) -or
            $probe.httpGet.path -cne $expected[$i][1] -or $probe.httpGet.port -isnot [int] -or $probe.httpGet.port -ne 8080) {
            return $false
        }
        foreach ($field in @('failureThreshold', 'periodSeconds', 'successThreshold', 'timeoutSeconds')) {
            if (-not (Test-VLiteHaSecretApplicationCount $probe[$field] 1)) { return $false }
        }
    }
    $true
}

function Test-VLiteHaSecretApplicationIngress([string]$Role, $Ingress) {
    $traffic = @($Ingress.traffic)
    (Test-VLiteHaSecretApplicationKeys $Ingress @(
        'additionalPortMappings', 'allowInsecure', 'external', 'stickySessions', 'targetPort', 'traffic', 'transport'
    )) -and
        $Ingress.external -is [bool] -and $Ingress.external -eq ($Role -ceq 'gateway') -and
        $Ingress.targetPort -is [int] -and $Ingress.targetPort -eq 8080 -and
        $Ingress.transport -ceq 'http' -and $Ingress.allowInsecure -is [bool] -and -not $Ingress.allowInsecure -and
        $Ingress.additionalPortMappings -is [Collections.IList] -and @($Ingress.additionalPortMappings).Count -eq 0 -and
        (Test-VLiteHaSecretApplicationKeys $Ingress.stickySessions @('affinity')) -and $Ingress.stickySessions.affinity -ceq 'none' -and
        $Ingress.traffic -is [Collections.IList] -and $traffic.Count -eq 1 -and
        (Test-VLiteHaSecretApplicationKeys $traffic[0] @('latestRevision', 'weight')) -and
        $traffic[0].latestRevision -is [bool] -and $traffic[0].latestRevision -and
        $traffic[0].weight -is [int] -and $traffic[0].weight -eq 100
}

function Test-VLiteHaSecretApplicationScale([string]$Role, $Scale) {
    if (-not (Test-VLiteHaSecretApplicationKeys $Scale @('maxReplicas', 'minReplicas', 'rules')) -or
        -not (Test-VLiteHaSecretApplicationCount $Scale.minReplicas 0) -or
        -not (Test-VLiteHaSecretApplicationCount $Scale.maxReplicas 1) -or
        $Scale.minReplicas -gt $Scale.maxReplicas -or $Scale.rules -isnot [Collections.IList]) {
        return $false
    }
    $rules = @($Scale.rules)
    if ($Role -ceq 'writer') {
        return $Scale.minReplicas -eq 1 -and $Scale.maxReplicas -eq 1 -and $rules.Count -eq 0
    }
    # Only the template's HTTP concurrency rule; custom rules can carry secretRef auth.
    $rules.Count -eq 1 -and (Test-VLiteHaSecretApplicationKeys $rules[0] @('http', 'name')) -and
        $rules[0].name -ceq "$Role-http" -and (Test-VLiteHaSecretApplicationKeys $rules[0].http @('metadata')) -and
        (Test-VLiteHaSecretApplicationKeys $rules[0].http.metadata @('concurrentRequests')) -and
        $rules[0].http.metadata.concurrentRequests -is [string] -and
        $rules[0].http.metadata.concurrentRequests -cmatch '^[1-9][0-9]{0,5}$'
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
        -not (Test-VLiteHaSecretApplicationKeys $Body.identity @('type', 'userAssignedIdentities')) -or
        -not (Test-VLiteHaSecretApplicationKeys $Body.tags @('vliteHaDeployment', 'vliteHaProduction', 'vliteHaRole', 'vliteHaStorage'))) {
        throw $refuse
    }
    $role = [string]$Plan.binding.role
    $expectedDataType = switch ($role) {
        'gateway' { $null }
        'writer' { 'AzureFile' }
        'reader' { 'EmptyDir' }
        default { throw $refuse }
    }
    # The trusted template's tags exactly: non-production and unqualified storage.
    if ($Body.name -cne $Plan.binding.appName -or
        $Body.tags.vliteHaDeployment -cne $Plan.binding.deploymentId -or
        $Body.tags.vliteHaRole -cne $role -or
        $Body.tags.vliteHaProduction -cne 'false' -or
        $Body.tags.vliteHaStorage -cne 'unqualified-azure-files' -or
        $Body.properties.managedEnvironmentId -isnot [string] -or
        -not [StringComparer]::OrdinalIgnoreCase.Equals($Body.properties.managedEnvironmentId, $Plan.binding.environmentId) -or
        $Body.properties.workloadProfileName -isnot [string] -or [string]::IsNullOrWhiteSpace($Body.properties.workloadProfileName) -or
        $Body.location -isnot [string] -or [string]::IsNullOrWhiteSpace($Body.location) -or
        $Body.properties.configuration.activeRevisionsMode -cne 'Single' -or
        -not (Test-VLiteHaSecretApplicationIngress $role $Body.properties.configuration.ingress) -or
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
    # Secrets and projections in the plan's (and template's) sorted order, values bound by digest. W-AUTH: a backend's
    # startup token follows them, outside the witnessed set: checked by its shape only, 64 lowercase hexadecimal
    # characters, and projected only by vlite-token. The gateway gets none.
    $entries = @($Plan.entries)
    $token = $null
    if ($role -cne 'gateway') {
        if (-not $Plan.Contains('token') -or $Plan.token -isnot [Collections.IDictionary]) { throw $refuse }
        $token = $Plan.token
    } elseif ($Plan.Contains('token')) {
        throw $refuse
    }
    $secrets = @($Body.properties.configuration.secrets)
    $expectedSecrets = $entries.Count
    if ($null -ne $token) { $expectedSecrets++ }
    if ($Body.properties.configuration.secrets -isnot [Collections.IList] -or $secrets.Count -ne $expectedSecrets) { throw $refuse }
    for ($i = 0; $i -lt $entries.Count; $i++) {
        if (-not (Test-VLiteHaSecretApplicationKeys $secrets[$i] @('name', 'value')) -or
            $secrets[$i].name -isnot [string] -or $secrets[$i].value -isnot [string] -or
            $secrets[$i].name -cne $entries[$i].secretName -or
            (Get-VLiteHaSha256Hex ([Text.UTF8Encoding]::new($false).GetBytes($secrets[$i].value))) -cne $entries[$i].sha256) {
            throw $refuse
        }
    }
    if ($null -ne $token) {
        $last = $secrets[$entries.Count]
        if (-not (Test-VLiteHaSecretApplicationKeys $last @('name', 'value')) -or $last.name -isnot [string] -or $last.value -isnot [string] -or
            -not [string]::Equals($last.name, [string]$token.secretName, [StringComparison]::Ordinal) -or
            $last.value -cnotmatch '\A[0-9a-f]{64}\z') {
            throw $refuse
        }
    }
    $template = $Body.properties.template
    $suffix = $template.revisionSuffix
    if ($suffix -isnot [string] -or $suffix -cnotmatch '^[a-z][a-z0-9]*(?:-[a-z0-9]+)*$' -or
        ("$($Plan.binding.appName)--$suffix").Length -gt 64 -or
        -not (Test-VLiteHaSecretApplicationCount $template.terminationGracePeriodSeconds 0) -or
        -not (Test-VLiteHaSecretApplicationScale $role $template.scale) -or
        $template.containers -isnot [Collections.IList] -or @($template.containers).Count -ne 1) {
        throw $refuse
    }
    $container = @($template.containers)[0]
    if (-not (Test-VLiteHaSecretApplicationKeys $container @(
            'args', 'command', 'env', 'image', 'name', 'probes', 'resources', 'volumeMounts'
        )) -or
        $container.name -cne 'vlite' -or
        $container.image -isnot [string] -or $container.image -cnotmatch '^\S+$' -or
        -not (Test-VLiteHaSecretApplicationStrings $container.command @('/usr/local/bin/vlite-server')) -or
        -not (Test-VLiteHaSecretApplicationArgs $role $container.args) -or
        -not (Test-VLiteHaSecretApplicationKeys $container.resources @('cpu', 'memory')) -or
        -not ($container.resources.cpu -is [double] -or $container.resources.cpu -is [int]) -or $container.resources.cpu -le 0 -or
        $container.resources.memory -isnot [string] -or $container.resources.memory -cnotmatch '^[0-9]+(?:\.[0-9]+)?Gi$' -or
        -not (Test-VLiteHaSecretApplicationProbes $container.probes) -or
        -not (Test-VLiteHaSecretProjectionEnv $Plan $container.env)) {
        throw $refuse
    }
    $expectedVolumeCount = if ($null -eq $expectedDataType) { 1 } else { 3 }
    if ($template.volumes -isnot [Collections.IList] -or @($template.volumes).Count -ne $expectedVolumeCount) { throw $refuse }
    $secretVolumes = @($template.volumes | Where-Object {
        $_ -is [Collections.IDictionary] -and ($_.storageType -ieq 'Secret' -or $_.Contains('secrets'))
    })
    $configVolumes = @($secretVolumes | Where-Object { $_.name -is [string] -and [string]::Equals($_.name, 'vlite-config', [StringComparison]::Ordinal) })
    $tokenVolumes = @($secretVolumes | Where-Object { $_.name -is [string] -and [string]::Equals($_.name, 'vlite-token', [StringComparison]::Ordinal) })
    $expectedTokenVolumes = if ($null -ne $token) { 1 } else { 0 }
    if ($secretVolumes.Count -ne 1 + $expectedTokenVolumes -or $configVolumes.Count -ne 1 -or $tokenVolumes.Count -ne $expectedTokenVolumes -or
        $configVolumes[0].storageType -cne 'Secret' -or
        -not (Test-VLiteHaSecretApplicationKeys $configVolumes[0] @('name', 'secrets', 'storageType'))) {
        throw $refuse
    }
    $projections = @($configVolumes[0].secrets)
    if ($configVolumes[0].secrets -isnot [Collections.IList] -or $projections.Count -ne $entries.Count) { throw $refuse }
    for ($i = 0; $i -lt $entries.Count; $i++) {
        if (-not (Test-VLiteHaSecretApplicationKeys $projections[$i] @('path', 'secretRef')) -or
            $projections[$i].secretRef -cne $entries[$i].secretName -or $projections[$i].path -cne $entries[$i].path) {
            throw $refuse
        }
    }
    if ($null -ne $token) {
        $tokenProjection = @($tokenVolumes[0].secrets)
        if ($tokenVolumes[0].storageType -cne 'Secret' -or
            -not (Test-VLiteHaSecretApplicationKeys $tokenVolumes[0] @('name', 'secrets', 'storageType')) -or
            $tokenVolumes[0].secrets -isnot [Collections.IList] -or $tokenProjection.Count -ne 1 -or
            -not (Test-VLiteHaSecretApplicationKeys $tokenProjection[0] @('path', 'secretRef')) -or
            $tokenProjection[0].secretRef -isnot [string] -or $tokenProjection[0].path -isnot [string] -or
            -not [string]::Equals($tokenProjection[0].secretRef, [string]$token.secretName, [StringComparison]::Ordinal) -or
            -not [string]::Equals($tokenProjection[0].path, 'backend.token', [StringComparison]::Ordinal)) {
            throw $refuse
        }
    }
    $dataVolumes = @($template.volumes | Where-Object { $_.name -ceq 'vlite-data' })
    if ($null -eq $expectedDataType) {
        if ($dataVolumes.Count -ne 0) { throw $refuse }
    } elseif ($dataVolumes.Count -ne 1 -or $dataVolumes[0].storageType -cne $expectedDataType) {
        throw $refuse
    } elseif ($expectedDataType -ceq 'AzureFile' -and
        (-not (Test-VLiteHaSecretApplicationKeys $dataVolumes[0] @('mountOptions', 'name', 'storageName', 'storageType')) -or
            $dataVolumes[0].mountOptions -cne 'uid=10001,gid=10001,file_mode=0600,dir_mode=0700' -or
            $dataVolumes[0].storageName -isnot [string] -or [string]::IsNullOrWhiteSpace($dataVolumes[0].storageName))) {
        throw $refuse
    } elseif ($expectedDataType -ceq 'EmptyDir' -and
        -not (Test-VLiteHaSecretApplicationKeys $dataVolumes[0] @('name', 'storageType'))) {
        throw $refuse
    }
    $expectedMounts = @('vlite-config=/run/vlite')
    if ($null -ne $token) { $expectedMounts += 'vlite-token=/run/vlite-token' }
    if ($null -ne $expectedDataType) { $expectedMounts += 'vlite-data=/data' }
    if ($container.volumeMounts -isnot [Collections.IList]) { throw $refuse }
    $actualMounts = @($container.volumeMounts | ForEach-Object {
        if (-not (Test-VLiteHaSecretApplicationKeys $_ @('mountPath', 'volumeName'))) { throw $refuse }
        "$($_.volumeName)=$($_.mountPath)"
    })
    if (($actualMounts -join ',') -cne ($expectedMounts -join ',')) {
        throw $refuse
    }
}

function Invoke-VLiteHaSecretApplication {
    param(
        [Parameter(Mandatory)][string]$StateDirectory,
        [Parameter(Mandatory)]$Plan,
        # Builds the secret-bearing body; invoked only after the observation resolves to Absent.
        [Parameter(Mandatory)][scriptblock]$BodyFactory,
        [Parameter(Mandatory)][string]$SubscriptionId,
        [Parameter(Mandatory)][string]$ResourceGroup,
        [Parameter(Mandatory)][AllowNull()][object]$Observation
    )
    Assert-VLiteHaSecretMaterializationPlan $Plan | Out-Null
    Assert-VLiteHaMaterializationStateCurrent $StateDirectory $Plan
    Assert-VLiteHaSecretApplicationTarget $StateDirectory $Plan $SubscriptionId $ResourceGroup
    $resolved = Resolve-VLiteHaSecretMaterialization -StateDirectory $StateDirectory -Plan $Plan -LiveSecretObservation $Observation
    if ($resolved.result -ceq 'NotApplied') {
        throw 'secret_write_primitive_unproven: no qualified no-read writer exists (CLI update and direct secret-set paths read values; the secret-set path returns the secret list; explicit-array ARM PATCH replacement was observed but concurrency fencing, old-revision safety and unknown-outcome recovery remain unproven; omitted-secret semantics are unverified).'
    }
    if ($resolved.result -cne 'Absent') {
        $resolved.action = 'Stop'
        return $resolved
    }
    # Any factory error, terminating or not (even if the factory lowers its own preference), fails
    # closed; error records are captured rather than emitted, and other streams are discarded.
    $unavailable = 'secret_application_body_unavailable: the body factory failed; details are withheld.'
    try {
        $ErrorActionPreference = 'Stop'
        $produced = @(& $BodyFactory 2>&1 3>$null 4>$null 5>$null 6>$null)
    } catch {
        throw $unavailable
    }
    if (@($produced | Where-Object { $_ -is [Management.Automation.ErrorRecord] }).Count -ne 0) {
        $produced = $null
        throw $unavailable
    }
    if ($produced.Count -ne 1) {
        throw 'secret_application_body_mismatch: request body is not bound exactly to the plan; contents are withheld.'
    }
    Assert-VLiteHaSecretApplicationBody $Plan $produced[0]
    $produced = $null
    [ordered]@{
        result = 'Refused'; reason = 'secret_write_primitive_unproven'; action = 'Stop'
        planSha256 = $Plan.planSha256; statusCode = $null
    }
}
