#Requires -Version 7.2
# Offline tests for the fail-closed HA qualification evidence protocol (qualification-protocol.ps1).
# Evidence is synthetic; no collector runs and nothing is marked qualified.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'qualification-protocol.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

$deploymentId = 'test-ha'
$image = 'example.invalid/vlite@sha256:' + ('a' * 64)
$now = [DateTimeOffset]::Parse('2026-11-28T10:00:00Z')
$container = '/subscriptions/s/resourceGroups/g/providers/Microsoft.Storage/storageAccounts/a/blobServices/default/containers/'

function New-Observation([string]$Gate) {
    switch ($Gate) {
        'runtime_capability' { @{
            imageReference = $image; platform = @{ os = 'linux'; architecture = 'amd64' }
            serverFlags = @('--serve-mode', '--gateway-trust-file', '--authority-target-file', '--archive-policy-file', '--reader-apply-file', '--bind')
        } }
        'route_inventory' { @{ httpStatus = 200; routes = @(); nextLink = $null } }
        'effective_grants' { @{
            principals = @(
                @{ role = 'gateway'; principalId = 'p-gw'; groupMemberships = @() }
                @{ role = 'writer'; principalId = 'p-wr'; groupMemberships = @() }
            )
            assignments = @(
                @{ role = 'gateway'; roleDefinitionName = 'Storage Blob Data Reader'; scope = $container + 'control'; inherited = $false }
                @{ role = 'writer'; roleDefinitionName = 'Storage Blob Data Contributor'; scope = $container + 'data'; inherited = $false }
                @{ role = 'writer'; roleDefinitionName = 'Storage Blob Data Contributor'; scope = $container + 'coordination'; inherited = $false }
            )
        } }
        'quota_storage' { @{
            coreQuota = @{ limit = 100; currentValue = 10 }; plannedCores = 4
            storage = @{ sku = 'Standard_ZRS'; httpsOnly = $true; minimumTlsVersion = 'TLS1_2'; allowSharedKeyAccess = $false }
        } }
        'writer_only_routing' { @{
            writerBackend = 'https://test-writer.internal.example'
            routes = @(@{ tenant = 't1'; backend = 'https://test-writer.internal.example' })
            readerEndpoints = @()
        } }
        'recovery_authority' { @{
            quiesce = @{ flushed = $true; lossReport = 'no unacknowledged writes' }
            authorityInit = @{ firstCreate = 'Created'; secondCreate = 'AlreadyExists' }
            oldRevisions = @(@{ name = 'test-writer--old'; replicas = 0 })
            handoff = @{ expectedEpoch = 4; newEpoch = 5; result = 'Committed' }
        } }
        'secret_materialization' { @{ planSha256 = @('b' * 64); liveSecretNames = @('verify-g7') } }
    }
}

function New-Evidence([string]$Gate, [hashtable]$Observation) {
    [ordered]@{
        schema = 'vlite.ha-qualification-evidence/1'; gate = $Gate; deploymentId = $deploymentId
        imageDigest = $image; collectedAt = $now.AddMinutes(-5).ToString('o')
        collector = @{ name = "collect-$Gate"; version = '1'; sha256 = 'c' * 64 }
        observation = $Observation
    }
}

function Write-Evidence([string]$Dir, [string]$Gate, $Evidence) {
    $json = if ($Evidence -is [string]) { $Evidence } else { $Evidence | ConvertTo-Json -Depth 10 }
    [IO.File]::WriteAllText((Join-Path $Dir "$Gate.json"), $json, [Text.UTF8Encoding]::new($false))
}

function Invoke-Protocol([string]$Dir) {
    Test-VLiteHaQualificationEvidence -EvidenceDirectory $Dir -DeploymentId $deploymentId -ImageDigest $image -Now $now
}

function Get-Gate($Report, [string]$Gate) { @($Report.gates | Where-Object { $_.gate -ceq $Gate })[0] }

$gates = @('runtime_capability', 'route_inventory', 'effective_grants', 'quota_storage',
    'writer_only_routing', 'recovery_authority', 'secret_materialization')
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("vlite-qual-" + [Guid]::NewGuid().ToString('N'))
try {
    Assert ((@(Get-VLiteHaQualificationGates) -join ',') -ceq ($gates -join ',')) 'Gate inventory differs from the deploy.ps1 refusal list.'

    # --- Empty evidence: every gate Blocked with evidence_missing; overall Blocked.
    $empty = Join-Path $tempRoot 'empty'; [IO.Directory]::CreateDirectory($empty) | Out-Null
    $report = Invoke-Protocol $empty
    Assert ($report.result -ceq 'Blocked') 'Missing evidence must block.'
    foreach ($gate in $gates) {
        $g = Get-Gate $report $gate
        Assert ($g.status -ceq 'Blocked' -and $g.reasons -contains 'evidence_missing') "$gate must be blocked when missing."
    }
    Assert ((Invoke-Protocol (Join-Path $tempRoot 'absent')).result -ceq 'Blocked') 'Missing directory must block.'

    # --- Complete synthetic evidence: criteria evaluated per gate; overall still never Qualified.
    $full = Join-Path $tempRoot 'full'; [IO.Directory]::CreateDirectory($full) | Out-Null
    foreach ($gate in $gates) { Write-Evidence $full $gate (New-Evidence $gate (New-Observation $gate)) }
    $report = Invoke-Protocol $full
    Assert ($report.result -ceq 'Blocked') 'Overall result must remain Blocked while open blockers exist.'
    Assert ($report.result -cnotin @('Qualified', 'Passed', 'Verified')) 'Protocol must never report qualification.'
    foreach ($gate in @('runtime_capability', 'route_inventory', 'effective_grants', 'writer_only_routing')) {
        $g = Get-Gate $report $gate
        Assert ($g.status -ceq 'CriteriaMetAwaitingGateOwner' -and $g.reasons.Count -eq 0) "$gate criteria should be met: $($g.reasons -join ',')"
        Assert ($g.evidenceSha256 -match '^[0-9a-f]{64}$') "$gate must bind the evidence digest."
    }
    $secret = Get-Gate $report 'secret_materialization'
    Assert ($secret.status -ceq 'Blocked' -and $secret.reasons -contains 'runtime_projection_collection_unproven') 'Secret gate must stay blocked.'
    $recovery = Get-Gate $report 'recovery_authority'
    Assert ($recovery.status -ceq 'Blocked' -and $recovery.reasons -contains 'actuator_fence_unproven') 'Recovery gate must stay blocked by OD-002.'
    Assert ($recovery.criteriaReasons.Count -eq 0) 'Recovery criteria themselves should be met by the fixture.'
    $quota = Get-Gate $report 'quota_storage'
    Assert ($quota.status -ceq 'Blocked' -and $quota.reasons -contains 'quota_unproven' -and $quota.criteriaReasons.Count -eq 0) 'Quota gate must stay blocked by OD-006.'

    # --- Envelope failures block (malformed, wrong binding, stale, future, unknown schema, links).
    $envelopeCases = @(
        @{ Mutate = { param($e) '{not json' }; Reason = 'evidence_malformed' }
        @{ Mutate = { param($e) '[1,2]' }; Reason = 'evidence_malformed' }
        @{ Mutate = { param($e) $e.schema = 'other/1'; $e }; Reason = 'evidence_schema_unknown' }
        @{ Mutate = { param($e) $e.gate = 'route_inventory'; $e }; Reason = 'evidence_binding_mismatch' }
        @{ Mutate = { param($e) $e.deploymentId = 'other'; $e }; Reason = 'evidence_binding_mismatch' }
        @{ Mutate = { param($e) $e.imageDigest = 'example.invalid/vlite:latest'; $e }; Reason = 'evidence_binding_mismatch' }
        @{ Mutate = { param($e) $e.collectedAt = $now.AddHours(-2).ToString('o'); $e }; Reason = 'evidence_stale' }
        @{ Mutate = { param($e) $e.collectedAt = $now.AddHours(1).ToString('o'); $e }; Reason = 'evidence_from_future' }
        @{ Mutate = { param($e) $e.collectedAt = 'yesterday'; $e }; Reason = 'evidence_malformed' }
        @{ Mutate = { param($e) $e.collector = @{ name = 'x' }; $e }; Reason = 'evidence_collector_unbound' }
        @{ Mutate = { param($e) $e.Remove('observation'); $e }; Reason = 'evidence_malformed' }
    )
    $i = 0
    foreach ($case in $envelopeCases) {
        $dir = Join-Path $tempRoot "env$i"; $i++
        [IO.Directory]::CreateDirectory($dir) | Out-Null
        $evidence = & $case.Mutate (New-Evidence 'runtime_capability' (New-Observation 'runtime_capability'))
        Write-Evidence $dir 'runtime_capability' $evidence
        $g = Get-Gate (Invoke-Protocol $dir) 'runtime_capability'
        Assert ($g.status -ceq 'Blocked' -and $g.reasons -contains $case.Reason) "Envelope case $i expected $($case.Reason); got $($g.reasons -join ',')"
    }

    # --- Per-gate criteria failures block with specific reasons.
    $criteriaCases = @(
        ,@('runtime_capability', { param($o) $o.imageReference = 'example.invalid/vlite:latest' }, 'runtime_image_not_digest_bound')
        ,@('runtime_capability', { param($o) $o.platform.architecture = 'arm64' }, 'runtime_platform_mismatch')
        ,@('runtime_capability', { param($o) $o.serverFlags = @('--serve-mode') }, 'runtime_capability_missing')
        ,@('route_inventory', { param($o) $o.routes = @(@{ name = 'r' }) }, 'environment_routes_present')
        ,@('route_inventory', { param($o) $o.routes = $null }, 'route_inventory_incomplete')
        ,@('route_inventory', { param($o) $o.nextLink = 'https://next' }, 'route_inventory_incomplete')
        ,@('route_inventory', { param($o) $o.httpStatus = 206 }, 'route_inventory_incomplete')
        ,@('effective_grants', { param($o) $o.assignments += @{ role = 'gateway'; roleDefinitionName = 'Storage Blob Data Contributor'; scope = $container + 'control'; inherited = $false } }, 'gateway_write_grant')
        ,@('effective_grants', { param($o) $o.assignments[1].scope = '/subscriptions/s/resourceGroups/g' }, 'grant_scope_broader_than_container')
        ,@('effective_grants', { param($o) $o.principals += @{ role = 'reader'; principalId = 'p-rd'; groupMemberships = @() }; $o.assignments += @{ role = 'reader'; roleDefinitionName = 'Storage Blob Data Contributor'; scope = $container + 'coordination'; inherited = $false } }, 'reader_pin_scope_unproven')
        ,@('effective_grants', { param($o) $o.assignments += @{ role = 'writer'; roleDefinitionName = 'Owner'; scope = $container + 'data'; inherited = $true } }, 'grant_role_unrecognized')
        ,@('effective_grants', { param($o) $o.principals[0].Remove('groupMemberships') }, 'grant_inventory_incomplete')
        ,@('effective_grants', { param($o) $o.assignments = @($o.assignments | Where-Object { $_.role -ne 'writer' }) }, 'writer_data_grant_missing')
        ,@('quota_storage', { param($o) $o.plannedCores = 95 }, 'core_quota_insufficient')
        ,@('quota_storage', { param($o) $o.storage.allowSharedKeyAccess = $true }, 'storage_profile_unqualified')
        ,@('quota_storage', { param($o) $o.storage.sku = 'Standard_LRS' }, 'storage_profile_unqualified')
        ,@('writer_only_routing', { param($o) $o.routes[0].backend = 'https://test-reader.internal.example' }, 'non_writer_route')
        ,@('writer_only_routing', { param($o) $o.readerEndpoints = @('https://test-reader.internal.example') }, 'reader_endpoint_published')
        ,@('writer_only_routing', { param($o) $o.routes = @() }, 'control_directory_unobserved')
        ,@('recovery_authority', { param($o) $o.oldRevisions[0].replicas = 1 }, 'old_writer_replicas_running')
        ,@('recovery_authority', { param($o) $o.handoff.newEpoch = 6 }, 'epoch_not_successor')
        ,@('recovery_authority', { param($o) $o.authorityInit.secondCreate = 'Created' }, 'authority_init_not_create_only')
        ,@('recovery_authority', { param($o) $o.quiesce.lossReport = '' }, 'quiesce_unacknowledged')
    )
    foreach ($case in $criteriaCases) {
        $gate, $mutate, $reason = $case
        $observation = New-Observation $gate
        & $mutate $observation
        $reasons = @(Test-VLiteHaQualificationCriteria -Gate $gate -Observation ($observation | ConvertTo-Json -Depth 10 | ConvertFrom-Json -AsHashtable) -ImageDigest $image)
        Assert ($reasons -contains $reason) "$gate expected $reason; got $($reasons -join ',')"
    }
    foreach ($gate in $gates) {
        $reasons = @(Test-VLiteHaQualificationCriteria -Gate $gate -Observation @{} -ImageDigest $image)
        Assert ($reasons.Count -gt 0) "$gate must refuse an empty observation."
    }

    # --- Not wired to deployment; the production gate still refuses unconditionally.
    $deploySource = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')
    Assert (-not $deploySource.Contains('qualification-protocol')) 'deploy.ps1 must not wire the qualification protocol.'
    $source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'qualification-protocol.ps1')
    Assert (-not ($source -match "'Qualified'|`"Qualified`"")) 'Protocol must not be able to emit Qualified.'
} finally {
    if (Test-Path -LiteralPath $tempRoot) { Remove-Item -LiteralPath $tempRoot -Recurse -Force }
}
'qualification-protocol tests passed'
