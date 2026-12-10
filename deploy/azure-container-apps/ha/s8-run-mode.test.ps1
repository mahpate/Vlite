#Requires -Version 5.1
# DD-009 S8 -Mode Run (batch 74; dd009-s8-run-composition.md sections 4.2 and 4.3): R0 to R14 and every outcome, over
# recording seams in an admitted run folder, offline. The inputs have s8-inputs version 9's shape, with ciEvidence; the
# Validate seam stands in for Test-VLiteS8Inputs, whose v9 admission S7a's line (merged here) brings. R5's landed chain
# also runs through the real Test-VLiteS8Go (go v2), over record-only go commits in a scratch repository.
# -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own process; -ModulePath runs it
# against another file (the red-first stub).
param([string]$Mutation = '', [switch]$Mutants, [string]$ModulePath = '')
$ErrorActionPreference = 'Stop'
# Under -Mutation, the deciding failure on one line, from the error's first stack frame: the suite's Assert, or a
# module's refusal thrown outside this file. The error then ends the run as before.
trap {
    if ($Mutation) {
        $frame = [string]@(([string]$_.ScriptStackTrace) -split "`r?`n")[0]
        $comma = $frame.IndexOf(', ', [StringComparison]::Ordinal)
        $where = ''
        if ($frame.StartsWith('at ', [StringComparison]::Ordinal) -and $comma -gt 3) { $where = $frame.Substring(3, $comma - 3) }
        $kind = 'other'
        if ([string]::Equals($where, 'Assert', [StringComparison]::Ordinal) -and $frame.Contains($PSCommandPath)) { $kind = 'assertion' }
        elseif (-not $frame.Contains($PSCommandPath) -and $_.Exception.Message -cmatch '\As8_[a-z0-9_]+_(refused|stopped): ') { $kind = "refusal ($where)" }
        [Console]::Out.WriteLine("DECIDING $kind :: " + ($_.Exception.Message -replace '\s+', ' '))
    }
    break
}
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
if ($ModulePath.Length -eq 0) { $ModulePath = Join-Path $PSScriptRoot 's8-run-mode.ps1' }
$mutantTable = [ordered]@{
    control = @('# -Mode Run''s work (the header), offline-testable: every live part is a seam.', '# -Mode Run''s work (comment-only control): every live part is a seam.')
    # R0 and R1, and the seams.
    attest = @('if (-not $AttestExclusiveResourceGroup) { throw $script:VLiteS8RunAttestRefusal }', '$null = 0')
    transport = @('if ($null -eq $Transport) { throw ''s8_run_refused: transport'' }', '$null = 0')
    wired = @('Assert-VLiteS8RunModeWired $Seams', '$null = 0')
    wiredSkip = @('if ($null -ne $Seams -and $Seams.Contains($seam)) { continue }', 'if ($false) { continue }')
    wiredParameter = @('if (-not $parameters.ContainsKey($parameter)) { $missing.Add("$name -$parameter") }', '$null = 0')
    compositionWired = @('if (-not ($null -ne $Seams -and $Seams.Contains(''Composition'')) -and (Test-Path -LiteralPath ''Function:\Assert-VLiteS8RunCompositionWired'')) {', 'if ($false) {')
    compositionSkip = @('if (-not ($null -ne $Seams -and $Seams.Contains(''Composition'')) -and', 'if (-not ($false) -and')
    seamOrdinal = @('[Array]::IndexOf([string[]]$script:VLiteS8RunSeamNames, [string]$key) -lt 0', '$script:VLiteS8RunSeamNames -cnotcontains [string]$key')
    seamsAll = @('foreach ($name in $script:VLiteS8RunSeamNames) { if ($chosen[$name] -isnot [scriptblock]) { throw "s8_run_refused: seam $name" } }', '$null = 0')
    # R2. A mutant that drops a call keeps it in a dead branch, so R1's syntax-derived table still holds and only the
    # behaviour decides.
    folder = @('$folder = Assert-VLiteS8RunFolder $InputRoot $runId $script:VLiteS8RunFolderRefusal', '$folder = $InputRoot; if ($false) { $null = Assert-VLiteS8RunFolder $InputRoot $runId $script:VLiteS8RunFolderRefusal }')
    rerun = @('if ([IO.File]::Exists($path) -or [IO.Directory]::Exists($path)) { throw $script:VLiteS8RunRerunRefusal }', '$null = 0')
    rerunDirectory = @(' -or [IO.Directory]::Exists($path)) { throw $script:VLiteS8RunRerunRefusal }', ') { throw $script:VLiteS8RunRerunRefusal }')
    rerunRehearsal = @('$script:VLiteS8RunFiles = @(''phase2-result.json'', ''campaign.json'', ''run.json'', ''rehearsal.json'')', '$script:VLiteS8RunFiles = @(''phase2-result.json'', ''campaign.json'', ''run.json'')')
    ledgerExists = @('if ([string]::IsNullOrEmpty($LedgerPath) -or (Test-Path -LiteralPath $LedgerPath)) {', 'if ([string]::IsNullOrEmpty($LedgerPath)) {')
    ledgerFolder = @('$LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath $script:VLiteS8RunLedgerFolderRefusal', 'if ($false) { $LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath $script:VLiteS8RunLedgerFolderRefusal }')
    # R2, the coordinator's addition: the run folder short enough for the export's 240-character paths.
    exportPathCheck = @('if ([long]$exportPath -gt [long]$script:VLiteS8RunExportPathMax) { throw ($script:VLiteS8RunExportPathRefusal -f $exportPath) }', '$null = 0')
    exportPathBound = @('if ([long]$exportPath -gt [long]$script:VLiteS8RunExportPathMax) {', 'if ([long]$exportPath -ge [long]$script:VLiteS8RunExportPathMax) {')
    exportFolderIndex = @('$root = [IO.Path]::Combine($Folder, ''export-'' + ([int]$script:VLiteS8RehearsalExportLimit).ToString([Globalization.CultureInfo]::InvariantCulture))', '$root = [IO.Path]::Combine($Folder, ''export-1'')')
    exportRevoked = @('$names.Add($script:VLiteS8EvidencePrefix + $revoked)', '$null = $revoked')
    exportPrefix = @('$names.Add($script:VLiteS8EvidencePrefix + $revoked)', '$names.Add($revoked)')
    exportRequests = @('foreach ($name in (Get-VLiteS8EvidenceFixedNames $script:VLiteS8RequestSteps)) { $names.Add($script:VLiteS8EvidencePrefix + [string]$name) }', 'if ($false) { $null = Get-VLiteS8EvidenceFixedNames $script:VLiteS8RequestSteps }')
    exportNamesGuard = @('if ($value -isnot [string] -or $value.Length -eq 0) { throw $refusal }', '$null = 0')
    exportPattern = @('if ($revoked -cnotmatch $script:VLiteS8EvidenceRevokedPattern) { throw $refusal }', '$null = 0')
    # R3.
    validationShape = @('if ($validation -isnot [Collections.IDictionary] -or $validation[''Valid''] -isnot [bool]) { throw ''s8_run_refused: validation'' }', '$null = 0')
    validationReasons = @('if (-not $validation[''Valid'']) { throw (@($validation[''Reasons'']) -join ''; '') }', '$null = 0')
    approval = @('if (-not (Test-VLiteS8RunModeMember $Inputs ''producerPolicyApproval'')) { throw $script:VLiteS8NoPolicyStart }', '$null = 0')
    ciEvidence = @('if (-not (Test-VLiteS8RunModeMember $Inputs ''ciEvidence'')) { throw $script:VLiteS8RunCiEvidenceRefusal }', '$null = 0')
    ciEvidenceText = @('$script:VLiteS8RunCiEvidenceRefusal = ''s8_run_refused: ciEvidence is required for Run''', '$script:VLiteS8RunCiEvidenceRefusal = ''s8_run_refused: ciEvidence''')
    memberCase = @('if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::Ordinal)) { return $true }', 'if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return $true }')
    memberCulture = @('if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::Ordinal)) { return $true }', 'if ($key -is [string] -and $key -ceq $Name) { return $true }')
    producerBytes = @('$producerPolicy = Get-VLiteS8RunModeBytes (& $seam[''ProducerPolicy''] $Inputs[''producerPolicyApproval'']) ''producer policy''', '$producerPolicy = & $seam[''ProducerPolicy''] $Inputs[''producerPolicyApproval'']')
    # R4.
    listingCapacity = @('-CandidateSha $CandidateSha -CapacitySha256 $CapacitySha256 -Repository $script:VLiteS8Repo', '-CandidateSha $CandidateSha -CapacitySha256 $null -Repository $script:VLiteS8Repo')
    acceptorBytes = @('$acceptorPolicy = Get-VLiteS8RunModeBytes (& $seam[''Listing''] $candidate $capacity) ''acceptor policy''', '$acceptorPolicy = & $seam[''Listing''] $candidate $capacity')
    capacityArgument = @('try { $capacity = [string]$Inputs[''configurations''][''capacity''][''sha256''] } catch { $capacity = $null }', '$capacity = $null')
    acceptorCommit = @('if ($CandidateSha -cmatch ''\A[0-9a-f]{40}\z'') {', 'if ($true) {')
    # R5.
    goMode = @('-Head $Head -Mode ''Run'' -Now $Now', '-Head $Head -Mode ''Rehearsal'' -Now $Now')
    goHead = @('$go = & $seam[''Go''] $candidate (& $seam[''Clock''])', '$go = & $seam[''Go''] ([string]$Inputs[''runId'']) (& $seam[''Clock''])')
    landedCheck = @('        Assert-VLiteS8RunModeLanded $go', '        if ($false) { Assert-VLiteS8RunModeLanded $go }')
    landedMember = @('if (-not (Test-VLiteS8RunModeMember $Go ''landed'') -or $Go[''landed''] -isnot [string[]]) { throw $refusal }', 'if ($Go[''landed''] -isnot [string[]]) { throw $refusal }')
    landedArray = @(' -or $Go[''landed''] -isnot [string[]]) { throw $refusal }', ') { throw $refusal }')
    landedType = @(' -or $Go[''landed''] -isnot [string[]]) { throw $refusal }', ' -or $Go[''landed''] -isnot [array]) { throw $refusal }')
    landedCampaign = @('try { $null = New-VLiteS8CampaignRows $Go[''landed''] } catch {', 'try { if ($false) { $null = New-VLiteS8CampaignRows $Go[''landed''] } } catch {')
    landedRead = @('$landed = $go[''landed'']', '$landed = [string[]]@(''S5 slice E'')')
    landedUnroll = @('$landed = $go[''landed'']', '$landed = & { $go[''landed''] }')
    landedStraight = @('$landed = $go[''landed'']', '$landed = [string[]]$go[''landed''].Clone()')
    recordLanded = @('$Record.landed = $landed', '$Record.landed = [string[]]$landed.Clone()')
    compositionLanded = @('ProducerPolicy = $producerPolicy; Landed = $landed; NotBeforeUtc = $notBefore', 'ProducerPolicy = $producerPolicy; Landed = @($landed); NotBeforeUtc = $notBefore')
    # R6.
    captureShape = @('if ($capture -isnot [Collections.IDictionary]) { throw ''s8_run_refused: ci evidence: capture'' }', '$null = 0')
    ciCheck = @('$null = & $seam[''CiCheck''] $capture $acceptorPolicy $candidate', '$null = 0')
    ciPolicy = @('$null = & $seam[''CiCheck''] $capture $acceptorPolicy $candidate', '$null = & $seam[''CiCheck''] $capture $producerPolicy $candidate')
    captureCandidate = @('$capture = & $seam[''Capture''] $folder $Inputs[''ciEvidence''] $candidate', '$capture = & $seam[''Capture''] $folder $Inputs[''ciEvidence''] $Inputs[''runId'']')
    # R7 and R8.
    sendersMode = @('$built = @(& $seam[''Senders''] ''Run'' $candidate)', '$built = @(& $seam[''Senders''] ''Rehearsal'' $candidate)')
    sendersShape = @('$built[0][''Evidence''] -isnot [scriptblock]) { throw ''s8_run_refused: senders'' }', '$false) { throw ''s8_run_refused: senders'' }')
    evidenceLogMode = @('$logged = @(& $seam[''EvidenceLogSender''] ''Run'' $candidate)', '$logged = @(& $seam[''EvidenceLogSender''] ''Rehearsal'' $candidate)')
    evidenceLogShape = @('if ($logged.Count -ne 1 -or $logged[0] -isnot [scriptblock]) { throw ''s8_run_refused: senders'' }', '$null = 0')
    evidenceLogSwitch = @('New-VLiteS8EvidenceSender -Log -GoMode $GoMode -CandidateSha $CandidateSha', 'New-VLiteS8EvidenceSender -GoMode $GoMode -CandidateSha $CandidateSha')
    probeMode = @('$actorProbe = { & $liveProbe ''Run'' $candidate }.GetNewClosure()', '$actorProbe = { & $liveProbe ''Rehearsal'' $candidate }.GetNewClosure()')
    probeCheck = @('if ($liveProbe -isnot [scriptblock]) { throw ''s8_run_refused: probe'' }', '$null = 0')
    notBeforeUtc = @('if ($notBefore -isnot [DateTime] -or [int]$notBefore.Kind -ne [int][DateTimeKind]::Utc) { throw ''s8_run_refused: clock'' }', 'if ($notBefore -isnot [DateTime]) { throw ''s8_run_refused: clock'' }')
    notBeforeRead = @('$notBefore = & $seam[''Clock'']', '$notBefore = $start')
    # R7, batch 74 B2 (the review of 20c4020c): one floor, in the composition's range, passed on.
    activeRange = @('if ([long]$activeSeconds -lt 1 -or [long]$activeSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax) { throw ''s8_run_refused: limits.activeSeconds'' }', 'if ($false) { throw ''s8_run_refused: limits.activeSeconds'' }')
    activeLow = @('if ([long]$activeSeconds -lt 1 -or [long]$activeSeconds -gt', 'if ([long]$activeSeconds -gt')
    activeHigh = @(' -or [long]$activeSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax) {', ') {')
    activeEdge = @('[long]$activeSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax) {', '[long]$activeSeconds -ge [long]$script:VLiteS8RunCompositionActiveMax) {')
    activePassed = @('ActiveSeconds = $activeSeconds; Gate = $gate', 'ActiveSeconds = $Inputs[''limits''][''activeSeconds'']; Gate = $gate')
    # R9 and R10.
    attestPhaseTwo = @('StepGate = $gate; AttestExclusiveResourceGroup = $true; Result = $result; RetentionCache = $refsCache }', 'StepGate = $gate; AttestExclusiveResourceGroup = $false; Result = $result; RetentionCache = $refsCache }')
    phaseTwoGate = @('StepGate = $gate; AttestExclusiveResourceGroup = $true; Result = $result; RetentionCache = $refsCache }', 'StepGate = { param($Step) }; AttestExclusiveResourceGroup = $true; Result = $result; RetentionCache = $refsCache }')
    stopApproval = @('kind = (Get-VLiteS8RehearsalStopKind $message $true)', 'kind = (Get-VLiteS8RehearsalStopKind $message $false)')
    plannedKind = @('if ($persisted -and [string]::Equals([string]$stop.kind, ''foundation'', [StringComparison]::Ordinal)) {', 'if ($persisted) {')
    persistedFirst = @('$persisted = $false', '$persisted = $true')
    noReturn = @('$message = $script:VLiteS8RunNoReturn', '$message = $script:VLiteS8AfterFoundation')
    resultWrite = @('$Record.phase2ResultSha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunResultName $result', '$Record.phase2ResultSha256 = (''0'' * 64)')
    # R11 and R12.
    onlyPlanned = @('if ($stop.planned) {', 'if ($true) {')
    campaignStopped = @('if ($failed.StartsWith(''s8_campaign_stopped: '', [StringComparison]::Ordinal)) { $outcome.campaign = ''stopped'' }', '$null = 0')
    stoppedCulture = @('if ($failed.StartsWith(''s8_campaign_stopped: '', [StringComparison]::Ordinal)) {', 'if ($failed.StartsWith(''s8_campaign_stopped: '')) {')
    doneStatus = @('$outcome.status = ''S8_RUN_DONE''', '$null = 0')
    rowsRead = @('$outcome.rows = Get-VLiteS8RunModeRows $campaignRecord', '$outcome.rows = $null')
    campaignWrite = @('$Record.campaign.sha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunCampaignName $campaignRecord', '$Record.campaign.sha256 = $null')
    campaignMessage = @('$Record.campaign.message = $failed', '$null = 0')
    compositionRecord = @('Record = $campaignRecord; RetentionCache = $refsCache }', 'Record = [ordered]@{}; RetentionCache = $refsCache }')
    # Batch 80 (ruling 1): one refs cache for the whole Run, phase 2's retention and the composition's alike.
    runCacheShared = @('Record = $campaignRecord; RetentionCache = $refsCache }', 'Record = $campaignRecord; RetentionCache = (New-VLiteS8C4RefsCache) }')
    runCachePhaseTwo = @('Result = $result; RetentionCache = $refsCache }', 'Result = $result }')
    # Batch 81 (run D's finding): the composition reads phase 1's receipt.json, W7, from the run folder.
    compositionInputRoot = @('@{ Inputs = $Inputs; InputRoot = $InputRoot; Phase2 = $result;', '@{ Inputs = $Inputs; Phase2 = $result;')
    compositionOtherRoot = @('@{ Inputs = $Inputs; InputRoot = $InputRoot; Phase2 = $result;', '@{ Inputs = $Inputs; InputRoot = (Split-Path -Parent $InputRoot); Phase2 = $result;')
    # R13 and R14.
    phaseOneOnly = @('if (-not [IO.File]::Exists($LedgerPath) -or $result[''plan''] -isnot [Collections.IDictionary]) {', 'if ($result[''plan''] -isnot [Collections.IDictionary]) {')
    exportRequired = @('if (& $seam[''ExportRequired''] $result[''plan''] $ledger $folder) {', 'if ($true) {')
    executionsEnded = @('$ended = Test-VLiteS8RehearsalExecutionsEnded $ledger', '$ended = $true; if ($false) { $null = Test-VLiteS8RehearsalExecutionsEnded $ledger }')
    counted = @('$counter.calls++; & $inner $Request', '& $inner $Request')
    cleanupDone = @('$outcome.cleanup = ''done''', '$null = 0')
    overrun = @('$Record.cleanupOverrun = [long]$seconds -gt [long]$cleanupSeconds', '$Record.cleanupOverrun = [long]$seconds -ge [long]$cleanupSeconds')
    runWrite = @('try { $outcome.run = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunRecordName $Record }', 'try { $outcome.run = $null }')
    azureCalls = @('$outcome.azureCalls = [int]$counter.calls', '$null = 0')
    unexpected = @('$Record.unexpected = [string]$_.Exception.Message', '$null = 0')
    neverThrow = @('$Record.unexpected = [string]$_.Exception.Message', 'throw')
    # The exit code (Q9) and the rows.
    exitCleanup = @('$expected = [ordered]@{ status = ''S8_RUN_DONE''; stop = ''planned''; campaign = ''done''; cleanup = ''done'' }', '$expected = [ordered]@{ status = ''S8_RUN_DONE''; stop = ''planned''; campaign = ''done'' }')
    exitExact = @('-not [string]::Equals([string]$Result[$name], [string]$expected[$name], [StringComparison]::Ordinal)) { return 1 }', '[string]$Result[$name] -cne [string]$expected[$name]) { return 1 }')
    exitFiles = @('foreach ($name in @(''phase2Result'', ''campaignRecord'', ''run'')) {', 'foreach ($name in @(''phase2Result'', ''campaignRecord'')) {')
    exitHash = @('if ($Result[$name] -isnot [string] -or $Result[$name] -cnotmatch ''\A[0-9a-f]{64}\z'') { return 1 }', 'if ($Result[$name] -isnot [string]) { return 1 }')
    exitRows = @('if ($rows -isnot [Collections.IDictionary] -or $rows.Count -eq 0) { return 1 }', 'if ($rows -isnot [Collections.IDictionary]) { return 1 }')
    exitKnown = @('if ($key -isnot [string] -or [Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, [string]$key) -lt 0) { return 1 }', '$null = 0')
    exitCount = @('if ($count -isnot [int] -or [int]$count -lt 1) { return 1 }', '$null = 0')
    exitFail = @('if ($failed -gt 0) { return 2 }', '$null = 0')
    rowsNone = @('$status = ''(none)''', '$status = ''NOT EXECUTED''')
    rowsOrder = @('foreach ($status in @($script:VLiteS8CampaignStatuses) + @($order)) {', 'foreach ($status in @($order)) {')
    rowsCase = @('$seen = [Collections.Generic.Dictionary[string, int]]::new([StringComparer]::Ordinal)', '$seen = [Collections.Generic.Dictionary[string, int]]::new([StringComparer]::OrdinalIgnoreCase)')
    # CR-R429-1 (batch 74): the transport's record in run.json.
    transportRecordRead = @('try { $Record.transportRecord = ConvertTo-VLiteS8RunTransportRecord @(& $inner @{ action = ''TransportRecord'' }) }', 'try { $Record.transportRecord = @() }')
    transportRecordError = @('catch { $Record.transportRecord = $null; $Record.transportRecordError = [string]$_.Exception.Message }', 'catch { }')
    transportRecordEntry = @('if ($entry -isnot [Collections.IDictionary]) { throw ''s8_run_refused: transport record: entry'' }', '$null = 0')
    transportRecordField = @('if ($key -isnot [string] -or ($null -ne $value -and $value -isnot [string] -and $value -isnot [int] -and $value -isnot [long])) {', 'if ($false) {')
}
if ($Mutants) {
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ([string]::Equals($name, 'control', [StringComparison]::Ordinal)) {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -cmatch 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else {
            # Only a suite assertion or a module's refusal decides; anything else is the suite's own scaffolding.
            $deciding = @($output | Where-Object { $_.StartsWith('DECIDING ', [StringComparison]::Ordinal) })
            $line = ''
            if ($deciding.Count -eq 1) { $line = $deciding[0].Substring(9) }
            if (-not ($line.StartsWith('assertion :: ', [StringComparison]::Ordinal) -or $line.StartsWith('refusal (', [StringComparison]::Ordinal))) {
                $failures.Add("$name was not killed by an assertion or a module's refusal: $(@($deciding) + @($output | Select-Object -Last 1))")
                Write-Output "$name SCAFFOLD"
            } else {
                $cut = $line.IndexOf(" (got '", [StringComparison]::Ordinal)
                if ($cut -gt 0) { $line = $line.Substring(0, $cut) }
                if ($line.Length -gt 240) { $line = $line.Substring(0, 240) + '...' }
                Write-Output "$name KILLED by $line"
            }
        }
    }
    if ($failures.Count -gt 0) { throw ("s8-run-mode mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-run-mode mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
$moduleSource = [IO.File]::ReadAllText($ModulePath)
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $pair = @([string]$mutantTable[$Mutation][0], [string]$mutantTable[$Mutation][1])
    $at = $moduleSource.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $moduleSource.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $moduleSource = $moduleSource.Replace($pair[0], $pair[1])
    . ([scriptblock]::Create($moduleSource.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))))
} else { . $ModulePath }

$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Refusal([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Sorted([string[]]$Names) { $copy = [string[]]@($Names); [Array]::Sort($copy, [StringComparer]::Ordinal); return ($copy -join ',') }
$utf8 = [Text.UTF8Encoding]::new($false, $true)
$temp = [IO.Path]::GetTempPath().TrimEnd([char[]]@('\', '/'))
# A short scratch name: R2 refuses a run folder too long for the export, so every run folder here stays well under it.
$scratch = Join-Path $temp ('vlite-s8-rm-' + [Guid]::NewGuid().ToString('N').Substring(0, 12))
$null = [IO.Directory]::CreateDirectory($scratch)
try {
    $privateRoot = New-VLiteS8EvidenceRoot -Parent $scratch -Name 'runs'
    $script:RunCounter = 0
    $afterFoundation = $script:VLiteS8AfterFoundation
    $windowStart = [DateTime]::new(2026, 12, 7, 10, 0, 0, [DateTimeKind]::Utc)
    $ledgerName = 'phase2-ledger.ndjson'
    $candidateSha = 'c' * 40
    $capacitySha = 'a' * 64
    $w1a = $utf8.GetBytes('{"schema":"vlite.s8-producer-policy/1"}')
    $w1b = $utf8.GetBytes('{"schema":"vlite.s8-acceptor-policy/1","status":"approved"}')
    $signed = 'https://pipelines.example/logs/4242?sig=SIGNED-SECRET'

    function New-Run {
        # A fresh run folder named by a fresh run ID, its baseline, a ledger path in it that doesn't exist yet, and s8-inputs
        # version 9's shape: the approval and ciEvidence Run requires.
        $script:RunCounter++
        $runId = '0123456789' + $script:RunCounter.ToString('x2', [Globalization.CultureInfo]::InvariantCulture)
        $folder = New-VLiteS8EvidenceDirectory -Root $privateRoot -RunId $runId
        $baselinePath = Join-Path $scratch "baseline-$runId.json"
        $bytes = $utf8.GetBytes('{"capturedAtUtc":"2026-12-07T10:00:00.0000000+00:00","inventory":{},"planSha256":"' + ('b' * 64) +
            '","runId":"' + $runId + '","schema":"vlite.s8-baseline/1"}' + "`n")
        [IO.File]::WriteAllBytes($baselinePath, $bytes)
        $plan = @{ runId = $runId; planSha256 = ('b' * 64); baseline = @{ sha256 = (Get-VLiteS8Sha256 $bytes) } }
        $inputs = [ordered]@{ schema = 's8-inputs'; version = 9; runId = $runId; candidateSha = $candidateSha
            limits = [ordered]@{ activeSeconds = 28800; cleanupSeconds = 7200 }
            configurations = [ordered]@{ capacity = [ordered]@{ path = 'capacity.json'; sha256 = $capacitySha } }
            producerPolicyApproval = [ordered]@{ path = $script:VLiteS8ProducerPolicyPath; sha256 = ('d' * 64); commit = ('e' * 40) }
            ciEvidence = [ordered]@{ repository = 'mahpate/Vlite'; runId = [long]4242; attempt = [long]1
                capture = [ordered]@{ path = 'ci-capture.json'; sha256 = ('f' * 64) } } }
        return @{ RunId = $runId; Folder = $folder; Baseline = $baselinePath; Ledger = (Join-Path $folder $ledgerName); Plan = $plan; Inputs = $inputs }
    }

    function New-State($Run, [hashtable]$Options) {
        $capture = [ordered]@{ repository = 'mahpate/Vlite'; runId = [long]4242; attempt = [long]1; headSha = $candidateSha
            capturedUnixMs = [long]1765101600000; sha256 = ('9' * 64)
            exchanges = @([ordered]@{ url = $signed; step = 's7'; location = [string[]]@($signed); body = [byte[]](1, 2, 3) }) }
        $state = @{ Log = [Collections.Generic.List[string]]::new(); Now = $windowStart.AddSeconds(3600); ClockKind = 'Utc'; Plan = $Run.Plan
            Validation = @{ Valid = $true; Reasons = @() }; W1a = $w1a; W1b = $w1b; PolicyThrow = $null; ListingThrow = $null
            Go = [ordered]@{ go = $candidateSha; reviewed = ('1' * 40); modes = [string[]]@('Image', 'Rehearsal', 'Run'); landed = [string[]]@('S5 slice E') }
            GoThrow = $null; Capture = $capture; CaptureThrow = $null; CiThrow = $null
            Senders = @{ Log = { 'log' }; Evidence = { 'evidence' } }; EvidenceLog = { 'evidence-log' }
            PhaseSteps = @('start', 'checkpoint', 'foundation'); WriteLedger = $true; PhaseArmCalls = 2; AdvanceAfterPhase = 0; Return = $false
            StopMessage = $afterFoundation; Foundation = [ordered]@{ result = 'CANDIDATE' }; ExtraResult = @{}; CallProbe = $false
            CompositionGates = @('producers', 'successor', 'campaign', 'd9-attempt'); CompositionArmCalls = 3; CompositionThrow = $null
            Rows = @('PASS', 'PASS', 'NOT EXECUTED'); NoCampaign = $false
            Ledger = @([ordered]@{ executionStatus = 'Succeeded' }, [ordered]@{ executionStatus = $null }); ReadLedgerThrow = $null
            ExportRequired = $true; CleanupThrow = $null; CleanupAdvance = 60; ClockFailsAfterCleanup = $false; Args = @{} }
        foreach ($key in $Options.Keys) { $state[$key] = $Options[$key] }
        return $state
    }

    function New-Seams($State) {
        $s = $State
        $foundationStop = $afterFoundation
        return @{
            Validate = { param($Inputs, $InputRoot, $LocalState) $s.Log.Add('validate'); $s.Validation }.GetNewClosure()
            ProducerPolicy = {
                param($Approval)
                $s.Log.Add('producer-policy'); $s.Args.Approval = $Approval
                if ($null -ne $s.PolicyThrow) { throw $s.PolicyThrow }
                return ,$s.W1a
            }.GetNewClosure()
            Listing = {
                param([string]$CandidateSha, [string]$CapacitySha256)
                $s.Log.Add('listing'); $s.Args.Listing = "$CandidateSha $CapacitySha256"
                if ($null -ne $s.ListingThrow) { throw $s.ListingThrow }
                return ,$s.W1b
            }.GetNewClosure()
            Go = {
                param([string]$Head, $Now)
                $s.Log.Add('go'); $s.Args.Go = @{ Head = $Head; Now = $Now }
                if ($null -ne $s.GoThrow) { throw $s.GoThrow }
                return $s.Go
            }.GetNewClosure()
            Capture = {
                param([string]$InputRoot, $CiEvidence, [string]$CandidateSha)
                $s.Log.Add('capture'); $s.Args.Capture = @{ InputRoot = $InputRoot; CiEvidence = $CiEvidence; CandidateSha = $CandidateSha }
                if ($null -ne $s.CaptureThrow) { throw $s.CaptureThrow }
                return $s.Capture
            }.GetNewClosure()
            CiCheck = {
                param($Capture, [byte[]]$Policy, [string]$CandidateSha)
                $s.Log.Add('ci-check'); $s.Args.CiCheck = @{ Capture = $Capture; Policy = $Policy; CandidateSha = $CandidateSha }
                if ($null -ne $s.CiThrow) { throw $s.CiThrow }
            }.GetNewClosure()
            Plan = { param($Inputs, $InputRoot) $s.Log.Add('plan'); $s.Plan }.GetNewClosure()
            Clock = {
                if ($s.ClockFailsAfterCleanup -and $s.Log.Contains('cleanup')) { throw 'fixture: the clock failed' }
                [DateTime]::SpecifyKind($s.Now, [DateTimeKind]$s.ClockKind)
            }.GetNewClosure()
            Sleep = { param($Seconds) $s.Log.Add("sleep $Seconds") }.GetNewClosure()
            Senders = { param([string]$GoMode, [string]$CandidateSha) $s.Log.Add('senders'); $s.Args.Senders = "$GoMode $CandidateSha"; $s.Senders }.GetNewClosure()
            EvidenceLogSender = {
                param([string]$GoMode, [string]$CandidateSha)
                $s.Log.Add('evidence-log-sender'); $s.Args.EvidenceLog = "$GoMode $CandidateSha"; $s.EvidenceLog
            }.GetNewClosure()
            PhaseTwo = {
                param([hashtable]$Arguments)
                $s.Log.Add('phase2')
                $s.Args.PhaseTwo = $Arguments
                $Arguments.Result.plan = $s.Plan
                foreach ($key in $s.ExtraResult.Keys) { $Arguments.Result[$key] = $s.ExtraResult[$key] }
                if ($s.WriteLedger) { [IO.File]::WriteAllText($Arguments.LedgerPath, "{}`n") }
                if ($s.CallProbe) { $null = & $Arguments.ActorProbe }
                for ($i = 0; $i -lt $s.PhaseArmCalls; $i++) { $null = & $Arguments.Transport @{ action = 'GetExact' } }
                foreach ($step in $s.PhaseSteps) { & $Arguments.StepGate $step }
                $s.Now = $s.Now.AddSeconds($s.AdvanceAfterPhase)
                if ($s.Return) { return }
                if ([string]::Equals([string]$s.StopMessage, $foundationStop, [StringComparison]::Ordinal) -and $null -ne $s.Foundation) {
                    $Arguments.Result.foundation = $s.Foundation
                }
                throw $s.StopMessage
            }.GetNewClosure()
            Composition = {
                param([hashtable]$Arguments)
                $s.Log.Add('composition')
                $s.Args.Composition = $Arguments
                $record = $Arguments.Record
                $record['composition'] = [ordered]@{ reached = [Collections.Generic.List[string]]::new(); stop = $null }
                foreach ($name in $s.CompositionGates) { $null = & $Arguments.Gate $name; $record['composition'].reached.Add($name) }
                for ($i = 0; $i -lt $s.CompositionArmCalls; $i++) { $null = & $Arguments.Transport @{ action = 'GetExact' } }
                if (-not $s.NoCampaign) {
                    $rows = @(foreach ($status in $s.Rows) { [ordered]@{ id = "row-$status"; status = $status; reason = ''; evidence = @() } })
                    $record['campaign'] = [ordered]@{ schema = 'vlite.s8-campaign/1'; rows = $rows; stop = $null }
                }
                if ($null -ne $s.CompositionThrow) { $record['composition'].stop = $s.CompositionThrow; throw $s.CompositionThrow }
                return $record
            }.GetNewClosure()
            ReadLedger = {
                param([string]$Path, $Plan)
                $s.Log.Add('ledger')
                if ($null -ne $s.ReadLedgerThrow) { throw $s.ReadLedgerThrow }
                return ,@($s.Ledger)
            }.GetNewClosure()
            ExportRequired = {
                param($Plan, $Ledger, [string]$EvidenceDirectory)
                $s.Log.Add('required'); $s.Args.ExportRequired = @{ Plan = $Plan; EvidenceDirectory = $EvidenceDirectory }
                $s.ExportRequired
            }.GetNewClosure()
            Exporter = {
                param($Target, [string]$OutputRoot)
                $s.Log.Add('export'); $s.Args.Exporter = @{ Target = $Target; OutputRoot = $OutputRoot }
                $directory = Join-Path $OutputRoot 's8-evidence-export'
                $null = [IO.Directory]::CreateDirectory($directory)
                $manifest = Join-Path $directory 'manifest.json'
                [IO.File]::WriteAllText($manifest, '{"schema":"vlite.s8-evidence-export/1"}')
                return [ordered]@{ manifestPath = $manifest; manifestSha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($manifest))); blobs = 2; bytes = 10 }
            }.GetNewClosure()
            Cleanup = {
                param($Plan, [string]$LedgerPath, [string]$BaselinePath, $Transport, $Export, [string]$EvidenceDirectory, [bool]$ProcessesStopped,
                    [bool]$HandlesClosed)
                $s.Log.Add('cleanup')
                $s.Args.Cleanup = @{ Plan = $Plan; LedgerPath = $LedgerPath; BaselinePath = $BaselinePath; Export = $Export
                    EvidenceDirectory = $EvidenceDirectory; ProcessesStopped = $ProcessesStopped; HandlesClosed = $HandlesClosed }
                $null = & $Transport @{ action = 'DeleteExact' }
                $s.Now = $s.Now.AddSeconds($s.CleanupAdvance)
                if ($null -ne $s.CleanupThrow) { throw $s.CleanupThrow }
                return [ordered]@{ removed = @('job', 'app'); elapsedSeconds = 3 }
            }.GetNewClosure()
        }
    }

    function Invoke-Case([hashtable]$Options = @{}, [scriptblock]$Prepare = $null, [switch]$NoAttest, $Transport = { param($Request) $null },
        [switch]$NullRecord, [string[]]$Default = @(), [string]$Candidate = '') {
        # Default names seams left to Run's own (Get-VLiteS8RunModeSeams); Candidate replaces the inputs' candidateSha.
        $run = New-Run
        if ($Candidate.Length -gt 0) { $run.Inputs['candidateSha'] = $Candidate }
        $state = New-State $run $Options
        if ($null -ne $Prepare) { & $Prepare $run $state }
        $record = [ordered]@{}
        if ($NullRecord) { $record = $null }
        $seams = New-Seams $state
        foreach ($name in $Default) { $seams.Remove($name) }
        $failure = ''
        $outcome = $null
        try {
            $outcome = Invoke-VLiteS8RunMode -Inputs $run.Inputs -InputRoot $run.Folder -LocalState @{} -Transport $Transport `
                -LedgerPath $run.Ledger -BaselinePath $run.Baseline -AttestExclusiveResourceGroup:(-not $NoAttest) -Seams $seams -Record $record
        } catch { $failure = $_.Exception.Message }
        return @{ Run = $run; State = $state; Outcome = $outcome; Record = $record; Failure = $failure; Seams = $seams }
    }
    function Get-Names([string]$Folder) {
        $names = [string[]]@([IO.Directory]::GetFileSystemEntries($Folder) | ForEach-Object { [IO.Path]::GetFileName($_) })
        [Array]::Sort($names, [StringComparer]::Ordinal)
        return ($names -join ',')
    }
    function Read-Json([string]$Path) { return (ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($Path))) }
    function Show-Rows($Rows) {
        if ($null -eq $Rows) { return '<none>' }
        return (@(foreach ($key in @($Rows.Keys)) { "$key=$($Rows[$key])" }) -join ',')
    }
    function Expect-Refused($Case, [string]$Reason, [string]$Label, [string]$Logged) {
        Same $Case.Outcome.status 'S8_REFUSED' "${Label}: refused"
        Same (@($Case.Outcome.reasons) -join '|') $Reason "${Label}: its reason"
        Same $Case.Outcome.azureCalls 0 "${Label}: no Azure call"
        Same $Case.Failure '' "${Label}: returned, never thrown"
        Same ($Case.State.Log -join ',') $Logged "${Label}: how far it got"
        Same (Get-VLiteS8RunModeExitCode $Case.Outcome) 1 "${Label}: exits 1"
    }

    # --- 1. R0: the attestation first, and the transport ------------------------------------------------------------
    $case = Invoke-Case -NoAttest
    Same $case.Outcome.status 'S8_REFUSED' 'R0: without the attestation, Run refuses'
    Expect-Refused $case $script:VLiteS8RunAttestRefusal 'R0 attestation' ''
    Same ([string]$case.Outcome.exclusiveResourceGroup) 'False' 'R0: the result says the group is not attested'
    Same (Get-Names $case.Run.Folder) '' 'R0: a refusal writes nothing'
    $case = Invoke-Case -Transport $null
    Expect-Refused $case 's8_run_refused: transport' 'R0 transport' ''

    # --- 2. The seams: exact names only ------------------------------------------------------------------------------
    Same (@((Get-VLiteS8RunModeSeams @{}).Keys) -join ',') 'Validate,ProducerPolicy,Listing,Go,Capture,CiCheck,Plan,Clock,Sleep,Senders,EvidenceLogSender,PhaseTwo,Composition,ReadLedger,ExportRequired,Exporter,Cleanup' 'the seams'
    foreach ($bad in @('Bogus', 'validate', ('Validate' + [char]0x00AD), ('Validate' + [char]0x200B))) {
        Same (Get-Refusal { Get-VLiteS8RunModeSeams @{ $bad = { } } }) "s8_run_refused: seam $bad" "an unknown seam refuses: $bad"
    }
    Same (Get-Refusal { Get-VLiteS8RunModeSeams @{ Clock = 'now' } }) 's8_run_refused: seam Clock' 'a seam must be a script block'
    Assert ([object]::ReferenceEquals((Get-VLiteS8RunModeSeams @{}).Senders, $script:VLiteS8PhaseTwoSenders)) 'the Senders seam is phase 2''s own'
    $savedSenders = $script:VLiteS8PhaseTwoSenders
    $script:VLiteS8PhaseTwoSenders = $null
    try { Same (Get-Refusal { Get-VLiteS8RunModeSeams @{} }) 's8_run_refused: seam Senders' 'without phase 2''s senders the seam refuses' }
    finally { $script:VLiteS8PhaseTwoSenders = $savedSenders }
    $case = Invoke-Case -Prepare { param($run, $state) $state.Log.Add('prepared') } -Options @{}
    Same $case.Outcome.status 'S8_RUN_DONE' 'the whole run with every seam replaced ends done'

    # --- 3. The default seams call the live functions with Run's arguments --------------------------------------------
    $defaults = Get-VLiteS8RunModeSeams @{}
    $script:seen = [Collections.Generic.List[string]]::new()
    & {
        function Test-VLiteS8Inputs { param($Inputs, $InputRoot, $LocalState, $CapacityRows) $script:seen.Add("inputs $($Inputs.x) $InputRoot $($LocalState.y)"); @{ Valid = $true } }
        function Read-VLiteS8ProducerPolicy { param($Approval) $script:seen.Add("policy $($Approval.z)"); return ,[byte[]](7) }
        function Assert-VLiteS8CapacityListed { param($CandidateSha, $CapacitySha256, $Repository) $script:seen.Add("listed $CandidateSha $CapacitySha256 $Repository") }
        function Read-VLiteS8RunAcceptorPolicy { param($CandidateSha, $Repository) $script:seen.Add("w1b $CandidateSha $Repository"); return ,[byte[]](8) }
        function Test-VLiteS8Go { param($Repository, $Head, $Mode, $Now) $script:seen.Add("go $Repository $Head $Mode $($Now.Ticks)"); 'go' }
        function Read-VLiteS8GitHubCapture { param($InputRoot, $Record, $CiEvidence, $CandidateSha) $script:seen.Add("capture $InputRoot $($CiEvidence.r) $CandidateSha $($null -eq $Record)") }
        function Test-VLiteS8RunCiEvidence { param($Capture, $Policy, $CandidateSha, $Resolver) $script:seen.Add("ci $($Capture.c) $($Policy[0]) $CandidateSha $($null -eq $Resolver)") }
        function New-VLiteS8Plan { param($Inputs, $InputRoot) $script:seen.Add("plan $($Inputs.x) $InputRoot") }
        function New-VLiteS8EvidenceSender { param([switch]$Log, $GoMode, $CandidateSha) $script:seen.Add("evidence-log $Log $GoMode $CandidateSha") }
        function Invoke-VLiteS8PhaseTwo { param($Inputs, $StepGate) $script:seen.Add("phase2 $($Inputs.x) $StepGate") }
        function Invoke-VLiteS8RunComposition { param($Inputs, $Gate) $script:seen.Add("composition $($Inputs.x) $Gate") }
        function Read-VLiteS8Ledger { param($Path, $Plan) $script:seen.Add("ledger $Path $($Plan.p)") }
        function Test-VLiteS8EvidenceExportRequired { param($Plan, $Ledger, $EvidenceDirectory) $script:seen.Add("required $($Plan.p) $Ledger $EvidenceDirectory") }
        function Export-VLiteS8Evidence { param($Target, $OutputRoot) $script:seen.Add("exporter $($Target.t) $OutputRoot") }
        function Invoke-VLiteS8Cleanup {
            param($Plan, $LedgerPath, $BaselinePath, $Transport, $Export, $EvidenceDirectory, [switch]$ProcessesStopped, [switch]$HandlesClosed, $ReceiptPath, $AttestAbsent)
            $script:seen.Add("cleanup $($Plan.p) $LedgerPath $BaselinePath $(& $Transport) $($Export.e) $EvidenceDirectory $ProcessesStopped $HandlesClosed $($null -eq $ReceiptPath) $($null -eq $AttestAbsent)")
        }
        function Start-Sleep { param($Seconds) $script:seen.Add("sleep $Seconds") }
        $null = & $defaults.Validate @{ x = 'i' } 'root' @{ y = 'l' }
        $null = & $defaults.ProducerPolicy @{ z = 'a' }
        $null = & $defaults.Listing $candidateSha $capacitySha
        $null = & $defaults.Go $candidateSha $windowStart
        $null = & $defaults.Capture 'root' @{ r = 'ci' } $candidateSha
        $null = & $defaults.CiCheck @{ c = 'cap' } ([byte[]](9)) $candidateSha
        $null = & $defaults.Plan @{ x = 'i' } 'root'
        $null = & $defaults.EvidenceLogSender 'Run' $candidateSha
        $null = & $defaults.PhaseTwo @{ Inputs = @{ x = 'i' }; StepGate = 'gate' }
        $null = & $defaults.Composition @{ Inputs = @{ x = 'i' }; Gate = 'gate' }
        $null = & $defaults.ReadLedger 'ledger-path' @{ p = 'plan' }
        $null = & $defaults.ExportRequired @{ p = 'plan' } 'ledger' 'folder'
        $null = & $defaults.Exporter @{ t = 'target' } 'out'
        $null = & $defaults.Cleanup @{ p = 'plan' } 'ledger-path' 'baseline-path' { 'transport' } @{ e = 'export' } 'folder' $true $false
        $null = & $defaults.Sleep 15
    }
    $repo = [string]$script:VLiteS8Repo
    $expectedSeen = @("inputs i root l", "policy a", "listed $candidateSha $capacitySha $repo", "w1b $candidateSha $repo",
        "go $repo $candidateSha Run $($windowStart.Ticks)", "capture root ci $candidateSha True", "ci cap 9 $candidateSha True", "plan i root",
        "evidence-log True Run $candidateSha", "phase2 i gate", "composition i gate", "ledger ledger-path plan", "required plan ledger folder",
        "exporter target out", "cleanup plan ledger-path baseline-path transport export folder True False True True", "sleep 15")
    for ($index = 0; $index -lt $expectedSeen.Count; $index++) {
        Same $script:seen[$index] $expectedSeen[$index] "default seam call $index"
    }
    Same $script:seen.Count $expectedSeen.Count 'each default seam makes exactly its calls'
    $now = & $defaults.Clock
    Assert ($now -is [DateTime] -and [int]$now.Kind -eq [int][DateTimeKind]::Utc) 'the default clock is UTC'

    # --- 4. R1: the wiring, its table this module's own --------------------------------------------------------------
    Same (Get-Refusal { Assert-VLiteS8RunModeWired @{} }) '' 'R1: this checkout is wired, the composition with it'
    $tokens = $null; $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseInput($moduleSource, [ref]$tokens, [ref]$errors)
    Same $errors.Count 0 'the module parses'
    $defined = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($node in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] }, $true)) { $null = $defined.Add($node.Name) }
    $found = [ordered]@{}
    $splatted = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($node in $ast.FindAll({ param($n) $n -is [Management.Automation.Language.CommandAst] }, $true)) {
        $name = $node.GetCommandName()
        if ($null -eq $name -or $name -cnotmatch '\A[A-Z][A-Za-z]+-VLiteS8') { continue }
        if (-not $found.Contains($name)) { $found[$name] = [Collections.Generic.List[string]]::new() }
        foreach ($element in $node.CommandElements) {
            if ($element -is [Management.Automation.Language.CommandParameterAst] -and -not $found[$name].Contains($element.ParameterName)) { $found[$name].Add($element.ParameterName) }
            if ($element -is [Management.Automation.Language.VariableExpressionAst] -and $element.Splatted) { $null = $splatted.Add($name) }
        }
    }
    $external = [string[]]@(@($found.Keys) | Where-Object { -not $defined.Contains($_) })
    $listed = [Collections.Generic.List[string]]::new()
    foreach ($seam in @($script:VLiteS8RunNeeds.Keys)) { foreach ($name in @($script:VLiteS8RunNeeds[$seam])) { $listed.Add([string]$name) } }
    Same (Sorted $listed.ToArray()) (Sorted $external) 'R1''s table lists exactly the functions this module calls from elsewhere'
    Same $listed.Count $external.Count 'R1''s table lists each function once'
    Same (Sorted ([string[]]@($script:VLiteS8RunNeeds.Keys))) (Sorted ([string[]](@($script:VLiteS8RunSeamNames | Where-Object { $_ -cnotin @('Clock', 'Sleep', 'Senders') }) + @('Run')))) 'R1''s table: each seam that calls a live function, and Run'
    Same (Sorted $splatted) 'Invoke-VLiteS8PhaseTwo,Invoke-VLiteS8RunComposition' 'only phase 2 and the composition take their arguments by splatting'
    $withParameters = [Collections.Generic.List[string]]::new()
    foreach ($name in $external) {
        if ($splatted.Contains($name)) { $withParameters.Add($name); continue }
        if ($found[$name].Count -gt 0) {
            $withParameters.Add($name)
            Same (Sorted ([string[]]@($script:VLiteS8RunParameters[$name]))) (Sorted $found[$name].ToArray()) "R1 lists exactly the parameters passed to $name by name"
        }
    }
    Same (Sorted ([string[]]@($script:VLiteS8RunParameters.Keys))) (Sorted $withParameters.ToArray()) 'R1''s parameter table: each function called with named or splatted arguments'
    foreach ($name in @($script:VLiteS8RunParameters.Keys)) {
        $real = (Get-Command -Name $name -CommandType Function).Parameters
        foreach ($parameter in @($script:VLiteS8RunParameters[$name])) { Assert $real.ContainsKey($parameter) "$name takes -$parameter" }
    }
    # A missing function or parameter refuses, all at once; a replaced seam needs nothing.
    $savedGo = ${function:Test-VLiteS8Go}
    $savedQuery = ${function:Get-VLiteS8D9QueryUrls}
    try {
        Remove-Item -LiteralPath Function:\Test-VLiteS8Go
        Same (Get-Refusal { Assert-VLiteS8RunModeWired @{} }) 's8_run_refused: not wired: Test-VLiteS8Go' 'R1: a missing function is named'
        Same (Get-Refusal { Assert-VLiteS8RunModeWired @{ Go = { } } }) '' 'R1: a replaced Go seam needs no Test-VLiteS8Go'
        Remove-Item -LiteralPath Function:\Get-VLiteS8D9QueryUrls
        Same (Get-Refusal { Assert-VLiteS8RunModeWired @{} }) 's8_run_refused: not wired: Test-VLiteS8Go, Get-VLiteS8D9QueryUrls' 'R1: the composition''s missing function joins Run''s'
        Same (Get-Refusal { Assert-VLiteS8RunModeWired @{ Go = { }; Composition = { } } }) '' 'R1: a replaced Composition seam takes no composition check'
        ${function:Get-VLiteS8D9QueryUrls} = $savedQuery
        function Test-VLiteS8Go { param($Repository, $Head, $Now) }
        Same (Get-Refusal { Assert-VLiteS8RunModeWired @{} }) 's8_run_refused: not wired: Test-VLiteS8Go -Mode' 'R1: a function without a parameter Run passes is named'
    } finally {
        ${function:Test-VLiteS8Go} = $savedGo
        ${function:Get-VLiteS8D9QueryUrls} = $savedQuery
    }
    $savedKind = ${function:Get-VLiteS8RehearsalStopKind}
    try {
        Remove-Item -LiteralPath Function:\Get-VLiteS8RehearsalStopKind
        $case = Invoke-Case
        Expect-Refused $case 's8_run_refused: not wired: Get-VLiteS8RehearsalStopKind' 'R1 at the run, every seam replaced' ''
    } finally { ${function:Get-VLiteS8RehearsalStopKind} = $savedKind }

    # --- 5. R2: the folder, the rerun and the ledger ------------------------------------------------------------------
    foreach ($item in @(
        @('ordinary folder', $script:VLiteS8RunFolderRefusal, { param($run, $state) $run.Folder = $scratch }),
        @('ordinary folder named by the run', $script:VLiteS8RunFolderRefusal, { param($run, $state) $run.Folder = [IO.Directory]::CreateDirectory((Join-Path $scratch $run.RunId)).FullName }),
        @('misnamed folder', $script:VLiteS8RunFolderRefusal, { param($run, $state) $run.Inputs.runId = 'ffffffffffff' }),
        @('inputs not a map', $script:VLiteS8RunFolderRefusal, { param($run, $state) $run.Inputs = 'not a map' }),
        @('private folder in a checkout', $script:VLiteS8RunFolderRefusal, { param($run, $state) $null = [IO.Directory]::CreateDirectory((Join-Path $run.Folder '.git')) }),
        @('rerun after a phase-2 result', $script:VLiteS8RunRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'phase2-result.json'), '{}') }),
        @('rerun after a campaign', $script:VLiteS8RunRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'campaign.json'), '{}') }),
        @('rerun after a run', $script:VLiteS8RunRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'run.json'), '{}') }),
        @('rerun after a rehearsal', $script:VLiteS8RunRerunRefusal, { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'rehearsal.json'), '{}') }),
        @('rerun over a run.json folder', $script:VLiteS8RunRerunRefusal, { param($run, $state) $null = [IO.Directory]::CreateDirectory((Join-Path $run.Folder 'run.json')) }),
        @('existing ledger', $script:VLiteS8RunLedgerRefusal, { param($run, $state) [IO.File]::WriteAllText($run.Ledger, "{}`n") }),
        @('empty ledger path', $script:VLiteS8RunLedgerRefusal, { param($run, $state) $run.Ledger = '' }),
        @('ledger outside the run folder', $script:VLiteS8RunLedgerFolderRefusal, { param($run, $state) $run.Ledger = Join-Path $scratch "ledger-$($run.RunId).ndjson" }),
        @('ledger in a folder inside the run folder', $script:VLiteS8RunLedgerFolderRefusal, { param($run, $state) $run.Ledger = Join-Path (Join-Path $run.Folder 'sub') $ledgerName })
    )) {
        $case = Invoke-Case -Prepare $item[2]
        Expect-Refused $case $item[1] "R2 $($item[0])" ''
    }
    $case = Invoke-Case -Prepare { param($run, $state) [IO.File]::WriteAllText((Join-Path $run.Folder 'run.json'), '{}') }
    Same (Get-Names $case.Run.Folder) 'run.json' 'R2: a refused rerun writes nothing of its own'
    # The coordinator's R2 addition: the export at R13 refuses a local path over 240 characters (s8-evidence-export.ps1),
    # after the campaign's hours, so R2 refuses first a run folder too long for it. The longest export path is the last
    # export folder's (export-99) revocation marker, \s8\control\v1\revoked\<64 hex>.json, 127 characters after the folder:
    # a folder of 113 characters fits exactly, and one of 114 doesn't.
    function New-SizedFolder([string]$RunId, [int]$Length) {
        # The run's private folder, exactly Length characters long: under an owner-only root whose name pads it.
        $pad = $Length - $scratch.Length - 2 - $RunId.Length
        Assert ($pad -ge 5 -and $pad -le 128) "fixture: the temp folder leaves room for a run folder of $Length characters"
        $root = New-VLiteS8EvidenceRoot -Parent $scratch -Name ('w{0}-' -f $Length).PadRight($pad, 'p')
        $folder = New-VLiteS8EvidenceDirectory -Root $root -RunId $RunId
        Same $folder.Length $Length "fixture: a run folder of $Length characters"
        return $folder
    }
    $exportFit = 240 - 127
    $case = Invoke-Case -Prepare { param($run, $state) $run.Folder = New-SizedFolder $run.RunId $exportFit; $run.Ledger = Join-Path $run.Folder $ledgerName }
    Same "$($case.Outcome.status) $(@($case.Outcome.reasons) -join '|')" "S8_RUN_DONE $afterFoundation" "R2: a run folder of $exportFit characters, whose longest export path is 240, is admitted"
    $case = Invoke-Case -Prepare { param($run, $state) $run.Folder = New-SizedFolder $run.RunId ($exportFit + 1); $run.Ledger = Join-Path $run.Folder $ledgerName }
    Expect-Refused $case ($script:VLiteS8RunExportPathRefusal -f 241) 'R2 a run folder one character too long for the export' ''
    Same (Get-Names $case.Run.Folder) '' 'R2: a run folder too long for the export holds nothing written'
    # The bound is the exporter's own. The names are every form the run's evidence container is written under, each at
    # its longest, and the export's classes take each as the run's; under the 113-character folder's last export folder
    # the real name check admits them all, its longest path the bound, and under the 114-character folder it refuses.
    $names = Get-VLiteS8RunEvidenceNames
    $expectedNames = [Collections.Generic.List[string]]::new()
    $expectedNames.Add('s8/objects/' + ('0' * 64))
    foreach ($pair in @(@('d9', 2), @('xfer', 3), @('work', 3), @('stage', 3), @('suffix', 3))) {
        for ($n = 0; $n -lt $pair[1]; $n++) { $expectedNames.Add("s8/requests/v1/$($pair[0])/$n.json") }
    }
    foreach ($name in @('s8/receipts/v1/image.json', 's8/control/v1/campaign-ended.json', ('s8/control/v1/revoked/' + ('0' * 64) + '.json'))) { $expectedNames.Add($name) }
    Assert ($names -is [string[]]) 'the export''s names are a list of text'
    Same (Sorted $names) (Sorted $expectedNames.ToArray()) 'the export''s names: an object, each request of the step table, the two fixed names and a revocation marker'
    Same (@($names | Where-Object { [string]::Equals((Get-VLiteS8EvidenceExportClass $_), 'other', [StringComparison]::Ordinal) }).Count) 0 'the export classes each name as the run''s'
    foreach ($length in @($exportFit, ($exportFit + 1))) {
        $folder = [IO.Path]::Combine(('Q:\' + ('f' * ($length - 16))), '0123456789ab')
        Same $folder.Length $length "fixture: a folder path of $length characters"
        $blobRoot = [IO.Path]::Combine([IO.Path]::Combine([IO.Path]::Combine($folder, 'export-99'), 's8-evidence-export'), 'blobs')
        $listing = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
        foreach ($name in $names) { $listing.Add($name, @{ path = $null }) }
        $refusal = Get-Refusal { Assert-VLiteS8EvidenceExportNames $listing $blobRoot }
        Same (Get-VLiteS8RunExportPathLength $folder) ($length + 127) "the longest export path under a folder of $length characters"
        if ($length -eq $exportFit) {
            Same $refusal '' "the exporter's name check admits every name under export-99 of a folder of $length characters"
            Same (@($listing.Values | ForEach-Object { ([string]$_.path).Length } | Measure-Object -Maximum).Maximum) 240 'and its longest path is the bound'
        } else { Same $refusal 's8_evidence_export_refused: name' "the exporter's name check refuses under export-99 of a folder of $length characters" }
    }
    Same "$($script:VLiteS8RehearsalExportLimit) $($script:VLiteS8RunExportPathMax)" '99 240' 'the last export folder and the export''s bound'
    foreach ($item in @(@('VLiteS8EvidencePrefix', $null), @('VLiteS8EvidenceReadyName', ''), @('VLiteS8EvidenceRevokedPattern', '\Acontrol/v2/revoked/[0-9a-f]{64}\.json\z'))) {
        $saved = Get-Variable -Scope Script -Name $item[0] -ValueOnly
        Set-Variable -Scope Script -Name $item[0] -Value $item[1]
        try { Same (Get-Refusal { Get-VLiteS8RunEvidenceNames }) 's8_run_refused: evidence names' "the export's names refuse with `$$($item[0]) as '$($item[1])'" }
        finally { Set-Variable -Scope Script -Name $item[0] -Value $saved }
    }

    # --- 6. R3: the inputs, the approval and ciEvidence by their exact names, and W1a's bytes ---------------------------
    function Rename-Member($Map, [string]$From, [string]$To) {
        $value = $Map[$From]
        $Map.Remove($From)
        $Map[$To] = $value
    }
    foreach ($item in @(
        @('invalid inputs', 'reason one; reason two', 'validate', { param($run, $state) $state.Validation = @{ Valid = $false; Reasons = @('reason one', 'reason two') } }),
        @('malformed validation', 's8_run_refused: validation', 'validate', { param($run, $state) $state.Validation = 'yes' }),
        @('validation without a verdict', 's8_run_refused: validation', 'validate', { param($run, $state) $state.Validation = @{ Valid = 'true' } }),
        @('no approval', $script:VLiteS8NoPolicyStart, 'validate', { param($run, $state) $run.Inputs.Remove('producerPolicyApproval') }),
        @('the approval with a soft hyphen', $script:VLiteS8NoPolicyStart, 'validate', { param($run, $state) Rename-Member $run.Inputs 'producerPolicyApproval' ('producerPolicy' + [char]0x00AD + 'Approval') }),
        @('no ciEvidence', $script:VLiteS8RunCiEvidenceRefusal, 'validate', { param($run, $state) $run.Inputs.Remove('ciEvidence') }),
        @('ciEvidence with a zero-width space', $script:VLiteS8RunCiEvidenceRefusal, 'validate', { param($run, $state) Rename-Member $run.Inputs 'ciEvidence' ('ciEvidence' + [char]0x200B) }),
        @('ciEvidence with a soft hyphen', $script:VLiteS8RunCiEvidenceRefusal, 'validate', { param($run, $state) Rename-Member $run.Inputs 'ciEvidence' ('ci' + [char]0x00AD + 'Evidence') }),
        @('CiEvidence', $script:VLiteS8RunCiEvidenceRefusal, 'validate', { param($run, $state) Rename-Member $run.Inputs 'ciEvidence' 'CiEvidence' }),
        @('W1a refused', 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit', 'validate,producer-policy',
            { param($run, $state) $state.PolicyThrow = 'producerPolicyApproval.sha256 is not the SHA-256 of the document at producerPolicyApproval.commit' }),
        @('W1a as text', 's8_run_refused: producer policy', 'validate,producer-policy', { param($run, $state) $state.W1a = '{"schema":"x"}' }),
        @('W1a empty', 's8_run_refused: producer policy', 'validate,producer-policy', { param($run, $state) $state.W1a = [byte[]]@() })
    )) {
        $case = Invoke-Case -Prepare $item[3]
        Expect-Refused $case $item[1] "R3 $($item[0])" $item[2]
    }
    $case = Invoke-Case
    Assert ([object]::ReferenceEquals($case.State.Args.Approval, $case.Run.Inputs['producerPolicyApproval'])) 'R3: W1a is read at the approval the inputs name'
    # S7a's v9 admission is merged here (7f0eb0f5): Run's own refusal without ciEvidence is that admission's exact text.
    Same $script:VLiteS8RunCiEvidenceRefusal $script:VLiteS8NoCiEvidence 'R3: no ciEvidence refuses with v9''s admission text (QDW $VLiteS8NoCiEvidence)'

    # --- 7. R4: W1b's listing at the candidate, then its bytes --------------------------------------------------------
    $draft = 's8_capacity_refused: listing: W1b at candidateSha is not approved'
    foreach ($item in @(
        @('a draft W1b', $draft, { param($run, $state) $state.ListingThrow = $draft }),
        @('W1b empty', 's8_run_refused: acceptor policy', { param($run, $state) $state.W1b = [byte[]]@() }),
        @('W1b as text', 's8_run_refused: acceptor policy', { param($run, $state) $state.W1b = 'approved' })
    )) {
        $case = Invoke-Case -Prepare $item[2]
        Expect-Refused $case $item[1] "R4 $($item[0])" 'validate,producer-policy,listing'
    }
    Same $case.State.Args.Listing "$candidateSha $capacitySha" 'R4: the listing is asked for the candidate and the capacity record''s SHA-256'
    # The real reader: W1b's blob at a commit, byte for byte, as Assert-VLiteS8CapacityListed reads it.
    $head = (& git -C $script:VLiteS8Repo rev-parse HEAD).Trim()
    $path = (Get-VLiteS8CapacityConstants).ACCEPTOR_POLICY_PATH
    $blob = Read-VLiteS8CapacityGit $script:VLiteS8Repo @('cat-file', 'blob', "${head}:$path")
    Same (Get-VLiteS8Sha256 (Read-VLiteS8RunAcceptorPolicy $head $script:VLiteS8Repo)) (Get-VLiteS8Sha256 $blob) 'R4: W1b''s bytes are the blob at the candidate'
    foreach ($bad in @('not-a-sha', ('0' * 40), $head.ToUpperInvariant(), ($head.Substring(0, 39) + [char]0x00AD))) {
        Same (Get-Refusal { Read-VLiteS8RunAcceptorPolicy $bad $script:VLiteS8Repo }) 's8_run_refused: W1b at candidateSha' "R4: no W1b at $bad"
    }

    # --- 8. R5: the go for Run, and the landed prerequisites it attests (Q4) -------------------------------------------
    $landedRefusal = 's8_run_refused: go: landed'
    $campaignLanded = "${landedRefusal}: s8_campaign_refused: landed"
    # The list must be the string[] Test-VLiteS8Go returns; its names are the campaign's to admit (New-VLiteS8CampaignRows),
    # and their order and uniqueness are the go record's own (s8-go.ps1 ConvertTo-VLiteS8GoRecord), so R5 checks neither.
    $nullName = [string[]]::new(2)
    $nullName[0] = 'K2b'
    foreach ($item in @(
        @('a go refusal', 's8_go_refused: expired', { param($run, $state) $state.GoThrow = 's8_go_refused: expired' }),
        @('a go record without landed', $landedRefusal, { param($run, $state) $state.Go.Remove('landed') }),
        @('a go record with Landed', $landedRefusal, { param($run, $state) Rename-Member $state.Go 'landed' 'Landed' }),
        @('landed as text', $landedRefusal, { param($run, $state) $state.Go.landed = 'S5 slice E' }),
        @('landed as an empty object[]', $landedRefusal, { param($run, $state) $state.Go.landed = @() }),
        @('landed as an object[] of a known name', $landedRefusal, { param($run, $state) $state.Go.landed = @('K2b') }),
        @('landed with an unknown name', $campaignLanded, { param($run, $state) $state.Go.landed = [string[]]@('S5 slice F') }),
        @('landed with a soft hyphen', $campaignLanded, { param($run, $state) $state.Go.landed = [string[]]@('K2' + [char]0x00AD + 'b') }),
        @('landed with a zero-width space', $campaignLanded, { param($run, $state) $state.Go.landed = [string[]]@('K2b' + [char]0x200B) }),
        @('landed with an empty name', $campaignLanded, { param($run, $state) $state.Go.landed = [string[]]@('K2b', '') }),
        @('landed with a null name', $campaignLanded, { param($run, $state) $state.Go.landed = $nullName }),
        @('landed with a number', $landedRefusal, { param($run, $state) $state.Go.landed = @(1) }),
        @('landed with a null', $landedRefusal, { param($run, $state) $state.Go.landed = @($null) }),
        @('no go result', $landedRefusal, { param($run, $state) $state.Go = $null })
    )) {
        $case = Invoke-Case -Prepare $item[2]
        Expect-Refused $case $item[1] "R5 $($item[0])" 'validate,producer-policy,listing,go'
    }
    Same "$($case.State.Args.Go.Head) $($case.State.Args.Go.Now.Ticks)" "$candidateSha $($windowStart.AddSeconds(3600).Ticks)" 'R5: the go is asked for the candidate, at the clock''s time'
    # The coordinator's R5 constraint: the go map's landed goes on as the map holds it, never through a function's return,
    # where none would become $null and one name a bare string.
    $case = Invoke-Case -Options @{ Go = [ordered]@{ go = $candidateSha; landed = [string[]]@() } }
    Same $case.Outcome.status 'S8_RUN_DONE' 'R5: nothing landed, Test-VLiteS8Go''s empty string[], is admitted'
    Assert ($case.State.Args.Composition.Landed -is [string[]] -and $case.State.Args.Composition.Landed.Length -eq 0) 'R5: nothing landed reaches the composition as an empty list'
    Assert ($case.Record.landed -is [string[]] -and $case.Record.landed.Length -eq 0) 'R5: run.json''s landed is that empty list'
    $case = Invoke-Case -Options @{ Go = [ordered]@{ go = $candidateSha; landed = [string[]]@('K2b', 'S5 slice E') } }
    Same ($case.State.Args.Composition.Landed -join '|') 'K2b|S5 slice E' 'R5: the landed names reach the composition, in order'
    Assert ([object]::ReferenceEquals($case.State.Args.Composition.Landed, $case.State.Go.landed)) 'R5: the composition takes the go''s own list, straight from its map'
    Assert ([object]::ReferenceEquals($case.Record.landed, $case.State.Go.landed)) 'R5: run.json''s landed is the go''s own list'
    $case = Invoke-Case -Options @{ Go = [ordered]@{ go = $candidateSha; landed = [string[]]@('K2b') } }
    Assert ($case.State.Args.Composition.Landed -is [string[]] -and $case.State.Args.Composition.Landed.Length -eq 1) 'R5: one landed name reaches the composition as a one-element list'

    # The landed chain through the real Test-VLiteS8Go (go v2) and Run's own Go seam, on both shells (the coordinator's R5
    # constraint, from S2's landed-chain probe). QDW's live gate (Assert-VLiteS8LiveGo) discards Test-VLiteS8Go's map, so
    # R5 reads the go itself, at the candidate. Each go here is a record-only child of a reviewed commit in a scratch
    # repository, its record built by New-VLiteS8GoRecord: Run only, attesting nothing, K2b, or K2b and S5 slice E; and
    # one naming only Image and Rehearsal.
    $goRepo = Join-Path $scratch 'go'
    $goHooks = Join-Path $scratch 'go-hooks'
    $null = [IO.Directory]::CreateDirectory($goRepo)
    $null = [IO.Directory]::CreateDirectory($goHooks)
    function Invoke-GoGit([string[]]$Arguments) {
        $previous = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        try {
            $output = @(& git -C $goRepo -c core.autocrlf=false -c core.safecrlf=false -c commit.gpgsign=false -c "core.hooksPath=$goHooks" @Arguments 2>&1 |
                ForEach-Object { [string]$_ })
            $code = $LASTEXITCODE
        } finally { $ErrorActionPreference = $previous }
        if ($code -ne 0) { throw "fixture: git $($Arguments -join ' '): $($output -join '; ')" }
        return ($output -join "`n")
    }
    $savedGit = @{}
    foreach ($name in @('GIT_AUTHOR_DATE', 'GIT_COMMITTER_DATE', 'GIT_INDEX_FILE', 'GIT_DIR', 'GIT_WORK_TREE')) {
        $savedGit[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process')
    }
    $goHeads = @{}
    try {
        # Committed half an hour before the suite's clock, so inside the go's 72 hours.
        [Environment]::SetEnvironmentVariable('GIT_AUTHOR_DATE', '2026-12-07T10:30:00Z', 'Process')
        [Environment]::SetEnvironmentVariable('GIT_COMMITTER_DATE', '2026-12-07T10:30:00Z', 'Process')
        $null = Invoke-GoGit @('init', '--quiet')
        $null = Invoke-GoGit @('config', 'user.name', 'S8 run-mode test')
        $null = Invoke-GoGit @('config', 'user.email', 's8-run-mode@example.invalid')
        [IO.File]::WriteAllText((Join-Path $goRepo 'reviewed.txt'), "reviewed`n", $utf8)
        $null = Invoke-GoGit @('add', '--all')
        $null = Invoke-GoGit @('commit', '--quiet', '-m', 'reviewed')
        $reviewed = Invoke-GoGit @('rev-parse', 'HEAD')
        # Each go's tree is the reviewed one plus its record, built in a separate index.
        [Environment]::SetEnvironmentVariable('GIT_INDEX_FILE', (Join-Path $scratch 'go-index'), 'Process')
        $recordFile = Join-Path $scratch 'go-record.json'
        foreach ($goSpec in @(@('nothing', [string[]]@()), @('K2b', [string[]]@('K2b')), @('both', [string[]]@('K2b', 'S5 slice E')), @('no Run', $null))) {
            if ($null -eq $goSpec[1]) { $recordBytes = New-VLiteS8GoRecord -Reviewed $reviewed -Modes @('Image', 'Rehearsal') }
            else { $recordBytes = New-VLiteS8GoRecord -Reviewed $reviewed -Modes @('Run') -Landed $goSpec[1] }
            [IO.File]::WriteAllBytes($recordFile, [byte[]]$recordBytes)
            $null = Invoke-GoGit @('read-tree', $reviewed)
            $blob = Invoke-GoGit @('hash-object', '-w', '--', $recordFile)
            $null = Invoke-GoGit @('update-index', '--add', '--cacheinfo', "100644,$blob,$script:VLiteS8GoPath")
            $tree = Invoke-GoGit @('write-tree')
            $goHeads[$goSpec[0]] = Invoke-GoGit @('commit-tree', $tree, '-p', $reviewed, '-m', "go: $($goSpec[0])")
        }
    } finally {
        foreach ($name in @($savedGit.Keys)) { [Environment]::SetEnvironmentVariable($name, $savedGit[$name], 'Process') }
    }
    $savedRepo = $script:VLiteS8Repo
    try {
        $script:VLiteS8Repo = $goRepo
        foreach ($pin in @(@('nothing', ''), @('K2b', 'K2b'), @('both', 'K2b|S5 slice E'))) {
            $head = $goHeads[$pin[0]]
            $count = 0
            if ($pin[1].Length -gt 0) { $count = $pin[1].Split('|').Length }
            $label = "R5 through the real go v2, landed $($pin[0])"
            $case = Invoke-Case -Default @('Go') -Candidate $head
            Same "$($case.Outcome.status) $(@($case.Outcome.reasons) -join '|')" "S8_RUN_DONE $afterFoundation" "${label}: the run ends done"
            Same "$($case.Record.go['go']) $($case.Record.go['modes'] -join ',')" "$head Run" "${label}: the go is Test-VLiteS8Go's, for the candidate"
            $landed = $case.State.Args.Composition.Landed
            Assert ($landed -is [string[]] -and $landed.Length -eq $count) "${label}: the composition takes a string[] of $count"
            Same ($landed -join '|') $pin[1] "${label}: the names, in the record's order"
            Assert ([object]::ReferenceEquals($landed, $case.Record.go['landed'])) "${label}: the composition's list is the go map's own"
            Assert ([object]::ReferenceEquals($case.Record.landed, $case.Record.go['landed'])) "${label}: run.json's landed is the go map's own"
            Assert ([IO.File]::Exists((Join-Path $case.Run.Folder 'run.json'))) "${label}: run.json is written"
            $runFile = Read-Json (Join-Path $case.Run.Folder 'run.json')
            Assert ($runFile.landed -is [array] -and $runFile.landed.Count -eq $count -and (@($runFile.landed) -join '|') -ceq $pin[1]) "${label}: run.json records the names"
        }
        $case = Invoke-Case -Default @('Go') -Candidate $goHeads['no Run']
        Expect-Refused $case 's8_go_refused: mode-not-named' 'R5 through the real go v2, a record not naming Run' 'validate,producer-policy,listing'
    } finally { $script:VLiteS8Repo = $savedRepo }

    # --- 9. R6: the capture, then the producers over a dry replay ------------------------------------------------------
    foreach ($item in @(
        @('a capture refusal', 's8_github_replay_refused: capture body', 'validate,producer-policy,listing,go,capture', { param($run, $state) $state.CaptureThrow = 's8_github_replay_refused: capture body' }),
        @('no capture', 's8_run_refused: ci evidence: capture', 'validate,producer-policy,listing,go,capture', { param($run, $state) $state.Capture = 'capture' }),
        @('a producer refusal', 's8_run_refused: ci evidence: s8_s7_refused: conclusion', 'validate,producer-policy,listing,go,capture,ci-check',
            { param($run, $state) $state.CiThrow = 's8_run_refused: ci evidence: s8_s7_refused: conclusion' })
    )) {
        $case = Invoke-Case -Prepare $item[3]
        Expect-Refused $case $item[1] "R6 $($item[0])" $item[2]
    }
    $case = Invoke-Case
    Same $case.State.Args.Capture.InputRoot $case.Run.Folder 'R6: the capture is read from the run folder'
    Assert ([object]::ReferenceEquals($case.State.Args.Capture.CiEvidence, $case.Run.Inputs['ciEvidence'])) 'R6: the capture is the one ciEvidence pins'
    Same $case.State.Args.Capture.CandidateSha $candidateSha 'R6: the capture is the candidate''s'
    Assert ([object]::ReferenceEquals($case.State.Args.CiCheck.Capture, $case.State.Capture)) 'R6: the producers replay that capture'
    Same (Get-VLiteS8Sha256 $case.State.Args.CiCheck.Policy) (Get-VLiteS8Sha256 $w1b) 'R6: the producers check against W1b'
    Same $case.State.Args.CiCheck.CandidateSha $candidateSha 'R6: the producers check the candidate'

    # --- 10. R7 and R8: the plan, the window, the senders and the probe, and notBeforeUtc ----------------------------
    $upTo = 'validate,producer-policy,listing,go,capture,ci-check,plan'
    foreach ($item in @(
        @('a baseline mismatch', 'baseline file is not the phase-1 baseline the image receipt binds', $upTo, { param($run, $state) $state.Plan = @{ runId = $run.RunId; baseline = @{ sha256 = ('0' * 64) } } }),
        @('zero active seconds', 's8_rehearsal_refused: limits.activeSeconds', $upTo, { param($run, $state) $run.Inputs.limits.activeSeconds = 0 }),
        @('text active seconds', 's8_rehearsal_refused: limits.activeSeconds', $upTo, { param($run, $state) $run.Inputs.limits.activeSeconds = '28800' }),
        # Batch 74 B2 (the review of 20c4020c): a floor the composition's C0 would refuse refuses here, before phase 2.
        @('half a second, floored to 0', 's8_run_refused: limits.activeSeconds', $upTo, { param($run, $state) $run.Inputs.limits.activeSeconds = [double]0.5 }),
        @('28801 active seconds', 's8_run_refused: limits.activeSeconds', $upTo, { param($run, $state) $run.Inputs.limits.activeSeconds = 28801 }),
        @('no cleanup seconds', 's8_rehearsal_refused: limits.cleanupSeconds', $upTo, { param($run, $state) $run.Inputs.limits.Remove('cleanupSeconds') }),
        @('malformed senders', 's8_run_refused: senders', "$upTo,senders", { param($run, $state) $state.Senders = @{ Log = { } } }),
        @('no log evidence sender', 's8_run_refused: senders', "$upTo,senders,evidence-log-sender", { param($run, $state) $state.EvidenceLog = 'sender' }),
        @('a clock without UTC', 's8_run_refused: clock', "$upTo,senders,evidence-log-sender", { param($run, $state) $state.ClockKind = 'Local' })
    )) {
        $case = Invoke-Case -Prepare $item[3]
        Expect-Refused $case $item[1] "R7 $($item[0])" $item[2]
    }
    $savedProbe = $script:VLiteS8ActorProbe
    try {
        $script:VLiteS8ActorProbe = 'not a probe'
        $case = Invoke-Case
        Expect-Refused $case 's8_run_refused: probe' 'R7 no run-actor probe' "$upTo,senders,evidence-log-sender"
    } finally { $script:VLiteS8ActorProbe = $savedProbe }
    # Batch 74 B2 (the review of 20c4020c, Medium): JSON's 28800.0 is a [decimal] on 5.1 and a [double] on pwsh, and R3
    # admits any positive number. R7 floors it once, and the gate, the composition (-ActiveSeconds) and run.json take that
    # one [long]: never the inputs' raw value, and never a [long] cast, which would round 1800.5 half to even.
    foreach ($item in @(@('[decimal] 28800', [decimal]28800, [long]28800, 3600), @('[double] 1800.5', [double]1800.5, [long]1800, 600))) {
        $value = $item[1]
        $label = "R7 activeSeconds $($item[0])"
        $case = Invoke-Case -Options @{ Now = $windowStart.AddSeconds($item[3]) } -Prepare ({ param($run, $state) $run.Inputs.limits.activeSeconds = $value }.GetNewClosure())
        Same "$($case.Outcome.status) stop=$($case.Outcome.stop) campaign=$($case.Outcome.campaign)" 'S8_RUN_DONE stop=planned campaign=done' "${label}: the run completes (reasons: $(@($case.Outcome.reasons) -join ' || '))"
        $passed = $case.State.Args.Composition['ActiveSeconds']
        $type = '<none>'
        if ($null -ne $passed) { $type = $passed.GetType().FullName }
        Same "$type $passed" "System.Int64 $($item[2])" "${label}: the composition takes R7's floor, a [long]"
        Same "$($case.Record.activeSeconds)" "$($item[2])" "${label}: run.json takes the same floor"
    }

    # --- 11. The whole run: phase 2's planned stop, the composition and campaign, the export and cleanup --------------
    $probeBox = @{ seen = '' }
    $savedProbe = $script:VLiteS8ActorProbe
    try {
        $script:VLiteS8ActorProbe = { param([string]$GoMode, [string]$CandidateSha) $probeBox.seen = "$GoMode $CandidateSha"; @{ objectId = 'x' } }.GetNewClosure()
        $calls = @{ n = 0; record = 0 }
        # CR-R429-1: the transport's record, which Run reads once at R14 from the transport itself; the stub counts that read
        # apart from its requests.
        $transportRecord = @([ordered]@{ kind = 'resent'; method = 'GET'; path = '/fixture/a?api-version=1'; status = 503; attempt = 1; retryAfter = $null; wait = 10 },
            [ordered]@{ kind = 'no-answer'; method = 'GET'; path = '/fixture/a?api-version=1'; status = 'body deadline'; attempt = 2; retryAfter = '3'; wait = [long]10 })
        $case = Invoke-Case -Options @{ CallProbe = $true } -Transport ({
                param($Request)
                if ([string]::Equals([string]$Request['action'], 'TransportRecord', [StringComparison]::Ordinal)) { $calls.record++; return $transportRecord }
                $calls.n++ }.GetNewClosure())
    } finally { $script:VLiteS8ActorProbe = $savedProbe }
    $o = $case.Outcome
    $s = $case.State
    Same "$($o.status) $($o.qualification) stop=$($o.stop) campaign=$($o.campaign) cleanup=$($o.cleanup)" 'S8_RUN_DONE INCOMPLETE stop=planned campaign=done cleanup=done' 'the run: done, planned, the campaign done, cleaned up'
    Same (Show-Rows $o.rows) 'PASS=2,NOT EXECUTED=1' 'the rows counted per status, in the campaign''s order'
    Same (Get-VLiteS8RunModeExitCode $o) 0 'the run exits 0 with no FAIL row'
    Same ($s.Log -join ',') 'validate,producer-policy,listing,go,capture,ci-check,plan,senders,evidence-log-sender,phase2,composition,ledger,required,export,cleanup' 'R0 to R13 in order'
    Same "$($o.azureCalls) $($calls.n)" '6 6' 'azureCalls counts every ARM request: phase 2''s, the composition''s and cleanup''s'
    Same (@($o.reasons) -join '|') $afterFoundation 'the reason is phase 2''s planned stop'
    Same ([string]$o.exclusiveResourceGroup) 'True' 'the group is attested'
    Same (Get-Names $case.Run.Folder) "campaign.json,export-1,$ledgerName,phase2-result.json,run.json" 'the run folder: the three files, the export and the ledger'
    foreach ($pair in @(@('phase2Result', 'phase2-result.json'), @('campaignRecord', 'campaign.json'), @('run', 'run.json'))) {
        Same $o[$pair[0]] (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes((Join-Path $case.Run.Folder $pair[1])))) "the result names $($pair[1]) by its SHA-256"
    }
    Same "$($s.Args.Senders) / $($s.Args.EvidenceLog)" "Run $candidateSha / Run $candidateSha" 'R7: the three senders are built for Run and the candidate'
    Same $probeBox.seen "Run $candidateSha" 'R7: the run-actor probe is built for Run and the candidate'
    # Phase 2's arguments: exactly R1's, each a parameter of the real phase 2, and never -AllowNoProducerPolicy.
    $phase = $s.Args.PhaseTwo
    Same (Sorted ([string[]]@($phase.Keys))) (Sorted ([string[]]@($script:VLiteS8RunParameters['Invoke-VLiteS8PhaseTwo']))) 'R9: phase 2 takes exactly R1''s arguments'
    Assert ($phase.AttestExclusiveResourceGroup -is [bool] -and $phase.AttestExclusiveResourceGroup) 'R9: phase 2 is attested'
    Assert (-not $phase.ContainsKey('AllowNoProducerPolicy')) 'R9: phase 2 never runs without the producer policy approval'
    Assert ([object]::ReferenceEquals($phase.Inputs, $case.Run.Inputs)) 'R9: phase 2 takes the inputs'
    Same "$($phase.InputRoot) $($phase.LedgerPath) $($phase.BaselinePath)" "$($case.Run.Folder) $($case.Run.Ledger) $($case.Run.Baseline)" 'R9: phase 2''s run folder, ledger and baseline'
    $pair = & $phase.Senders
    Assert ([object]::ReferenceEquals($pair, $s.Senders)) 'R9: phase 2 takes the senders built for Run'
    Assert ([object]::ReferenceEquals($phase.Clock, $case.Seams.Clock) -and [object]::ReferenceEquals($phase.Sleep, $case.Seams.Sleep)) 'R9: phase 2 takes the clock and the sleep seams'
    Same (@($case.Record.steps | ForEach-Object { "$($_.step):$($_.admitted)" }) -join ',') 'start:True,checkpoint:True,foundation:True,producers:True,successor:True,campaign:True,d9-attempt:True' 'R9 and R11: phase 2 and the composition take the window''s one gate'
    # The composition's arguments: exactly R1's, each a parameter of the real composition.
    $c = $s.Args.Composition
    Same (Sorted ([string[]]@($c.Keys))) (Sorted ([string[]]@($script:VLiteS8RunParameters['Invoke-VLiteS8RunComposition']))) 'R11: the composition takes exactly R1''s arguments'
    Assert ([object]::ReferenceEquals($c.Phase2, $phase.Result)) 'R11: the composition takes phase 2''s result'
    Assert ([object]::ReferenceEquals($c.Inputs, $case.Run.Inputs)) 'R11: the composition takes the inputs'
    Assert ([object]::ReferenceEquals($c.LogSend, $s.Senders.Log) -and [object]::ReferenceEquals($c.EvidenceSend, $s.Senders.Evidence)) 'R11: the composition takes phase 2''s two senders'
    Assert ([object]::ReferenceEquals($c.EvidenceLogSend, $s.EvidenceLog)) 'R11: the composition takes the log evidence sender'
    Assert ([object]::ReferenceEquals($c.Capture, $s.Capture)) 'R11: the composition replays the capture R6 checked'
    Same "$(Get-VLiteS8Sha256 $c.AcceptorPolicy) $(Get-VLiteS8Sha256 $c.ProducerPolicy)" "$(Get-VLiteS8Sha256 $w1b) $(Get-VLiteS8Sha256 $w1a)" 'R11: W1b and W1a, as R4 and R3 read them'
    Same ($c.Landed -join '|') 'S5 slice E' 'R11: the landed names'
    Same "$($c.NotBeforeUtc.Ticks) $($c.NotBeforeUtc.Kind)" "$($windowStart.AddSeconds(3600).Ticks) Utc" 'R11: notBeforeUtc, read at R8'
    Same "$($c.WindowStartUtc.Ticks) $($c.WindowStartUtc.Kind)" "$($windowStart.Ticks) Utc" 'R11: the window''s start, phase 1''s baseline'
    Same $c.LedgerPath $case.Run.Ledger 'R11: the ledger'
    Same $c.InputRoot $case.Run.Folder 'batch 81: the composition takes the run folder, where phase 1''s receipt.json is, for W7'
    Assert ([object]::ReferenceEquals($c.Gate, $phase.StepGate)) 'R11: the composition''s gate is phase 2''s'
    Assert ($phase.RetentionCache -is [Collections.Generic.Dictionary[string, object]] -and [object]::ReferenceEquals($c.RetentionCache, $phase.RetentionCache)) 'batch 80: phase 2 and the composition take Run''s one refs cache'
    Assert ([object]::ReferenceEquals($c.Transport, $phase.Transport)) 'R11: the composition sends through the counted transport'
    Assert ([object]::ReferenceEquals($c.Clock, $phase.Clock) -and [object]::ReferenceEquals($c.Sleep, $phase.Sleep)) 'R11: the composition takes the clock and the sleep'
    $campaignFile = Read-Json (Join-Path $case.Run.Folder 'campaign.json')
    Same (ConvertTo-VLiteS8Canonical $campaignFile) (ConvertTo-VLiteS8Canonical (ConvertTo-VLiteS8RehearsalPlain $c.Record 0 ([long[]]@(100000)))) 'R12: campaign.json is the composition''s record'
    Same ($campaignFile.composition.reached -join ',') 'producers,successor,campaign,d9-attempt' 'R12: campaign.json keeps what the composition reached'
    # run.json: the go, the landed names, the capture by its hash and never its URLs, the window and its steps, the stop,
    # the files, the export, the observations, cleanup and the outcome.
    $runText = [IO.File]::ReadAllText((Join-Path $case.Run.Folder 'run.json'))
    $runFile = ConvertFrom-VLiteS8Json $runText
    Same "$($runFile.schema) $($runFile.runId) $($runFile.go.go) $($runFile.landed -join '|')" "vlite.s8-run/1 $($case.Run.RunId) $candidateSha S5 slice E" 'R14: run.json''s schema, run, go and landed names'
    Same (ConvertTo-VLiteS8Canonical $runFile.ciEvidence) ('{"attempt":1,"captureSha256":"' + ('9' * 64) + '","headSha":"' + $candidateSha + '","repository":"mahpate/Vlite","runId":4242}') 'R14: run.json names the capture by its hash'
    Assert (-not $runText.Contains('SIGNED-SECRET') -and -not $runText.Contains('pipelines.example')) 'R14: run.json keeps no captured URL'
    Same "$($runFile.notBeforeUtc) $($runFile.windowStartUtc) $($runFile.activeSeconds) $($runFile.cleanupSeconds)" '2026-12-07T11:00:00Z 2026-12-07T10:00:00Z 28800 7200' 'R14: run.json''s window'
    Same "$($runFile.stop.kind) $($runFile.stop.planned) $($runFile.stop.message)" "foundation True $afterFoundation" 'R14: run.json''s stop'
    Same "$($runFile.phase2ResultSha256) $($runFile.campaign.sha256) $($runFile.campaign.outcome)" "$($o.phase2Result) $($o.campaignRecord) done" 'R14: run.json names phase 2''s result and campaign.json'
    Same "$($runFile.export.folder) $($runFile.observations.processesStopped) $($runFile.cleanupElapsedSeconds) $($runFile.cleanupOverrun)" 'export-1 True 60 False' 'R14: run.json''s export, observations and cleanup time'
    Same "$($runFile.outcome.status) $($runFile.outcome.azureCalls)" 'S8_RUN_DONE 6' 'R14: run.json keeps the outcome'
    # CR-R429-1 (batch 74): run.json keeps the ARM transport's record of its re-sends, read once from the transport itself
    # and never counted as a request.
    Same "$($calls.record) $($o.azureCalls) $($calls.n)" '1 6 6' 'R14: the transport''s record is read once, and is no request'
    Same "$(ConvertTo-VLiteS8Canonical $runFile['transportRecord']) [$($runFile['transportRecordError'])]" "$(ConvertTo-VLiteS8Canonical $transportRecord) []" 'R14: run.json keeps the transport''s record of its re-sends'
    Same ([string]$case.Record.schema) 'vlite.s8-run/1' 'Record holds run.json''s content for the caller'
    # Export and cleanup: the exporter's export, the run folder, and the executions observed ended.
    Same "$($s.Args.Exporter.OutputRoot)" (Join-Path $case.Run.Folder 'export-1') 'R13: the export goes into the run folder''s next export folder'
    Same "$($s.Args.Cleanup.Export.folder) $($s.Args.Cleanup.EvidenceDirectory) $($s.Args.Cleanup.ProcessesStopped) $($s.Args.Cleanup.HandlesClosed)" "export-1 $($case.Run.Folder) True True" 'R13: cleanup takes the export, the run folder and the observations'
    Same "$($s.Args.Cleanup.LedgerPath) $($s.Args.Cleanup.BaselinePath)" "$($case.Run.Ledger) $($case.Run.Baseline)" 'R13: cleanup takes the ledger and the baseline'

    # --- 12. Every other outcome (section 4.3) ----------------------------------------------------------------------
    $case = Invoke-Case -Options @{ Rows = @('PASS', 'FAIL', 'FAIL', 'INCOMPLETE') }
    Same "$($case.Outcome.status) $(Show-Rows $case.Outcome.rows) $(Get-VLiteS8RunModeExitCode $case.Outcome)" 'S8_RUN_DONE PASS=1,FAIL=2,INCOMPLETE=1 2' 'FAIL rows: done, exit 2'
    $case = Invoke-Case -Options @{ Rows = @('PASS', 'WEIRD', $null, ('FAIL' + [char]0x00AD)) }
    Same "$(Show-Rows $case.Outcome.rows) $(Get-VLiteS8RunModeExitCode $case.Outcome)" "PASS=1,WEIRD=1,(none)=1,FAIL$([char]0x00AD)=1 1" 'a row without one of the campaign''s statuses: exit 1'
    $stopped = 's8_campaign_stopped: S8-03: a fixture stop'
    $case = Invoke-Case -Options @{ CompositionThrow = $stopped; Rows = @('FAIL', 'INCOMPLETE', 'NOT EXECUTED') }
    Same "$($case.Outcome.status) campaign=$($case.Outcome.campaign) $(Show-Rows $case.Outcome.rows) cleanup=$($case.Outcome.cleanup)" 'S8_RUN_STOPPED campaign=stopped FAIL=1,INCOMPLETE=1,NOT EXECUTED=1 cleanup=done' 'the campaign''s stop: stopped, its rows kept'
    Same (@($case.Outcome.reasons) -join '|') "$afterFoundation|$stopped" 'the campaign''s stop is a reason'
    Same (Get-Names $case.Run.Folder) "campaign.json,export-1,$ledgerName,phase2-result.json,run.json" 'the campaign''s stop: all three files'
    Same (Get-VLiteS8RunModeExitCode $case.Outcome) 1 'the campaign''s stop exits 1'
    Same "$((Read-Json (Join-Path $case.Run.Folder 'run.json')).campaign.message)" $stopped 'run.json keeps the campaign''s stop'
    foreach ($item in @(
        @('the campaign''s refusal', 's8_campaign_refused: landed', $true),
        @('the composition''s refusal', 's8_run_composition_refused: successor', $true),
        @('a producer''s refusal', 's8_s7_refused: conclusion', $true),
        @('a stop spelled with a soft hyphen', ('s8_campaign_stop' + [char]0x00AD + 'ped: S8-03: x'), $false)
    )) {
        $case = Invoke-Case -Options @{ CompositionThrow = $item[1]; NoCampaign = $item[2] }
        Same "$($case.Outcome.status) campaign=$($case.Outcome.campaign) cleanup=$($case.Outcome.cleanup) $(Get-VLiteS8RunModeExitCode $case.Outcome)" 'S8_RUN_STOPPED campaign=refused cleanup=done 1' "$($item[0]): refused"
        Same (Get-Names $case.Run.Folder) "campaign.json,export-1,$ledgerName,phase2-result.json,run.json" "$($item[0]): all three files"
    }
    # The window spent at the composition's first gate: the composition stops there, as refused.
    $case = Invoke-Case -Options @{ AdvanceAfterPhase = 28000 }
    Same "$($case.Outcome.campaign) $(Show-Rows $case.Outcome.rows) $(Get-VLiteS8RunModeExitCode $case.Outcome)" 'refused <none> 1' 'a spent window at producers: refused'
    Same (@($case.Outcome.reasons) -join '|') "$afterFoundation|$($script:VLiteS8RehearsalTimeStop)" 'a spent window''s stop is the reason'
    Same (@($case.Record.steps | ForEach-Object { "$($_.step):$($_.admitted)" }) -join ',') 'start:True,checkpoint:True,foundation:True,producers:False' 'the gate log keeps the refused gate'
    # Unplanned stops: no composition, but phase 2's result, run.json, the export and cleanup.
    foreach ($item in @(
        @('the checkpoint''s stop, with the approval', @{ StopMessage = $script:VLiteS8NoPolicyCheckpoint }, $script:VLiteS8NoPolicyCheckpoint),
        @('another stop', @{ StopMessage = 's8_driver_step_refused: seed' }, 's8_driver_step_refused: seed'),
        @('phase 2 returning', @{ Return = $true }, $script:VLiteS8RunNoReturn),
        @('the foundation''s stop with a zero-width space', @{ StopMessage = ($afterFoundation + [char]0x200B) }, ($afterFoundation + [char]0x200B)),
        @('the window spent in phase 2', @{ PhaseSteps = @('start') }, $script:VLiteS8RehearsalTimeStop)
    )) {
        $options = $item[1]
        $prepare = $null
        if ($item[0] -ceq 'the window spent in phase 2') { $prepare = { param($run, $state) $run.Inputs.limits.activeSeconds = 3600 } }
        $case = Invoke-Case -Options $options -Prepare $prepare
        Same "$($case.Outcome.status) stop=$($case.Outcome.stop) campaign=$($case.Outcome.campaign) cleanup=$($case.Outcome.cleanup)" 'S8_RUN_STOPPED stop=unplanned campaign=not run cleanup=done' "unplanned: $($item[0])"
        Same (@($case.Outcome.reasons) -join '|') $item[2] "unplanned: $($item[0]) is the reason"
        Assert (-not $case.State.Log.Contains('composition')) "unplanned: $($item[0]) runs no composition"
        Same (Get-Names $case.Run.Folder) "export-1,$ledgerName,phase2-result.json,run.json" "unplanned: $($item[0]) writes phase 2's result and run.json"
        Same (Get-VLiteS8RunModeExitCode $case.Outcome) 1 "unplanned: $($item[0]) exits 1"
    }
    # Phase 2's result not persisted: the stop is unplanned, though it is the foundation's.
    $case = Invoke-Case -Options @{ ExtraResult = @{ unwritable = { 'a script block' } } }
    Same "$($case.Outcome.stop) $($case.Outcome.campaign) $($case.Outcome.cleanup)" 'unplanned not run done' 'an unpersisted result: unplanned'
    Same (@($case.Outcome.reasons)[-1]) $script:VLiteS8RunResultStop 'an unpersisted result names why the stop is unplanned'
    Same (Get-Names $case.Run.Folder) "export-1,$ledgerName,run.json" 'an unpersisted result: run.json only'
    Assert (-not $case.State.Log.Contains('composition')) 'an unpersisted result runs no composition'
    # A stop that left no ledger leaves only phase 1's ACR.
    $case = Invoke-Case -Options @{ WriteLedger = $false; StopMessage = 's8_phase2_refused: start' }
    Same "$($case.Outcome.cleanup) $((Read-Json (Join-Path $case.Run.Folder 'run.json')).cleanup.status)" 'phase-1-only phase-1-only' 'no ledger: phase 1''s cleanup'
    Assert (-not $case.State.Log.Contains('ledger') -and -not $case.State.Log.Contains('cleanup')) 'no ledger: no export or cleanup here'
    Same (Get-VLiteS8RunModeExitCode $case.Outcome) 1 'no ledger exits 1'
    # Cleanup refusing after a done campaign: exit 1.
    $case = Invoke-Case -Options @{ CleanupThrow = 's8_cleanup_refused: executions' }
    Same "$($case.Outcome.status) $($case.Outcome.cleanup) $(Get-VLiteS8RunModeExitCode $case.Outcome)" 'S8_RUN_DONE refused 1' 'cleanup refused: exit 1'
    Same (@($case.Outcome.reasons)[-1]) 's8_cleanup_refused: executions' 'cleanup''s refusal is a reason'
    $case = Invoke-Case -Options @{ ReadLedgerThrow = 'the ledger is torn' }
    Same "$($case.Outcome.cleanup) $(@($case.Outcome.reasons)[-1])" 'refused the ledger is torn' 'an unreadable ledger: cleanup refused'
    # No export without the grant's proof; an execution still running is observed.
    $case = Invoke-Case -Options @{ ExportRequired = $false; Ledger = @([ordered]@{ executionStatus = 'Running' }) }
    Assert (-not $case.State.Log.Contains('export')) 'no export unless cleanup requires one'
    Same "$($null -eq $case.State.Args.Cleanup.Export) $($case.State.Args.Cleanup.ProcessesStopped) $($case.State.Args.Cleanup.HandlesClosed)" 'True False False' 'cleanup takes no export, and the running execution'
    Same (Get-Names $case.Run.Folder) "campaign.json,$ledgerName,phase2-result.json,run.json" 'no export folder without an export'
    # Nothing after phase 2 starts throws to the caller, and run.json is written.
    $case = Invoke-Case -Options @{ ClockFailsAfterCleanup = $true }
    Same "$($case.Failure)|$($case.Outcome.cleanup)|$(@($case.Outcome.reasons)[-1])" '|done|fixture: the clock failed' 'an unforeseen failure after phase 2 is a reason, never a throw'
    Assert ([IO.File]::Exists((Join-Path $case.Run.Folder 'run.json'))) 'an unforeseen failure still writes run.json'
    Same (Read-Json (Join-Path $case.Run.Folder 'run.json')).unexpected 'fixture: the clock failed' 'run.json keeps the unforeseen failure under its own name'
    $case = Invoke-Case -NullRecord
    Same "$($case.Failure)|$($case.Outcome.status)" '|S8_RUN_DONE' 'a caller''s null record is replaced'
    # The cleanup overrun is recorded, never enforced.
    $case = Invoke-Case -Options @{ CleanupAdvance = 7201 }
    Same "$($case.Outcome.cleanup) $((Read-Json (Join-Path $case.Run.Folder 'run.json')).cleanupOverrun)" 'done True' 'a cleanup past its allowance is recorded'
    $case = Invoke-Case -Options @{ CleanupAdvance = 7200 }
    Same "$((Read-Json (Join-Path $case.Run.Folder 'run.json')).cleanupElapsedSeconds) $((Read-Json (Join-Path $case.Run.Folder 'run.json')).cleanupOverrun)" '7200 False' 'a cleanup of exactly its allowance is no overrun'
    # CR-R429-1 (batch 74): a transport record that can't be read or kept is named in run.json, never a stop: run.json is
    # still written, and the outcome is the run's own.
    foreach ($item in @(
        @('a record that throws', { throw 'fixture: no record' }, 'fixture: no record'),
        @('a record entry that is not a dictionary', { 'not an entry' }, 's8_run_refused: transport record: entry'),
        @('a transport that answers the record with null', { $null }, 's8_run_refused: transport record: entry'),
        @('a record value that is a script block', { [ordered]@{ kind = 'resent'; wait = { 'a script block' } } }, 's8_run_refused: transport record: field'),
        @('a record value that is a list', { [ordered]@{ kind = 'resent'; status = @(503) } }, 's8_run_refused: transport record: field')
    )) {
        $answer = $item[1]
        $case = Invoke-Case -Transport ({
                param($Request)
                if ([string]::Equals([string]$Request['action'], 'TransportRecord', [StringComparison]::Ordinal)) { return (& $answer) } }.GetNewClosure())
        $runPath = Join-Path $case.Run.Folder 'run.json'
        Assert ([IO.File]::Exists($runPath) -and $case.Outcome.run -is [string] -and [string]::Equals($case.Outcome.run, (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($runPath))), [StringComparison]::Ordinal)) "R14: $($item[0]): run.json is still written"
        $runFile = Read-Json $runPath
        Same "$($case.Failure)|$($case.Outcome.status)|$(Get-VLiteS8RunModeExitCode $case.Outcome)|$($null -eq $runFile['transportRecord'])|$($runFile['transportRecordError'])" "|S8_RUN_DONE|0|True|$($item[2])" "R14: $($item[0]) is named in run.json, never a stop"
    }
    $case = Invoke-Case -Transport ({ param($Request) if ([string]::Equals([string]$Request['action'], 'TransportRecord', [StringComparison]::Ordinal)) { return @() } })
    $runFile = Read-Json (Join-Path $case.Run.Folder 'run.json')
    Same "$(ConvertTo-VLiteS8Canonical $runFile['transportRecord']) [$($runFile['transportRecordError'])]" '[] []' 'R14: a transport that re-sent nothing: an empty record'

    # --- 13. The exit code (Q9) and the rows ---------------------------------------------------------------------------
    $base = Invoke-Case
    function Copy-Result([hashtable]$Changes) {
        $copy = [ordered]@{}
        foreach ($key in @($base.Outcome.Keys)) { $copy[$key] = $base.Outcome[$key] }
        foreach ($key in @($Changes.Keys)) { if ($null -eq $Changes[$key]) { $copy.Remove($key) } else { $copy[$key] = $Changes[$key] } }
        return $copy
    }
    function Rows-Of([string[]]$Pairs) {
        $rows = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
        foreach ($pair in $Pairs) { $at = $pair.LastIndexOf('='); $rows[$pair.Substring(0, $at)] = [int]$pair.Substring($at + 1) }
        return $rows
    }
    Same (Get-VLiteS8RunModeExitCode $base.Outcome) 0 'exit: done with no FAIL row is 0'
    foreach ($item in @(
        @('failed rows', @{ rows = (Rows-Of @('PASS=1', 'FAIL=1')) }, 2),
        @('three failed rows', @{ rows = (Rows-Of @('FAIL=3')) }, 2),
        @('stopped', @{ status = 'S8_RUN_STOPPED' }, 1),
        @('done with a soft hyphen', @{ status = 'S8_RUN_DONE' + [char]0x00AD }, 1),
        @('done with a zero-width space', @{ status = 'S8_RUN_DONE' + [char]0x200B }, 1),
        @('unplanned', @{ stop = 'unplanned' }, 1),
        @('the campaign stopped', @{ campaign = 'stopped' }, 1),
        @('the campaign done with a soft hyphen', @{ campaign = 'do' + [char]0x00AD + 'ne' }, 1),
        @('cleanup refused', @{ cleanup = 'refused' }, 1),
        @('cleanup phase-1-only', @{ cleanup = 'phase-1-only' }, 1),
        @('no phase-2 result', @{ phase2Result = $null }, 1),
        @('no campaign.json', @{ campaignRecord = $null }, 1),
        @('no run.json', @{ run = $null }, 1),
        @('run.json named in capitals', @{ run = ('A' * 64) }, 1),
        @('no rows', @{ rows = $null }, 1),
        @('empty rows', @{ rows = (Rows-Of @()) }, 1),
        @('an unknown status', @{ rows = (Rows-Of @('PASS=1', 'WEIRD=1')) }, 1),
        @('a soft-hyphened FAIL', @{ rows = (Rows-Of @('PASS=1', ('FA' + [char]0x00AD + 'IL=1'))) }, 1),
        @('a zero count', @{ rows = (Rows-Of @('PASS=0')) }, 1),
        @('a count as text', @{ rows = ([ordered]@{ PASS = '2' }) }, 1)
    )) {
        Same (Get-VLiteS8RunModeExitCode (Copy-Result $item[1])) $item[2] "exit: $($item[0])"
    }
    Same (Get-VLiteS8RunModeExitCode 'S8_RUN_DONE') 1 'exit: a result that is no map'
    Same (Get-VLiteS8RunModeExitCode $null) 1 'exit: no result'
    $record = [ordered]@{ campaign = [ordered]@{ rows = @(
        [ordered]@{ status = 'NOT EXECUTED' }, [ordered]@{ status = 'PASS' }, [ordered]@{ status = 'pass' }, [ordered]@{ status = $null },
        [ordered]@{ status = 'FAIL' }, [ordered]@{ status = 'PASS' }, 'not a row') } }
    Same (Show-Rows (Get-VLiteS8RunModeRows $record)) 'PASS=2,FAIL=1,NOT EXECUTED=1,pass=1,(none)=2' 'rows: the campaign''s statuses in its order, then others as first seen'
    Same (Show-Rows (Get-VLiteS8RunModeRows ([ordered]@{ composition = @{} }))) '<none>' 'rows: none without the campaign'
    Same (Show-Rows (Get-VLiteS8RunModeRows ([ordered]@{ campaign = [ordered]@{ stop = 'x' } }))) '<none>' 'rows: none without the campaign''s rows'
} finally {
    if ([IO.Directory]::Exists($scratch)) { Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue }
}
Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-run-mode: $script:Checks checks passed"
