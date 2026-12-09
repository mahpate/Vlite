#Requires -Version 5.1
# DD-009 S8 D9 step (decision 41 B-D9 part 2, s8-d9-step.ps1), offline. The candidate's anchors against the digests and
# keys the product pinned (candidate_vectors.json); the d9 values and the envelope the request step builds from them;
# S5's d9-accept contract (2026-12-04), row by row; the reader over the real log channel with a fake workspace; every
# section-D refusal, before any write; and the orchestration with injected stubs. -Mutation <name> runs the suite against
# one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-d9-step.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @('DD-009 S8 D9 step: decision 41''s B-D9 part 2.', 'DD-009 S8 D9 step (comment-only control): decision 41''s B-D9 part 2.')
    # The candidate as d9-accept reads it, and its claims.
    candidateType = @('if ($bytes -isnot [byte[]]) { Stop-VLiteS8D9Step ''candidate'' }', 'if ($false) { Stop-VLiteS8D9Step ''candidate'' }')
    candidateSize = @('$bytes.Length -le $script:VLiteS8D9MaxRecord) {', '$bytes.Length -le ($script:VLiteS8D9MaxRecord + 1)) {')
    candidateProfile = @('Assert-VLiteS8S7Profile $decoded', '$null = $decoded')
    candidateCanonical = @('[string]::Equals((ConvertTo-VLiteS8C4Canonical $decoded), $text, [StringComparison]::Ordinal)', '$true')
    candidateSchema = @('[string]::Equals($decoded[''schema''], $script:VLiteS8D9CandidateSchema, [StringComparison]::Ordinal)', '$true')
    gDigest = @('value = (Get-VLiteS8C4Digest $script:VLiteS8D9CandidateSchema $bytes) }', 'value = (Get-VLiteS8Sha256 $bytes) }')
    keyMatch = @('if (-not $match.Success) { Stop-VLiteS8D9Step ''acceptance key'' }', 'if ($false) { Stop-VLiteS8D9Step ''acceptance key'' }')
    keyStem = @('''\Add009-d9/acceptances/([0-9a-f]{64})\.json\z''', '''\Add009-d9/acceptances/([0-9a-f]{64}\.json)\z''')
    claimDigest = @('if (-not (Test-VLiteS8D9StepSame $Candidate[''digest''] $digest)) {', 'if ($false) {')
    claimKey = @('if ($Candidate[''idempotency_key''] -isnot [string] -or -not [string]::Equals($Candidate[''idempotency_key''], $stem, [StringComparison]::Ordinal)) {', 'if ($false) {')
    sameOrdinal = @('(ConvertTo-VLiteS8C4Canonical $Right), [StringComparison]::Ordinal) }', '(ConvertTo-VLiteS8C4Canonical $Right), [StringComparison]::OrdinalIgnoreCase) }')
    sameProfile = @('catch { return $false }', 'catch { return $true }')
    # Section D, and the two references.
    tenantGrammar = @('$TenantId -cnotmatch ''\A[0-9a-f]{32}\z''', '$TenantId -cnotmatch ''\A[0-9a-fA-F]{32}\z''')
    tenantEqual = @('-not [string]::Equals($TenantId, $bound.scope.tenant_id, [StringComparison]::Ordinal)) {', '$false) {')
    runGrammar = @('$RunId -cnotmatch ''\A[0-9a-f]{12}\z''', '$RunId -cnotmatch ''\A[0-9a-fA-F]{12}\z''')
    runEqual = @('-not [string]::Equals($RunId, $bound.run_id, [StringComparison]::Ordinal)) {', '$false) {')
    bindingSame = @('if ($Binding -isnot [Collections.IDictionary] -or -not (Test-VLiteS8D9StepSame $Binding $bound)) {', 'if ($Binding -isnot [Collections.IDictionary]) {')
    bindingDigest = @('if (-not (Test-VLiteS8D9StepSame $digest $info.candidate.c4.binding_digest)) {', 'if ($false) {')
    bindingDomain = @('$digest = Get-VLiteS8C4Tagged ''vlite.s8-c4-binding/1''', '$digest = Get-VLiteS8C4Tagged ''vlite.s8-c4-foundation/1''')
    candidateRef = @('if (-not (Test-VLiteS8D9StepRef $CandidateRef) -or', 'if ($false -or')
    candidateRefSha = @('-not [string]::Equals($CandidateRef[''raw_sha256''], (Get-VLiteS8Sha256 $info.bytes), [StringComparison]::Ordinal) -or', '$false -or')
    candidateRefLength = @('$CandidateRef[''byte_length''] -ne $info.bytes.Length) {', '$false) {')
    liveRef = @('if (-not (Test-VLiteS8D9StepRef $LiveRef)) {', 'if ($false) {')
    valuesLive = @('c4_packet = (Copy-VLiteS8D9StepRef $LiveRef)', 'c4_packet = (Copy-VLiteS8D9StepRef $CandidateRef)')
    refMembers = @('(Test-VLiteS8D9Members $Ref @(''name'', ''raw_sha256'', ''byte_length'', ''media_type'', ''retention_revision''))', '($Ref -is [Collections.IDictionary])')
    refSha = @('(Test-VLiteS8D9Text $Ref[''raw_sha256''] ''\A[0-9a-f]{64}\z'')', '(Test-VLiteS8D9Text $Ref[''raw_sha256''] ''\A[0-9a-fA-F]{64}\z'')')
    refName = @('[string]::Equals($Ref[''name''], "objects/$($Ref[''raw_sha256''])", [StringComparison]::Ordinal) -and', '$true -and')
    refMin = @('(Test-VLiteS8D9Count $Ref[''byte_length''] 1)', '(Test-VLiteS8D9Count $Ref[''byte_length''] 0)')
    refMax = @('$Ref[''byte_length''] -le [long]$script:VLiteS8D9MaxRecord', '$Ref[''byte_length''] -le [long]($script:VLiteS8D9MaxRecord + 1)')
    refMedia = @('[string]::Equals($Ref[''media_type''], ''application/json'', [StringComparison]::Ordinal)', '[string]::Equals($Ref[''media_type''], ''application/json'', [StringComparison]::OrdinalIgnoreCase)')
    refRevision = @('$Ref[''retention_revision''] ''\A[\x21-\x7e]{1,128}\z''', '$Ref[''retention_revision''] ''\A[\x20-\x7e]{1,128}\z''')
    refRevisionLength = @('$Ref[''retention_revision''] ''\A[\x21-\x7e]{1,128}\z''', '$Ref[''retention_revision''] ''\A[\x21-\x7e]{1,129}\z''')
    # S5's contract, row by row, and how a row is chosen.
    rowAccepted = @('@(''Succeeded'', ''acceptance'', ''accepted'', ''''),', '@(''Succeeded'', ''acceptance'', ''retry'', ''exhausted''),')
    rowUnverified = @('@(''Succeeded'', ''unverified acceptance'', ''defect'', ''''),', '@(''Succeeded'', ''unverified acceptance'', ''retry'', ''exhausted''),')
    rowSucceededPending = @('@(''Succeeded'', ''pending'', ''retry'', ''exhausted''),', '@(''Succeeded'', ''pending'', ''defect'', ''''),')
    rowInvalidArguments = @('@(''*'', ''refused invalid_arguments'', ''defect'', ''''),', '@(''*'', ''refused invalid_arguments'', ''retry'', ''exhausted''),')
    rowMissing = @('@(''*'', ''refused drv_request_missing'', ''defect'', ''''),', '@(''*'', ''refused drv_request_missing'', ''retry'', ''exhausted''),')
    rowInvalid = @('@(''*'', ''refused drv_request_invalid'', ''defect'', ''''),', '@(''*'', ''refused drv_request_invalid'', ''retry'', ''exhausted''),')
    rowMismatch = @('@(''*'', ''refused drv_request_mismatch'', ''defect'', ''''),', '@(''*'', ''refused drv_request_mismatch'', ''retry'', ''exhausted''),')
    rowConsumed = @('@(''*'', ''refused drv_request_consumed'', ''defect'', ''''),', '@(''*'', ''refused drv_request_consumed'', ''retry'', ''exhausted''),')
    rowUnavailable = @('@(''*'', ''refused drv_request_unavailable'', ''retry'', ''exhausted''),', '@(''*'', ''refused drv_request_unavailable'', ''defect'', ''''),')
    rowQualificationRetry = @('@(''*'', ''refused qualification_missing'', ''retry'', ''G-refused''),', '@(''*'', ''refused qualification_missing'', ''defect'', ''''),')
    rowQualificationStop = @('@(''*'', ''refused qualification_missing'', ''retry'', ''G-refused''),', '@(''*'', ''refused qualification_missing'', ''retry'', ''exhausted''),')
    rowOtherCode = @('@(''*'', ''refused *'', ''retry'', ''exhausted''),', '@(''*'', ''refused *'', ''defect'', ''''),')
    rowUnreadable = @('@(''*'', ''unreadable refusal'', ''retry'', ''exhausted''),', '@(''*'', ''unreadable refusal'', ''defect'', ''''),')
    rowPending = @('@(''*'', ''pending'', ''retry'', ''exhausted'')', '@(''*'', ''pending'', ''defect'', '''')')
    refusedWildcard = @('''refused *'', [StringComparison]::Ordinal) -and $null -ne $code)', '''refused *'', [StringComparison]::Ordinal))')
    firstMatch = @('foreach ($row in $contract.rows) {', 'foreach ($row in @($contract.rows)[($contract.rows.Count - 1)..0]) {')
    noRowDefect = @('return [ordered]@{ outcome = ''defect''; read = $read;', 'return [ordered]@{ outcome = ''retry''; read = $read;')
    # Reading one attempt: its result, its one marker line, and the closed member sets.
    markerSucceeded = @('if ([string]::Equals($Result[''status''], [string]$contract.succeeded, [StringComparison]::Ordinal)) {', 'if ([string]::Equals($Result[''status''], [string]$contract.succeeded, [StringComparison]::OrdinalIgnoreCase)) {')
    acceptedMembers = @('(Test-VLiteS8D9Members $Value $contract.acceptedMembers)', '($Value -is [Collections.IDictionary])')
    acceptedTime = @('(Test-VLiteS8D9Count $Value[''accepted_at_unix_ms''] 1)', '(Test-VLiteS8D9Count $Value[''accepted_at_unix_ms''] 0)')
    acceptedLengthMin = @('(Test-VLiteS8D9Count $Value[''byte_length''] 1)', '(Test-VLiteS8D9Count $Value[''byte_length''] 0)')
    acceptedLengthMax = @('$Value[''byte_length''] -le [long]$script:VLiteS8D9MaxRecord', '$Value[''byte_length''] -le [long]($script:VLiteS8D9MaxRecord + 1)')
    acceptedDigest = @('(Test-VLiteS8D9StepSame $Value[''candidate_digest''] $Anchors.candidate_digest)', '$true')
    acceptedEtag = @('(Test-VLiteS8D9Text $Value[''etag''] ''\A[\x21-\x7e]{1,128}\z'')', '(Test-VLiteS8D9Text $Value[''etag''] ''\A[\x20-\x7e]{1,128}\z'')')
    acceptedName = @('[string]::Equals($Value[''name''], [string]$Anchors.name, [StringComparison]::Ordinal)', '$true')
    acceptedSha = @('(Test-VLiteS8D9Text $Value[''raw_sha256''] ''\A[0-9a-f]{64}\z'')', '(Test-VLiteS8D9Text $Value[''raw_sha256''] ''\A[0-9a-fA-F]{64}\z'')')
    acceptedTenant = @('[string]::Equals($Value[''tenant_id''], [string]$Anchors.tenant_id, [StringComparison]::Ordinal)', '$true')
    refusedMembers = @('(Test-VLiteS8D9Members $Value $contract.refusedMembers)', '($Value -is [Collections.IDictionary])')
    refusedCode = @('(Test-VLiteS8D9Text $Value[''code''] ''\A[a-z0-9_]{1,64}\z'')', '(Test-VLiteS8D9Text $Value[''code''] ''\A[a-zA-Z0-9_]{1,64}\z'')')
    refusedStatus = @('$Value[''status''] -ge 400', '$Value[''status''] -ge 399')
    refusedStatusType = @('($Value[''status''] -is [int] -or $Value[''status''] -is [long])', '$true')
    foundSingle = @('$keys.Count -eq 1 -and', '$keys.Count -ge 1 -and')
    foundMarker = @('[string]::Equals($keys[0], $marker, [StringComparison]::Ordinal)', '$true')
    pendingEmpty = @('$lines -is [Collections.IDictionary] -and $keys.Count -eq 0) {', '$lines -is [Collections.IDictionary]) {')
    resultN = @('$Result[''n''] -le 9 -and', '$Result[''n''] -le 10 -and')
    resultStatus = @('if ($Result -is [Collections.IDictionary] -and $Result[''status''] -is [string] -and', 'if ($Result -is [Collections.IDictionary] -and')
    # The reader.
    readerMarker = @('if ($Result.status -is [string] -and [string]::Equals($Result.status, $succeeded, [StringComparison]::Ordinal)) { $marker = $accepted }', 'if ($true) { $marker = $accepted }')
    readerJob = @('$job.Substring($job.LastIndexOf([char]''/'') + 1)', '$job.Substring($job.IndexOf([char]''/'') + 1)')
    readerUtc = @(' -or [int]$NotBeforeUtc.Kind -ne [int][DateTimeKind]::Utc) {', ') {')
    readerNotBefore = @('New-VLiteS8D9StepReader $Channel $now $Retention', 'New-VLiteS8D9StepReader $Channel ($now.AddSeconds(-60)) $Retention')
    readerClockAgain = @('New-VLiteS8D9StepReader $Channel $now $Retention', 'New-VLiteS8D9StepReader $Channel (& $Clock) $Retention')
    # The orchestration: what refuses before any write, the attempts and their bound, the stops.
    poolBound = @('for ($attempt = 1; $attempt -le [long]$pool; $attempt++) {', 'for ($attempt = 1; $attempt -le ([long]$pool + 1); $attempt++) {')
    poolMin = @('$pool -lt 1 -or $pool -gt 10', '$pool -lt 0 -or $pool -gt 10')
    poolMax = @('$pool -lt 1 -or $pool -gt 10', '$pool -lt 1 -or $pool -gt 11')
    planOne = @('if ($definitions.Count -eq 1) {', 'if ($definitions.Count -ge 1) {')
    ledgerCheck = @('if ($Ledger -isnot [Collections.Generic.List[object]]) {', 'if ($false) {')
    retentionCheck = @('if ($Retention -isnot [Collections.IDictionary] -or $Retention[''Publish''] -isnot [scriptblock]) {', 'if ($Retention -isnot [Collections.IDictionary]) {')
    collectorCheck = @('if ($null -eq $CollectLive) {', 'if ($false) {')
    callbacksCheck = @('if ($null -eq $Publish -or $null -eq $Transport -or $null -eq $Persist) {', 'if ($null -eq $Publish -or $null -eq $Transport) {')
    channelChecked = @('try { Assert-VLiteS8LogChannel $Channel; $readable', 'try { $readable')
    readerCheck = @('if (-not $readable) {', 'if ($false) {')
    defaultStep = @('$RequestStep = ${function:Invoke-VLiteS8RequestStep}', '$RequestStep = $null')
    requestStepCheck = @('if ($null -eq $RequestStep) { Stop-VLiteS8D9Step', 'if ($false) { Stop-VLiteS8D9Step')
    dryValues = @('$null = New-VLiteS8D9StepValues $Candidate $dry $dry $Plan.runId $Plan.tenantId $Binding', '$null = $dry')
    valuesDryRef = @('$built = New-VLiteS8D9StepValues $Candidate $candidateRef $liveRef', '$built = New-VLiteS8D9StepValues $Candidate $dry $liveRef')
    anchorName = @('name = [string]$info.candidate.binding.scope.operations.prefix + $info.acceptance_key }', 'name = [string]$info.acceptance_key }')
    candidateNotLive = @('$null = $packets.Add([string]$candidateRef[''raw_sha256''])', '$null = $candidateRef')
    collectEachAttempt = @('$live = @(& $CollectLive)', 'if ($attempt -eq 1) { $live = @(& $CollectLive) }')
    liveCount = @('if ($live.Count -ne 1 -or $live[0] -isnot [byte[]]', 'if ($live[0] -isnot [byte[]]')
    liveSize = @('$live[0].Length -gt $script:VLiteS8D9MaxRecord) {', '$live[0].Length -gt ($script:VLiteS8D9MaxRecord + 1)) {')
    liveFresh = @('if (-not $packets.Add([string]$liveRef[''raw_sha256''])) {', 'if ($false) {')
    acceptReturns = @('if ([string]::Equals($outcome.outcome, ''accepted'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    defectStops = @('if (-not [string]::Equals($outcome.outcome, ''retry'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    gRefusedStop = @('if ([string]::Equals($last.stop, ''G-refused'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    lastNames = @('$last = $outcome', 'if ($null -eq $last) { $last = $outcome }')
    nFresh = @(' -or -not $used.Add([long]$step[''n'']))) {', ')) {')
    nPool = @('($step[''n''] -ge [long]$pool -or', '($false -or')
    # A throw from the request step taken for an attempt with no line: it would be retried.
    throwPropagates = @(('$step = & $RequestStep -Plan $Plan -Ledger $Ledger -Step ''d9'' -Values $values -Binding $Binding -Publish $Publish -Transport $Transport `' +
        "`r`n" + '            -Persist $Persist -ReadOutput $reader'), ('$step = $null' + "`r`n" + '        try { $step = & $RequestStep -Plan $Plan -Ledger $Ledger -Step ''d9'' -Values $values -Binding $Binding -Publish $Publish -Transport $Transport `' +
        "`r`n" + '            -Persist $Persist -ReadOutput $reader } catch { $step = [ordered]@{ status = ''Failed''; n = [long]($attempt - 1); output = @{ status = ''Pending''; lines = [ordered]@{} } } }'))
    resultAttempts = @('$Result[''attempts''] = $attempts', '$null = $attempts')
    # Batch 80 (coordinator ruling 3, 2026-12-09): the freshness guard before each request step, and its recollections.
    guardOff = @('if ([string]::Equals($check.verdict, ''fresh'', [StringComparison]::Ordinal)) { $values = $built }', 'if ($true) { $values = $built }')
    nConsumed = @('$now = & $Clock', ('$null = & $RequestStep -Plan $Plan -Ledger $Ledger -Step ''d9'' -Values $built -Binding $Binding -Publish $Publish -Transport $Transport ' +
        '-Persist $Persist -ReadOutput $ReadOutput; $now = & $Clock'))
    clockOnce = @('$now = & $Clock', 'if ($null -eq $now) { $now = & $Clock }')
    recollectOff = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) {', 'elseif ($true) {')
    recollectUnbounded = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) {', 'elseif ($false) {')
    recollectBound = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) {', 'elseif ($collections.Count -gt ([int]$script:VLiteS8C4LiveRecollections + 1)) {')
    recollectBoundLow = @('elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) {', 'elseif ($collections.Count -ge [int]$script:VLiteS8C4LiveRecollections) {')
    staleOutcome = @('$record[''outcome''] = ''stale''', '$record[''outcome''] = ''collecting''')
    staleRecorded = @('if ($collections.Count -eq 1) { $attempts.Add($record) }', 'if ($null -ne $values) { $attempts.Add($record) }')
    collectionsKept = @('outcome = ''collecting''; read = $null; code = $null; collections = $collections }', 'outcome = ''collecting''; read = $null; code = $null }')
    windowStop = @('if ($null -eq $check) { Stop-VLiteS8D9Step ''c4_packet window'' }', 'if ($false) { Stop-VLiteS8D9Step ''c4_packet window'' }')
    clockDefault = @('if ($null -eq $Clock -and $Channel -is [Collections.IDictionary] -and $Channel[''Clock''] -is [scriptblock]) { $Clock = $Channel[''Clock''] }',
        'if ($false) { $Clock = $Channel[''Clock''] }')
    clockCheck = @('if ($null -eq $Clock) { Stop-VLiteS8D9Step ''clock'' }', 'if ($false) { Stop-VLiteS8D9Step ''clock'' }')
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ($name -ceq 'control') {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED ($($output | Select-Object -Last 1))" }
    }
    if ($failures.Count -gt 0) { throw ("s8-d9-step mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-d9-step mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0) {
        # The checkout's line endings: try the anchor with LF.
        $pair = @($pair[0].Replace("`r`n", "`n"), $pair[1].Replace("`r`n", "`n"))
        $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    }
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }

$script:Checks = 0
$ascii = [Text.Encoding]::ASCII
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Failure([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Rule, [string]$Label) {
    Same (Get-Failure $Action) "s8_d9_step_refused: $Rule" "$Label refuses"
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }
function Copy-Map($Value) { return (ConvertFrom-VLiteS8Json (Canonical $Value)) }
function Get-SortedKeys($Map) {
    $keys = [string[]]@($Map.get_Keys())
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    return ($keys -join ',')
}

# --- Fixtures: the product's two candidates, and the run they belong to ---------------------------------------------
$vectors = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\candidate_vectors.json')))
$harness = $vectors.harness_fixture
$product = $vectors.product_fixture
$harnessBytes = [byte[]]$ascii.GetBytes($harness.candidate)
$productBytes = [byte[]]$ascii.GetBytes($product.candidate)
$harnessRecord = ConvertFrom-VLiteS8Json $harness.candidate
$productRecord = ConvertFrom-VLiteS8Json $product.candidate
$runId = '0123456789ab'
$tenant = '1' * 32
$harnessKey = $harness.acceptance_key.Substring(21, 64)
$productKey = $product.acceptance_key.Substring(21, 64)
function New-Digest([string]$Value) { return [ordered]@{ algorithm = 'sha256'; domain = 'vlite.dd009-d9-candidate/1'; value = $Value } }
$harnessDigest = New-Digest $harness.candidate_digest
function New-CandidateResult([byte[]]$Bytes, [string]$Digest, [string]$Key) {
    # New-VLiteS8D9Candidate's result for these bytes, carrying the digest and key the product pinned for them.
    return [ordered]@{ candidate = (ConvertFrom-VLiteS8Json $ascii.GetString($Bytes)); bytes = $Bytes; digest = (New-Digest $Digest)
        acceptance_key = "dd009-d9/acceptances/$Key.json"; idempotency_key = $Key }
}
function New-HarnessResult { return (New-CandidateResult $harnessBytes $harness.candidate_digest $harnessKey) }
function New-Ref([byte[]]$Bytes, [string]$Revision = '"0x8DD0000000000001"') {
    $sha = Get-VLiteS8Sha256 $Bytes
    return [ordered]@{ byte_length = [long]$Bytes.Length; media_type = 'application/json'; name = "objects/$sha"; raw_sha256 = $sha
        retention_revision = $Revision }
}
function New-Edited([scriptblock]$Edit) {
    # The harness candidate's record changed, then re-encoded canonically: other bytes, with their own digest and key.
    $record = ConvertFrom-VLiteS8Json $harness.candidate
    $null = & $Edit $record
    return ,([byte[]]$ascii.GetBytes((Canonical $record)))
}
function New-BindingDigest($Binding) {
    return [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Binding)) }
}
$live = [byte[]]$ascii.GetBytes('{"invocation_id":"00000000000000000000000000000001","schema":"vlite.s8-c4-live/1"}')

# --- The candidate's anchors: the digests and keys the product computed for both fixtures ----------------------------
$info = Get-VLiteS8D9StepCandidate $harnessBytes
Same $info.digest.value $harness.candidate_digest 'harness fixture: G''s candidate digest of the bytes, as the product computed it'
Same (Canonical $info.digest) (Canonical $harnessDigest) 'harness fixture: the digest is tagged sha256, vlite.dd009-d9-candidate/1'
Same $info.acceptance_key $harness.acceptance_key 'harness fixture: G''s acceptance key, as the product computed it'
Same $info.idempotency_key $harnessKey 'harness fixture: the idempotency key is the acceptance key''s 64-hex stem'
Same (Canonical $info.candidate) $harness.candidate 'harness fixture: the record is its bytes'
Same $ascii.GetString($info.bytes) $harness.candidate 'harness fixture: the bytes are kept exactly'
$productInfo = Get-VLiteS8D9StepCandidate $productBytes
Same (Canonical $productInfo.digest) (Canonical (New-Digest $product.candidate_digest)) 'product fixture: G''s candidate digest, as the product computed it'
Same $productInfo.acceptance_key $product.acceptance_key 'product fixture: G''s acceptance key, as the product computed it'
Same $productInfo.idempotency_key $productKey 'product fixture: the idempotency key is the key''s stem'
$fromResult = Get-VLiteS8D9StepCandidate (New-HarnessResult)
Same "$($fromResult.digest.value) $($fromResult.idempotency_key)" "$($harness.candidate_digest) $harnessKey" 'the candidate result: its digest and key are its bytes'''

# --- The d9 values: the harness fixture's, and the product's own fixture -----------------------------------------------
function New-ValueParts {
    return @{ Candidate = (New-HarnessResult); CandidateRef = (New-Ref $harnessBytes); LiveRef = (New-Ref $live); RunId = $runId; TenantId = $tenant
        Binding = (Copy-Map $harnessRecord.binding) }
}
function Invoke-Values([scriptblock]$Edit = { param($p) }) {
    $parts = New-ValueParts
    $null = & $Edit $parts
    return (New-VLiteS8D9StepValues -Candidate $parts.Candidate -CandidateRef $parts.CandidateRef -LiveRef $parts.LiveRef -RunId $parts.RunId `
        -TenantId $parts.TenantId -Binding $parts.Binding)
}
function Refused([scriptblock]$Edit, [string]$Rule, [string]$Label) { Refuses { Invoke-Values $Edit } $Rule $Label }
$values = Invoke-Values
Same (Get-SortedKeys $values) 'c4_packet,candidate,expected_candidate_digest,idempotency_key' 'values: exactly d9''s four (addendum section C)'
Same (Canonical $values.expected_candidate_digest) (Canonical $harnessDigest) 'values: expected_candidate_digest is the product''s pinned candidate digest'
Same $values.idempotency_key $harnessKey 'values: idempotency_key is the stem of the product''s pinned acceptance key'
Same (Canonical $values.candidate) (Canonical (New-Ref $harnessBytes)) 'values: candidate is its reference'
Same (Canonical $values.c4_packet) (Canonical (New-Ref $live)) 'values: c4_packet is the live packet''s reference'
Same (Canonical (Invoke-Values { param($p) $p.Candidate = $harnessBytes })) (Canonical $values) 'values: the same from the candidate''s bytes alone'
$reordered = [ordered]@{}
foreach ($key in @('subscription_id', 'scope', 'run_id') + @($harnessRecord.binding.get_Keys())) { if (-not $reordered.Contains($key)) { $reordered[$key] = $harnessRecord.binding[$key] } }
Same (Canonical (Invoke-Values { param($p) $p.Binding = $reordered })) (Canonical $values) 'values: a binding is compared by its canonical form, not its member order'
foreach ($edge in @(@([long]1, 'a 1-byte live packet'), @([long]1048576, 'a 1 MiB live packet'))) {
    $null = Invoke-Values { param($p) $p.LiveRef.byte_length = $edge[0] }
    Assert $true "values: $($edge[1]) is admitted"
}
$null = Invoke-Values { param($p) $p.LiveRef.retention_revision = '"' + ('a' * 126) + '"' }
Assert $true 'values: a revision of 128 characters is admitted'
# The product's own fixture is not a consistent d9 request: its c4.binding_digest is a placeholder, not the digest of its
# binding, so the product's d9-accept answers 409 drv_request_mismatch (binding_digest), and the harness refuses it first.
Same (Canonical (New-BindingDigest $productRecord.binding)) (Canonical ([ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = $product.binding_digest })) 'product fixture: its binding''s digest, as the product computed it'
Assert (-not [string]::Equals([string]$productRecord.c4.binding_digest.value, [string]$product.binding_digest, [StringComparison]::Ordinal)) 'product fixture: its c4.binding_digest is not that digest'
Refuses { New-VLiteS8D9StepValues (New-CandidateResult $productBytes $product.candidate_digest $productKey) (New-Ref $productBytes) (New-Ref $live) $runId ('0' * 32) (Copy-Map $productRecord.binding) } 'binding_digest' 'product fixture as a d9 request'

# --- The envelope the request step publishes (ConvertTo-VLiteS8DrvRequest, the admitted d9 definition) ----------------
$requestSteps = Get-VLiteS8RequestSteps $runId
$definitions = @($requestSteps | Where-Object { $_.step -ceq 'd9' })
Assert ($definitions.Count -eq 1) 'envelope: the request-step table has one d9 definition'
$d9 = $definitions[0]
$pool = [int]$d9.pool
# Invoke-VLiteS8RequestStep's binding digest: the C4 module's tagged digest over the campaign binding.
$requestDigest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $harnessRecord.binding)
Same (Canonical $requestDigest) (Canonical $harnessRecord.c4.binding_digest) 'envelope: the request step''s binding digest is candidate.c4.binding_digest'
Same $requestDigest.value $harness.binding_digest 'envelope: and the binding digest the product computed'
for ($n = 0; $n -lt $pool; $n++) {
    $bytes = ConvertTo-VLiteS8DrvRequest $d9 $runId $tenant $requestDigest $n $values
    $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
    $envelope = ConvertFrom-VLiteS8Json $text
    Same (Canonical $envelope) $text "envelope $($n): canonical bytes"
    Same (Canonical $envelope.values) (Canonical $values) "envelope $($n): exactly these values"
    Same "$($envelope.schema) $($envelope.step) $($envelope.n) $($envelope.run_id) $($envelope.tenant_id)" "vlite.s8-drv-request/1 d9 $n $runId $tenant" "envelope $($n): its fields"
    Same "$($envelope.run_id) $($envelope.tenant_id)" "$($harnessRecord.binding.run_id) $($harnessRecord.binding.scope.tenant_id)" "envelope $($n): run and tenant are the candidate binding's (section D)"
    Same (Canonical $envelope.binding_digest) (Canonical $harnessRecord.c4.binding_digest) "envelope $($n): binding_digest is candidate.c4.binding_digest (section D)"
    Assert ($bytes.Length -le 16384) "envelope $($n): within P6's 16 KiB"
}

# --- S5's d9-accept contract (2026-12-04): the classifier, row by row -------------------------------------------------
$acceptedMarker = 'vlite.dd009-d9-accepted/1'
$refusedMarker = 'vlite.dd009-d9-refused/1'
$opsPrefix = [string]$harnessRecord.binding.scope.operations.prefix
$acceptanceName = $opsPrefix + $harness.acceptance_key
$anchors = [ordered]@{ tenant_id = $tenant; name = $acceptanceName; candidate_digest = $harnessDigest }
$job = 'vha-s8-0123456789ab-drv-d9'
function New-AcceptedValue([hashtable]$Changes = @{}) {
    $value = [ordered]@{ accepted_at_unix_ms = [long]1796400000123; byte_length = [long]2345; candidate_digest = (New-Digest $harness.candidate_digest)
        etag = '"0x8DD0000000000042"'; name = $acceptanceName; raw_sha256 = 'ab' * 32; schema = $acceptedMarker; tenant_id = $tenant }
    foreach ($key in @($Changes.Keys)) { if ($null -eq $Changes[$key]) { $value.Remove($key) } else { $value[$key] = $Changes[$key] } }
    return $value
}
function New-AcceptedLine([hashtable]$Changes = @{}) { return "$acceptedMarker $(Canonical (New-AcceptedValue $Changes))" }
function New-RefusedLine([string]$Code, $Status = [long]409, [hashtable]$Changes = @{}) {
    $value = [ordered]@{ code = $Code; schema = $refusedMarker; status = $Status }
    foreach ($key in @($Changes.Keys)) { if ($null -eq $Changes[$key]) { $value.Remove($key) } else { $value[$key] = $Changes[$key] } }
    return "$refusedMarker $(Canonical $value)"
}
function New-Read([string]$Marker, $Line) {
    # Read-VLiteS8StepOutput's Found: the one requested marker and its exact line.
    return @{ status = 'Found'; lines = [ordered]@{ $Marker = $Line }; query = $null; response = $null; attempts = 1 }
}
function New-Pending { return @{ status = 'Pending'; lines = [ordered]@{}; query = $null; response = $null; attempts = 60 } }
function New-StepResult($Status, $Output, $N = [long]0) {
    # Invoke-VLiteS8RequestStep's result for the d9 job at n, with the reader's output.
    return [ordered]@{ step = 'd9'; n = $N; job = "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job-$N"; operationId = "operation-$N"
        request = [ordered]@{ name = "requests/v1/d9/$N.json"; rawSha256 = 'cd' * 32; etag = '"0x8DD00000000000AA"' }; execution = "$job-$N-k3x9q2a"
        status = $Status; output = $Output }
}
function Expect($Result, [string]$Outcome, [string]$Read, $Code, [string]$Stop, [string]$Label) {
    $got = Get-VLiteS8D9StepOutcome $Result $anchors
    Same "$($got.outcome)|$($got.read)|$($got.code)|$($got.stop)" "$Outcome|$Read|$Code|$Stop" "contract: $Label"
}
$accepted = Get-VLiteS8D9StepOutcome (New-StepResult 'Succeeded' (New-Read $acceptedMarker (New-AcceptedLine))) $anchors
Same "$($accepted.outcome)|$($accepted.read)|$($accepted.code)" 'accepted|acceptance|' 'contract: Succeeded with an accepted line that verifies is accepted'
Same (Canonical $accepted.acceptance) (Canonical ([ordered]@{ accepted_at_unix_ms = [long]1796400000123; byte_length = [long]2345
    etag = '"0x8DD0000000000042"'; name = $acceptanceName; raw_sha256 = 'ab' * 32 })) 'contract: the acceptance record'
$canonicalAccepted = Canonical (New-AcceptedValue)
$tenantFirst = '{"tenant_id":"' + $tenant + '",' + $canonicalAccepted.Substring(1).Replace(',"tenant_id":"' + $tenant + '"', '')
foreach ($bad in @(
    @((New-AcceptedLine @{ name = $opsPrefix + 'dd009-d9/acceptances/' + ('0' * 64) + '.json' }), 'another acceptance''s name'),
    @((New-AcceptedLine @{ name = $harness.acceptance_key }), 'the key without the operations root'),
    @((New-AcceptedLine @{ name = 'control/other/' + $harness.acceptance_key }), 'another operations root'),
    @((New-AcceptedLine @{ candidate_digest = (New-Digest ('0' * 64)) }), 'another candidate digest'),
    @((New-AcceptedLine @{ candidate_digest = [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = $harness.candidate_digest } }), 'the digest under another domain'),
    @((New-AcceptedLine @{ tenant_id = '2' * 32 }), 'another tenant'),
    @((New-AcceptedLine @{ extra = 'x' }), 'an extra member'),
    @((New-AcceptedLine @{ etag = $null }), 'no etag'),
    @((New-AcceptedLine @{ accepted_at_unix_ms = [long]0 }), 'acceptance at time 0'),
    @((New-AcceptedLine @{ accepted_at_unix_ms = '1796400000123' }), 'its time as text'),
    @((New-AcceptedLine @{ byte_length = [long]0 }), 'an empty acceptance'),
    @((New-AcceptedLine @{ byte_length = [long]1048577 }), 'an acceptance past 1 MiB'),
    @((New-AcceptedLine @{ etag = '"0x8DD 1"' }), 'an etag with a space'),
    @((New-AcceptedLine @{ etag = '"' + ('a' * 127) + '"' }), 'an etag of 129 characters'),
    @((New-AcceptedLine @{ raw_sha256 = 'AB' * 32 }), 'an uppercase raw SHA-256'),
    @((New-AcceptedLine @{ raw_sha256 = 'ab' * 31 }), 'a short raw SHA-256'),
    @((New-AcceptedLine @{ schema = $refusedMarker }), 'another schema'),
    @(("$acceptedMarker " + $canonicalAccepted.Replace('","', '", "')), 'non-canonical JSON (whitespace)'),
    @(("$acceptedMarker $tenantFirst"), 'non-canonical JSON (member order)'),
    @(("$acceptedMarker $canonicalAccepted "), 'a trailing space'),
    @(("$acceptedMarker  $canonicalAccepted"), 'two spaces after the marker'),
    @(("$acceptedMarker " + $canonicalAccepted.Replace('"etag":"', '"etag":"' + [char]0xE9)), 'a non-ASCII character'),
    @(("$acceptedMarker " + $canonicalAccepted.Replace('}', '')), 'JSON that does not parse'),
    @($null, 'no line text'), @([long]1, 'a line that is a number'))) {
    Expect (New-StepResult 'Succeeded' (New-Read $acceptedMarker $bad[0])) 'defect' 'unverified acceptance' $null '' "Succeeded with an accepted line with $($bad[1]) is a defect"
}
Expect (New-StepResult 'Succeeded' (New-Pending)) 'retry' 'pending' $null 'exhausted' 'Succeeded with no accepted line within the log bound retries'
foreach ($code in @('invalid_arguments', 'drv_request_missing', 'drv_request_invalid', 'drv_request_mismatch', 'drv_request_consumed')) {
    Expect (New-StepResult 'Failed' (New-Read $refusedMarker (New-RefusedLine $code))) 'defect' "refused $code" $code '' "a refused line with $code is a defect"
}
Expect (New-StepResult 'Failed' (New-Read $refusedMarker (New-RefusedLine 'drv_request_unavailable' ([long]503)))) 'retry' 'refused drv_request_unavailable' 'drv_request_unavailable' 'exhausted' 'drv_request_unavailable retries'
Expect (New-StepResult 'Failed' (New-Read $refusedMarker (New-RefusedLine 'qualification_missing'))) 'retry' 'refused qualification_missing' 'qualification_missing' 'G-refused' 'qualification_missing retries, and an exhausted pool is G-refused'
foreach ($code in @('internal_error', 'c4_binding_mismatch', 'operation_store_unavailable', 'drv_request_other', 'invalid_argument', 'x', ('a' * 64), '0')) {
    Expect (New-StepResult 'Failed' (New-Read $refusedMarker (New-RefusedLine $code))) 'retry' "refused $code" $code 'exhausted' "any other code ($code) retries"
}
foreach ($status in @([long]400, [long]599, [int]409)) {
    Expect (New-StepResult 'Failed' (New-Read $refusedMarker (New-RefusedLine 'drv_request_mismatch' $status))) 'defect' 'refused drv_request_mismatch' 'drv_request_mismatch' '' "a refused line with status $status counts"
}
foreach ($status in @('Stopped', 'Degraded', 'Unknown', 'Running')) {
    Expect (New-StepResult $status (New-Read $refusedMarker (New-RefusedLine 'invalid_arguments'))) 'defect' 'refused invalid_arguments' 'invalid_arguments' '' "a refused line under status $status counts"
}
$canonicalRefused = Canonical ([ordered]@{ code = 'drv_request_mismatch'; schema = $refusedMarker; status = [long]409 })
foreach ($bad in @(
    @((New-RefusedLine 'DRV_REQUEST_MISMATCH'), 'an uppercase code'), @((New-RefusedLine 'Invalid_arguments'), 'a code with an uppercase letter'),
    @((New-RefusedLine 'drv_request_mismatch' -Changes @{ extra = 'x' }), 'drv_request_mismatch and an extra member'),
    @((New-RefusedLine 'invalid_arguments' -Changes @{ message = 'm' }), 'invalid_arguments and a message member'),
    @((New-RefusedLine 'qualification_missing' -Changes @{ extra = 'x' }), 'qualification_missing and an extra member'),
    @((New-RefusedLine 'drv_request_consumed' -Changes @{ status = $null }), 'no status'),
    @((New-RefusedLine 'drv_request_mismatch' ([long]399)), 'status 399'), @((New-RefusedLine 'drv_request_mismatch' ([long]600)), 'status 600'),
    @((New-RefusedLine 'drv_request_mismatch' '409'), 'a status that is text'),
    @((New-RefusedLine ('a' * 65)), 'a code of 65 characters'), @((New-RefusedLine 'drv-request-mismatch'), 'a code with hyphens'),
    @((New-RefusedLine ''), 'an empty code'), @((New-RefusedLine 'drv_request_mismatch' -Changes @{ schema = $acceptedMarker }), 'another schema'),
    @(("$refusedMarker " + $canonicalRefused.Replace(',', ', ')), 'non-canonical JSON'), @(("$refusedMarker$canonicalRefused"), 'no space after the marker'),
    @($null, 'no line text'))) {
    Expect (New-StepResult 'Failed' (New-Read $refusedMarker $bad[0])) 'retry' 'unreadable refusal' $null 'exhausted' "a refused line with $($bad[1]) is not that code: it retries"
}
foreach ($status in @('Failed', 'Stopped', 'Degraded', 'Unknown', 'Running', 'succeeded', 'SUCCEEDED', ('Succeeded' + [char]0x200B))) {
    Expect (New-StepResult $status (New-Pending)) 'retry' 'pending' $null 'exhausted' "status '$status' with no refused line (no exit) retries"
}
# Exit 0 is 'Succeeded' exactly: any other spelling called for the refused line, so an accepted line there is not the reader's.
Expect (New-StepResult 'succeeded' (New-Read $acceptedMarker (New-AcceptedLine))) 'defect' 'malformed result' $null '' 'an accepted line under status succeeded is not the reader''s'
$twoLines = @{ status = 'Found'; lines = [ordered]@{ $acceptedMarker = (New-AcceptedLine); $refusedMarker = (New-RefusedLine 'x') }; attempts = 1 }
$keyed = @{ status = 'Found'; lines = @{ Keys = (New-AcceptedLine) }; attempts = 1 }
foreach ($bad in @(
    @($null, 'no result'), @('Succeeded', 'a result that is text'),
    @((New-StepResult $null (New-Pending)), 'no status'), @((New-StepResult ([long]1) (New-Pending)), 'a status that is a number'),
    @((New-StepResult 'Succeeded' $null), 'no output'), @((New-StepResult 'Succeeded' 'lines'), 'output that is text'),
    @((New-StepResult 'Succeeded' @{ status = 'Done'; lines = [ordered]@{} }), 'a read that is neither Found nor Pending'),
    @((New-StepResult 'Succeeded' @{ status = 'found'; lines = [ordered]@{ $acceptedMarker = (New-AcceptedLine) } }), 'a read that is found, not Found'),
    @((New-StepResult 'Succeeded' @{ status = 'Found'; lines = $null }), 'Found without lines'),
    @((New-StepResult 'Succeeded' $twoLines), 'Found with two markers'), @((New-StepResult 'Succeeded' $keyed), 'Found with a line keyed Keys'),
    @((New-StepResult 'Succeeded' (New-Read $refusedMarker (New-RefusedLine 'x'))), 'Succeeded with the refused marker'),
    @((New-StepResult 'Failed' (New-Read $acceptedMarker (New-AcceptedLine))), 'Failed with the accepted marker'),
    @((New-StepResult 'Failed' @{ status = 'Pending'; lines = [ordered]@{ $refusedMarker = (New-RefusedLine 'x') } }), 'Pending with a line'),
    @((New-StepResult 'Succeeded' @{ status = 'Pending'; lines = $null }), 'Pending without lines'),
    @((New-StepResult 'Succeeded' (New-Pending) ([long]10)), 'n 10'), @((New-StepResult 'Succeeded' (New-Pending) ([long]-1)), 'n -1'),
    @((New-StepResult 'Succeeded' (New-Pending) '0'), 'n as text'), @((New-StepResult 'Succeeded' (New-Pending) $null), 'no n'))) {
    Expect $bad[0] 'defect' 'malformed result' $null '' "a result with $($bad[1]) is a defect"
}

# --- The reader: the real Read-VLiteS8StepOutput over a fake workspace -----------------------------------------------
$script:Workspace = '5c0b6a3e-8f1d-4e2a-9b7c-0d1e2f3a4b5c'
$script:Lines = @{}
$script:Urls = [Collections.Generic.List[string]]::new()
$script:Sleeps = [Collections.Generic.List[int]]::new()
$script:Now = [DateTime]::new(2026, 12, 4, 10, 0, 0, [DateTimeKind]::Utc)
$columns = '[{"name":"TimeGenerated","type":"datetime"},{"name":"JobName","type":"string"},{"name":"ContainerGroupName","type":"string"},' +
    '{"name":"Log","type":"string"},{"name":"_ResourceId","type":"string"},{"name":"IngestedTime","type":"datetime"}]'
$send = {
    param([string]$Url)
    # The workspace: the rows of the job and execution the query names whose line starts with a marker it names.
    $script:Urls.Add($Url)
    $query = [Uri]::UnescapeDataString($Url.Substring($Url.IndexOf('query=', [StringComparison]::Ordinal) + 6).Split('&')[0])
    $jobName = [regex]::Match($query, "JobName == '([^']+)'").Groups[1].Value
    $execution = [regex]::Match($query, "ContainerGroupName startswith_cs '([^']+)-'").Groups[1].Value
    $markers = @(foreach ($match in [regex]::Matches($query, "Log startswith_cs '([^' ]+) '")) { $match.Groups[1].Value })
    $rows = @(foreach ($line in @($script:Lines[$jobName])) {
        if ($line -isnot [string]) { continue }
        if (@($markers | Where-Object { $line.StartsWith("$_ ", [StringComparison]::Ordinal) }).Count -eq 0) { continue }
        '[' + ((@('2026-12-04T10:00:05.1000000Z', $jobName, "$execution-7zq4m", $line, $script:VLiteS8EnvironmentId.ToLowerInvariant(),
            '2026-12-04T10:04:05.1000000Z') | ForEach-Object { ConvertTo-VLiteS8JsonString $_ }) -join ',') + ']'
    })
    $body = '{"tables":[{"name":"PrimaryResult","columns":' + $columns + ',"rows":[' + ($rows -join ',') + ']}]}'
    return @{ StatusCode = 200; Body = [byte[]][Text.UTF8Encoding]::new($false).GetBytes($body) }
}
$clock = { $at = $script:Now; $script:Now = $at.AddSeconds(15); return $at }
$sleep = { param($Seconds) $script:Sleeps.Add($Seconds) }
function New-Channel { return (New-VLiteS8LogChannel $script:Workspace $send $clock $sleep) }
$script:Published = [Collections.Generic.List[string]]::new()
$publishObject = {
    param([string]$Name, [byte[]]$Bytes, [string]$MediaType)
    $script:Published.Add($Name)
    return '"0x8DD' + $Name.Substring(8, 11).ToUpperInvariant() + '"'
}
function Get-QueryOf([string]$Url) { return [Uri]::UnescapeDataString($Url.Substring($Url.IndexOf('query=', [StringComparison]::Ordinal) + 6).Split('&')[0]) }
$script:Lines = @{ "$job-0" = @('INFO d9-accept starting', (New-AcceptedLine), (New-RefusedLine 'internal_error'), '{"error":"internal_error: x"}') }
$notBefore = [DateTime]::new(2026, 12, 4, 9, 59, 0, [DateTimeKind]::Utc)
$reader = New-VLiteS8D9StepReader (New-Channel) $notBefore (New-VLiteS8C4Retention $publishObject)
$script:Urls.Clear()
$read = & $reader (New-StepResult 'Succeeded' $null)
Same "$($read.status) $(Get-SortedKeys $read.lines)" "Found $acceptedMarker" 'reader: Succeeded reads the accepted marker line, found'
Same $read.lines[$acceptedMarker] (New-AcceptedLine) 'reader: the exact line'
$query = Get-QueryOf $script:Urls[0]
Assert ($script:Urls.Count -eq 1 -and $query.Contains("JobName == '$job-0'") -and $query.Contains("ContainerGroupName startswith_cs '$job-0-k3x9q2a-'")) 'reader: the job is the last segment of the result''s job, and the execution its own'
Assert ($query.Contains("Log startswith_cs '$acceptedMarker '") -and -not $query.Contains($refusedMarker)) 'reader: Succeeded asks for the accepted marker alone'
Assert ($script:Urls[0].Contains('timespan=2026-12-04T09%3A54%3A00Z%2F')) 'reader: the window starts at NotBeforeUtc less the channel''s skew'
Same (Get-VLiteS8D9StepOutcome (New-StepResult 'Succeeded' $read) $anchors).outcome 'accepted' 'reader: its Found read classifies'
$script:Urls.Clear()
$read = & $reader (New-StepResult 'Failed' $null)
Same "$($read.status) $(Get-SortedKeys $read.lines)" "Found $refusedMarker" 'reader: any other status reads the refused marker line'
$query = Get-QueryOf $script:Urls[0]
Assert ($query.Contains("Log startswith_cs '$refusedMarker '") -and -not $query.Contains($acceptedMarker)) 'reader: Failed asks for the refused marker alone'
Same (Get-VLiteS8D9StepOutcome (New-StepResult 'Failed' $read) $anchors).read 'refused internal_error' 'reader: its refused line classifies'
$script:Urls.Clear(); $script:Sleeps.Clear()
$read = & $reader (New-StepResult 'Stopped' $null ([long]1))
Same "$($read.status) $($read.lines.Count) $($script:Urls.Count) $($script:Sleeps.Count)" 'Pending 0 60 59' 'reader: no line within the channel''s bound is Pending'
Refuses { New-VLiteS8D9StepReader (New-Channel) ([DateTime]::new(2026, 12, 4, 10, 0, 0, [DateTimeKind]::Local)) (New-VLiteS8C4Retention $publishObject) } 'reader' 'a NotBeforeUtc that is not UTC'
Refuses { New-VLiteS8D9StepReader (New-Channel) '2026-12-04T10:00:00Z' (New-VLiteS8C4Retention $publishObject) } 'reader' 'a NotBeforeUtc that is text'

# --- New-VLiteS8D9StepValues refuses, naming the rule and never a value ----------------------------------------------
Refused { param($p) $p.Candidate = $harness.candidate } 'candidate' 'a candidate given as text'
Refused { param($p) $p.Candidate = $null } 'candidate' 'no candidate'
Refused { param($p) $p.Candidate.Remove('bytes') } 'candidate' 'a candidate result without its bytes'
Refused { param($p) $p.Candidate.bytes = $harness.candidate } 'candidate' 'a candidate result whose bytes are text'
$trailing = [byte[]]($harnessBytes + [byte]10)
$moved = $harness.candidate.Replace(',"writer_profile":"disposable-v1"}', '}')
foreach ($bad in @(
    @([byte[]]::new(0), 'no bytes'), @([byte[]]::new(1048577), 'past 1 MiB'), @($trailing, 'a trailing LF'),
    @([byte[]]($ascii.GetBytes(' ') + $harnessBytes), 'a leading space'), @([byte[]](@([byte]0xEF, [byte]0xBB, [byte]0xBF) + $harnessBytes), 'a BOM'),
    @([byte[]]$ascii.GetBytes('{"writer_profile":"disposable-v1",' + $moved.Substring(1)), 'members out of order'),
    @([byte[]]$ascii.GetBytes($harness.candidate.Replace('":', '": ')), 'whitespace'),
    @([byte[]]$ascii.GetBytes($harness.candidate.Replace('"schema":"vlite.dd009-d9-candidate/1"', '"schema":"vlite.dd009-d9-candidate/1","schema":"vlite.dd009-d9-candidate/1"')), 'a duplicate member'),
    @([byte[]]$ascii.GetBytes($harness.candidate.Replace('"installation_id":"installation"', '"installation_id":"install\u00e9"')), 'a non-ASCII character'),
    @([byte[]]($ascii.GetBytes('{"a":"') + [byte]0xFF + $ascii.GetBytes('"}')), 'bytes that are not UTF-8'),
    @((New-Edited { param($r) $r.binding.scope.installation_id = 'i' * 4097 }), 'a string past 4096 characters'),
    @((New-Edited { param($r) $r.extra = $true }), 'a boolean'),
    @((New-Edited { param($r) $r.schema = 'vlite.dd009-d9-candidate/2' }), 'another schema'),
    @([byte[]]$ascii.GetBytes('[' + $harness.candidate + ']'), 'an array'))) {
    Refused { param($p) $p.Candidate = $bad[0]; $p.CandidateRef = (New-Ref $bad[0]) } 'candidate bytes' "a candidate with $($bad[1])"
}
function New-Sized([long]$Length) {
    # The harness record with a padding array of strings: canonical, in G's profile and of G's schema, at exactly Length bytes.
    $base = (New-Edited { param($r) $r.padding = @('') }).Length
    $full = [long][Math]::Floor(($Length - $base) / 4003)
    $rest = [int](($Length - $base) - $full * 4003)
    return ,(New-Edited { param($r) $r.padding = @(@(for ($i = 0; $i -lt $full; $i++) { 'p' * 4000 }) + @('p' * $rest)) })
}
$mib = New-Sized 1048576
Same $mib.Length 1048576 'a canonical candidate in G''s profile of exactly 1 MiB'
$null = Invoke-Values { param($p) $p.Candidate = $mib; $p.CandidateRef = (New-Ref $mib) }
Assert $true 'values: a canonical candidate of exactly 1 MiB is admitted'
$past = New-Sized 1048577
Same $past.Length 1048577 'a canonical candidate in G''s profile of 1 MiB and a byte'
Refused { param($p) $p.Candidate = $past; $p.CandidateRef = (New-Ref $past) } 'candidate bytes' 'a canonical candidate in G''s profile past 1 MiB'
Refused { param($p) $p.Candidate = (New-Edited { param($r) $r.binding.scope.lineage = [long]7 }) } 'acceptance key' 'a binding with no acceptance key (a lineage that is a number)'
Refused { param($p) $p.Candidate = (New-Edited { param($r) $r.binding.Remove('scope') }) } 'acceptance key' 'a binding without its scope'
foreach ($bad in @(@({ param($c) $c.digest.value = '0' * 64 }, 'another digest'), @({ param($c) $c.digest.domain = 'vlite.s8-c4-binding/1' }, 'another domain'),
    @({ param($c) $c.digest.Remove('algorithm') }, 'no algorithm'), @({ param($c) $c.Remove('digest') }, 'no digest'),
    @({ param($c) $c.digest.extra = 'x' }, 'an extra member'), @({ param($c) $c.digest.value = $c.digest.value.ToUpperInvariant() }, 'the digest in uppercase'))) {
    Refused { param($p) $null = & $bad[0] $p.Candidate } 'expected_candidate_digest' "a candidate result with $($bad[1])"
}
foreach ($bad in @(@(('0' * 64), 'another key'), @($harnessKey.ToUpperInvariant(), 'the stem in uppercase'), @($harness.acceptance_key, 'the whole acceptance key'),
    @($harnessKey.Substring(0, 63), '63 characters'), @($null, 'no key'), @([long]7, 'a number'))) {
    Refused { param($p) $p.Candidate.idempotency_key = $bad[0] } 'idempotency_key' "an idempotency key that is $($bad[1]), not the stem of acceptance_key(candidate.binding)"
}
foreach ($bad in @(@(('2' * 32), 'another tenant'), @(('1' * 31), 'a short tenant'), @($null, 'no tenant'), @(('1' * 32) + [char]0x200B, 'a tenant with U+200B'))) {
    Refused { param($p) $p.TenantId = $bad[0] } 'tenant_id' "the plan's tenant: $($bad[1])"
}
foreach ($bad in @(@('ba9876543210', 'another run'), @('0123456789AB', 'an uppercase run'), @($null, 'no run'), @([long]123456789012, 'a number'))) {
    Refused { param($p) $p.RunId = $bad[0] } 'run_id' "the plan's run: $($bad[1])"
}
# A tenant and run with hex letters: the comparison is case-exact.
$lettered = New-Edited { param($r) $r.binding.scope.tenant_id = 'ab' * 16; $r.binding.run_id = 'abcdef012345'; $r.c4.binding_digest = (New-BindingDigest $r.binding) }
$letteredRecord = ConvertFrom-VLiteS8Json $ascii.GetString($lettered)
$null = Invoke-Values { param($p) $p.Candidate = $lettered; $p.CandidateRef = (New-Ref $lettered); $p.TenantId = 'ab' * 16; $p.RunId = 'abcdef012345'; $p.Binding = $letteredRecord.binding }
Assert $true 'a consistent candidate of another tenant and run is admitted'
Refused { param($p) $p.Candidate = $lettered; $p.CandidateRef = (New-Ref $lettered); $p.TenantId = 'AB' * 16; $p.RunId = 'abcdef012345'; $p.Binding = $letteredRecord.binding } 'tenant_id' 'the tenant in uppercase'
Refused { param($p) $p.Candidate = $lettered; $p.CandidateRef = (New-Ref $lettered); $p.TenantId = 'ab' * 16; $p.RunId = 'ABCDEF012345'; $p.Binding = $letteredRecord.binding } 'run_id' 'the run in uppercase'
# The plan's tenant and run are lowercase hex even when the candidate's binding carries the same uppercase spelling.
$upperTenant = New-Edited { param($r) $r.binding.scope.tenant_id = 'AB' * 16; $r.c4.binding_digest = (New-BindingDigest $r.binding) }
$upperRun = New-Edited { param($r) $r.binding.run_id = 'ABCDEF012345'; $r.c4.binding_digest = (New-BindingDigest $r.binding) }
Refused { param($p) $p.Candidate = $upperTenant; $p.CandidateRef = (New-Ref $upperTenant); $p.TenantId = 'AB' * 16
    $p.Binding = (ConvertFrom-VLiteS8Json $ascii.GetString($upperTenant)).binding } 'tenant_id' 'an uppercase tenant, even the candidate''s own'
Refused { param($p) $p.Candidate = $upperRun; $p.CandidateRef = (New-Ref $upperRun); $p.RunId = 'ABCDEF012345'
    $p.Binding = (ConvertFrom-VLiteS8Json $ascii.GetString($upperRun)).binding } 'run_id' 'an uppercase run, even the candidate''s own'
foreach ($bad in @(@({ param($b) $b.harness_commit = 'a' * 40 }, 'another harness commit'), @({ param($b) $b.extra = 'x' }, 'an extra member'),
    @({ param($b) $b.Remove('tool_sha256') }, 'a member missing'), @({ param($b) $b.scope.lineage = 'fedcba9876543210' }, 'another lineage'),
    @({ param($b) $b.scope.lineage = [double]1.5 }, 'a value outside the canonical profile'))) {
    Refused { param($p) $null = & $bad[0] $p.Binding } 'binding' "the campaign binding with $($bad[1]), not candidate.binding"
}
Refused { param($p) $p.Binding = $null } 'binding' 'no campaign binding'
Refused { param($p) $p.Binding = $harness.candidate } 'binding' 'a campaign binding that is text'
$inconsistent = New-Edited { param($r) $r.c4.binding_digest.value = 'b1' * 32 }
Refused { param($p) $p.Candidate = $inconsistent; $p.CandidateRef = (New-Ref $inconsistent) } 'binding_digest' 'a candidate whose c4.binding_digest is not its binding''s'
$domain = New-Edited { param($r) $r.c4.binding_digest.domain = 'vlite.s8-c4-foundation/1' }
Refused { param($p) $p.Candidate = $domain; $p.CandidateRef = (New-Ref $domain) } 'binding_digest' 'a candidate whose binding digest has another domain'
$other = [byte[]]$ascii.GetBytes('{"other":"bytes"}')
foreach ($bad in @(
    @({ param($r) $r.Clear(); foreach ($k in @((New-Ref $other).get_Keys())) { $r[$k] = (New-Ref $other)[$k] } }, 'naming other bytes'),
    @({ param($r) $twin = New-Ref ([byte[]]$ascii.GetBytes('x' * $harnessBytes.Length)); foreach ($k in @($twin.get_Keys())) { $r[$k] = $twin[$k] } }, 'naming other bytes of its length'),
    @({ param($r) $r.byte_length = [long]($harnessBytes.Length + 1) }, 'another length'),
    @({ param($r) $r.byte_length = [string]$harnessBytes.Length }, 'a length that is text'),
    @({ param($r) $r.name = 'objects/' + ('0' * 64) }, 'a name that is not its content address'),
    @({ param($r) $r.name = $r.raw_sha256 }, 'a name without objects/'),
    @({ param($r) $r.media_type = 'text/plain' }, 'another media type'),
    @({ param($r) $r.media_type = 'application/JSON' }, 'the media type in another case'),
    @({ param($r) $r.retention_revision = '"0x8DD 1"' }, 'a revision with a space'),
    @({ param($r) $r.retention_revision = '' }, 'an empty revision'),
    @({ param($r) $r.retention_revision = '"' + ('a' * 127) + '"' }, 'a revision of 129 characters'),
    @({ param($r) $r.extra = 'x' }, 'an extra member'), @({ param($r) $r.Remove('retention_revision') }, 'no revision'),
    @({ param($r) $r.raw_sha256 = $r.raw_sha256.ToUpperInvariant(); $r.name = "objects/$($r.raw_sha256)" }, 'an uppercase digest'))) {
    Refused { param($p) $null = & $bad[0] $p.CandidateRef } 'candidate ref' "a candidate reference $($bad[1])"
}
Refused { param($p) $p.CandidateRef = $null } 'candidate ref' 'no candidate reference'
foreach ($bad in @(
    @({ param($r) $r.name = 'objects/' + ('0' * 64) }, 'a name that is not its content address'),
    @({ param($r) $r.byte_length = [long]0 }, 'of 0 bytes'), @({ param($r) $r.byte_length = [long]1048577 }, 'past 1 MiB'),
    @({ param($r) $r.byte_length = [double]84 }, 'with a fractional-typed length'),
    @({ param($r) $r.media_type = 'application/x-ndjson' }, 'of another media type'), @({ param($r) $r.retention_revision = '' }, 'with an empty revision'),
    @({ param($r) $r.retention_revision = '"0x8DD 1"' }, 'with a revision with a space'),
    @({ param($r) $r.extra = 'x' }, 'with an extra member'), @({ param($r) $r.Remove('byte_length') }, 'without its length'),
    @({ param($r) $r.raw_sha256 = $r.raw_sha256.ToUpperInvariant(); $r.name = "objects/$($r.raw_sha256)" }, 'with an uppercase digest'))) {
    Refused { param($p) $null = & $bad[0] $p.LiveRef } 'c4_packet' "a live packet reference $($bad[1])"
}
Refused { param($p) $p.LiveRef = $null } 'c4_packet' 'no live packet reference'
Refused { param($p) $p.LiveRef = 'objects/x' } 'c4_packet' 'a live packet reference that is text'

# --- The step: Invoke-VLiteS8D9Step with injected stubs --------------------------------------------------------------
$candidateSha = Get-VLiteS8Sha256 $harnessBytes
$candidateName = "objects/$candidateSha"
$plan = [ordered]@{ runId = $runId; tenantId = $tenant; requestSteps = (Get-VLiteS8RequestSteps $runId) }
function New-Run {
    $script:Run = @{ calls = [Collections.Generic.List[object]]::new(); collected = 0; plays = @(); live = $null; result = $null }
    $script:Published.Clear(); $script:Urls.Clear(); $script:Sleeps.Clear()
}
function New-LivePacket([int]$Count, [DateTime]$From, [DateTime]$To) {
    # A live packet as C4 writes one, with the window the guard reads (B's time form, whole UTC seconds).
    $format = 'yyyy-MM-ddTHH:mm:ssZ'
    $culture = [Globalization.CultureInfo]::InvariantCulture
    return ,([byte[]][Text.Encoding]::ASCII.GetBytes('{"invocation_id":"' + ('{0:d32}' -f $Count) + '","observed_from":"' + $From.ToString($format, $culture) +
        '","observed_to":"' + $To.ToString($format, $culture) + '","schema":"vlite.s8-c4-live/1"}'))
}
$collect = {
    # A fresh packet each call, observed at the step's clock, unless the run scripts its collector; what that writes
    # passes through as it is.
    $script:Run.collected++
    if ($null -ne $script:Run.live) { & $script:Run.live $script:Run.collected; return }
    New-LivePacket $script:Run.collected $script:Now $script:Now
}
$stepStub = {
    param($Plan, $Ledger, $Step, $Values, $Binding, $Publish, $Transport, $Persist, $ReadOutput)
    # The request step: records what it was given, then plays its scripted attempt; n is the attempt's index unless the
    # play names one, and its output is the given ReadOutput's, as Invoke-VLiteS8RequestStep's is. A call past the script
    # (a mutant's extra request step) replays the last play, or with none answers Failed with no line, so the suite's
    # assertions on the calls decide it.
    $index = $script:Run.calls.Count
    $plays = @($script:Run.plays)
    $play = @{ status = 'Failed'; read = (New-Pending) }
    if ($plays.Count -gt 0) { $play = $plays[[Math]::Min($index, $plays.Count - 1)] }
    $script:Run.calls.Add(@{ plan = $Plan; ledger = $Ledger; step = $Step; values = $Values; binding = $Binding; publish = $Publish
        transport = $Transport; persist = $Persist; read = $ReadOutput })
    if ($play.Contains('throw')) { throw $play.throw }
    $n = [long]$index
    if ($play.Contains('n')) { $n = $play.n }
    $result = New-StepResult $play.status $null $n
    $result.output = & $ReadOutput $result
    return $result
}
$readStub = {
    param($Result)
    $plays = @($script:Run.plays)
    if ($plays.Count -eq 0) { return (New-Pending) }
    return $plays[[Math]::Min($script:Run.calls.Count, $plays.Count) - 1].read
}
$fixedPublish = { param($Name, $Bytes, $MediaType) throw 'the fixed-name publisher is the request step''s' }
$transport = { param($Request) throw 'the transport is the request step''s' }
$persist = { param($Entry) throw 'the ledger is the request step''s' }
function Invoke-Step([scriptblock]$Edit = { param($p) }) {
    $parts = @{ Plan = $plan; Ledger = [Collections.Generic.List[object]]::new(); Candidate = (New-HarnessResult); Binding = (Copy-Map $harnessRecord.binding)
        Retention = (New-VLiteS8C4Retention $publishObject); CollectLive = $collect; Publish = $fixedPublish; Transport = $transport; Persist = $persist
        ReadOutput = $readStub; RequestStep = $stepStub; Result = $script:Run.result; Clock = { $script:Now } }
    $null = & $Edit $parts
    $script:Run.parts = $parts
    return (Invoke-VLiteS8D9Step @parts)
}
$acceptPlay = @{ status = 'Succeeded'; read = (New-Read $acceptedMarker (New-AcceptedLine)) }
function New-Refusal([string]$Code) { return @{ status = 'Failed'; read = (New-Read $refusedMarker (New-RefusedLine $Code)) } }
function Get-Count([string]$Name) { return @($script:Published | Where-Object { $_ -ceq $Name }).Count }
function Assert-Attempts([int]$Count, [string]$Label) {
    # Every attempt names the SAME candidate artifact, digest and key, and a fresh live packet of its own; the candidate
    # is retained once, each live packet once.
    Same $script:Run.calls.Count $Count "${Label}: request steps"
    Same $script:Run.collected $Count "${Label}: live packets collected, one per attempt"
    Same (Get-Count $candidateName) 1 "${Label}: the candidate is retained once"
    $lives = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($call in $script:Run.calls) {
        Same $call.step 'd9' "${Label}: the step is d9"
        Assert ([object]::ReferenceEquals($call.plan, $script:Run.parts.Plan) -and [object]::ReferenceEquals($call.ledger, $script:Run.parts.Ledger) -and
            [object]::ReferenceEquals($call.binding, $script:Run.parts.Binding) -and [object]::ReferenceEquals($call.publish, $fixedPublish) -and
            [object]::ReferenceEquals($call.transport, $transport) -and [object]::ReferenceEquals($call.persist, $persist)) "${Label}: the run's plan, ledger, binding and callbacks pass through"
        Same (Get-SortedKeys $call.values) 'c4_packet,candidate,expected_candidate_digest,idempotency_key' "${Label}: d9's values"
        Same (Canonical $call.values.candidate) (Canonical $script:Run.calls[0].values.candidate) "${Label}: the same candidate artifact every attempt"
        Same $call.values.candidate.name $candidateName "${Label}: the candidate artifact is the candidate's bytes"
        Same (Canonical $call.values.expected_candidate_digest) (Canonical $harnessDigest) "${Label}: the same expected_candidate_digest every attempt"
        Same $call.values.idempotency_key $harnessKey "${Label}: the same idempotency_key every attempt"
        Assert ($lives.Add([string]$call.values.c4_packet.raw_sha256)) "${Label}: a fresh live packet every attempt"
        Same (Get-Count $call.values.c4_packet.name) 1 "${Label}: each live packet is retained once"
    }
}

New-Run
$script:Run.plays = @($acceptPlay)
$out = Invoke-Step
Assert-Attempts 1 'accepted at once'
Same (Canonical $out.acceptance) (Canonical $accepted.acceptance) 'accepted at once: the acceptance record'
# The result holds its attempts list before any case reads into it, so a step that drops it fails here, on an assertion.
Assert ($out.attempts -is [Collections.Generic.List[object]]) 'accepted at once: the result holds its attempts'
Same "$($out.attempts.Count) $($out.attempts[0].n) $($out.attempts[0].outcome) $($out.attempts[0].read)" '1 0 accepted acceptance' 'accepted at once: one attempt, n 0'
Same "$($out.attempts[0].job) $($out.attempts[0].execution) $($out.attempts[0].status)" "$script:VLiteS8Root/providers/Microsoft.App/jobs/$job-0 $job-0-k3x9q2a Succeeded" 'accepted at once: the attempt''s job, execution and status'
Same (Canonical $out.attempts[0].request) (Canonical (New-StepResult 'Succeeded' $null).request) 'accepted at once: the attempt''s request'
Same (Canonical $out.attempts[0].c4_packet) (Canonical $script:Run.calls[0].values.c4_packet) 'accepted at once: the attempt''s live packet'
Same "$($out.candidate.name) $($out.idempotency_key)" "$candidateName $harnessKey" 'accepted at once: the candidate artifact and idempotency key'
Same (Canonical $script:Run.calls[0].values.candidate) (Canonical $out.candidate) 'accepted at once: the request names the retained candidate artifact, with its revision'
Same (Canonical $out.expected_candidate_digest) (Canonical $harnessDigest) 'accepted at once: the expected candidate digest'
Same $out.candidate.retention_revision ('"0x8DD' + $candidateSha.Substring(0, 11).ToUpperInvariant() + '"') 'accepted at once: the candidate''s retention revision is its publish ETag'

foreach ($first in @(
    @(@{ status = 'Succeeded'; read = (New-Pending) }, 'Succeeded with no line'), @(@{ status = 'Failed'; read = (New-Pending) }, 'no exit'),
    @((New-Refusal 'drv_request_unavailable'), 'drv_request_unavailable'), @((New-Refusal 'qualification_missing'), 'qualification_missing'),
    @((New-Refusal 'internal_error'), 'internal_error'), @((New-Refusal 'c4_binding_mismatch'), 'another code'),
    @(@{ status = 'Failed'; read = (New-Read $refusedMarker (New-RefusedLine 'DRV_REQUEST_MISMATCH')) }, 'an unreadable refusal'))) {
    New-Run
    $script:Run.plays = @($first[0], $acceptPlay)
    $out = Invoke-Step
    Assert-Attempts 2 "after $($first[1])"
    Same "$($out.attempts.Count) $($out.attempts[0].n) $($out.attempts[0].outcome) $($out.attempts[1].n) $($out.attempts[1].outcome)" '2 0 retry 1 accepted' "after $($first[1]): retried at the next n"
    Same $out.acceptance.name $acceptanceName "after $($first[1]): accepted"
}

foreach ($defect in @(
    @((New-Refusal 'invalid_arguments'), 'refused invalid_arguments'), @((New-Refusal 'drv_request_missing'), 'refused drv_request_missing'),
    @((New-Refusal 'drv_request_invalid'), 'refused drv_request_invalid'), @((New-Refusal 'drv_request_mismatch'), 'refused drv_request_mismatch'),
    @((New-Refusal 'drv_request_consumed'), 'refused drv_request_consumed'),
    @(@{ status = 'Succeeded'; read = (New-Read $acceptedMarker (New-AcceptedLine @{ tenant_id = '2' * 32 })) }, 'unverified acceptance'),
    @(@{ status = 'Succeeded'; read = 'lines' }, 'malformed result'))) {
    New-Run
    $script:Run.plays = @($defect[0], $acceptPlay)
    $script:Run.result = @{}
    Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: defect ($($defect[1])) at d9 attempt 1 of $($pool): never retried; the run stops" "a defect ($($defect[1])) stops"
    Assert-Attempts 1 "a defect ($($defect[1]))"
    Same "$($script:Run.result.attempts.Count) $($script:Run.result.attempts[0].outcome) $($script:Run.result.candidate.name)" "1 defect $candidateName" "a defect ($($defect[1])): the caller's Result holds the attempt"
}

New-Run
$script:Run.plays = @((New-Refusal 'qualification_missing'), (New-Refusal 'qualification_missing'), (New-Refusal 'qualification_missing'), $acceptPlay)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: G-refused (qualification_missing) after $pool d9 attempts, the pool's bound; the run stops" 'qualification_missing every attempt: G-refused'
Assert-Attempts $pool 'qualification_missing every attempt'
foreach ($case in @(
    @(@{ status = 'Failed'; read = (New-Pending) }, 'pending'), @((New-Refusal 'drv_request_unavailable'), 'refused drv_request_unavailable'),
    @((New-Refusal 'internal_error'), 'refused internal_error'),
    @(@{ status = 'Failed'; read = (New-Read $refusedMarker (New-RefusedLine 'qualification_missing' -Changes @{ extra = 'x' })) }, 'unreadable refusal'))) {
    New-Run
    $script:Run.plays = @(for ($i = 0; $i -lt $pool; $i++) { $case[0] }) + @($acceptPlay)
    Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: exhausted ($($case[1])) after $pool d9 attempts, the pool's bound; the run stops" "$($case[1]) every attempt: exhausted"
    Assert-Attempts $pool "$($case[1]) every attempt"
}
New-Run
$script:Run.plays = @((New-Refusal 'qualification_missing'), @{ status = 'Failed'; read = (New-Pending) }, $acceptPlay)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: exhausted (pending) after $pool d9 attempts, the pool's bound; the run stops" 'the last attempt names the stop: pending'
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending) }, (New-Refusal 'qualification_missing'), $acceptPlay)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: G-refused (qualification_missing) after $pool d9 attempts, the pool's bound; the run stops" 'the last attempt names the stop: G-refused'

# The bound is the plan's d9 pool, whatever it is.
$wider = [ordered]@{ runId = $runId; tenantId = $tenant; requestSteps = @(foreach ($definition in $plan.requestSteps) {
    if ($definition.step -ceq 'd9') { $copy = [ordered]@{}; foreach ($key in @($definition.get_Keys())) { $copy[$key] = $definition[$key] }; $copy.pool = 3; $copy } else { $definition } }) }
New-Run
$script:Run.plays = @((New-Refusal 'qualification_missing'), (New-Refusal 'qualification_missing'), (New-Refusal 'qualification_missing'), $acceptPlay)
Same (Get-Failure { Invoke-Step { param($p) $p.Plan = $wider } }) "s8_d9_step_stopped: G-refused (qualification_missing) after 3 d9 attempts, the pool's bound; the run stops" 'a pool of 3: three attempts'
Assert-Attempts 3 'a pool of 3'
New-Run
$script:Run.plays = @((New-Refusal 'qualification_missing'), (New-Refusal 'internal_error'), $acceptPlay)
$out = Invoke-Step { param($p) $p.Plan = $wider }
Assert-Attempts 3 'a pool of 3, accepted at the third'
Same "$($out.attempts.Count) $($out.attempts[2].n) $($out.attempts[2].outcome)" '3 2 accepted' 'a pool of 3: accepted at n 2'

# A throw from the request step (an Unknown start, a broken invariant) stops the run as it is, never replayed.
New-Run
$script:Run.plays = @(@{ throw = 'request step job vha-s8-0123456789ab-drv-d9-0''s start is Unknown (lost); it is never replayed' }, $acceptPlay)
$script:Run.result = @{}
Same (Get-Failure { Invoke-Step }) 'request step job vha-s8-0123456789ab-drv-d9-0''s start is Unknown (lost); it is never replayed' 'a request step that throws stops with its message'
Assert-Attempts 1 'a request step that throws'
Same "$($script:Run.result.attempts.Count) $($script:Run.result.attempts[0].outcome)" '1 started' 'a request step that throws: the caller''s Result holds the started attempt'
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending) }, @{ throw = 'request step ''d9'' has no unstarted job left in its pool of 2; the run stops' })
Same (Get-Failure { Invoke-Step }) 'request step ''d9'' has no unstarted job left in its pool of 2; the run stops' 'a throw at the second attempt stops'
Same $script:Run.calls.Count 2 'a throw at the second attempt: no third'

# Each attempt's n is new and within the pool (the request step picks it).
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending) }, @{ status = 'Succeeded'; read = (New-Read $acceptedMarker (New-AcceptedLine)); n = [long]0 })
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: defect (n not fresh) at d9 attempt 2 of $($pool): never retried; the run stops" 'an n used twice stops, even accepted'
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending); n = [long]$pool }, $acceptPlay)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: defect (n not fresh) at d9 attempt 1 of $($pool): never retried; the run stops" 'an n past the pool stops'

# A live packet is never reused, and never the candidate; a collector gives one packet's bytes.
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending) }, $acceptPlay)
$script:Run.live = { param($Count) New-LivePacket 0 $script:Now $script:Now }
Refuses { Invoke-Step } 'c4_packet is not fresh' 'the same live packet twice'
Same "$($script:Run.calls.Count) $($script:Run.collected)" '1 2' 'the same live packet twice: refused before the second request'
New-Run
$script:Run.plays = @($acceptPlay)
$script:Run.live = { param($Count) return ,([byte[]]$harnessBytes.Clone()) }
Refuses { Invoke-Step } 'c4_packet is not fresh' 'the candidate as the live packet'
Same "$($script:Run.calls.Count) $(Get-Count $candidateName)" '0 1' 'the candidate as the live packet: no request'
foreach ($bad in @(@({ param($Count) 'text' }, 'text'), @({ param($Count) return ,([byte[]]::new(0)) }, 'no bytes'),
    @({ param($Count) return [byte[]](1, 2, 3) }, 'unrolled bytes'), @({ param($Count) ,([byte[]](1, 2)); ,([byte[]](3, 4)) }, 'two packets'),
    @({ param($Count) return ,([byte[]]::new(1048577)) }, 'a packet past 1 MiB'), @({ param($Count) }, 'nothing'))) {
    New-Run
    $script:Run.plays = @($acceptPlay)
    $script:Run.live = $bad[0]
    Refuses { Invoke-Step } 'c4_packet bytes' "a collector that gives $($bad[1])"
    Same $script:Run.calls.Count 0 "a collector that gives $($bad[1]): no request"
}

# Batch 80 (coordinator ruling 3, 2026-12-09): immediately before its request step, an attempt's live packet is fresh by
# the step's clock, at most 180 s past its observed_from (B's 300 s less D = 120 s). A stale one is retained and recorded,
# then collected again with no n consumed (no request step: no request published, no job started), at most twice more;
# a third stale one stops the run, naming B's 300 s window, and none is dispatched. Each collection's window, the clock
# that checked it, its age and its verdict are recorded on its attempt.
$staleReason = ('3 live C4 packets collected, none within 180 s of its observed_from at its request step; B consumes a live packet only within ' +
    'the product''s 300 s window (no_reader_sources.rs), so none was dispatched')
$manyPlays = @($acceptPlay, $acceptPlay, $acceptPlay, $acceptPlay, $acceptPlay, $acceptPlay)
function Get-Collections($Attempt) { return (@($Attempt.collections | ForEach-Object { "$($_.age_seconds) $($_.verdict)" }) -join ',') }
function Set-Takes([int[]]$Takes) {
    # Each collection is observed when it starts and takes the given seconds of the step's clock (the last one repeats),
    # so its age at the check is that many.
    $script:Run.takes = $Takes
    $script:Run.live = { param($Count)
        if ($Count -gt 6) { throw 'fixture collector: collected past any bound' }
        $at = $script:Now
        $script:Now = $at.AddSeconds($script:Run.takes[[Math]::Min($Count, $script:Run.takes.Count) - 1])
        New-LivePacket $Count $at $at
    }
}
$script:Now = [DateTime]::new(2026, 12, 9, 10, 0, 0, [DateTimeKind]::Utc)
New-Run
$script:Run.plays = $manyPlays
Set-Takes @(181, 181, 180)
$out = Invoke-Step
Same "$($script:Run.collected) $($script:Run.calls.Count) $($out.attempts.Count) $($out.attempts[0].n) $($out.attempts[0].outcome)" '3 1 1 0 accepted' 'batch 80: stale, stale, then fresh: one request step, at the attempt''s first n'
Same (Get-Collections $out.attempts[0]) '181 stale,181 stale,180 fresh' 'batch 80: 181 s is stale and collected again, 180 s is fresh'
$kept = @($out.attempts[0].collections)
Same (Canonical $script:Run.calls[0].values.c4_packet) (Canonical $kept[2].c4_packet) 'batch 80: the request names the fresh packet'
Same (Canonical $out.attempts[0].c4_packet) (Canonical $kept[2].c4_packet) 'batch 80: the attempt names the fresh packet'
$distinct = [Collections.Generic.HashSet[string]]::new([string[]]@($kept | ForEach-Object { [string]$_.c4_packet.raw_sha256 }), [StringComparer]::Ordinal)
Same "$(@($kept | ForEach-Object { Get-Count $_.c4_packet.name }) -join ',') $($distinct.Count)" '1,1,1 3' 'batch 80: three packets, each retained once'
Same (Get-SortedKeys $kept[0]) 'age_seconds,c4_packet,checked_at,observed_from,observed_to,verdict' 'batch 80: a collection''s record'
Same "$($kept[0].observed_from) $($kept[0].observed_to) $($kept[0].checked_at) $($kept[2].observed_from) $($kept[2].checked_at)" ('2026-12-09T10:00:00Z ' +
    '2026-12-09T10:00:00Z 2026-12-09T10:03:01.0000000Z 2026-12-09T10:06:02Z 2026-12-09T10:09:02.0000000Z') 'batch 80: each collection''s window and the clock that checked it'
New-Run
$script:Run.plays = $manyPlays
Set-Takes @(180)
$out = Invoke-Step
Same "$($script:Run.collected) $($script:Run.calls.Count) $($out.attempts[0].outcome) $(Get-Collections $out.attempts[0])" '1 1 accepted 180 fresh' 'batch 80: 180 s past observed_from is fresh at once'
New-Run
$script:Run.plays = $manyPlays
$script:Run.result = @{}
Set-Takes @(181)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: stale ($staleReason) at d9 attempt 1 of ${pool}: the run stops" 'batch 80: three stale packets stop the run, naming B''s 300 s window'
Same "$($script:Run.collected) $($script:Run.calls.Count)" '3 0' 'batch 80: three collections and no request step: no request published, no job started'
$stale = @($script:Run.result.attempts)
Same "$($stale.Count) $($stale[0].outcome) [$($stale[0].n)] [$($stale[0].c4_packet)] $(Get-Collections $stale[0])" '1 stale [] [] 181 stale,181 stale,181 stale' 'batch 80: the caller''s Result holds the stale attempt and its three collections'
Same "$(@($stale[0].collections | ForEach-Object { Get-Count $_.c4_packet.name }) -join ',') $(@($script:Published | Where-Object { $_ -cne $candidateName }).Count)" '1,1,1 3' 'batch 80: each stale packet is retained once, and nothing else but the candidate'
# The bound is per attempt: a retried attempt collects afresh, and the stop names its attempt.
New-Run
$script:Run.plays = @(@{ status = 'Failed'; read = (New-Pending) }) + $manyPlays
$script:Run.result = @{}
Set-Takes @(0, 181)
Same (Get-Failure { Invoke-Step }) "s8_d9_step_stopped: stale ($staleReason) at d9 attempt 2 of ${pool}: the run stops" 'batch 80: a second attempt that is never fresh stops at its own bound'
Same "$($script:Run.collected) $($script:Run.calls.Count) $(Get-Collections $script:Run.result.attempts[0]) | $(Get-Collections $script:Run.result.attempts[1])" '4 1 0 fresh | 181 stale,181 stale,181 stale' 'batch 80: each attempt keeps its own collections'
# A packet without B's window, or a clock that is not UTC, stops before any request.
foreach ($bad in @(
    @({ param($Count) return ,([byte[]][Text.Encoding]::ASCII.GetBytes('{"invocation_id":"' + ('{0:d32}' -f $Count) + '","schema":"vlite.s8-c4-live/1"}')) }, 'without a window'),
    @({ param($Count) New-LivePacket $Count $script:Now $script:Now.AddSeconds(1) }, 'observed after the clock'),
    @({ param($Count) New-LivePacket $Count $script:Now.AddSeconds(1) $script:Now.AddSeconds(1) }, 'observed from after the clock'),
    @({ param($Count) New-LivePacket $Count $script:Now $script:Now.AddSeconds(-1) }, 'observed from after observed to'))) {
    New-Run
    $script:Run.plays = $manyPlays
    $script:Run.live = $bad[0]
    Refuses { Invoke-Step } 'c4_packet window' "batch 80: a live packet $($bad[1])"
    Same "$($script:Run.calls.Count) $($script:Run.collected)" '0 1' "batch 80: a live packet $($bad[1]): no request, no other collection"
}
New-Run
$script:Run.plays = $manyPlays
Refuses { Invoke-Step { param($p) $p.Clock = { [DateTime]::new(2026, 12, 9, 10, 0, 0, [DateTimeKind]::Local) } } } 'c4_packet window' 'batch 80: a clock that is not UTC'
Same "$($script:Run.calls.Count) $($script:Run.collected)" '0 1' 'batch 80: a clock that is not UTC: no request'

# Everything that can refuse does so before any write: nothing retained, collected or requested.
function Assert-Early([scriptblock]$Edit, [string]$Rule, [string]$Label) {
    New-Run
    $script:Run.plays = @($acceptPlay)
    Refuses { Invoke-Step $Edit } $Rule $Label
    Same "$($script:Published.Count) $($script:Run.collected) $($script:Run.calls.Count)" '0 0 0' "${Label}: nothing retained, collected or requested"
}
Assert-Early { param($p) $p.Plan = [ordered]@{ runId = $runId; tenantId = '2' * 32; requestSteps = $plan.requestSteps } } 'tenant_id' 'the plan''s tenant is not candidate.binding.scope.tenant_id'
Assert-Early { param($p) $p.Plan = [ordered]@{ runId = 'ba9876543210'; tenantId = $tenant; requestSteps = $plan.requestSteps } } 'run_id' 'the plan''s run is not candidate.binding.run_id'
Assert-Early { param($p) $p.Binding.harness_commit = 'a' * 40 } 'binding' 'the campaign binding is not candidate.binding'
Assert-Early { param($p) $p.Candidate = $inconsistent } 'binding_digest' 'candidate.c4.binding_digest is not the binding''s'
Assert-Early { param($p) $p.Candidate.idempotency_key = '0' * 64 } 'idempotency_key' 'an idempotency key that is not the stem of acceptance_key(candidate.binding)'
Assert-Early { param($p) $p.Candidate.digest.value = '0' * 64 } 'expected_candidate_digest' 'a candidate digest that is not G''s'
Assert-Early { param($p) $p.Candidate = $trailing } 'candidate bytes' 'a candidate that is not canonical'
Assert-Early { param($p) $p.Candidate = $null } 'candidate' 'no candidate'
Assert-Early { param($p) $p.Plan = [ordered]@{ runId = $runId; tenantId = $tenant; requestSteps = @($plan.requestSteps | Where-Object { $_.step -cne 'd9' }) } } 'plan' 'a plan without d9'
Assert-Early { param($p) $p.Plan = $null } 'plan' 'no plan'
foreach ($bad in @(0, 11, '2', $null)) {
    $broken = [ordered]@{ runId = $runId; tenantId = $tenant; requestSteps = @(foreach ($definition in $plan.requestSteps) {
        if ($definition.step -ceq 'd9') { $copy = [ordered]@{}; foreach ($key in @($definition.get_Keys())) { $copy[$key] = $definition[$key] }; $copy.pool = $bad; $copy } else { $definition } }) }
    Assert-Early { param($p) $p.Plan = $broken } 'plan' "a d9 pool of '$bad'"
}
$twice = [ordered]@{ runId = $runId; tenantId = $tenant; requestSteps = @($plan.requestSteps) + @($plan.requestSteps | Where-Object { $_.step -ceq 'd9' }) }
Assert-Early { param($p) $p.Plan = $twice } 'plan' 'a plan with two d9 definitions'
Assert-Early { param($p) $p.Ledger = @() } 'ledger' 'a ledger that is not the run''s list'
Assert-Early { param($p) $p.Retention = $null } 'retention' 'no retention'
Assert-Early { param($p) $p.Retention = @{ Publish = 'x' } } 'retention' 'a retention without its publisher'
Assert-Early { param($p) $p.CollectLive = $null } 'collector' 'no live packet collector'
foreach ($name in @('Publish', 'Transport', 'Persist')) { Assert-Early { param($p) $p[$name] = $null } 'request callbacks' "no $name" }
Assert-Early { param($p) $p.ReadOutput = $null } 'reader' 'no reader and no log channel'
Assert-Early { param($p) $p.ReadOutput = $null; $p.Channel = (New-Channel); $p.Channel.Attempts = 3 } 'reader' 'a log channel with another bound'
Assert-Early { param($p) $p.Clock = $null } 'clock' 'batch 80: no clock and no log channel'
# The default request step is Invoke-VLiteS8RequestStep, resolved when the step runs.
$original = ${function:Invoke-VLiteS8RequestStep}
Assert ($null -ne $original) 'the request step is loaded with the module''s dependencies'
try {
    Remove-Item -LiteralPath Function:\Invoke-VLiteS8RequestStep
    Assert-Early { param($p) $p.RequestStep = $null } 'request step' 'no request step to resolve'
    Set-Item -LiteralPath Function:\Invoke-VLiteS8RequestStep -Value $stepStub
    New-Run
    $script:Run.plays = @($acceptPlay)
    $out = Invoke-Step { param($p) $p.RequestStep = $null }
    Same "$($script:Run.calls.Count) $($out.attempts[0].outcome)" '1 accepted' 'the default request step is the function of that name when the step runs'
} finally { Set-Item -LiteralPath Function:\Invoke-VLiteS8RequestStep -Value $original }

# The real reader through the log channel: NotBeforeUtc from the channel's clock just before each request step. With no
# clock of its own, the step's guard reads the channel's (batch 80), once per attempt, and the reader starts there.
New-Run
$script:Lines = @{ "$job-0" = @((New-RefusedLine 'qualification_missing')); "$job-1" = @((New-AcceptedLine)) }
$script:Run.plays = @(@{ status = 'Failed' }, @{ status = 'Succeeded' })
$script:Now = [DateTime]::new(2026, 12, 4, 11, 0, 0, [DateTimeKind]::Utc)
$out = Invoke-Step { param($p) $p.ReadOutput = $null; $p.Channel = (New-Channel); $p.Clock = $null }
Assert-Attempts 2 'the log channel''s reader'
Same "$($out.attempts[0].read) $($out.attempts[1].read) $($out.acceptance.name)" "refused qualification_missing acceptance $acceptanceName" 'the log channel''s reader: refused, then accepted'
$queries = @($script:Urls | ForEach-Object { Get-QueryOf $_ })
Assert ($queries.Count -eq 2 -and $queries[0].Contains("JobName == '$job-0'") -and $queries[0].Contains("'$refusedMarker '") -and
    $queries[1].Contains("JobName == '$job-1'") -and $queries[1].Contains("'$acceptedMarker '")) 'the log channel''s reader: each attempt''s job and marker'
Assert ($script:Urls[0].Contains('timespan=2026-12-04T10%3A55%3A00Z%2F') -and $script:Urls[1].Contains('timespan=2026-12-04T10%3A55%3A30Z%2F')) 'the log channel''s reader: each window starts at that attempt''s NotBeforeUtc less the skew'
Assert (@($script:Published | Where-Object { $_ -cne $candidateName }).Count -ge 4) 'the log channel''s reader: its query and response are retained too'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-d9-step: $script:Checks checks passed"
