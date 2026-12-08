#Requires -Version 7.2
# Offline tests for the runtime secret-projection witness validator (secret-projection.ps1).
# Test-only, non-secret file contents come from tests/fixtures/ha/secret-projection-vector.json,
# the same vector src/server/secret_projection.rs hashes, so both languages pin one digest.
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'deploy.ps1')
. (Join-Path $PSScriptRoot 'secret-materialization.ps1')
. (Join-Path $PSScriptRoot 'secret-projection.ps1')
. (Join-Path $PSScriptRoot 'archive-authority.test-helper.ps1')

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Assert-Throws([scriptblock]$Action, [string]$Pattern) {
    $failure = $null
    try { & $Action | Out-Null } catch { $failure = $_.Exception.Message }
    Assert ($failure -and $failure -match $Pattern) "Expected refusal /$Pattern/; received: $failure"
    $script:LastFailure = $failure
}

$vectorPath = Join-Path $PSScriptRoot '../../../tests/fixtures/ha/secret-projection-vector.json'
$vector = Get-Content -Raw -LiteralPath $vectorPath | ConvertFrom-Json -AsHashtable
$files = $vector.files

# The plan derives from private generation state exactly as for a live deployment; only the
# material values are the vector's test-only file contents.
$state = @{
    deploymentId = 'test-ha'
    environmentId = '/subscriptions/test-sub/resourceGroups/test-rg/providers/Microsoft.App/managedEnvironments/test-env'
    generation = 7
    generationSha256 = 'a' * 64
    deploymentSha256 = 'b' * 64
    appNames = @{ gateway = 'test-gateway'; writer = 'test-writer'; reader = 'test-reader' }
    material = @{
        'verify-g7' = $files['public-keys.json']
        'control-target-g7' = $files['control-target.json']
        'gw-seed-g7' = $files['signing-key']
        'gateway-config-g7' = $files['gateway.json']
    }
}
$plan = New-VLiteHaSecretMaterializationPlan -State $state -Role Gateway

function New-Report([hashtable]$Overrides = @{}) {
    $report = [ordered]@{
        schema = 'vlite.ha-secret-projection/1'
        deployment_id = 'test-ha'
        app_name = 'test-gateway'
        role = 'gateway'
        generation = 7
        files = @('control-target.json', 'gateway.json', 'public-keys.json', 'signing-key')
        projection_sha256 = $vector.projection_sha256
    }
    foreach ($key in $Overrides.Keys) { $report[$key] = $Overrides[$key] }
    # Round-trip as the collector would parse a /ready body.
    $report | ConvertTo-Json -Depth 5 -Compress | ConvertFrom-Json -AsHashtable
}

function Assert-NoContents([string]$Text) {
    foreach ($contents in $files.Values) {
        Assert (-not $Text.Contains($contents)) 'Validator output must never contain mounted file contents.'
    }
}

# --- Cross-language canonical digest: PowerShell over plan digests == Rust over file bytes.
$expected = Get-VLiteHaSecretProjectionDigest $plan
Assert ($expected.sha256 -ceq $vector.projection_sha256) "Plan-derived projection digest must equal the shared vector; got $($expected.sha256)."
Assert (($expected.files -join ',') -ceq 'control-target.json,gateway.json,public-keys.json,signing-key') 'Files must be in byte order.'

$outcome = Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report)
Assert ($outcome.result -ceq 'ProjectionDigestMatchesPlan' -and $outcome.action -ceq 'Stop') 'A matching report is evidence only and must stop.'
Assert ($outcome.reason -ceq 'per_replica_collection_unproven') 'A matching report must not claim per-replica collection.'
Assert ($outcome.planSha256 -ceq $plan.planSha256 -and $outcome.projectionSha256 -ceq $vector.projection_sha256) 'Outcome must bind plan and projection digests.'
Assert ((($outcome.Keys | Sort-Object -CaseSensitive) -join ',') -ceq 'action,planSha256,projectionSha256,reason,result') 'Outcome must contain only the value-free envelope.'
Assert (-not ($outcome.result -cmatch 'Verified|Qualified|Applied')) 'Outcome must never claim verification, qualification or application.'
Assert-NoContents ($outcome | ConvertTo-Json -Compress)

# --- Wrong file contents (plan from other material) give a digest mismatch.
$otherState = $state.Clone(); $otherState.material = $state.material.Clone()
$otherState.material['gw-seed-g7'] = 'test-only-other-seed'
$otherPlan = New-VLiteHaSecretMaterializationPlan -State $otherState -Role Gateway
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $otherPlan -Report (New-Report) } 'secret_projection_digest_mismatch'
Assert-NoContents $script:LastFailure
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ projection_sha256 = 'c' * 64 }) } 'secret_projection_digest_mismatch'

# --- Missing, extra, repeated or reordered files.
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('control-target.json', 'gateway.json', 'public-keys.json') }) } 'secret_projection_file_missing: .*signing-key'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('control-target.json', 'gateway.json', 'public-keys.json', 'signing-key', 'trust.json') }) } 'secret_projection_file_unplanned'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('control-target.json', 'gateway.json', 'public-keys.json', 'trust.json') }) } 'secret_projection_file_missing'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('control-target.json', 'gateway.json', 'public-keys.json', 'signing-key', 'signing-key') }) } 'secret_projection_report_invalid: files must not repeat'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('signing-key', 'control-target.json', 'gateway.json', 'public-keys.json') }) } 'byte order'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report @{ files = @('Control-target.json', 'gateway.json', 'public-keys.json', 'signing-key') }) } 'secret_projection_file_missing'

# --- Binding mismatches: deployment, app, role, generation.
foreach ($override in @(
    @{ deployment_id = 'other-ha' }
    @{ app_name = 'test-writer' }
    @{ app_name = 'TEST-GATEWAY' }
    @{ role = 'writer' }
    @{ generation = 8 }
)) {
    Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report $override) } 'secret_projection_binding_mismatch'
}
$writerState = $state.Clone(); $writerState.material = @{
    'verify-g7' = 'x'; 'writer-control-target-g7' = 'x'; 'writer-trust-g7' = 'x'
    'writer-archive-target-g7' = '{"account":"teststorage","auth":"managed_identity","client_id":"test-writer-client","container":"test-data","coordination_container":"test-coordination","prefix":"test/tenant/"}'
    'writer-archive-policy-g7' = 'x'
    # W-AUTH: a backend plan binds its startup token, which stays outside the witnessed /run/vlite set.
    'backend-token-g7' = ('0123456789abcdef' * 4)
}
$archiveRoot = Join-Path ([IO.Path]::GetTempPath()) ('vlite-secret-proj-' + [Guid]::NewGuid().ToString('N'))
try {
    $archive = New-TestArchiveAuthority $archiveRoot
    $writerState.archiveAuthority = ConvertTo-VLiteHaArchiveAuthority $archive.Authority 'test-ha'
    $writerState.archiveBinding = (Get-VLiteHaStoreArchiveBinding $writerState.archiveAuthority).record
    $writerPlan = New-VLiteHaSecretMaterializationPlan -State $writerState -Role Writer -ArchiveAuthority $archive.Authority
} finally {
    Remove-Item -LiteralPath $archiveRoot -Recurse -Force -ErrorAction SilentlyContinue
}
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $writerPlan -Report (New-Report) } 'secret_projection_binding_mismatch'

# --- Malformed reports fail closed.
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report $null } 'secret_projection_report_invalid'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report 'text' } 'secret_projection_report_invalid'
$extra = New-Report; $extra['value'] = 'test-only-not-a-seed'
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report $extra } 'secret_projection_report_invalid'
Assert-NoContents $script:LastFailure
$missingKey = New-Report; $missingKey.Remove('projection_sha256')
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report $missingKey } 'secret_projection_report_invalid'
foreach ($override in @(
    @{ schema = 'vlite.ha-secret-projection/2' }
    @{ generation = '7' }
    @{ files = 'signing-key' }
    @{ projection_sha256 = $vector.projection_sha256.ToUpperInvariant() }
    @{ projection_sha256 = 'abc' }
)) {
    Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $plan -Report (New-Report $override) } 'secret_projection_report_invalid'
}

# --- A tampered plan is refused before any comparison.
$tampered = New-VLiteHaSecretMaterializationPlan -State $state -Role Gateway
$tampered.entries[0].sha256 = 'f' * 64
Assert-Throws { Test-VLiteHaSecretProjectionReport -Plan $tampered -Report (New-Report) } 'secret_materialization_plan_digest_mismatch'

# --- Not wired: offline only, deployment and the production gate unchanged.
$source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'secret-projection.ps1')
$code = ($source -split '\r?\n' | Where-Object { $_ -notmatch '^\s*#' }) -join "`n"
Assert (-not ($code -match '(?m)\baz\b\s|Invoke-RestMethod|Invoke-WebRequest|HttpClient|listSecrets|ReadAllBytes|Get-Content')) 'Projection validator must not call Azure, a replica or read files.'
Assert (-not (Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'deploy.ps1')).Contains('secret-projection')) 'deploy.ps1 must not wire the projection validator.'
$config = @{
    EnableHa = $true; AllowUnqualifiedWriterStorage = $true; EnableReaders = $true
    SubscriptionId = 'test-sub'; ResourceGroup = 'test-rg'; Location = 'test-region'
    DeploymentId = 'test-ha'; Environment = 'test-ha-env'
}
Assert-Throws { Assert-VLiteHaQualification $config } 'HA deployment is blocked'

Write-Output 'All secret projection witness tests passed.'
