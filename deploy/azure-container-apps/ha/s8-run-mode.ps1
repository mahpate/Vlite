#Requires -Version 5.1
<#
DD-009 S8 -Mode Run (batch 74; dd009-s8-run-composition.md sections 4.2 and 4.3, under the coordinator's rulings Q1 to Q13).

Invoke-VLiteS8RunMode ...           -> the CLI's result: S8_REFUSED before any Azure call; else S8_RUN_STOPPED or S8_RUN_DONE
Get-VLiteS8RunModeExitCode Result   -> 0, 2 or 1 (Q9)
Assert-VLiteS8RunModeWired Seams    -> R1; else `s8_run_refused: not wired: <names>`
Get-VLiteS8RunModeSeams Seams       -> the live parts, each replaceable by a test; an unknown name refuses
Get-VLiteS8RunModeRows Record       -> the campaign's rows counted per status

Run has the rehearsal's shape (Invoke-VLiteS8Rehearsal, s8-rehearsal.ps1) with Run's own stop, steps and files. Every live
part is a seam or an existing function, so QDW's -Mode Run only calls Invoke-VLiteS8RunMode and prints its result.

Before any Azure call. A refusal returns S8_REFUSED with azureCalls 0 and writes nothing:
- R0: -AttestExclusiveResourceGroup, and an ARM transport.
- R1: every function a default seam calls and each one Run calls itself, with the parameters Run passes it by name; and,
  unless the Composition seam is replaced, the composition's own wiring (Assert-VLiteS8RunCompositionWired).
- R2: the run's private folder (ruling 11), with no phase2-result.json, campaign.json, run.json or rehearsal.json in it
  (ruling 13), and the ledger a new file directly in it. The folder must also be short enough for the export at R13 (the
  coordinator's addition): the longest path the export could write under it, the last export folder's revocation marker
  (Get-VLiteS8RunExportPathLength), at most 240 characters, the exporter's own bound.
- R3: Test-VLiteS8Inputs; then the producer policy approval and ciEvidence, each by its exact name; then W1a's bytes at the
  approval's commit (Read-VLiteS8ProducerPolicy).
- R4 (Q10): W1b's listing at the candidate (Assert-VLiteS8CapacityListed: approved, listing the run's capacity record
  once), then W1b's bytes from that same blob.
- R5 (Q4): the go for Run at the candidate (Test-VLiteS8Go), through Run's own Go seam: QDW's live gate
  (Assert-VLiteS8LiveGo) discards its map. The landed prerequisites it attests must be the string[] it returns, each name
  admitted by the campaign's own check (New-VLiteS8CampaignRows), the one the composition repeats at C0. That list goes
  to the composition and run.json as the map holds it, never through a function's return: none stays @(), and one name a
  one-element array.
- R6 (section 2.5): the capture ciEvidence pins (Read-VLiteS8GitHubCapture), and the producers over a dry replay of it
  (Test-VLiteS8RunCiEvidence). Run passes no resolver: W2's default resolver reads the executing checkout, which every
  live sender's go check holds at the candidate.
- R7: the plan; the window (ruling 12: its start at phase 1's baseline, limits.activeSeconds and cleanupSeconds) and its
  gate (New-VLiteS8RehearsalGate, also the composition's Gate); phase 2's two senders and the third, the -Log evidence
  sender, each built for Run and the candidate; and the run-actor probe for Run. activeSeconds is floored once, as the
  rehearsal's gate takes it, and that floor must be 1 to 28800 s, the composition's own bound at C0: the gate, the
  composition (-ActiveSeconds) and run.json take it, so no value the inputs admit is refused only after phase 2. Then
  the run's one retention refs cache (New-VLiteS8C4RefsCache, batch 80), which R9 and R11 both take as -RetentionCache.
- R8: notBeforeUtc from the clock, a UTC time.
From here run.json is written whatever happens (R14), and nothing throws to the caller:
- R9: phase 2, without -AllowNoProducerPolicy, with the gate, the attestation and the probe. Its planned stop is exactly
  the foundation's (a CANDIDATE packet, Get-VLiteS8RehearsalStopKind with the approval); any other stop is unplanned.
- R10: phase2-result.json. Unless it is persisted, the stop is unplanned.
- R11: only after a planned stop, the composition and the campaign (Invoke-VLiteS8RunComposition), with the run folder
  as its -InputRoot, where it reads phase 1's receipt.json for W7 (batch 81). The campaign's
  stop (s8_campaign_stopped) is `stopped`; any other throw, the composition's refusals and gate stops included, is
  `refused`; a return is `done`.
- R12: campaign.json, the composition's and the campaign's record, whenever R11 started.
- R13: a stop that left no phase-2 ledger leaves only phase 1's ACR (-Mode Cleanup with phase 1's files). Otherwise the
  export when cleanup requires it, the executions-ended observation, then cleanup over the run, ungated and under
  cleanup's own allowance, which is recorded and never enforced by cutting cleanup short.
- R14: run.json, with the ARM transport's own record of its re-sends (transportRecord; CR-R429-1, batch 74): read once from
  the transport itself, so it is no request and azureCalls never counts it. A record that can't be read or kept is named
  (transportRecordError), never a stop.
No safety probes run (Q11): the same go's rehearsal probed the same grants first. Postflight stays its own mode.

The result: status, qualification (always INCOMPLETE), azureCalls (the ARM transport's requests), reasons,
exclusiveResourceGroup; after R8 also stop (planned or unplanned), campaign (not run, refused, stopped or done), rows (the
campaign's rows counted per status, or $null), cleanup (not run, done, refused or phase-1-only), and the SHA-256 of each
file persisted: phase2Result, campaignRecord and run.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\Invoke-VLiteS8RunComposition)) { . (Join-Path $PSScriptRoot 's8-run-composition.ps1') }

$script:VLiteS8RunSchema = 'vlite.s8-run/1'
$script:VLiteS8RunResultName = 'phase2-result.json'
$script:VLiteS8RunCampaignName = 'campaign.json'
$script:VLiteS8RunRecordName = 'run.json'
# Ruling 13: a run folder holds one run. Any of these there refuses Run, a rehearsal's record among them.
$script:VLiteS8RunFiles = @('phase2-result.json', 'campaign.json', 'run.json', 'rehearsal.json')
$script:VLiteS8RunAttestRefusal = 'exclusive resource group write-use attestation required'
$script:VLiteS8RunFolderRefusal = 's8_run_refused: the manifest''s directory is not the run''s private folder (owner-only, outside every checkout and named by the run ID, ruling 11)'
$script:VLiteS8RunRerunRefusal = 's8_run_refused: this run folder already holds a run or a rehearsal; a rerun takes a new run ID (ruling 13)'
$script:VLiteS8RunLedgerRefusal = 'the ledger file already exists; phase 2 never replaces one'
$script:VLiteS8RunLedgerFolderRefusal = 's8_run_refused: the ledger is not a file directly in the run''s private folder (ruling 11)'
# The coordinator's R2 addition (batch 74): the export at R13 writes each blob it lists to
# <run folder>\export-<k>\s8-evidence-export\blobs\<the name's segments>, and refuses a local path over 240 characters
# (Assert-VLiteS8EvidenceExportNames, s8-evidence-export.ps1), only after the campaign's hours of live work. R2 refuses a
# run folder too long for it first, before any Azure call.
$script:VLiteS8RunExportPathMax = 240
$script:VLiteS8RunExportPathRefusal = 's8_run_refused: the run folder is too long for the evidence export: its longest export path would be {0} characters, and the export refuses one over 240 (s8-evidence-export.ps1)'
$script:VLiteS8RunCiEvidenceRefusal = 's8_run_refused: ciEvidence is required for Run'
$script:VLiteS8RunNoReturn = 's8_run_stop: phase 2 returned without a stop'
$script:VLiteS8RunResultStop = 's8_run_stop: phase 2''s result is not persisted, so the stop is unplanned (ruling 7)'
$script:VLiteS8RunWiredPrefix = 's8_run_refused: not wired: '
$script:VLiteS8RunSeamNames = @('Validate', 'ProducerPolicy', 'Listing', 'Go', 'Capture', 'CiCheck', 'Plan', 'Clock', 'Sleep', 'Senders',
    'EvidenceLogSender', 'PhaseTwo', 'Composition', 'ReadLedger', 'ExportRequired', 'Exporter', 'Cleanup')
# R1: the live functions each default seam calls, and those Run calls itself (Run, never a seam, so always checked). The
# Senders seam is phase 2's own ($script:VLiteS8PhaseTwoSenders), as the rehearsal's is. The suite derives this table
# from this module's syntax and pins it.
$script:VLiteS8RunNeeds = [ordered]@{
    Validate = @('Test-VLiteS8Inputs'); ProducerPolicy = @('Read-VLiteS8ProducerPolicy')
    Listing = @('Assert-VLiteS8CapacityListed', 'Get-VLiteS8CapacityConstants', 'Read-VLiteS8CapacityGit'); Go = @('Test-VLiteS8Go')
    Capture = @('Read-VLiteS8GitHubCapture'); CiCheck = @('Test-VLiteS8RunCiEvidence'); Plan = @('New-VLiteS8Plan')
    EvidenceLogSender = @('New-VLiteS8EvidenceSender'); PhaseTwo = @('Invoke-VLiteS8PhaseTwo')
    Composition = @('Invoke-VLiteS8RunComposition', 'Assert-VLiteS8RunCompositionWired'); ReadLedger = @('Read-VLiteS8Ledger')
    ExportRequired = @('Test-VLiteS8EvidenceExportRequired'); Exporter = @('Export-VLiteS8Evidence'); Cleanup = @('Invoke-VLiteS8Cleanup')
    Run = @('Assert-VLiteS8RunFile', 'Assert-VLiteS8RunFolder', 'ConvertTo-VLiteS8RehearsalSeconds', 'Get-VLiteS8EvidenceFixedNames',
        'Get-VLiteS8RehearsalStopKind', 'Get-VLiteS8RehearsalWindowStart', 'Invoke-VLiteS8RehearsalExport', 'New-VLiteS8C4RefsCache', 'New-VLiteS8CampaignRows',
        'New-VLiteS8RehearsalGate', 'Test-VLiteS8RehearsalExecutionsEnded', 'Write-VLiteS8RehearsalJson') }
# The parameters Run passes each of those functions by name: phase 2's and the composition's through their arguments' keys.
$script:VLiteS8RunParameters = [ordered]@{
    'Assert-VLiteS8CapacityListed' = @('CandidateSha', 'CapacitySha256', 'Repository')
    'Export-VLiteS8Evidence' = @('OutputRoot', 'Target')
    'Invoke-VLiteS8Cleanup' = @('BaselinePath', 'EvidenceDirectory', 'Export', 'HandlesClosed', 'LedgerPath', 'Plan', 'ProcessesStopped', 'Transport')
    'Invoke-VLiteS8PhaseTwo' = @('ActorProbe', 'AttestExclusiveResourceGroup', 'BaselinePath', 'Clock', 'InputRoot', 'Inputs', 'LedgerPath', 'LocalState',
        'Result', 'RetentionCache', 'Senders', 'Sleep', 'StepGate', 'Transport')
    'Invoke-VLiteS8RunComposition' = @('AcceptorPolicy', 'ActiveSeconds', 'Capture', 'Clock', 'EvidenceLogSend', 'EvidenceSend', 'Gate', 'InputRoot', 'Inputs', 'Landed',
        'LedgerPath', 'LogSend', 'NotBeforeUtc', 'Phase2', 'ProducerPolicy', 'Record', 'RetentionCache', 'Sleep', 'Transport', 'WindowStartUtc')
    'New-VLiteS8EvidenceSender' = @('CandidateSha', 'GoMode', 'Log')
    'Read-VLiteS8GitHubCapture' = @('CandidateSha', 'CiEvidence', 'InputRoot')
    'Test-VLiteS8EvidenceExportRequired' = @('EvidenceDirectory', 'Ledger', 'Plan')
    'Test-VLiteS8Go' = @('Head', 'Mode', 'Now', 'Repository')
    'Test-VLiteS8RunCiEvidence' = @('CandidateSha', 'Capture', 'Policy') }

function Assert-VLiteS8RunModeWired([Collections.IDictionary]$Seams) {
    # R1: each function above is loaded with each parameter Run passes it by name, unless the seam that calls it is
    # replaced; then the composition's own wiring, unless the Composition seam is replaced. Every missing name in one refusal.
    $missing = [Collections.Generic.List[string]]::new()
    foreach ($seam in @($script:VLiteS8RunNeeds.Keys)) {
        if ($null -ne $Seams -and $Seams.Contains($seam)) { continue }
        foreach ($name in @($script:VLiteS8RunNeeds[$seam])) {
            if (-not (Test-Path -LiteralPath "Function:\$name")) { $missing.Add([string]$name); continue }
            $wanted = $script:VLiteS8RunParameters[[string]$name]
            if ($null -eq $wanted) { continue }
            $parameters = (Get-Command -Name $name -CommandType Function).Parameters
            foreach ($parameter in @($wanted)) {
                if (-not $parameters.ContainsKey($parameter)) { $missing.Add("$name -$parameter") }
            }
        }
    }
    if (-not ($null -ne $Seams -and $Seams.Contains('Composition')) -and (Test-Path -LiteralPath 'Function:\Assert-VLiteS8RunCompositionWired')) {
        try { Assert-VLiteS8RunCompositionWired } catch {
            $message = [string]$_.Exception.Message
            if (-not $message.StartsWith($script:VLiteS8RunWiredPrefix, [StringComparison]::Ordinal)) { throw }
            foreach ($name in $message.Substring($script:VLiteS8RunWiredPrefix.Length).Split([string[]]@(', '), [StringSplitOptions]::None)) {
                if (-not $missing.Contains($name)) { $missing.Add($name) }
            }
        }
    }
    if ($missing.Count -gt 0) { throw ($script:VLiteS8RunWiredPrefix + ($missing -join ', ')) }
}

function Get-VLiteS8RunModeSeams([Collections.IDictionary]$Seams) {
    # The live parts, each replaceable by a test, by its exact name; an unknown name or a non-script-block refuses.
    $chosen = [ordered]@{
        Validate = { param($Inputs, [string]$InputRoot, $LocalState) Test-VLiteS8Inputs $Inputs $InputRoot $LocalState }
        ProducerPolicy = { param($Approval) Read-VLiteS8ProducerPolicy $Approval }
        Listing = {
            param([string]$CandidateSha, [string]$CapacitySha256)
            Assert-VLiteS8CapacityListed -CandidateSha $CandidateSha -CapacitySha256 $CapacitySha256 -Repository $script:VLiteS8Repo
            Read-VLiteS8RunAcceptorPolicy $CandidateSha $script:VLiteS8Repo
        }
        Go = { param([string]$Head, $Now) Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $Head -Mode 'Run' -Now $Now }
        Capture = {
            param([string]$InputRoot, $CiEvidence, [string]$CandidateSha)
            Read-VLiteS8GitHubCapture -InputRoot $InputRoot -CiEvidence $CiEvidence -CandidateSha $CandidateSha
        }
        CiCheck = { param($Capture, [byte[]]$Policy, [string]$CandidateSha) Test-VLiteS8RunCiEvidence -Capture $Capture -Policy $Policy -CandidateSha $CandidateSha }
        Plan = { param($Inputs, [string]$InputRoot) New-VLiteS8Plan $Inputs $InputRoot }
        Clock = { [DateTime]::UtcNow }
        Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds }
        Senders = $script:VLiteS8PhaseTwoSenders
        EvidenceLogSender = { param([string]$GoMode, [string]$CandidateSha) New-VLiteS8EvidenceSender -Log -GoMode $GoMode -CandidateSha $CandidateSha }
        PhaseTwo = { param([hashtable]$Arguments) Invoke-VLiteS8PhaseTwo @Arguments }
        Composition = { param([hashtable]$Arguments) Invoke-VLiteS8RunComposition @Arguments }
        ReadLedger = { param([string]$Path, $Plan) Read-VLiteS8Ledger $Path $Plan }
        ExportRequired = {
            param($Plan, $Ledger, [string]$EvidenceDirectory)
            Test-VLiteS8EvidenceExportRequired -Plan $Plan -Ledger $Ledger -EvidenceDirectory $EvidenceDirectory
        }
        Exporter = { param($Target, [string]$OutputRoot) Export-VLiteS8Evidence -Target $Target -OutputRoot $OutputRoot }
        Cleanup = {
            param($Plan, [string]$LedgerPath, [string]$BaselinePath, [scriptblock]$Transport, $Export, [string]$EvidenceDirectory,
                [bool]$ProcessesStopped, [bool]$HandlesClosed)
            Invoke-VLiteS8Cleanup -Plan $Plan -LedgerPath $LedgerPath -BaselinePath $BaselinePath -Transport $Transport -Export $Export `
                -EvidenceDirectory $EvidenceDirectory -ProcessesStopped:$ProcessesStopped -HandlesClosed:$HandlesClosed
        }
    }
    if ($null -ne $Seams) {
        foreach ($key in @($Seams.Keys)) {
            if ($key -isnot [string] -or [Array]::IndexOf([string[]]$script:VLiteS8RunSeamNames, [string]$key) -lt 0) { throw "s8_run_refused: seam $key" }
            $chosen[[string]$key] = $Seams[$key]
        }
    }
    # Every seam, replaced or not, is a script block: a replaced one and the default Senders (phase 2's own) alike.
    foreach ($name in $script:VLiteS8RunSeamNames) { if ($chosen[$name] -isnot [scriptblock]) { throw "s8_run_refused: seam $name" } }
    return $chosen
}

function Test-VLiteS8RunModeMember($Map, [string]$Name) {
    # A member under its exact name. The shared JSON reader's maps match names without case.
    if ($Map -isnot [Collections.IDictionary]) { return $false }
    foreach ($key in @($Map.Keys)) {
        if ($key -is [string] -and [string]::Equals($key, $Name, [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Read-VLiteS8RunAcceptorPolicy([string]$CandidateSha, [string]$Repository) {
    # R4: W1b's exact bytes at the candidate, read as Assert-VLiteS8CapacityListed reads them (git cat-file blob at
    # <candidate>:<the acceptor policy's path>) right after it admitted that blob. A git object never changes, so these are
    # the bytes it admitted.
    $constants = Get-VLiteS8CapacityConstants
    $bytes = $null
    if ($CandidateSha -cmatch '\A[0-9a-f]{40}\z') {
        $bytes = Read-VLiteS8CapacityGit $Repository @('cat-file', 'blob', "${CandidateSha}:$($constants.ACCEPTOR_POLICY_PATH)")
    }
    if ($bytes -isnot [byte[]] -or $bytes.Length -eq 0 -or [long]$bytes.Length -gt [long]$constants.ACCEPTOR_POLICY_MAX_BYTES) {
        throw 's8_run_refused: W1b at candidateSha'
    }
    return ,$bytes
}

function Get-VLiteS8RunModeBytes($Value, [string]$What) {
    # A policy's exact bytes, as its seam returns them: one byte array, never empty.
    if ($Value -isnot [byte[]] -or $Value.Length -eq 0) { throw "s8_run_refused: $What" }
    return ,$Value
}

function Get-VLiteS8RunEvidenceNames {
    # R2: every name form the run's evidence container is written under, each at its longest, under the run's prefix
    # (Get-VLiteS8EvidenceTarget): an object, named by its bytes' 64-hex SHA-256 (the readiness probe's reserved name is
    # one); each request of the request-step table and the two fixed names (Get-VLiteS8EvidenceFixedNames,
    # s8-evidence-store.ps1); and a revocation marker, named by an acceptance key's 64 hex
    # ($script:VLiteS8EvidenceRevokedPattern), the longest. The product's consumed markers there,
    # requests/v1/consumed/<step>/<n>.json (drv_request.rs), are shorter than the revocation marker.
    $refusal = 's8_run_refused: evidence names'
    foreach ($value in @($script:VLiteS8EvidencePrefix, $script:VLiteS8EvidenceReadyName, $script:VLiteS8EvidenceRevokedPattern)) {
        if ($value -isnot [string] -or $value.Length -eq 0) { throw $refusal }
    }
    $revoked = 'control/v1/revoked/' + ('0' * 64) + '.json'
    if ($revoked -cnotmatch $script:VLiteS8EvidenceRevokedPattern) { throw $refusal }
    $names = [Collections.Generic.List[string]]::new()
    $names.Add($script:VLiteS8EvidencePrefix + $script:VLiteS8EvidenceReadyName)
    foreach ($name in (Get-VLiteS8EvidenceFixedNames $script:VLiteS8RequestSteps)) { $names.Add($script:VLiteS8EvidencePrefix + [string]$name) }
    $names.Add($script:VLiteS8EvidencePrefix + $revoked)
    return ,[string[]]$names.ToArray()
}

function Get-VLiteS8RunExportPathLength([string]$Folder) {
    # R2: the longest local path the export at R13 can write under the run folder, built as the exporter builds its paths
    # (Export-VLiteS8Evidence and Assert-VLiteS8EvidenceExportNames): the run folder's last export folder, export-<the
    # limit> (New-VLiteS8RehearsalExportFolder, s8-rehearsal.ps1), then s8-evidence-export and blobs, then each segment of
    # each name.
    $root = [IO.Path]::Combine($Folder, 'export-' + ([int]$script:VLiteS8RehearsalExportLimit).ToString([Globalization.CultureInfo]::InvariantCulture))
    $root = [IO.Path]::Combine([IO.Path]::Combine($root, 's8-evidence-export'), 'blobs')
    $longest = 0
    foreach ($name in (Get-VLiteS8RunEvidenceNames)) {
        $path = $root
        foreach ($segment in $name.Split('/')) { $path = [IO.Path]::Combine($path, $segment) }
        if ($path.Length -gt $longest) { $longest = $path.Length }
    }
    return $longest
}

function Assert-VLiteS8RunModeLanded($Go) {
    # Q4: the landed prerequisites go v2 attests in a record naming Run, as Test-VLiteS8Go returns them: a string[] in its
    # map, possibly empty (the record keeps them sorted and unique, s8-go.ps1). Anything else refuses; then the campaign's
    # own check (New-VLiteS8CampaignRows), the one the composition repeats at C0, admits each name, its refusal kept. It
    # returns nothing: Run passes the map's own list on (the coordinator's R5 constraint), since through a function's
    # return none would become $null, which the campaign refuses, and one name a bare string.
    $refusal = 's8_run_refused: go: landed'
    if (-not (Test-VLiteS8RunModeMember $Go 'landed') -or $Go['landed'] -isnot [string[]]) { throw $refusal }
    try { $null = New-VLiteS8CampaignRows $Go['landed'] } catch { throw "${refusal}: $([string]$_.Exception.Message)" }
}

function Get-VLiteS8RunModeRows($CampaignRecord) {
    # Section 4.3's rows=: the campaign's rows counted per status, the campaign's statuses in its own order, then any other
    # status as first seen, and '(none)' for a row without one. $null when the campaign kept no rows.
    $campaign = $null
    if ($CampaignRecord -is [Collections.IDictionary]) { $campaign = $CampaignRecord['campaign'] }
    if ($campaign -isnot [Collections.IDictionary] -or $null -eq $campaign['rows']) { return $null }
    $seen = [Collections.Generic.Dictionary[string, int]]::new([StringComparer]::Ordinal)
    $order = [Collections.Generic.List[string]]::new()
    foreach ($row in @($campaign['rows'])) {
        $status = '(none)'
        if ($row -is [Collections.IDictionary] -and $row['status'] -is [string]) { $status = [string]$row['status'] }
        if (-not $seen.ContainsKey($status)) { $seen[$status] = 0; $order.Add($status) }
        $seen[$status] = [int]$seen[$status] + 1
    }
    $counts = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
    foreach ($status in @($script:VLiteS8CampaignStatuses) + @($order)) {
        if ($seen.ContainsKey([string]$status) -and -not $counts.Contains([string]$status)) { $counts[[string]$status] = [int]$seen[[string]$status] }
    }
    return $counts
}

function ConvertTo-VLiteS8RunTransportRecord($Entries) {
    # CR-R429-1 (batch 74): the ARM transport's record of its re-sends (R-429, M8 and M9; its TransportRecord action), as
    # run.json keeps it: each entry a dictionary whose keys are strings and whose values are each a string, a whole number
    # or null. Anything else refuses, so the record never stops run.json being written.
    $kept = [Collections.Generic.List[object]]::new()
    foreach ($entry in @($Entries)) {
        if ($entry -isnot [Collections.IDictionary]) { throw 's8_run_refused: transport record: entry' }
        $copy = [ordered]@{}
        foreach ($key in @($entry.Keys)) {
            $value = $entry[$key]
            if ($key -isnot [string] -or ($null -ne $value -and $value -isnot [string] -and $value -isnot [int] -and $value -isnot [long])) {
                throw 's8_run_refused: transport record: field'
            }
            $copy[$key] = $value
        }
        $kept.Add($copy)
    }
    return ,$kept.ToArray()
}

function Get-VLiteS8RunModeExitCode($Result) {
    # Q9: 0 when the campaign returned with no FAIL row; 2 when it returned with one or more. Each needs cleanup done, the
    # stop planned, phase2-result.json, campaign.json and run.json persisted (their SHA-256s in the result) and every row's
    # status one of the campaign's. Anything else is 1.
    if ($Result -isnot [Collections.IDictionary]) { return 1 }
    $expected = [ordered]@{ status = 'S8_RUN_DONE'; stop = 'planned'; campaign = 'done'; cleanup = 'done' }
    foreach ($name in @($expected.Keys)) {
        if ($Result[$name] -isnot [string] -or -not [string]::Equals([string]$Result[$name], [string]$expected[$name], [StringComparison]::Ordinal)) { return 1 }
    }
    foreach ($name in @('phase2Result', 'campaignRecord', 'run')) {
        if ($Result[$name] -isnot [string] -or $Result[$name] -cnotmatch '\A[0-9a-f]{64}\z') { return 1 }
    }
    $rows = $Result['rows']
    if ($rows -isnot [Collections.IDictionary] -or $rows.Count -eq 0) { return 1 }
    $failed = 0
    foreach ($key in @($rows.Keys)) {
        if ($key -isnot [string] -or [Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, [string]$key) -lt 0) { return 1 }
        $count = $rows[$key]
        if ($count -isnot [int] -or [int]$count -lt 1) { return 1 }
        if ([string]::Equals([string]$key, 'FAIL', [StringComparison]::Ordinal)) { $failed = [int]$count }
    }
    if ($failed -gt 0) { return 2 }
    return 0
}

function Invoke-VLiteS8RunMode {
    # -Mode Run's work (the header), offline-testable: every live part is a seam. Returns the CLI's result. Record holds
    # run.json's content, for a caller that catches.
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Transport, [string]$LedgerPath,
        [string]$BaselinePath, [switch]$AttestExclusiveResourceGroup, [Collections.IDictionary]$Seams = @{},
        [Collections.IDictionary]$Record = [ordered]@{})
    if ($null -eq $Record) { $Record = [ordered]@{} }
    $refused = [ordered]@{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @()
        exclusiveResourceGroup = [bool]$AttestExclusiveResourceGroup }
    try {
        # R0 and R1.
        $seam = Get-VLiteS8RunModeSeams $Seams
        if (-not $AttestExclusiveResourceGroup) { throw $script:VLiteS8RunAttestRefusal }
        if ($null -eq $Transport) { throw 's8_run_refused: transport' }
        Assert-VLiteS8RunModeWired $Seams
        # R2: the run's private folder, holding no earlier run, and the ledger a new file directly in it.
        $runId = $null
        if ($Inputs -is [Collections.IDictionary]) { $runId = $Inputs['runId'] }
        $folder = Assert-VLiteS8RunFolder $InputRoot $runId $script:VLiteS8RunFolderRefusal
        $exportPath = Get-VLiteS8RunExportPathLength $folder
        if ([long]$exportPath -gt [long]$script:VLiteS8RunExportPathMax) { throw ($script:VLiteS8RunExportPathRefusal -f $exportPath) }
        foreach ($name in $script:VLiteS8RunFiles) {
            $path = [IO.Path]::Combine($folder, $name)
            if ([IO.File]::Exists($path) -or [IO.Directory]::Exists($path)) { throw $script:VLiteS8RunRerunRefusal }
        }
        if ([string]::IsNullOrEmpty($LedgerPath) -or (Test-Path -LiteralPath $LedgerPath)) { throw $script:VLiteS8RunLedgerRefusal }
        $LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath $script:VLiteS8RunLedgerFolderRefusal
        # R3: the inputs; Run requires the approval (h-wiring D4) and ciEvidence; then W1a's bytes.
        $validation = & $seam['Validate'] $Inputs $InputRoot $LocalState
        if ($validation -isnot [Collections.IDictionary] -or $validation['Valid'] -isnot [bool]) { throw 's8_run_refused: validation' }
        if (-not $validation['Valid']) { throw (@($validation['Reasons']) -join '; ') }
        if (-not (Test-VLiteS8RunModeMember $Inputs 'producerPolicyApproval')) { throw $script:VLiteS8NoPolicyStart }
        if (-not (Test-VLiteS8RunModeMember $Inputs 'ciEvidence')) { throw $script:VLiteS8RunCiEvidenceRefusal }
        $producerPolicy = Get-VLiteS8RunModeBytes (& $seam['ProducerPolicy'] $Inputs['producerPolicyApproval']) 'producer policy'
        # R4 (Q10): W1b's listing at the candidate, then its bytes.
        $candidate = [string]$Inputs['candidateSha']
        $capacity = $null
        try { $capacity = [string]$Inputs['configurations']['capacity']['sha256'] } catch { $capacity = $null }
        $acceptorPolicy = Get-VLiteS8RunModeBytes (& $seam['Listing'] $candidate $capacity) 'acceptor policy'
        # R5 (Q4): the go for Run at the candidate, through Run's own Go seam, since QDW's live gate (Assert-VLiteS8LiveGo)
        # discards Test-VLiteS8Go's map; then what it attests has landed, passed on as the map holds it.
        $go = & $seam['Go'] $candidate (& $seam['Clock'])
        Assert-VLiteS8RunModeLanded $go
        $landed = $go['landed']
        # R6 (section 2.5): the capture, then the producers over a dry replay of it.
        $capture = & $seam['Capture'] $folder $Inputs['ciEvidence'] $candidate
        if ($capture -isnot [Collections.IDictionary]) { throw 's8_run_refused: ci evidence: capture' }
        $null = & $seam['CiCheck'] $capture $acceptorPolicy $candidate
        # R7: the plan, the window and its gate, and the senders and the run-actor probe, each for Run and the candidate.
        $plan = & $seam['Plan'] $Inputs $InputRoot
        $start = Get-VLiteS8RehearsalWindowStart $BaselinePath $plan
        $activeSeconds = ConvertTo-VLiteS8RehearsalSeconds $Inputs['limits']['activeSeconds'] 'activeSeconds'
        # The one floor the gate, the composition (-ActiveSeconds) and run.json take: one the composition's C0 would refuse
        # refuses here, before any Azure call, not at R11 after phase 2 (the review of 20c4020c).
        if ([long]$activeSeconds -lt 1 -or [long]$activeSeconds -gt [long]$script:VLiteS8RunCompositionActiveMax) { throw 's8_run_refused: limits.activeSeconds' }
        $cleanupSeconds = ConvertTo-VLiteS8RehearsalSeconds $Inputs['limits']['cleanupSeconds'] 'cleanupSeconds'
        $steps = [Collections.Generic.List[object]]::new()
        $gate = New-VLiteS8RehearsalGate $start $activeSeconds $seam['Clock'] $steps
        $built = @(& $seam['Senders'] 'Run' $candidate)
        if ($built.Count -ne 1 -or $built[0] -isnot [Collections.IDictionary] -or $built[0]['Log'] -isnot [scriptblock] -or
            $built[0]['Evidence'] -isnot [scriptblock]) { throw 's8_run_refused: senders' }
        $built = $built[0]
        $logged = @(& $seam['EvidenceLogSender'] 'Run' $candidate)
        if ($logged.Count -ne 1 -or $logged[0] -isnot [scriptblock]) { throw 's8_run_refused: senders' }
        $evidenceLog = $logged[0]
        # Batch 80 (ruling 1): the run's one retention refs cache, for phase 2's retention and the composition's alike.
        $refsCache = New-VLiteS8C4RefsCache
        $liveProbe = $script:VLiteS8ActorProbe
        if ($liveProbe -isnot [scriptblock]) { throw 's8_run_refused: probe' }
        $actorProbe = { & $liveProbe 'Run' $candidate }.GetNewClosure()
        # R8: the campaign's lower bound for its reads.
        $notBefore = & $seam['Clock']
        if ($notBefore -isnot [DateTime] -or [int]$notBefore.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_run_refused: clock' }
    } catch {
        $refused.reasons = @([string]$_.Exception.Message)
        return $refused
    }
    $Record.schema = $script:VLiteS8RunSchema
    $Record.runId = [string]$Inputs['runId']
    $Record.go = $go
    $Record.landed = $landed
    $Record.ciEvidence = [ordered]@{ captureSha256 = $capture['sha256']; repository = $capture['repository']; runId = $capture['runId']
        attempt = $capture['attempt']; headSha = $capture['headSha'] }
    $Record.notBeforeUtc = $notBefore.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $Record.windowStartUtc = $start.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $Record.activeSeconds = $activeSeconds
    $Record.cleanupSeconds = $cleanupSeconds
    $Record.steps = $steps
    # azureCalls counts the ARM transport's requests, as the rehearsal's does; the log and evidence senders' are not counted.
    $counter = @{ calls = 0 }
    $inner = $Transport
    $Transport = { param([Collections.IDictionary]$Request) $counter.calls++; & $inner $Request }.GetNewClosure()
    $result = @{}
    $outcome = [ordered]@{ status = 'S8_RUN_STOPPED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @(); exclusiveResourceGroup = $true
        stop = 'unplanned'; campaign = 'not run'; rows = $null; cleanup = 'not run' }
    try {
        try {
            # R9: phase 2 to its stop.
            try {
                $senders = { $built }.GetNewClosure()
                $null = & $seam['PhaseTwo'] @{ Inputs = $Inputs; InputRoot = $InputRoot; LocalState = $LocalState; Transport = $Transport
                    LedgerPath = $LedgerPath; BaselinePath = $BaselinePath; Senders = $senders; ActorProbe = $actorProbe; Clock = $seam['Clock']
                    Sleep = $seam['Sleep']; StepGate = $gate; AttestExclusiveResourceGroup = $true; Result = $result; RetentionCache = $refsCache }
                $message = $script:VLiteS8RunNoReturn
            } catch { $message = [string]$_.Exception.Message }
            $stop = [ordered]@{ message = $message; kind = (Get-VLiteS8RehearsalStopKind $message $true); planned = $false }
            $Record.stop = $stop
            $outcome.reasons = @($message)
            # R10 (ruling 7): phase 2's result first after the stop; unless it is persisted, the stop is unplanned.
            $persisted = $false
            try {
                $Record.phase2ResultSha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunResultName $result
                $outcome.phase2Result = $Record.phase2ResultSha256
                $persisted = $true
            } catch {
                $Record.phase2ResultError = [string]$_.Exception.Message
                $outcome.reasons += @([string]$_.Exception.Message, $script:VLiteS8RunResultStop)
            }
            if ($persisted -and [string]::Equals([string]$stop.kind, 'foundation', [StringComparison]::Ordinal)) {
                $stop.planned = $true
                $outcome.stop = 'planned'
            }
            # R11 and R12: the composition and the campaign only after a planned stop, then campaign.json.
            if ($stop.planned) {
                $campaignRecord = [ordered]@{}
                $Record.campaign = [ordered]@{ outcome = 'refused'; message = $null; rows = $null; sha256 = $null }
                try {
                    $null = & $seam['Composition'] @{ Inputs = $Inputs; InputRoot = $InputRoot; Phase2 = $result; LedgerPath = $LedgerPath; Transport = $Transport
                        LogSend = $built['Log']; EvidenceSend = $built['Evidence']; EvidenceLogSend = $evidenceLog; Capture = $capture
                        AcceptorPolicy = $acceptorPolicy; ProducerPolicy = $producerPolicy; Landed = $landed; NotBeforeUtc = $notBefore
                        WindowStartUtc = $start; ActiveSeconds = $activeSeconds; Gate = $gate; Clock = $seam['Clock']; Sleep = $seam['Sleep']
                        Record = $campaignRecord; RetentionCache = $refsCache }
                    $outcome.campaign = 'done'
                    $outcome.status = 'S8_RUN_DONE'
                } catch {
                    $failed = [string]$_.Exception.Message
                    $outcome.campaign = 'refused'
                    if ($failed.StartsWith('s8_campaign_stopped: ', [StringComparison]::Ordinal)) { $outcome.campaign = 'stopped' }
                    $Record.campaign.message = $failed
                    $outcome.reasons += $failed
                }
                $outcome.rows = Get-VLiteS8RunModeRows $campaignRecord
                $Record.campaign.outcome = $outcome.campaign
                $Record.campaign.rows = $outcome.rows
                try {
                    $Record.campaign.sha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunCampaignName $campaignRecord
                    $outcome.campaignRecord = $Record.campaign.sha256
                } catch {
                    $Record.campaign.error = [string]$_.Exception.Message
                    $outcome.reasons += [string]$_.Exception.Message
                }
            }
        } catch {
            $Record.error = [string]$_.Exception.Message
            $outcome.reasons += [string]$_.Exception.Message
        }
        # R13: a stop that left no phase-2 ledger leaves only phase 1's ACR (section 6).
        if (-not [IO.File]::Exists($LedgerPath) -or $result['plan'] -isnot [Collections.IDictionary]) {
            $outcome.cleanup = 'phase-1-only'
            $Record.cleanup = [ordered]@{ status = 'phase-1-only'; next = '-Mode Cleanup with phase 1''s manifest, ledger and baseline' }
            return $outcome
        }
        # Rulings 4 and 5: the export when cleanup requires one, then cleanup, under cleanup's own allowance.
        $cleanupStart = & $seam['Clock']
        try {
            $ledger = & $seam['ReadLedger'] $LedgerPath $result['plan']
            $export = $null
            if (& $seam['ExportRequired'] $result['plan'] $ledger $folder) {
                $export = Invoke-VLiteS8RehearsalExport $folder $result['plan'] $seam['Exporter']
                $Record.export = [ordered]@{ folder = $export['folder']; manifestSha256 = $export['manifestSha256']; blobs = $export['blobs']
                    bytes = $export['bytes'] }
            } else { $Record.export = [ordered]@{ required = $false } }
            $ended = Test-VLiteS8RehearsalExecutionsEnded $ledger
            $Record.observations = [ordered]@{ processesStopped = $ended; handlesClosed = $ended }
            $Record.cleanup = & $seam['Cleanup'] $result['plan'] $LedgerPath $BaselinePath $Transport $export $folder $ended $ended
            $outcome.cleanup = 'done'
        } catch {
            $Record.cleanupError = [string]$_.Exception.Message
            $outcome.cleanup = 'refused'
            $outcome.reasons += [string]$_.Exception.Message
        }
        $cleanupEnd = & $seam['Clock']
        if ($cleanupStart -is [DateTime] -and $cleanupEnd -is [DateTime]) {
            $seconds = [long][Math]::Floor($cleanupEnd.Subtract($cleanupStart).TotalSeconds)
            $Record.cleanupElapsedSeconds = $seconds
            $Record.cleanupOverrun = [long]$seconds -gt [long]$cleanupSeconds
        }
        return $outcome
    } catch {
        $Record.unexpected = [string]$_.Exception.Message
        $outcome.reasons += [string]$_.Exception.Message
        return $outcome
    } finally {
        $outcome.azureCalls = [int]$counter.calls
        # CR-R429-1: the transport's record of its re-sends, read once from the ARM transport itself, past the counter.
        try { $Record.transportRecord = ConvertTo-VLiteS8RunTransportRecord @(& $inner @{ action = 'TransportRecord' }) }
        catch { $Record.transportRecord = $null; $Record.transportRecordError = [string]$_.Exception.Message }
        $Record.outcome = $outcome
        try { $outcome.run = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RunRecordName $Record }
        catch { $outcome.reasons += [string]$_.Exception.Message }
    }
}
