#Requires -Version 5.1
<#
DD-009 S8 rehearsal, slice R2a (dd009-s8-rehearsal.md, under the coordinator's rulings of 2026-12-05, its section 8).

-Mode Rehearsal runs phase 2 to its planned stop, then the safety probes, the export of s8-evidence and cleanup, in one
process (ruling 2). Only the go (s8-go.ps1) for the candidate commit unlocks it (ruling 1), and it refuses without
-AttestExclusiveResourceGroup (ruling 6). The manifest's directory is the run's private folder (s8-evidence-dir.ps1,
ruling 11): owner-only, named by the run ID. Everything the rehearsal writes goes there, create-only.
- Pre-go lane 1, F1: the Go seam is not the only check. Each live sender (ARM, log and evidence) and phase 2's run-actor
  probe checks the go for Rehearsal at the candidate itself, before its first request or token, against the executing
  checkout and the real clock (Assert-VLiteS8LiveGo, qualify-disposable-writer.ps1). The export's GETs and cleanup
  need no go: cleanup must work after the go expires.
- The active window (ruling 12; protocol section 9's eight hours of active work per session) opens at phase 1's
  baseline capture. Every step of phase 2, and each step after it here, first checks the window (phase 2's -StepGate).
  A spent window is an unplanned stop: no new step starts. The export and cleanup still follow, under cleanup's own
  allowance, which is recorded and never enforced by cutting cleanup short.
- The planned stop is exactly one of two (section 1, "The go"). Without a producer policy approval, it is D4's checkpoint
  stop followed by a clean GET-only C4 collection (ruling 10): its evaluation CANDIDATE, with no finding at all. With
  one, it is the stop after a CANDIDATE foundation packet. Every other stop is unplanned, including a C4 refusal, a
  REFUSED or INCOMPLETE evaluation, or any finding.
- Phase 2's result is written to phase2-result.json first after the stop, and its SHA-256 is printed (ruling 7).
- The safety probes run only after a planned stop (ruling 3), under the eligibility the rehearsal issues there and
  nowhere else (R2b finding 4, New-VLiteS8ProbeEligibility): the checkpoint's with C4's clean GET-only verdict, the
  foundation's with its CANDIDATE packet. The window's gate runs before them ('probes') and before each probe target
  (lane 1, F6: 'probe-target-<n>'). Their records are written as safety-probe-<nn>.json. A probe stop, an eligibility
  refusal included, still goes on to the export and cleanup.
- The export (s8-evidence-export.ps1, ruling 4) goes into the run folder's next free export-<k> once cleanup requires
  one (Test-VLiteS8EvidenceExportRequired, s8-cleanup.ps1: the run actor's grant on s8-evidence read back proved).
  Cleanup (ruling 5, s8-cleanup.ps1) then takes the exporter's own result; before that grant, it exports the ledger,
  baseline and receipt to the run folder itself.
- Cleanup's controller observations are R2's: the harness's processes and handles are closed once phase 2 has unwound,
  and every step job's execution the ledger started must have ended. Otherwise R2 doesn't pass them, cleanup refuses,
  and the operator settles the run with -Mode Cleanup.
- A stop that left no phase-2 ledger leaves only phase 1's ACR: -Mode Cleanup settles it under phase 1's manifest.
- rehearsal.json records the stop, each step's time, the C4 summary, the probe records, the export and cleanup,
  whatever happened.
#>

if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
. (Join-Path $PSScriptRoot 's8-go.ps1')
. (Join-Path $PSScriptRoot 's8-evidence-dir.ps1')
. (Join-Path $PSScriptRoot 's8-evidence-export.ps1')
. (Join-Path $PSScriptRoot 's8-safety-probes.ps1')
# Ruling 5: S3's cleanup core and phase 1's postflight, which the rehearsal's cleanup and -Mode Cleanup call.
. (Join-Path $PSScriptRoot 's8-cleanup.ps1')

$script:VLiteS8RehearsalSchema = 'vlite.s8-rehearsal/1'
$script:VLiteS8RehearsalResultName = 'phase2-result.json'
$script:VLiteS8RehearsalRecordName = 'rehearsal.json'
$script:VLiteS8RehearsalExportLimit = 99
$script:VLiteS8RehearsalAttestRefusal = 'exclusive resource group write-use attestation required'
$script:VLiteS8RehearsalFolderRefusal = 's8_rehearsal_refused: the manifest''s directory is not the run''s private folder (owner-only, outside every checkout and named by the run ID, ruling 11)'
$script:VLiteS8RehearsalTimeStop = 's8_rehearsal_stop: the active window is spent (limits.activeSeconds since phase 1''s baseline capture, ruling 12); no new step starts'
$script:VLiteS8RehearsalNoReturn = 's8_rehearsal_stop: phase 2 returned without a stop'
$script:VLiteS8RehearsalC4Stop = 's8_rehearsal_stop: the GET-only C4 collection is {0} ({1}), so the stop is unplanned (ruling 10)'
$script:VLiteS8RehearsalResultStop = 's8_rehearsal_stop: phase 2''s result is not persisted, so the stop is unplanned (ruling 7)'
$script:VLiteS8RehearsalC4Results = @('CANDIDATE', 'REFUSED', 'INCOMPLETE')
$script:VLiteS8RehearsalSeamNames = @('Validate', 'Plan', 'Go', 'Clock', 'Sleep', 'Senders', 'PhaseTwo', 'C4', 'Probes',
    'ReadLedger', 'ExportRequired', 'Exporter', 'Cleanup')
$script:VLiteS8RehearsalRerunRefusal = 's8_rehearsal_refused: this run folder already holds a rehearsal; a rerun takes a new run ID (ruling 13)'
$script:VLiteS8RehearsalLedgerRefusal = 'the ledger file already exists; phase 2 never replaces one'
$script:VLiteS8RehearsalLedgerFolderRefusal = 's8_rehearsal_refused: the ledger is not a file directly in the run''s private folder (ruling 11)'
# The live functions each default seam calls, and under Rehearsal those the rehearsal calls itself: the probes'
# eligibility, never a seam, so always checked. Before phase 2 starts, a seam the caller doesn't replace must find all of
# them, each with the parameters the rehearsal passes it, so a rehearsal never creates what it can't then probe, export
# or clean up.
$script:VLiteS8RehearsalNeeds = [ordered]@{ Validate = @('Test-VLiteS8Inputs'); Plan = @('New-VLiteS8Plan'); Go = @('Test-VLiteS8Go')
    PhaseTwo = @('Invoke-VLiteS8PhaseTwo'); C4 = @('Invoke-VLiteS8C4Collect', 'Test-VLiteS8C4', 'New-VLiteS8FoundationExpected')
    Probes = @('Invoke-VLiteS8SafetyProbes', 'New-VLiteS8SafetyProbeSeams'); ReadLedger = @('Read-VLiteS8Ledger')
    ExportRequired = @('Test-VLiteS8EvidenceExportRequired'); Exporter = @('Export-VLiteS8Evidence'); Cleanup = @('Invoke-VLiteS8Cleanup')
    Rehearsal = @('New-VLiteS8ProbeEligibility', 'Revoke-VLiteS8ProbeEligibility') }
# The parameters the rehearsal passes each of those functions: one without them is not the function it was built for.
$script:VLiteS8RehearsalParameters = [ordered]@{
    'Invoke-VLiteS8PhaseTwo' = @('StepGate', 'AttestExclusiveResourceGroup', 'AllowNoProducerPolicy', 'Result', 'ActorProbe')
    'Invoke-VLiteS8SafetyProbes' = @('Plan', 'Ledger', 'Seams', 'Eligibility')
    'New-VLiteS8SafetyProbeSeams' = @('Transport', 'Persist', 'TargetGate')
    'New-VLiteS8ProbeEligibility' = @('Plan', 'StopMessage', 'C4') }

function Assert-VLiteS8RehearsalWired([Collections.IDictionary]$Seams, [Collections.IDictionary]$Needs) {
    $missing = [Collections.Generic.List[string]]::new()
    foreach ($seam in @($Needs.Keys)) {
        if ($null -ne $Seams -and $Seams.Contains($seam)) { continue }
        foreach ($name in @($Needs[$seam])) {
            if (-not (Test-Path -LiteralPath "Function:\$name")) { $missing.Add([string]$name); continue }
            $wanted = $script:VLiteS8RehearsalParameters[[string]$name]
            if ($null -eq $wanted) { continue }
            $parameters = (Get-Command -Name $name -CommandType Function).Parameters
            foreach ($parameter in @($wanted)) {
                if (-not $parameters.ContainsKey($parameter)) { $missing.Add("$name -$parameter") }
            }
        }
    }
    if ($missing.Count -gt 0) { throw ('s8_rehearsal_refused: not wired: ' + ($missing -join ', ')) }
}

function Get-VLiteS8RehearsalSeams([Collections.IDictionary]$Seams) {
    # The live parts, each replaceable by a test; an unknown name or a non-script-block refuses.
    $chosen = [ordered]@{
        Validate = { param($Inputs, [string]$InputRoot, $LocalState) Test-VLiteS8Inputs $Inputs $InputRoot $LocalState }
        Plan = { param($Inputs, [string]$InputRoot) New-VLiteS8Plan $Inputs $InputRoot }
        Go = { param([string]$Head, $Now) Test-VLiteS8Go -Repository $script:VLiteS8Repo -Head $Head -Mode 'Rehearsal' -Now $Now }
        Clock = { [DateTime]::UtcNow }
        Sleep = { param($Seconds) Start-Sleep -Seconds $Seconds }
        Senders = $script:VLiteS8PhaseTwoSenders
        PhaseTwo = { param([hashtable]$Arguments) Invoke-VLiteS8PhaseTwo @Arguments }
        C4 = ${function:Invoke-VLiteS8RehearsalC4}
        Probes = {
            param($Plan, $Ledger, [scriptblock]$Transport, [scriptblock]$Persist, [scriptblock]$TargetGate, $Eligibility)
            Invoke-VLiteS8SafetyProbes -Plan $Plan -Ledger $Ledger -Eligibility $Eligibility `
                -Seams (New-VLiteS8SafetyProbeSeams -Transport $Transport -Persist $Persist -TargetGate $TargetGate)
        }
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
            if ([Array]::IndexOf([string[]]$script:VLiteS8RehearsalSeamNames, [string]$key) -lt 0 -or $Seams[$key] -isnot [scriptblock]) {
                throw "s8_rehearsal_refused: seam $key"
            }
            $chosen[[string]$key] = $Seams[$key]
        }
    }
    return $chosen
}

function Assert-VLiteS8RunFolder([string]$InputRoot, $RunId, [string]$Refusal) {
    # Ruling 11, at admission (pre-go lane 1, F4): the manifest's directory is the run's private folder, admitted as its
    # creation admits it (Assert-VLiteS8EvidenceFolderAdmitted, s8-evidence-dir.ps1: a canonical local path, no link or
    # .git on it or any ancestor, so outside every checkout, and the exact owner-only ACL), and named by the run ID.
    # Rehearsal and Image both admit their folder here. Returns its full path.
    if ($RunId -isnot [string] -or [string]::IsNullOrEmpty($InputRoot)) { throw $Refusal }
    try { $full = Assert-VLiteS8EvidenceFolderAdmitted -Path $InputRoot } catch { throw $Refusal }
    if (-not [string]::Equals([IO.Path]::GetFileName($full), $RunId, [StringComparison]::Ordinal)) { throw $Refusal }
    return $full
}

function Assert-VLiteS8RunFile([string]$Folder, [string]$Path, [string]$Refusal) {
    # Pre-go lane 1, F4: a path the operator names for a mode to write is a file directly in the admitted run folder, with
    # an evidence name and no link (Assert-VLiteS8EvidenceFileAdmitted). Returns its full path, the one the mode then uses.
    try {
        if ([string]::IsNullOrWhiteSpace($Path)) { throw 'missing' }
        return (Assert-VLiteS8EvidenceFileAdmitted -Folder $Folder -Path ([IO.Path]::GetFullPath($Path)))
    } catch { throw $Refusal }
}

function Assert-VLiteS8RehearsalFolder([string]$InputRoot, $Inputs) {
    # Ruling 11: the manifest's directory is the run's private folder, owner-only and named by its run ID.
    $runId = $null
    if ($Inputs -is [Collections.IDictionary]) { $runId = $Inputs['runId'] }
    return (Assert-VLiteS8RunFolder $InputRoot $runId $script:VLiteS8RehearsalFolderRefusal)
}

function Test-VLiteS8RehearsalApproval($Inputs) {
    # The approval's presence decides the planned stop; its validity is phase 2's (h-wiring D4).
    foreach ($key in @($Inputs.Keys)) {
        if ([string]::Equals([string]$key, 'producerPolicyApproval', [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Get-VLiteS8RehearsalWindowStart([string]$BaselinePath, $Plan) {
    # Ruling 12 opens the window at phase 1's baseline capture, just before the run's first create, so it covers the run
    # ACR's whole life. The baseline is the one the image receipt binds, read once and checked by its hash.
    $full = Assert-VLiteS8ExternalPath $BaselinePath 'baseline' -MustExist
    $bytes = [IO.File]::ReadAllBytes($full)
    if ($Plan -isnot [Collections.IDictionary] -or $Plan['baseline'] -isnot [Collections.IDictionary] -or
        -not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Plan['baseline']['sha256'], [StringComparison]::Ordinal)) {
        throw 'baseline file is not the phase-1 baseline the image receipt binds'
    }
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
        if ($text.Length -gt 0 -and [int]$text[0] -eq 0xfeff) { $text = $text.Substring(1) }
        $captured = (ConvertFrom-VLiteS8Json $text)['capturedAtUtc']
        if ($captured -isnot [string]) { throw 'capturedAtUtc' }
        $start = [DateTimeOffset]::ParseExact($captured, 'o', [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None)
    } catch { throw 's8_rehearsal_refused: the baseline''s capturedAtUtc is not a round-trip time' }
    return $start.UtcDateTime
}

function New-VLiteS8RehearsalGate([DateTime]$StartUtc, [long]$ActiveSeconds, [scriptblock]$Clock,
    [Collections.Generic.List[object]]$Steps) {
    # Ruling 12: each new step first checks the time since the window opened against limits.activeSeconds, and a spent
    # window throws before the step starts. Every check is kept, admitted or not.
    if ([long]$ActiveSeconds -le 0 -or [int]$StartUtc.Kind -ne [int][DateTimeKind]::Utc -or $null -eq $Clock -or $null -eq $Steps) {
        throw 's8_rehearsal_refused: window'
    }
    $stop = $script:VLiteS8RehearsalTimeStop
    return {
        param([string]$Step)
        $now = & $Clock
        if ($now -isnot [DateTime] -or [int]$now.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_rehearsal_refused: clock' }
        $elapsed = [long][Math]::Floor($now.Subtract($StartUtc).TotalSeconds)
        $admitted = [long]$elapsed -lt [long]$ActiveSeconds
        $Steps.Add([ordered]@{ step = $Step; atUtc = $now.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
            elapsedSeconds = $elapsed; admitted = $admitted })
        if (-not $admitted) { throw $stop }
    }.GetNewClosure()
}

function Get-VLiteS8RehearsalStopKind([string]$Message, [bool]$Approval) {
    # Section 1, "The go": the planned stop is exactly one of two, and it depends on the approval; anything else is
    # unplanned. The checkpoint stop is planned only once C4's GET-only collection is clean (ruling 10).
    if (-not $Approval -and [string]::Equals($Message, $script:VLiteS8NoPolicyCheckpoint, [StringComparison]::Ordinal)) {
        return 'checkpoint'
    }
    if ($Approval -and [string]::Equals($Message, $script:VLiteS8AfterFoundation, [StringComparison]::Ordinal)) {
        return 'foundation'
    }
    return 'unplanned'
}

function Invoke-VLiteS8RehearsalC4($Inputs, $Result, [string]$LedgerPath, [scriptblock]$Transport, [scriptblock]$EvidenceSend,
    [scriptblock]$Sleep) {
    # Ruling 10: without an approval, after D4's checkpoint stop, the GET-only collection over the ledger the checkpoint
    # retained, and its evaluation. Its objects are published create-only in s8-evidence, as the foundation's are.
    # Returns the scan count, the evaluation's result and its finding codes; a collection refusal throws, and so does an
    # evaluation of another shape.
    $plan = $Result['plan']
    $bytes = [IO.File]::ReadAllBytes((Assert-VLiteS8ExternalPath $LedgerPath 'ledger' -MustExist))
    if (-not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Result['checkpoint']['ledger']['raw_sha256'], [StringComparison]::Ordinal)) {
        throw $script:VLiteS8LedgerMoved
    }
    $expected = New-VLiteS8FoundationExpected $plan $Inputs $Result
    $records = Get-VLiteS8LatestByResource (Read-VLiteS8Ledger $LedgerPath $plan)
    $retention = New-VLiteS8C4Retention (New-VLiteS8EvidencePublisher (Get-VLiteS8EvidenceTarget $plan) $EvidenceSend $Sleep)
    $state = @{ Send = (New-VLiteS8FoundationSend (New-VLiteS8RawReader $Transport)); Publish = $retention.Publish }
    $observations = Invoke-VLiteS8C4Collect $state $expected
    # Test-VLiteS8C4 returns one evaluation, @{ result; findings; bypass }: the codes are its findings', never its own.
    $evaluation = Test-VLiteS8C4 $observations $expected $records
    if ($evaluation -isnot [Collections.IDictionary] -or $evaluation['result'] -isnot [string] -or
        [Array]::IndexOf([string[]]$script:VLiteS8RehearsalC4Results, [string]$evaluation['result']) -lt 0 -or
        $evaluation['findings'] -isnot [Collections.IList]) { throw 's8_rehearsal_refused: C4''s evaluation has another shape' }
    $codes = [Collections.Generic.List[string]]::new()
    foreach ($finding in $evaluation['findings']) {
        if ($finding -isnot [Collections.IDictionary] -or $finding['code'] -isnot [string] -or [string]::IsNullOrEmpty($finding['code'])) {
            throw 's8_rehearsal_refused: C4''s evaluation has another shape'
        }
        if (-not $codes.Contains([string]$finding['code'])) { $codes.Add([string]$finding['code']) }
    }
    return [ordered]@{ scans = @($observations.scans).Count; result = [string]$evaluation['result']; codes = [string[]]$codes.ToArray() }
}

function ConvertTo-VLiteS8RehearsalPlain($Value, [int]$Depth, [long[]]$Budget) {
    # Maps, lists, text, numbers, booleans and times only, at most 64 deep and Budget values in all. Anything else refuses
    # at once: ConvertTo-VLiteS8Canonical hands other objects to ConvertTo-Json, whose walk of a script block never ends,
    # and a rehearsal must always reach cleanup.
    $Budget[0] = [long]$Budget[0] - 1
    if ([long]$Budget[0] -lt 0 -or [int]$Depth -gt 64) { throw 's8_rehearsal_refused: unserializable: too large or too deep' }
    if ($null -eq $Value -or $Value -is [string] -or $Value -is [bool]) { return ,$Value }
    if ($Value -is [char] -or $Value -is [Enum] -or $Value -is [Guid]) { return ([string]$Value) }
    if ($Value -is [DateTime] -or $Value -is [DateTimeOffset]) { return $Value.ToString('o', [Globalization.CultureInfo]::InvariantCulture) }
    $code = [int][Type]::GetTypeCode($Value.GetType())
    if ($code -ge 5 -and $code -le 15) { return ,$Value }
    if ($Value -is [Collections.IDictionary] -or $Value -is [Management.Automation.PSCustomObject]) {
        $map = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
        if ($Value -is [Collections.IDictionary]) {
            foreach ($key in @($Value.Keys)) {
                if ($key -isnot [string]) { throw 's8_rehearsal_refused: unserializable: a map key is not text' }
                $map[$key] = ConvertTo-VLiteS8RehearsalPlain $Value[$key] ($Depth + 1) $Budget
            }
        } else {
            foreach ($property in $Value.PSObject.Properties) {
                $map[[string]$property.Name] = ConvertTo-VLiteS8RehearsalPlain $property.Value ($Depth + 1) $Budget
            }
        }
        return ,$map
    }
    if ($Value -is [byte[]]) {
        # Raw bytes (the checkpoint's incarnations) as their base64, length and SHA-256.
        return [ordered]@{ base64 = [Convert]::ToBase64String($Value); length = $Value.Length; sha256 = (Get-VLiteS8Sha256 $Value) }
    }
    if ($Value -is [Collections.IList]) {
        $items = [object[]]::new($Value.Count)
        for ($i = 0; $i -lt $Value.Count; $i++) { $items[$i] = ConvertTo-VLiteS8RehearsalPlain $Value[$i] ($Depth + 1) $Budget }
        return ,$items
    }
    throw ('s8_rehearsal_refused: unserializable ' + $Value.GetType().FullName)
}

function Write-VLiteS8RehearsalJson([string]$Directory, [string]$Name, $Value) {
    # Canonical JSON of the plain form, create-only in the run folder. Returns its SHA-256.
    $plain = ConvertTo-VLiteS8RehearsalPlain $Value 0 ([long[]]@(1000000))
    $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes((ConvertTo-VLiteS8Canonical $plain))
    return (Write-VLiteS8EvidenceFile -Directory $Directory -Name $Name -Bytes $bytes)
}

function New-VLiteS8RehearsalProbePersist([string]$Directory, [Collections.Generic.List[object]]$Written) {
    # Each probe record goes create-only into the run folder as safety-probe-<nn>.json before the probe acts on it.
    $write = ${function:Write-VLiteS8RehearsalJson}
    return {
        param($Record)
        $name = 'safety-probe-' + ($Written.Count + 1).ToString('00', [Globalization.CultureInfo]::InvariantCulture) + '.json'
        $sha = & $write $Directory $name $Record
        $Written.Add([ordered]@{ name = $name; sha256 = $sha; type = [string]$Record['type']; kind = [string]$Record['kind']
            outcome = [string]$Record['outcome'] })
        return $sha
    }.GetNewClosure()
}

function New-VLiteS8RehearsalExportFolder([string]$Directory) {
    # The run folder's next free export-<k>, which inherits the folder's owner-only rule.
    for ($k = 1; [int]$k -le [int]$script:VLiteS8RehearsalExportLimit; $k++) {
        $name = 'export-' + $k.ToString([Globalization.CultureInfo]::InvariantCulture)
        $path = [IO.Path]::Combine($Directory, $name)
        if (-not ([IO.Directory]::Exists($path) -or [IO.File]::Exists($path))) {
            $null = [IO.Directory]::CreateDirectory($path)
            return [ordered]@{ name = $name; path = $path }
        }
    }
    throw 's8_rehearsal_refused: no free export folder'
}

function Get-VLiteS8RehearsalLatestExport([string]$Directory) {
    # The newest complete export, in the exporter's result shape: the highest export-<k> whose
    # s8-evidence-export\manifest.json exists, with its hash and the counts it lists, or none. Cleanup checks it in full.
    for ($k = $script:VLiteS8RehearsalExportLimit; $k -ge 1; $k--) {
        $name = 'export-' + $k.ToString([Globalization.CultureInfo]::InvariantCulture)
        $manifest = [IO.Path]::Combine([IO.Path]::Combine([IO.Path]::Combine($Directory, $name), 's8-evidence-export'), 'manifest.json')
        if ([IO.File]::Exists($manifest)) {
            $bytes = [IO.File]::ReadAllBytes($manifest)
            $counts = $null
            try { $counts = (ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($bytes)))['counts'] } catch { $counts = $null }
            if ($counts -isnot [Collections.IDictionary]) { $counts = @{} }
            return [ordered]@{ manifestPath = $manifest; manifestSha256 = (Get-VLiteS8Sha256 $bytes); blobs = $counts['blobs']
                bytes = $counts['bytes']; classes = $counts['classes']; folder = $name }
        }
    }
    return $null
}

function Invoke-VLiteS8RehearsalExport([string]$Directory, $Plan, [scriptblock]$Exporter) {
    # Ruling 4, before cleanup: s8-evidence's objects and their manifest, in the run folder's next free export-<k>.
    # Returns the exporter's own result, which cleanup checks against the plan's evidence target, with the folder.
    $folder = New-VLiteS8RehearsalExportFolder $Directory
    $export = & $Exporter (Get-VLiteS8EvidenceTarget $Plan) $folder['path']
    if ($export -isnot [Collections.IDictionary] -or $export['manifestSha256'] -isnot [string] -or
        $export['manifestSha256'] -cnotmatch '\A[0-9a-f]{64}\z' -or $export['manifestPath'] -isnot [string]) {
        throw 's8_rehearsal_refused: the export returned no manifest'
    }
    $export['folder'] = $folder['name']
    return $export
}

$script:VLiteS8CleanupExporter = { param($Target, [string]$OutputRoot) Export-VLiteS8Evidence -Target $Target -OutputRoot $OutputRoot }
# Invoke-VLiteS8Cleanup's refusal when it requires the exporter's export and has none (Stop-VLiteS8Cleanup 'export-missing').
$script:VLiteS8CleanupExportMissing = 's8_cleanup_refused: export-missing ('
# T2-1 (coordinator, batch 73): the one exporter failure the newest complete export stands in for. Once cleanup has
# removed the run actor's grant on s8-evidence, the exporter's first request, the container list, answers 403.
$script:VLiteS8CleanupGrantGone = 's8_evidence_export_refused: http 403'
$script:VLiteS8CleanupFolderRefusal = 's8_cleanup_refused: folder (the manifest''s directory is not the run''s private folder: owner-only, outside every checkout and named by the run ID, ruling 11)'

function Invoke-VLiteS8CleanupCommand {
    # -Mode Cleanup (ruling 5): S3's Invoke-VLiteS8Cleanup over the run's files, phase 1's or phase 2's by the manifest's
    # schema, from a new process. It is the only cleanup the command line runs: the export assertions come from the export
    # cleanup checks itself, never from the operator. The manifest's directory is the run's private folder (ruling 11), the
    # folder the export goes into or is read from: it is admitted first, as Image and the rehearsal admit theirs
    # (Assert-VLiteS8RunFolder; T2-1, batch 73). Cleanup first runs with no export, so each of its checks before the
    # export (the operator's observations and attestations, the ledger, baseline and receipt) refuses before any export
    # or Azure call. Exactly when it then refuses export-missing (Test-VLiteS8EvidenceExportRequired holds there, and it
    # has written and called nothing), this exports s8-evidence into the next free export-<k> and runs it again with the
    # exporter's result. Only when that export fails because the run actor's grant is gone (the list's 403, matched
    # exactly) does it take the newest complete export there instead, which cleanup then checks in full; any other export
    # failure refuses, so cleanup does not start and the run stays up for review (T2-1). The operator's observations and
    # attestations pass through unchanged; R2a's in-process call never attests an absence.
    param($Inputs, [string]$InputRoot, [scriptblock]$Transport, [string]$LedgerPath, [string]$BaselinePath, [string]$ReceiptPath,
        [string[]]$AttestAbsent, [switch]$ProcessesStopped, [switch]$HandlesClosed, [scriptblock]$Exporter = $script:VLiteS8CleanupExporter,
        [scriptblock]$Clock = { [DateTimeOffset]::UtcNow })
    $counter = @{ calls = 0 }
    $result = @{ status = 'S8_REFUSED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @(); cleanup = [ordered]@{} }
    try {
        $plan = Get-VLiteS8CleanupPlan $Inputs $InputRoot
        $result.cleanup = [ordered]@{ phase = (Get-VLiteS8CleanupPhase $plan); runId = $plan.runId; planSha256 = $plan.planSha256 }
        $folder = Assert-VLiteS8RunFolder $InputRoot $plan.runId $script:VLiteS8CleanupFolderRefusal
        if ($null -eq $Transport) { Stop-VLiteS8Cleanup 'transport' 'no Azure transport' }
        $arguments = @{ Plan = $plan; LedgerPath = $LedgerPath; BaselinePath = $BaselinePath; Transport = (New-VLiteS8CountingTransport $Transport $counter)
            EvidenceDirectory = $folder; ReceiptPath = $ReceiptPath; AttestAbsent = $AttestAbsent; ProcessesStopped = $ProcessesStopped.IsPresent
            HandlesClosed = $HandlesClosed.IsPresent; Clock = $Clock }
        try { $result.cleanup = Invoke-VLiteS8Cleanup @arguments -Export $null }
        catch {
            if (-not ([string]$_.Exception.Message).StartsWith($script:VLiteS8CleanupExportMissing, [StringComparison]::Ordinal)) { throw }
            $export = $null
            try { $export = Invoke-VLiteS8RehearsalExport $folder $plan $Exporter }
            catch {
                $failed = $_.Exception.Message
                if (-not [string]::Equals($failed, $script:VLiteS8CleanupGrantGone, [StringComparison]::Ordinal)) {
                    Stop-VLiteS8Cleanup 'export' "$failed; cleanup did not start, and the run stays up"
                }
                $export = Get-VLiteS8RehearsalLatestExport $folder
                if ($null -eq $export) { Stop-VLiteS8Cleanup 'export' "$failed; and the run folder holds no complete export" }
            }
            $result.cleanup = Invoke-VLiteS8Cleanup @arguments -Export $export
        }
        $result.status = 'S8_CLEANUP_DONE'
    } catch { $result.reasons = @($_.Exception.Message) }
    $result.azureCalls = [int]$counter.calls
    return $result
}

function Test-VLiteS8RehearsalSucceeded($Result) {
    # The command line's exit code: a rehearsal succeeds only at its planned stop, with its probes and cleanup done, and
    # with phase 2's result and its own record both persisted, each by its SHA-256 (lane 1, F5).
    if ($Result -isnot [Collections.IDictionary]) { return $false }
    foreach ($name in 'phase2Result', 'rehearsal') {
        if ($Result[$name] -isnot [string] -or $Result[$name] -cnotmatch '\A[0-9a-f]{64}\z') { return $false }
    }
    $expected = [ordered]@{ status = 'S8_REHEARSAL_STOPPED'; stop = 'planned'; probes = 'done'; cleanup = 'done' }
    foreach ($name in @($expected.Keys)) {
        if ($Result[$name] -isnot [string] -or -not [string]::Equals($Result[$name], $expected[$name], [StringComparison]::Ordinal)) { return $false }
    }
    return $true
}

function Test-VLiteS8RehearsalExecutionsEnded($Ledger) {
    # A controller observation for cleanup: every step job execution the ledger started has ended.
    foreach ($record in @($Ledger)) {
        if ($record -isnot [Collections.IDictionary]) { return $false }
        $status = $record['executionStatus']
        if ($null -ne $status -and ($status -isnot [string] -or
                [Array]::IndexOf([string[]]$script:VLiteS8ArmExecutionEnded, [string]$status) -lt 0)) { return $false }
    }
    return $true
}

function ConvertTo-VLiteS8RehearsalSeconds($Value, [string]$Name) {
    # A limit in whole seconds, rounded down so a cap is never exceeded by rounding; any number New-VLiteS8Plan admits.
    if (-not ($Value -is [int] -or $Value -is [long] -or $Value -is [double] -or $Value -is [decimal]) -or [double]$Value -le 0) {
        throw "s8_rehearsal_refused: limits.$Name"
    }
    return [long][Math]::Floor([double]$Value)
}

function Invoke-VLiteS8Rehearsal {
    # -Mode Rehearsal's work, offline-testable: every live part is a seam. Returns the CLI's result. rehearsal.json is
    # written whatever happens after phase 2 starts; Record holds the same, for a caller that catches.
    param($Inputs, [string]$InputRoot, [Collections.IDictionary]$LocalState, [scriptblock]$Transport, [string]$LedgerPath,
        [string]$BaselinePath, [switch]$AttestExclusiveResourceGroup, [Collections.IDictionary]$Seams = @{},
        [Collections.IDictionary]$Record = [ordered]@{})
    $seam = Get-VLiteS8RehearsalSeams $Seams
    if (-not $AttestExclusiveResourceGroup) { throw $script:VLiteS8RehearsalAttestRefusal }
    Assert-VLiteS8RehearsalWired $Seams $script:VLiteS8RehearsalNeeds
    $folder = Assert-VLiteS8RehearsalFolder $InputRoot $Inputs
    foreach ($name in @($script:VLiteS8RehearsalResultName, $script:VLiteS8RehearsalRecordName)) {
        $path = [IO.Path]::Combine($folder, $name)
        if ([IO.File]::Exists($path) -or [IO.Directory]::Exists($path)) { throw $script:VLiteS8RehearsalRerunRefusal }
    }
    # Phase 2 refuses an existing ledger too; refusing here keeps cleanup off another run's ledger.
    if ([string]::IsNullOrEmpty($LedgerPath) -or (Test-Path -LiteralPath $LedgerPath)) { throw $script:VLiteS8RehearsalLedgerRefusal }
    # Pre-go lane 1, F4: phase 2's ledger, the one path the operator names for the rehearsal to write, sits in the run
    # folder too (section 7).
    $LedgerPath = Assert-VLiteS8RunFile $folder $LedgerPath $script:VLiteS8RehearsalLedgerFolderRefusal
    $validation = & $seam['Validate'] $Inputs $InputRoot $LocalState
    if ($validation -isnot [Collections.IDictionary] -or $validation['Valid'] -isnot [bool]) { throw 's8_rehearsal_refused: validation' }
    if (-not $validation['Valid']) { throw (@($validation['Reasons']) -join '; ') }
    $go = & $seam['Go'] ([string]$Inputs['candidateSha']) (& $seam['Clock'])
    $plan = & $seam['Plan'] $Inputs $InputRoot
    $start = Get-VLiteS8RehearsalWindowStart $BaselinePath $plan
    $approval = Test-VLiteS8RehearsalApproval $Inputs
    $activeSeconds = ConvertTo-VLiteS8RehearsalSeconds $Inputs['limits']['activeSeconds'] 'activeSeconds'
    $cleanupSeconds = ConvertTo-VLiteS8RehearsalSeconds $Inputs['limits']['cleanupSeconds'] 'cleanupSeconds'
    $steps = [Collections.Generic.List[object]]::new()
    $gate = New-VLiteS8RehearsalGate $start $activeSeconds $seam['Clock'] $steps
    # Pre-go lane 1, F1: the live senders and phase 2's run-actor probe check the go for Rehearsal at the candidate
    # themselves, before their first request or token, whatever the Go seam answered.
    $candidate = [string]$Inputs['candidateSha']
    $built = @(& $seam['Senders'] 'Rehearsal' $candidate)
    if ($built.Count -ne 1 -or $built[0] -isnot [Collections.IDictionary] -or $built[0]['Log'] -isnot [scriptblock] -or
        $built[0]['Evidence'] -isnot [scriptblock]) { throw 'phase 2 needs its log and evidence senders' }
    $built = $built[0]
    $liveProbe = $script:VLiteS8ActorProbe
    $actorProbe = { & $liveProbe 'Rehearsal' $candidate }.GetNewClosure()
    $Record.schema = $script:VLiteS8RehearsalSchema
    $Record.runId = [string]$Inputs['runId']
    $Record.go = $go
    $Record.approval = $approval
    $Record.windowStartUtc = $start.ToString('yyyy-MM-ddTHH:mm:ssZ', [Globalization.CultureInfo]::InvariantCulture)
    $Record.activeSeconds = $activeSeconds
    $Record.cleanupSeconds = $cleanupSeconds
    $Record.steps = $steps
    # azureCalls counts the ARM transport's requests, as Postflight's does; the log and evidence senders' are not counted.
    $counter = @{ calls = 0 }
    $inner = $Transport
    $Transport = { param([Collections.IDictionary]$Request) $counter.calls++; & $inner $Request }.GetNewClosure()
    $result = @{}
    $outcome = [ordered]@{ status = 'S8_REHEARSAL_STOPPED'; qualification = 'INCOMPLETE'; azureCalls = 0; reasons = @()
        exclusiveResourceGroup = $true; stop = 'unplanned'; probes = 'not run'; cleanup = 'not run' }
    try {
        try {
            $senders = { $built }.GetNewClosure()
            $null = & $seam['PhaseTwo'] @{ Inputs = $Inputs; InputRoot = $InputRoot; LocalState = $LocalState; Transport = $Transport
                LedgerPath = $LedgerPath; BaselinePath = $BaselinePath; Senders = $senders; ActorProbe = $actorProbe; Clock = $seam['Clock']
                Sleep = $seam['Sleep']; StepGate = $gate; AllowNoProducerPolicy = (-not $approval); AttestExclusiveResourceGroup = $true
                Result = $result }
            $message = $script:VLiteS8RehearsalNoReturn
        } catch { $message = $_.Exception.Message }
        $stop = [ordered]@{ message = $message; kind = (Get-VLiteS8RehearsalStopKind $message $approval); planned = $false }
        $Record.stop = $stop
        $outcome.reasons = @($message)
        # Ruling 7: phase 2's result, first after the stop. Unless it is persisted, the stop is unplanned (lane 1, F5): no
        # C4 collection and no probe follows, though the export and cleanup still do.
        $persisted = $false
        try {
            $Record.phase2ResultSha256 = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RehearsalResultName $result
            $outcome.phase2Result = $Record.phase2ResultSha256
            $persisted = $true
        } catch {
            $Record.phase2ResultError = $_.Exception.Message
            $outcome.reasons += @($_.Exception.Message, $script:VLiteS8RehearsalResultStop)
        }
        if ($persisted -and [string]::Equals($stop.kind, 'checkpoint', [StringComparison]::Ordinal)) {
            try {
                & $gate 'c4'
                $c4 = & $seam['C4'] $Inputs $result $LedgerPath $Transport $built['Evidence'] $seam['Sleep']
                $Record.c4 = $c4
                # Planned only for a CANDIDATE evaluation without a single finding; any other result or finding is recorded.
                $c4Codes = @($c4['codes'])
                if ([string]::Equals([string]$c4['result'], 'CANDIDATE', [StringComparison]::Ordinal) -and $c4Codes.Count -eq 0) { $stop.planned = $true }
                else {
                    $listed = 'no finding'
                    if ($c4Codes.Count -gt 0) { $listed = $c4Codes -join ', ' }
                    $outcome.reasons += ($script:VLiteS8RehearsalC4Stop -f [string]$c4['result'], $listed)
                }
            } catch {
                $Record.c4 = [ordered]@{ refused = $_.Exception.Message }
                $outcome.reasons += $_.Exception.Message
            }
        } elseif ($persisted -and [string]::Equals($stop.kind, 'foundation', [StringComparison]::Ordinal)) { $stop.planned = $true }
        if ($stop.planned) { $outcome.stop = 'planned' }
        # Ruling 3: the probes only after a planned stop; a probe stop still goes on to the export and cleanup.
        $runProbes = $stop.planned
        if ($runProbes) {
            $written = [Collections.Generic.List[object]]::new()
            $Record.probes = [ordered]@{ records = $written; stopped = $false }
            $eligibility = $null
            try {
                & $gate 'probes'
                $probeLedger = & $seam['ReadLedger'] $LedgerPath $result['plan']
                # R2b finding 4: the probes' eligibility, issued here only, at the planned stop and for its exact message:
                # the checkpoint's with C4's clean verdict, the foundation's with its CANDIDATE packet. It is this process's
                # alone and single-use; the runner claims and spends it, and the finally withdraws one it didn't spend.
                $verdict = $result['foundation']
                if ([string]::Equals($stop.kind, 'checkpoint', [StringComparison]::Ordinal)) { $verdict = $c4 }
                $eligibility = New-VLiteS8ProbeEligibility -Plan $result['plan'] -StopMessage $message -C4 $verdict
                $Record.probes.eligibility = [string]$eligibility['stop']
                # Lane 1, F6: the window's gate before each probe target too, as before each step of phase 2.
                $targetGate = { param($Target) & $gate ('probe-target-' + [string]$Target['index']) }.GetNewClosure()
                $null = & $seam['Probes'] $result['plan'] $probeLedger $Transport (New-VLiteS8RehearsalProbePersist $folder $written) `
                    $targetGate $eligibility
                $outcome.probes = 'done'
            } catch {
                $Record.probes.stopped = $true
                $Record.probes.message = $_.Exception.Message
                $outcome.probes = 'stopped'
                $outcome.reasons += $_.Exception.Message
            } finally { Revoke-VLiteS8ProbeEligibility $eligibility }
        }
        # A stop that left no phase-2 ledger leaves only phase 1's ACR (section 6).
        if ([string]::IsNullOrEmpty($LedgerPath) -or -not [IO.File]::Exists($LedgerPath) -or $result['plan'] -isnot [Collections.IDictionary]) {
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
                $Record.export = [ordered]@{ folder = $export['folder']; manifestSha256 = $export['manifestSha256']
                    blobs = $export['blobs']; bytes = $export['bytes'] }
            } else { $Record.export = [ordered]@{ required = $false } }
            $ended = Test-VLiteS8RehearsalExecutionsEnded $ledger
            $Record.observations = [ordered]@{ processesStopped = $ended; handlesClosed = $ended }
            $Record.cleanup = & $seam['Cleanup'] $result['plan'] $LedgerPath $BaselinePath $Transport $export $folder $ended $ended
            $outcome.cleanup = 'done'
        } catch {
            $Record.cleanupError = $_.Exception.Message
            $outcome.cleanup = 'refused'
            $outcome.reasons += $_.Exception.Message
        }
        $seconds = [long][Math]::Floor((& $seam['Clock']).Subtract($cleanupStart).TotalSeconds)
        $Record.cleanupElapsedSeconds = $seconds
        $Record.cleanupOverrun = [long]$seconds -gt [long]$cleanupSeconds
        return $outcome
    } finally {
        $outcome.azureCalls = [int]$counter.calls
        $Record.outcome = $outcome
        try { $outcome.rehearsal = Write-VLiteS8RehearsalJson $folder $script:VLiteS8RehearsalRecordName $Record }
        catch { $outcome.reasons += $_.Exception.Message }
    }
}
