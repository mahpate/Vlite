#Requires -Version 5.1
<#
DD-009 S8 campaign: the scenario driver (dd009-s8-campaign.md, accepted with the coordinator's rulings of 2026-12-05 and
2026-12-06).
After -Mode Run's phase 2 ends with a CANDIDATE foundation packet, it drives the live and refusal rows of the scenario
table (dd009-s8-readiness.md section 6), in the order the run observes them. Every Azure effect goes through an injected
seam, so its suite runs offline.

ConvertFrom-VLiteS8CampaignRefusal Log         -> a writer's startup refusal line (WriterAuthority::refusal_line), or $null
ConvertFrom-VLiteS8CampaignPollFailed Log      -> a failed control-state poll's event line (control_state.rs Feed::poll_once; M11), or $null
ConvertFrom-VLiteS8CampaignAdmission Log       -> an S3 data-latch event line (writer_fence.rs archive_event), or $null
Get-VLiteS8CampaignConsoleQuery App Markers    -> the console query: an app's lines that start with the markers
ConvertFrom-VLiteS8CampaignConsole Rows App Identity -> the console rows, checked, classified and in log order
Add-VLiteS8CampaignEvidence Holder Answer      -> an answer's evidence joined to its holder's, in call order (section 3)
Invoke-VLiteS8CampaignSeam Holder Seam Request -> one seam call, its answer's evidence joined; its throw never caught (X1)
Get-VLiteS8CampaignSeedRows Lines SeedWindow [-Lowering] -> S8-03-authority-missing and S8-03-seed-claimed (AD-C1), or what lowers them (D-N4)
Invoke-VLiteS8CampaignSeedRefusals Context Seams [Holder] -> rows 1 and 2's poll (AD-C2), and the clock after its last read (D-N4)
Update-VLiteS8CampaignSeedRows Seed Lines Read By -> rows 1 and 2 lowered by a later read's lines before b (D-N4)
Test-VLiteS8CampaignApp App Role Plan          -> S8-02's rules on one app's live ARM readback: its violations, or $null when unreadable
Get-VLiteS8CampaignS802 Apps Plan Lines Capacity -> S8-02: the ARM projections and the capacity file
Get-VLiteS8CampaignRevision Read App Image     -> an app's one active revision from its revisions list, and its image
Get-VLiteS8CampaignReplicas Read Revision      -> a revision's replicas and their containers
Get-VLiteS8CampaignReady Replicas Before       -> the ready containers, those ready before the fault and the others
Test-VLiteS8CampaignSettled Replicas           -> G: w0 settled: a replica listed, each with a container, every one ready
Get-VLiteS8CampaignWindowVerdict Lines From Serving -> S8-01's window: its claims, and lines that may hide one
Invoke-VLiteS8CampaignFault Context Seams Fault [Sink] [-Settle] -> one S8-01 repetition on w0 (AD-C4, the review of 73b32006; G)
ConvertFrom-VLiteS8CampaignExecutions Read     -> a request job's executions listing: listed (its names), absent (404) or unreadable
Get-VLiteS8CampaignDriverRow Ledger Executions [Unreadable] [Probe] -> campaign-driver: every drv execution the run started
New-VLiteS8CampaignRows Landed                 -> the table's rows, with each row the campaign never drives already decided
ConvertFrom-VLiteS8CampaignReport Line Tenant Identity -> transfer-report's acknowledgement and six target fields (amendment A)
New-VLiteS8CampaignTransferRequest Report Plan Digest Key -> xfer's TransferRequest, its canonical bytes
ConvertFrom-VLiteS8CampaignWork Line           -> work's drv-work line (amendment A), or $null
Get-VLiteS8CampaignWorkOutcome Step Read Op Tenant -> one work or suffix run: landed, blocked, unknown, refused or unreadable
Get-VLiteS8CampaignStepRefusalQuery Job Exec   -> AD-C9: a Failed xfer's or stage's {"error"} line query
Invoke-VLiteS8CampaignTransfer Context Seams State Steps -> rows 5-8: xfer, work (T) with w0's readiness, stage, suffix
Get-VLiteS8CampaignS803 Transfer Lines         -> S8-03, its receipt line when it passes, and whether its FAIL stands (ruling 6)
Update-VLiteS8CampaignS803 Row Sweep           -> S8-03 judged again through S8-01's final sweep (N2)
Split-VLiteS8CampaignSweep Lines Since First Serving [Before] -> the final sweep's lines, each one row's: rows 1-2, S8-03 or S8-01 (C2, D-N4)
Wait-VLiteS8CampaignUntil Seams Until -> waits on the injected clock until strictly after Until (D9's and S8-01's first starts)
Get-VLiteS8CampaignUncovered Samples From Through -> AD-C10's coverage rule: $null, or where the window's coverage ends
Get-VLiteS8CampaignS804 Receipt Lines Readiness -> S8-04 (AD-C3, R-C3, AD-C10)
Invoke-VLiteS8CampaignS801 State Seams [Repetitions] [SweepHolder] -> S8-01: its four repetitions in order, behind the gate, then a sweep
Assert-VLiteS8CampaignInputs Context Seams     -> every input checked before the first call, and what the transfer derives
Invoke-VLiteS8Campaign -Context -Seams [-Result] -> the campaign: every row, its steps and any stop
Get-VLiteS8CampaignQueryUrls Plan              -> its Log Analytics queries' URL templates, a fixed set for the plan
Get-VLiteS8CampaignCommands Plan               -> its own commands, for -Mode Plan

Refusals throw `s8_campaign_refused: <name>` before the call they guard. Neither they nor any row's reason echo a
value or a log line. The functions it reads are loaded by qualify-disposable-writer.ps1, which is to load this module.
#>
if (-not (Test-Path Function:\ConvertTo-VLiteS8SuccessorRoute)) { . (Join-Path $PSScriptRoot 's8-successor-route.ps1') }

$script:VLiteS8CampaignSchema = 'vlite.s8-campaign/1'
$script:VLiteS8CampaignStatuses = @('PASS', 'FAIL', 'INCOMPLETE', 'PENDING', 'NOT EXECUTED', 'OFFLINE', 'NOT PASSED')
# A row the campaign never drives keeps its table disposition (readiness section 6).
$script:VLiteS8CampaignCarried = [ordered]@{ offline = 'OFFLINE'; incomplete = 'INCOMPLETE'; 'not-passed' = 'NOT PASSED' }
# The coordinator's rulings of 2026-12-05: AD-C1's margin around the seed's execution, AD-C2's wait for the claimed
# line, and AD-C3's clock uncertainty and readiness sampling. The other bounds are this module's.
$script:VLiteS8CampaignMarginSeconds = 60
$script:VLiteS8CampaignClaimedWaitSeconds = 900
$script:VLiteS8CampaignConsolePollSeconds = 30
$script:VLiteS8CampaignUncertaintySeconds = 5
$script:VLiteS8CampaignReadinessSeconds = 2
$script:VLiteS8CampaignReplicaWaitSeconds = 600
$script:VLiteS8CampaignReplicaPollSeconds = 10
# Each line w0 prints is one compact JSON object with sorted keys (serde_json without preserve_order), so its first key
# names its kind: WriterAuthority::refusal_line's code, S2's witness event's base, and S3's admission_record.
$script:VLiteS8CampaignMarkers = [ordered]@{ refusal = '{"code":"'; witness = '{"base":'; admission = '{"admission_record":' }
# M11 (coordinator, 2026-12-08): Feed::poll_once (control_state.rs) logs each failed control-state poll as exactly
# {"code":<its code>,"event":"control_state_poll_failed"}, so it starts with the refusal marker too. It is the product's
# own event, not a refusal line: the console reader reads that exact line as an event, which no row judges.
$script:VLiteS8CampaignPollFailed = 'control_state_poll_failed'
# refusal_status (writer_authority.rs) for the codes w0 can print before T: the two S8-03 refusal rows' and, inside
# the seed's window only, the seed's create-to-claim gap's (AD-C1).
$script:VLiteS8CampaignMissing = @('writer_authority_missing', 503)
$script:VLiteS8CampaignClaimed = @('writer_authority_claimed', 409)
$script:VLiteS8CampaignBaseMissing = @('writer_image_base_missing', 409)
# archive_admission.rs log_fields and writer_fence.rs archive_event_because: the S3 event's members.
$script:VLiteS8CampaignAdmissionFields = @('admission_record', 'archived_sequence', 'attempt_prefix', 'baseline_confirmed', 'epoch',
    'event', 'first_head', 'unknown_reason', 'writer_prefix')
$script:VLiteS8CampaignConsoleColumns = @('TimeGenerated', 'ContainerAppName', 'RevisionName', 'ContainerGroupName', 'Log', '_ResourceId')
# The rows the campaign never drives in this delivery (AD-C6), and why.
$script:VLiteS8CampaignResiduals = [ordered]@{
    'S8-09-set-readers' = 'R-C1: under W6 the work request job carries --authority-target-file, so archive_target_unbound needs an rdrs step and an authority-less work step; a follow-up CR (AD-C6). Offline: ruling B''s source-order drift guard in s8-scenarios.test.ps1'
    'S8-14' = 'R-C2: w0 prints no line for its skipped scheduled collection (backup_policy.rs run_job), and no drv listing verb or run-actor grant on s8-data can show the archive unchanged (AD-C6)'
}

function ConvertTo-VLiteS8CampaignTime($Value) {
    # A time with an explicit offset, as Log Analytics (Z) and ARM (Z or +00:00) print it, as UTC. A time without an
    # offset is ambiguous, so it refuses.
    if ($Value -is [DateTimeOffset]) { return $Value.ToUniversalTime() }
    if ($Value -is [DateTime]) {
        if ([int]$Value.Kind -ne [int][DateTimeKind]::Utc) { throw 's8_campaign_refused: time' }
        return [DateTimeOffset]::new($Value)
    }
    if ($Value -isnot [string] -or $Value -cnotmatch '\A[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]{1,7})?(?:Z|[+-][0-9]{2}:[0-9]{2})\z') {
        throw 's8_campaign_refused: time'
    }
    $styles = [Globalization.DateTimeStyles]::AssumeUniversal -bor [Globalization.DateTimeStyles]::AdjustToUniversal
    try { return [DateTimeOffset]::Parse($Value, [Globalization.CultureInfo]::InvariantCulture, $styles) } catch { throw 's8_campaign_refused: time' }
}

function Get-VLiteS8CampaignTimeText($Time) {
    return $Time.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss.fffffffZ', [Globalization.CultureInfo]::InvariantCulture)
}

function ConvertFrom-VLiteS8CampaignObject($Text, [string[]]$Fields) {
    # One JSON object of exactly these members, or $null. ConvertFrom-VLiteS8Json refuses duplicate and case-alias keys,
    # and unwraps a top-level array, so the text must open the object itself.
    if ($Text -isnot [string] -or -not $Text.StartsWith('{', [StringComparison]::Ordinal)) { return $null }
    $parsed = $null
    try { $parsed = @(ConvertFrom-VLiteS8Json $Text) } catch { return $null }
    if ($parsed.Count -ne 1 -or $parsed[0] -isnot [Collections.IDictionary]) { return $null }
    $names = [string[]]@($Fields)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    if (-not [string]::Equals((Get-VLiteS8SortedKeys $parsed[0]), ($names -join ','), [StringComparison]::Ordinal)) { return $null }
    return $parsed[0]
}

function ConvertFrom-VLiteS8CampaignRefusal($Log) {
    # WriterAuthority::refusal_line, as vlite-server's main prints it on a failed writer start (decision 22c): exactly
    # {code, error, status}, the error "<code>: <message>" and the status refusal_status's. Anything else is unreadable.
    if ($Log -isnot [string] -or -not $Log.StartsWith($script:VLiteS8CampaignMarkers.refusal, [StringComparison]::Ordinal)) { return $null }
    $value = ConvertFrom-VLiteS8CampaignObject $Log.TrimEnd() @('code', 'error', 'status')
    if ($null -eq $value -or $value.code -isnot [string] -or $value.code -cnotmatch '\A[a-z0-9_]{1,64}\z' -or $value.error -isnot [string] -or
        -not $value.error.StartsWith($value.code + ': ', [StringComparison]::Ordinal) -or
        ($value.status -isnot [int] -and $value.status -isnot [long]) -or $value.status -lt 400 -or $value.status -gt 599) {
        return $null
    }
    return [ordered]@{ code = $value.code; status = [long]$value.status }
}

function ConvertFrom-VLiteS8CampaignPollFailed($Log) {
    # M11: Feed::poll_once's event line: exactly {code, event} by ordinal names, the event exactly
    # control_state_poll_failed and the code a lower-case snake_case string. Anything else that starts with the refusal
    # marker is read as a refusal.
    if ($Log -isnot [string] -or -not $Log.StartsWith($script:VLiteS8CampaignMarkers.refusal, [StringComparison]::Ordinal)) { return $null }
    $value = ConvertFrom-VLiteS8CampaignObject $Log.TrimEnd() @('code', 'event')
    if ($null -eq $value -or $value.event -isnot [string] -or -not [string]::Equals($value.event, $script:VLiteS8CampaignPollFailed, [StringComparison]::Ordinal) -or
        $value.code -isnot [string] -or $value.code -cnotmatch '\A[a-z][a-z0-9_]*\z') {
        return $null
    }
    return [ordered]@{ code = $value.code }
}

function ConvertFrom-VLiteS8CampaignAdmission($Log) {
    # writer_fence.rs archive_event: archive_admission.rs log_fields plus the event, and archive_event_because's reason.
    if ($Log -isnot [string] -or -not $Log.StartsWith($script:VLiteS8CampaignMarkers.admission, [StringComparison]::Ordinal)) { return $null }
    $text = $Log.TrimEnd()
    $value = ConvertFrom-VLiteS8CampaignObject $text $script:VLiteS8CampaignAdmissionFields
    if ($null -eq $value) { $value = ConvertFrom-VLiteS8CampaignObject $text (@($script:VLiteS8CampaignAdmissionFields) + 'reason') }
    if ($null -eq $value -or $value.event -isnot [string] -or $value.event -cnotmatch '\Awriter_[a-z_]{1,64}\z' -or
        ($value.epoch -isnot [int] -and $value.epoch -isnot [long]) -or $value.epoch -lt 1 -or
        $value.attempt_prefix -isnot [string] -or $value.attempt_prefix -cnotmatch '\A[0-9a-f]{8}\z' -or
        $value.baseline_confirmed -isnot [bool]) {
        return $null
    }
    return [ordered]@{ event = $value.event; epoch = [long]$value.epoch; attemptPrefix = $value.attempt_prefix
        baselineConfirmed = $value.baseline_confirmed }
}

function Get-VLiteS8CampaignConsoleQuery($App, $Markers) {
    # The resource-specific ContainerAppConsoleLogs table, as the log channel's witness query reads it, with TimeGenerated:
    # this run's environment and app, and only lines that start with one of the campaign's markers.
    try { Assert-VLiteS8WitnessConsoleApp $App } catch { throw 's8_campaign_refused: console query' }
    $known = [string[]]@($script:VLiteS8CampaignMarkers.Values)
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $predicates = [Collections.Generic.List[string]]::new()
    foreach ($marker in @($Markers)) {
        if ($marker -isnot [string] -or [Array]::IndexOf($known, [string]$marker) -lt 0 -or -not $seen.Add($marker)) {
            throw 's8_campaign_refused: console query'
        }
        $predicates.Add("Log startswith_cs '" + $marker + "'")
    }
    if ($predicates.Count -lt 1) { throw 's8_campaign_refused: console query' }
    return "$($script:VLiteS8LogSchema.Table) | where _ResourceId =~ '$script:VLiteS8EnvironmentId' | where ContainerAppName == '$App'" +
        ' | where ' + ($predicates.ToArray() -join ' or ') + ' | project ' + ($script:VLiteS8CampaignConsoleColumns -join ', ')
}

function ConvertFrom-VLiteS8CampaignConsole($Rows, $App, $Identity) {
    # Each row is this run's environment and app, a revision of the app and a replica of the revision, with a UTC time,
    # or the read refuses: a foreign row is a broken channel, not an observation. Each line is classified by its marker:
    # refusal, witness, admission, unreadable or other (no marker); Feed::poll_once's exact line, which starts with the
    # refusal marker, is an event (M11). Unreadable is a marked line that doesn't parse, or a witness-marked line that is
    # not exactly one event S2 prints, which may hide a claim (the review of 73b32006). Log order is TimeGenerated, then
    # the order the workspace returned.
    try { Assert-VLiteS8WitnessConsoleApp $App } catch { throw 's8_campaign_refused: console app' }
    try { Assert-VLiteS8RunIdentity $Identity } catch { throw 's8_campaign_refused: identity' }
    $revisionPattern = '\A' + [regex]::Escape($App) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z'
    $sorted = [Collections.Generic.List[object]]::new()
    foreach ($row in @($Rows)) {
        if ($row -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: console row' }
        foreach ($column in $script:VLiteS8CampaignConsoleColumns) { if ($row[$column] -isnot [string]) { throw 's8_campaign_refused: console row' } }
        if (-not [string]::Equals($row['_ResourceId'], $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or
            -not [string]::Equals($row['ContainerAppName'], $App, [StringComparison]::Ordinal) -or $row['RevisionName'] -cnotmatch $revisionPattern -or
            $row['ContainerGroupName'] -cnotmatch ('\A' + [regex]::Escape($row['RevisionName']) + '-[a-z0-9]+-[a-z0-9]+\z')) {
            throw 's8_campaign_refused: console row'
        }
        $time = $null
        try { $time = ConvertTo-VLiteS8CampaignTime $row['TimeGenerated'] } catch { throw 's8_campaign_refused: console row' }
        $entry = [ordered]@{ time = $time; revision = $row['RevisionName']; replica = $row['ContainerGroupName']; kind = 'other'; marker = $null }
        $log = $row['Log']
        foreach ($name in @($script:VLiteS8CampaignMarkers.Keys)) {
            if ($log.StartsWith($script:VLiteS8CampaignMarkers[$name], [StringComparison]::Ordinal)) { $entry.marker = $name }
        }
        if ($log.StartsWith($script:VLiteS8CampaignMarkers.refusal, [StringComparison]::Ordinal)) {
            $pollFailed = ConvertFrom-VLiteS8CampaignPollFailed $log
            if ($null -ne $pollFailed) { $entry.kind = 'event'; $entry.code = $pollFailed.code } else {
                $refusal = ConvertFrom-VLiteS8CampaignRefusal $log
                if ($null -eq $refusal) { $entry.kind = 'unreadable' } else { $entry.kind = 'refusal'; $entry.code = $refusal.code; $entry.status = $refusal.status }
            }
        } elseif ($log.StartsWith($script:VLiteS8CampaignMarkers.witness, [StringComparison]::Ordinal)) {
            $entry.kind = 'unreadable'
            $events = $null
            try { $events = @(ConvertFrom-VLiteS8WitnessLog @($log) $row['ContainerGroupName'] $Identity $row['RevisionName']) } catch { $events = $null }
            if ($null -ne $events -and $events.Count -eq 1 -and $events[0].interpreted -eq $true) { $entry.kind = 'witness'; $entry.event = $events[0] }
        } elseif ($log.StartsWith($script:VLiteS8CampaignMarkers.admission, [StringComparison]::Ordinal)) {
            $admission = ConvertFrom-VLiteS8CampaignAdmission $log
            if ($null -eq $admission) { $entry.kind = 'unreadable' } else { $entry.kind = 'admission'; $entry.admission = $admission }
        }
        # A stable insertion by time: equal times keep the workspace's order.
        $at = $sorted.Count
        while ($at -gt 0 -and [long]$sorted[$at - 1].time.UtcTicks -gt [long]$time.UtcTicks) { $at-- }
        $sorted.Insert($at, $entry)
    }
    return ,$sorted.ToArray()
}

function Assert-VLiteS8CampaignConsoleRead($Read) {
    # ReadConsole's answer, either form: a map whose rows are an array.
    if ($Read -isnot [Collections.IDictionary] -or -not $Read.Contains('rows') -or $Read['rows'] -isnot [array]) { throw 's8_campaign_refused: console read' }
}

function Read-VLiteS8CampaignConsole($Seams, [string]$App, $Markers, $NotBeforeUtc, $Identity, $Holder = $null) {
    # One console read through ReadConsole: its rows (an array, possibly empty) and the evidence the seam retained. With a
    # Holder, the evidence joins Holder's as it arrives, before the read is checked or its rows read, so a read the campaign
    # refuses, or a stop after it, keeps its reference (B2, the review of 6559039a). Holder is optional and last, passed by
    # name: without it the read is what it was before B2, so S3's positional call still reads (C1, the review of 2fe27f76).
    $query = Get-VLiteS8CampaignConsoleQuery $App $Markers
    $read = & $Seams.ReadConsole @{ app = $App; query = $query; notBeforeUtc = (ConvertTo-VLiteS8CampaignTime $NotBeforeUtc) }
    if ($null -ne $Holder) { Add-VLiteS8CampaignEvidence $Holder $read }
    Assert-VLiteS8CampaignConsoleRead $read
    return [ordered]@{ lines = (ConvertFrom-VLiteS8CampaignConsole $read['rows'] $App $Identity); evidence = @(@($read['evidence']) | Where-Object { $null -ne $_ }) }
}

function Add-VLiteS8CampaignEvidence($Holder, $Answer) {
    # An answer's evidence joins its holder's, in call order and without nulls (section 3), so each row keeps the evidence
    # of every read it was decided from. An answer without evidence adds none.
    if ($Answer -isnot [Collections.IDictionary] -or -not $Answer.Contains('evidence')) { return }
    $Holder['evidence'] = @(@($Holder['evidence']) + @($Answer['evidence']) | Where-Object { $null -ne $_ })
}

function Invoke-VLiteS8CampaignSeam($Holder, [scriptblock]$Seam, $Request) {
    # One seam call, its answer's evidence joined to Holder's. A seam's throw is its refusal, so nothing here catches it:
    # it stops the campaign (X1, coordinator 2026-12-06).
    $answer = & $Seam $Request
    Add-VLiteS8CampaignEvidence $Holder $answer
    return $answer
}

function Test-VLiteS8CampaignRefusalIs($Line, $Expected) {
    return ([string]::Equals([string]$Line.kind, 'refusal', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$Line.code, [string]$Expected[0], [StringComparison]::Ordinal) -and [long]$Line.status -eq [long]$Expected[1])
}

function Test-VLiteS8CampaignClaim($Line) {
    # A confirmed claim: its receipt, or a quarantine at stage claimed. image.rs claimed() moves the attempt to claimed
    # before it writes receipt.json, since the authority already names its writer, so a failed receipt write leaves the
    # quarantine without a receipt line (AD-C7).
    if (-not [string]::Equals([string]$Line.kind, 'witness', [StringComparison]::Ordinal)) { return $false }
    if ([string]::Equals([string]$Line.event.event, 'writer_image_receipt', [StringComparison]::Ordinal)) { return $true }
    return ([string]::Equals([string]$Line.event.event, 'writer_image_quarantined', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$Line.event.stage, 'claimed', [StringComparison]::Ordinal))
}

function Test-VLiteS8CampaignMaybeClaim($Line) {
    # AD-C8 (coordinator, 2026-12-05): after the CAS, a failed receipt, bind, work take, fence or fence transition, or an
    # unresolved CAS, quarantines the attempt at stage restored (disposable.rs claim_steps), so that line may be a landed
    # claim. The expected writer_authority_claimed refusal comes at the authority read, before any restore.
    return ([string]::Equals([string]$Line.kind, 'witness', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$Line.event.event, 'writer_image_quarantined', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$Line.event.stage, 'restored', [StringComparison]::Ordinal))
}

function Test-VLiteS8CampaignUnreadable($Line, [string]$Marker) {
    # A line with this marker that its reader refused: an unreadable witness line may hide a claim.
    return ([string]::Equals([string]$Line.kind, 'unreadable', [StringComparison]::Ordinal) -and
        [string]::Equals([string]$Line.marker, $Marker, [StringComparison]::Ordinal))
}

function Get-VLiteS8CampaignObservation($Line) {
    # What a row records of a line: never the line itself.
    $observation = [ordered]@{ time = (Get-VLiteS8CampaignTimeText $Line.time); revision = $Line.revision; replica = $Line.replica; kind = $Line.kind }
    if ([string]::Equals([string]$Line.kind, 'refusal', [StringComparison]::Ordinal)) { $observation.code = $Line.code; $observation.status = $Line.status }
    if ([string]::Equals([string]$Line.kind, 'witness', [StringComparison]::Ordinal)) {
        $observation.event = $Line.event.event; $observation.attemptId = $Line.event.attemptId
        if ($Line.event.Contains('stage')) { $observation.stage = $Line.event.stage }
    }
    if ([string]::Equals([string]$Line.kind, 'unreadable', [StringComparison]::Ordinal)) { $observation.marker = $Line.marker }
    if ([string]::Equals([string]$Line.kind, 'event', [StringComparison]::Ordinal)) { $observation.code = $Line.code }
    return $observation
}

function New-VLiteS8CampaignOutcome([string]$Status, [string]$Reason, $Observations = $null) {
    if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, $Status) -lt 0) { throw 's8_campaign_refused: status' }
    return [ordered]@{ status = $Status; reason = $Reason; observations = $Observations }
}

function Get-VLiteS8CampaignSeedRows($Lines, $SeedWindow, [switch]$Lowering) {
    # AD-C1 (coordinator, 2026-12-05): w0's refusal lines are placed against the seed's execution, widened by M each way.
    # Lines inside [seed start - M, seed end + M] are recorded, not judged: a start between seed-publish's create and its
    # claim can print writer_image_base_missing. Every line was read before T, so a claim anywhere (a receipt, or a
    # quarantine at stage claimed) is a claim before T, and an unreadable witness line or a quarantine at stage restored
    # (AD-C8) anywhere may hide one. With Lowering (D-N4, the review of 75c4e78b), only what a later read's lines before b
    # can do to rows 1 and 2: a claim, or a refusal in a row's span with another code or status, FAILs; an unreadable
    # witness line, a quarantine at stage restored or an unreadable refusal line in its span caps. No later read raises a
    # row, so a missing expected line is no criterion there, and a row nothing lowers is $null. Feed::poll_once's event
    # lines (M11) are recorded as events, anywhere, and never judged.
    $start = ConvertTo-VLiteS8CampaignTime $SeedWindow.startUtc
    $end = ConvertTo-VLiteS8CampaignTime $SeedWindow.endUtc
    if ([long]$end.UtcTicks -lt [long]$start.UtcTicks) { throw 's8_campaign_refused: seed window' }
    $before = [long]$start.AddSeconds(-$script:VLiteS8CampaignMarginSeconds).UtcTicks
    $after = [long]$end.AddSeconds($script:VLiteS8CampaignMarginSeconds).UtcTicks
    $first = [Collections.Generic.List[object]]::new()
    $second = [Collections.Generic.List[object]]::new()
    $recorded = [Collections.Generic.List[object]]::new()
    $claims = [Collections.Generic.List[object]]::new()
    $hidden = [Collections.Generic.List[object]]::new()
    $maybe = [Collections.Generic.List[object]]::new()
    $events = [Collections.Generic.List[object]]::new()
    foreach ($line in @($Lines)) {
        if (Test-VLiteS8CampaignClaim $line) { $claims.Add($line); continue }
        if (Test-VLiteS8CampaignUnreadable $line 'witness') { $hidden.Add($line); continue }
        if (Test-VLiteS8CampaignMaybeClaim $line) { $maybe.Add($line); continue }
        if ([string]::Equals([string]$line.kind, 'event', [StringComparison]::Ordinal)) { $events.Add($line); continue }
        if (-not ([string]::Equals([string]$line.kind, 'refusal', [StringComparison]::Ordinal) -or (Test-VLiteS8CampaignUnreadable $line 'refusal'))) { continue }
        $ticks = [long]$line.time.UtcTicks
        if ([long]$ticks -lt [long]$before) { $first.Add($line) } elseif ([long]$ticks -gt [long]$after) { $second.Add($line) } else { $recorded.Add($line) }
    }
    $rows = [ordered]@{}
    foreach ($row in @(@('S8-03-authority-missing', $first, $script:VLiteS8CampaignMissing, 'before seed start - M'),
            @('S8-03-seed-claimed', $second, $script:VLiteS8CampaignClaimed, 'after seed end + M'))) {
        $judged = $row[1]
        $expected = $row[2]
        $where = $row[3]
        $seen = @{ refusals = @($judged | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); recorded = @($recorded | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
            claims = @($claims | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); unreadable = @($hidden | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
            maybeClaims = @($maybe | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); events = @($events | ForEach-Object { Get-VLiteS8CampaignObservation $_ }) }
        $label = "$($expected[0]) $($expected[1])"
        $outcome = $null
        if ($claims.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome 'FAIL' 'a claim before T' $seen }
        elseif (@($judged | Where-Object { [string]::Equals([string]$_.kind, 'refusal', [StringComparison]::Ordinal) -and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) }).Count -gt 0) {
            $outcome = New-VLiteS8CampaignOutcome 'FAIL' "a refusal $where other than $label" $seen
        } elseif ($hidden.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'an unreadable witness line before T' $seen }
        elseif ($maybe.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a quarantine at stage restored before T, which may be a landed claim (AD-C8)' $seen }
        elseif (-not $Lowering -and @($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {
            $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' "no $label line $where" $seen
        } elseif (@($judged | Where-Object { Test-VLiteS8CampaignUnreadable $_ 'refusal' }).Count -gt 0) {
            $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' "an unreadable refusal line $where" $seen
        } elseif (-not $Lowering) { $outcome = New-VLiteS8CampaignOutcome 'PASS' "$label $where" $seen }
        $rows[$row[0]] = $outcome
    }
    return $rows
}

function Invoke-VLiteS8CampaignSeedRefusals($Context, $Seams, $Holder = $null) {
    # Rows 1 and 2 (AD-C1, AD-C2): w0's refusal and witness lines since phase 2 began, read before D9, so every line is
    # before T. Row 2 waits at most 15 minutes for a claimed line, polling; without one it stays INCOMPLETE, and the
    # campaign goes on. The last read decides both rows. Every read's evidence joins Holder's as it arrives (B2), and the
    # result's evidence is all of it. Holder keeps both rows as each read judges them (rows), so a stop keeps a FAIL the
    # reads so far decided: a claim, or a wrong refusal, that no later read can undo (ruling 6, the review of 2fe27f76).
    if ($null -eq $Holder) { $Holder = [ordered]@{ evidence = @() } }
    $app = "vha-s8-$($Context.plan.runId)-w0"
    $markers = @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)
    $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignClaimedWaitSeconds).UtcTicks
    while ($true) {
        $read = Read-VLiteS8CampaignConsole $Seams $app $markers $Context.notBeforeUtc $Context.identity -Holder $Holder
        $rows = Get-VLiteS8CampaignSeedRows $read.lines $Context.seedWindow
        $Holder['rows'] = $rows
        # D-N4 (coordinator, the review of 75c4e78b): the clock after each read. The last read's, c, ends the span these
        # reads judged (through), from which D9's start is placed.
        $polled = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        if (-not [string]::Equals([string]$rows['S8-03-seed-claimed'].status, 'INCOMPLETE', [StringComparison]::Ordinal) -or [long]$polled.UtcTicks -ge $deadline) {
            return [ordered]@{ rows = $rows; lines = $read.lines; evidence = @($Holder.evidence); through = (Get-VLiteS8CampaignTimeText $polled) }
        }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
    }
}

function Update-VLiteS8CampaignSeedRows($Seed, $Lines, $Read, [string]$By) {
    # D-N4 (coordinator, the review of 75c4e78b): rows 1 and 2 own every line before b, D9's first clock read less U, in
    # their own poll and in each later read that returns one: the serving reads' witness lines and the final sweep's
    # refusal and witness lines, passed here as Lines. A later read only lowers them, as the sweep does S8-03 (N2): a claim
    # FAILs both, a refusal in a row's span with another code or status FAILs that row, and an unreadable witness line, a
    # quarantine at stage restored or an unreadable refusal line in its span caps a PASS at INCOMPLETE. A FAIL keeps its
    # reason and nothing raises a row. Each row the poll decided in this run lists the read's evidence as the read arrives,
    # so a FAIL found this way stands on a later stop. Seed is $null when rows 1 and 2 had no poll in this run.
    if ($null -eq $Seed) { return }
    $lowered = Get-VLiteS8CampaignSeedRows $Lines $Seed.window -Lowering
    foreach ($id in @($Seed.rows.Keys)) {
        $row = $Seed.rows[$id]
        Add-VLiteS8CampaignEvidence $row $Read
        $low = $lowered[$id]
        if ($null -eq $low) { continue }
        if ([string]::Equals([string]$low.status, 'FAIL', [StringComparison]::Ordinal)) {
            if (-not [string]::Equals([string]$row.status, 'FAIL', [StringComparison]::Ordinal)) { $row.status = 'FAIL'; $row.reason = "${By}: $($low.reason)"; $row.observations['later'] = $low.observations }
        } elseif ([string]::Equals([string]$row.status, 'PASS', [StringComparison]::Ordinal)) {
            $row.status = $low.status; $row.reason = "${By}: $($low.reason)"; $row.observations['later'] = $low.observations
        }
    }
}

function Test-VLiteS8CampaignApp($App, [string]$Role, $Plan) {
    # S8-02, the private volume and no key, on one app's live readback, by the rules body admission held its admitted
    # body to: only its run identity; only Secret and EmptyDir volumes, with no storage binding; its role's secrets as
    # files under /run/vlite and never from env; w0's one vlite-data EmptyDir at /data and its capacity flag once; gw
    # without it. Returns each broken rule once; none is a value. A readback without its template or configuration is
    # unreadable, so it breaks no rule: $null (coordinator, the review of 75c4e78b).
    $violations = [Collections.Generic.List[string]]::new()
    $add = { param([string]$Rule) if (-not $violations.Contains($Rule)) { $violations.Add($Rule) } }
    if ([Array]::IndexOf([string[]]@('w0', 'gw'), $Role) -lt 0) { throw 's8_campaign_refused: role' }
    $ids = Get-VLiteS8RunIds $Plan.runId
    $label = "the live $Role"
    if ($App -isnot [Collections.IDictionary] -or $App['properties'] -isnot [Collections.IDictionary] -or
        $App['properties']['template'] -isnot [Collections.IDictionary] -or $App['properties']['configuration'] -isnot [Collections.IDictionary]) {
        return $null
    }
    if ($App['id'] -isnot [string] -or -not [string]::Equals($App['id'], $ids.apps[$Role], [StringComparison]::OrdinalIgnoreCase)) {
        & $add "$label readback is not the run's app"
    }
    $identity = $App['identity']
    $assigned = @()
    if ($identity -is [Collections.IDictionary] -and $identity['userAssignedIdentities'] -is [Collections.IDictionary]) { $assigned = @($identity['userAssignedIdentities'].PSBase.Keys) }
    if ($identity -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$identity['type'], 'UserAssigned', [StringComparison]::Ordinal) -or
        $assigned.Count -ne 1 -or -not [string]::Equals([string]$assigned[0], $ids.identities[$Role], [StringComparison]::OrdinalIgnoreCase)) {
        & $add "$label must use only its run identity"
    }
    $template = $App['properties']['template']
    $volumes = @()
    if ($template.Contains('volumes') -and $null -ne $template['volumes']) { $volumes = @($template['volumes']) }
    foreach ($volume in $volumes) {
        if ($volume -isnot [Collections.IDictionary] -or [Array]::IndexOf([string[]]@('Secret', 'EmptyDir'), [string]$volume['storageType']) -lt 0) {
            & $add "$label has a volume that is neither Secret nor EmptyDir"
        } elseif ($volume['storageName'] -is [string] -and $volume['storageName'].Length -gt 0) {
            & $add "$label has a volume bound to an environment storage"
        }
    }
    $containers = @($template['containers'])
    if ($containers.Count -ne 1 -or $containers[0] -isnot [Collections.IDictionary]) {
        & $add "$label must have a single container"
        return ,$violations.ToArray()
    }
    $container = $containers[0]
    foreach ($variable in @($container['env'])) {
        if ($null -eq $variable) { continue }
        if ($variable -isnot [Collections.IDictionary] -or ($variable.Contains('secretRef') -and $null -ne $variable['secretRef'])) {
            & $add "$label reads a secret from env"
        }
    }
    # Every named secret joins the set the projection is checked against; a value, a vault reference or a repeat
    # breaks names-only.
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($secret in @($App['properties']['configuration']['secrets'])) {
        if ($null -eq $secret) { continue }
        if ($secret -isnot [Collections.IDictionary] -or $secret['name'] -isnot [string]) { & $add "$label secrets must be names only"; continue }
        $fresh = $names.Add($secret['name'])
        if (-not $fresh -or ($secret.Contains('value') -and $null -ne $secret['value']) -or ($secret.Contains('keyVaultUrl') -and $null -ne $secret['keyVaultUrl'])) {
            & $add "$label secrets must be names only"
        }
    }
    try { Assert-VLiteS8SecretProjection $Role $names $volumes $container $label } catch { & $add ([string]$_.Exception.Message) }
    $arguments = [string[]]@(@($container['args']) | Where-Object { $null -ne $_ } | ForEach-Object { [string]$_ })
    $flags = @($arguments | Where-Object { [string]::Equals($_, '--writer-image-capacity-file', [StringComparison]::Ordinal) }).Count
    if ([string]::Equals($Role, 'w0', [StringComparison]::Ordinal)) {
        try { $null = Get-VLiteS8DataVolume $App $label } catch { & $add ([string]$_.Exception.Message) }
        if ($flags -ne 1 -or -not (Test-VLiteS8ArgPair $arguments '--writer-image-capacity-file' $script:VLiteS8CapacityFilePath)) {
            & $add "$label must pass --writer-image-capacity-file $script:VLiteS8CapacityFilePath once"
        }
    } elseif ($flags -ne 0) { & $add "$label must not pass --writer-image-capacity-file" }
    return ,$violations.ToArray()
}

function Get-VLiteS8CampaignS802($Apps, $Plan, $Lines, $Capacity) {
    # S8-02: both apps' live ARM projections, and the capacity file. Each writer start checks its capacity file, root,
    # platform and volume before it reads the authority (prepare_image's pinned order, E4c), so a line printed at or
    # after that read (writer_authority_missing, writer_authority_claimed, writer_image_base_missing, or a claim) shows
    # they passed at that start. Other codes can't be placed by code alone, so they are recorded, never judged; a wrong
    # code before the seed already FAILs S8-03-authority-missing.
    $violations = [Collections.Generic.List[string]]::new()
    $unread = [Collections.Generic.List[string]]::new()
    $unreadable = [Collections.Generic.List[string]]::new()
    $missing = $null
    foreach ($role in @('w0', 'gw')) {
        # Ruling 2 (coordinator, the review of 75c4e78b): every readback that was read is judged before a missing or an
        # unreadable one makes the row INCOMPLETE. A rule broken in a readback that was read is an observed violation, and
        # no later read can undo it. A readback without its template or configuration is unreadable, never a FAIL (the
        # coordinator's ruling, the same review). The row records the roles of each, and answers for the first in order.
        # E-N1 (coordinator, the review of 750c2554): Apps has an entry for each role the campaign read, with no readback
        # ($null) when the answer isn't one JSON object (ConvertFrom-VLiteS8CampaignRead). That role is unreadable, as one
        # whose readback lacks its template or configuration is: Test-VLiteS8CampaignApp gives neither a verdict. Only a
        # role with no entry, never read, is unread.
        if ($Apps -isnot [Collections.IDictionary] -or -not $Apps.Contains($role)) {
            $unread.Add($role); if ($null -eq $missing) { $missing = "no readback of $role" }; continue
        }
        $found = Test-VLiteS8CampaignApp $Apps[$role] $role $Plan
        if ($null -eq $found) { $unreadable.Add($role); if ($null -eq $missing) { $missing = "an unreadable readback of $role" }; continue }
        foreach ($violation in $found) { $violations.Add($violation) }
    }
    $reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed, $script:VLiteS8CampaignBaseMissing)
    $other = @(@($Lines) | Where-Object { $line = $_; [string]::Equals([string]$line.kind, 'refusal', [StringComparison]::Ordinal) -and
        @($reaching | Where-Object { Test-VLiteS8CampaignRefusalIs $line $_ }).Count -eq 0 })
    $observations = @{ violations = $violations.ToArray(); unread = $unread.ToArray(); unreadable = $unreadable.ToArray(); capacityFile = $null
        otherRefusals = @($other | ForEach-Object { Get-VLiteS8CampaignObservation $_ }) }
    if ($violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a private-volume, no-key or capacity rule is broken' $observations) }
    if ($null -ne $missing) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' $missing $observations) }
    $file = $null
    if ($Capacity -is [Collections.IDictionary]) { $file = $Capacity['file'] }
    if ($file -isnot [Collections.IDictionary] -or $file['raw_sha256'] -isnot [string] -or $file['raw_sha256'] -cnotmatch '\A[0-9a-f]{64}\z' -or
        $Capacity['fileBytes'] -isnot [byte[]] -or -not [string]::Equals((Get-VLiteS8Sha256 $Capacity['fileBytes']), $file['raw_sha256'], [StringComparison]::Ordinal)) {
        return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'phase 2''s capacity file is not retained' $observations)
    }
    $observations.capacityFile = $file['raw_sha256']
    $reached = @(@($Lines) | Where-Object { $line = $_; (Test-VLiteS8CampaignClaim $line) -or
        @($reaching | Where-Object { Test-VLiteS8CampaignRefusalIs $line $_ }).Count -gt 0 }).Count
    if ($reached -eq 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no writer start reached its authority read' $observations) }
    return (New-VLiteS8CampaignOutcome 'PASS' 'private volume, no key, and a writer start past its capacity checks' $observations)
}

function ConvertFrom-VLiteS8CampaignRead($Read) {
    # An ARM read through a seam: status 200 and strict UTF-8 bytes of one JSON object, or $null.
    if ($Read -isnot [Collections.IDictionary] -or ($Read['status'] -isnot [int] -and $Read['status'] -isnot [long]) -or $Read['status'] -ne 200 -or
        $Read['bytes'] -isnot [byte[]]) { return $null }
    $text = $null
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Read['bytes']) } catch { return $null }
    if (-not $text.StartsWith('{', [StringComparison]::Ordinal)) { return $null }
    $parsed = $null
    try { $parsed = @(ConvertFrom-VLiteS8Json $text) } catch { return $null }
    if ($parsed.Count -ne 1 -or $parsed[0] -isnot [Collections.IDictionary]) { return $null }
    return $parsed[0]
}

function Get-VLiteS8CampaignRevision($Read, [string]$App, [string]$Image) {
    # An app's revisions list: exactly one revision, active, running the phase-1 receipt's image (S8-01: no unexpected
    # revisions; a substituted image is a FAIL). Returns {name, violation}, or $null when unreadable, a list ARM pages (a
    # nextLink) among them: one page can't show "exactly one" (the review of 73b32006).
    $list = ConvertFrom-VLiteS8CampaignRead $Read
    if ($null -eq $list -or -not $list.Contains('value') -or ($null -ne $list['value'] -and $list['value'] -isnot [array] -and $list['value'] -isnot [Collections.IDictionary]) -or
        ($list.Contains('nextLink') -and $null -ne $list['nextLink'])) { return $null }
    $revisions = @($list['value'] | Where-Object { $null -ne $_ })
    $pattern = '\A' + [regex]::Escape($App) + '--[a-z0-9]+(?:-[a-z0-9]+)*\z'
    foreach ($revision in $revisions) {
        if ($revision -isnot [Collections.IDictionary] -or $revision['name'] -isnot [string] -or $revision['name'] -cnotmatch $pattern -or
            $revision['properties'] -isnot [Collections.IDictionary] -or $revision['properties']['active'] -isnot [bool]) { return $null }
    }
    if ($revisions.Count -ne 1) { return [ordered]@{ name = $null; violation = "$App has $($revisions.Count) revisions, not one" } }
    $revision = $revisions[0]
    if (-not $revision['properties']['active']) { return [ordered]@{ name = $revision['name']; violation = "$App's revision is not active" } }
    $containers = @()
    if ($revision['properties']['template'] -is [Collections.IDictionary]) { $containers = @($revision['properties']['template']['containers']) }
    if ($containers.Count -ne 1 -or $containers[0] -isnot [Collections.IDictionary] -or
        -not [string]::Equals([string]$containers[0]['image'], $Image, [StringComparison]::Ordinal)) {
        return [ordered]@{ name = $revision['name']; violation = "$App's revision does not run the phase-1 image" }
    }
    return [ordered]@{ name = $revision['name']; violation = $null }
}

function Get-VLiteS8CampaignReplicas($Read, [string]$Revision) {
    # A revision's replicas list: each replica of this revision, and each container's identity and readiness. Returns
    # the replicas, or $null when unreadable or paged (a nextLink).
    $list = ConvertFrom-VLiteS8CampaignRead $Read
    if ($null -eq $list -or -not $list.Contains('value') -or ($list.Contains('nextLink') -and $null -ne $list['nextLink'])) { return $null }
    $replicas = [Collections.Generic.List[object]]::new()
    $pattern = '\A' + [regex]::Escape($Revision) + '-[a-z0-9]+-[a-z0-9]+\z'
    foreach ($replica in @($list['value'] | Where-Object { $null -ne $_ })) {
        if ($replica -isnot [Collections.IDictionary] -or $replica['name'] -isnot [string] -or $replica['name'] -cnotmatch $pattern -or
            $replica['properties'] -isnot [Collections.IDictionary]) { return $null }
        $containers = [Collections.Generic.List[object]]::new()
        foreach ($container in @($replica['properties']['containers'] | Where-Object { $null -ne $_ })) {
            if ($container -isnot [Collections.IDictionary] -or $container['name'] -isnot [string] -or $container['ready'] -isnot [bool] -or
                ($null -ne $container['containerId'] -and $container['containerId'] -isnot [string]) -or
                ($null -ne $container['restartCount'] -and $container['restartCount'] -isnot [int] -and $container['restartCount'] -isnot [long])) { return $null }
            $containers.Add([ordered]@{ name = $container['name']; containerId = $container['containerId']; ready = $container['ready']
                restartCount = $container['restartCount']; runningState = [string]$container['runningState'] })
        }
        $replicas.Add([ordered]@{ name = $replica['name']; createdTime = [string]$replica['properties']['createdTime']
            runningState = [string]$replica['properties']['runningState']; containers = $containers.ToArray() })
    }
    return ,$replicas.ToArray()
}

function Get-VLiteS8CampaignReady($Replicas, $Before) {
    # The ready containers of these replicas, by replica, container and container ID, since a restart in place keeps the
    # replica's name and changes its container's ID (protocol S8-01): how many are in Before, ready before the fault and
    # unchanged, and how many are not.
    $keys = [Collections.Generic.List[string]]::new()
    $kept = 0
    $new = 0
    foreach ($replica in @($Replicas)) {
        foreach ($container in @($replica.containers)) {
            if ($container.ready -ne $true) { continue }
            $key = [string]$replica.name + '|' + [string]$container.name + '|' + [string]$container.containerId
            $keys.Add($key)
            if ($null -ne $Before -and $Before.Contains($key)) { $kept++ } else { $new++ }
        }
    }
    return [ordered]@{ list = $keys.ToArray(); kept = $kept; new = $new }
}

function Update-VLiteS8CampaignReplicas($Repetition, $Replicas, $Names, $Fresh) {
    # A post-fault read of w0's replicas, recorded; each replica no read before the fault listed joins newReplicas.
    $Repetition.after = $Replicas
    foreach ($replica in @($Replicas)) {
        if (-not $Names.Contains([string]$replica.name) -and -not $Fresh.Contains([string]$replica.name)) { $Fresh.Add([string]$replica.name) }
    }
    $Repetition.newReplicas = $Fresh.ToArray()
}

function Test-VLiteS8CampaignSettled($Replicas) {
    # G (coordinator, the live shape probe's R2): w0 has settled when a read lists at least one replica, each with at least
    # one container, and every container ready. A container listed but not ready, or a replica without one, may be S8-03's
    # serving writer still starting: go-1b's live replica was NotRunning, its container Waiting on its image pull with no
    # container ID, 6 s after ARM reported the app Succeeded.
    $listed = @($Replicas)
    if ($listed.Count -eq 0) { return $false }
    foreach ($replica in $listed) {
        $containers = @($replica.containers)
        if ($containers.Count -eq 0) { return $false }
        foreach ($container in $containers) { if ($container.ready -ne $true) { return $false } }
    }
    return $true
}

function Get-VLiteS8CampaignWindowVerdict($Lines, $From, $Serving) {
    # S8-01's window (the review of 73b32006): w0's lines at or after From, from any replica, since a post-fault claim can
    # come from a replica listed late, or from a crash loop's restart in place. A claim (AD-C7) of an attempt other than
    # Serving, S8-03's receipt's nonce, is a FAIL. An unreadable witness line, or a quarantine at stage restored (AD-C8),
    # may hide one. Returns the claims, the lines that may hide one, and every line judged.
    $claims = [Collections.Generic.List[object]]::new()
    $capped = [Collections.Generic.List[object]]::new()
    $judged = [Collections.Generic.List[object]]::new()
    foreach ($line in @($Lines)) {
        if ([long]$line.time.UtcTicks -lt [long]$From.UtcTicks) { continue }
        $judged.Add($line)
        if ($null -ne $Serving -and [string]::Equals([string]$line.kind, 'witness', [StringComparison]::Ordinal) -and
            [string]::Equals([string]$line.event.nonce, [string]$Serving, [StringComparison]::Ordinal)) { continue }
        if (Test-VLiteS8CampaignClaim $line) { $claims.Add($line) }
        elseif ((Test-VLiteS8CampaignUnreadable $line 'witness') -or (Test-VLiteS8CampaignMaybeClaim $line)) { $capped.Add($line) }
    }
    return [ordered]@{ claims = $claims.ToArray(); capped = $capped.ToArray(); lines = $judged.ToArray() }
}

function Invoke-VLiteS8CampaignFault($Context, $Seams, [string]$Fault, $Sink = $null, [switch]$Settle) {
    # One S8-01 repetition on w0 (AD-C4; the review of 73b32006). PENDING is the expected end (33(d)): the bootstrap's
    # custody stays held, so nothing is inferred as disposal (33(a)). The repetition joins Sink before its first call, so a
    # stop keeps it.
    # - Settle (G, the live shape probe's R2): the repetition faults S8-03's serving writer, so w0 must have settled first
    #   (Test-VLiteS8CampaignSettled): its replicas are read again every ReplicaPollSeconds, at most ReplicaWaitSeconds from
    #   the repetition's start, and it is INCOMPLETE, with no fault sent, if they never settle. Otherwise a container still
    #   starting at the read before the fault would answer ready after it and FAIL the row, though no post-fault writer.
    #   Every read before the fault lists the replicas that were there before it, and the last is the baseline.
    # - The fault: its revision actions on exactly w0's one active revision. 200, 202 or 204 sent it, and a 4xx refused it
    #   (INCOMPLETE). Any other answer, or one without a StatusCode (no answer), leaves its outcome unknown: it may have
    #   applied, so the campaign stops and no further fault is sent (section 3). A seam's throw is its refusal, and nothing
    #   here catches one: it stops the campaign with its own message (X1, coordinator 2026-12-06).
    # - The window: every w0 line from the repetition's start less U, from any replica, is judged (the window verdict), and
    #   w0's replicas are read every ReplicaPollSeconds: a container ready after the fault that was not ready, unchanged,
    #   before it is a FAIL at once.
    # - It closes on a writer_authority_claimed line, more than U after the fault, from a replica no read before the fault
    #   listed, since a crash loop restarts in place under its name; or at the bound. Then w0's replicas are read once more,
    #   and gw's identity is recorded.
    # - AD-C11 (coordinator-confirmed, 2026-12-06): a container ready before the fault and still ready, unchanged, at the
    #   end was never taken down, so the repetition is INCOMPLETE, not a post-fault writer's FAIL.
    # - Every seam answer's evidence joins the repetition's, in call order (section 3).
    $plan = $Context.plan
    $app = "vha-s8-$($plan.runId)-w0"
    $actions = $null
    try { $actions = @(Get-VLiteS8FaultActions $plan ([ordered]@{ fault = $Fault; target = 'w0' })) } catch { throw 's8_campaign_refused: fault' }
    # Decision 21: only w0 and gw of this run, by exact ID, through the three revision actions.
    try { Assert-VLiteS8FaultActionScope $plan $actions } catch { throw 's8_campaign_refused: fault action' }
    $start = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
    $repetition = [ordered]@{ fault = $Fault; status = 'INCOMPLETE'; reason = ''; windowStart = (Get-VLiteS8CampaignTimeText $start); revision = $null
        actions = @(); responses = @(); before = @(); after = @(); newReplicas = @(); lineCount = 0; lines = @(); refusal = $null; gw = $null
        suffix = $Context.suffixState; evidence = @() }
    if ($null -ne $Sink) { $Sink.Add($repetition) }
    $revision = Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = 'revisions'; role = 'w0' }) $app $plan.image.reference
    if ($null -eq $revision) { $repetition.reason = 'w0''s revisions are unreadable'; return $repetition }
    if ($null -ne $revision.violation) { $repetition.status = 'FAIL'; $repetition.reason = $revision.violation; return $repetition }
    $repetition.revision = $revision.name
    $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $settleBy = [long]$start.AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
    while ($true) {
        $before = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
        if ($null -eq $before) { $repetition.reason = 'w0''s replicas are unreadable before the fault'; return $repetition }
        $repetition.before = $before
        foreach ($replica in $before) { $null = $names.Add([string]$replica.name) }
        if (-not $Settle -or (Test-VLiteS8CampaignSettled $before)) { break }
        if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $settleBy) {
            $repetition.reason = 'w0 had not settled before the fault by the bound: its last read listed a container not ready, or no replica or container'
            return $repetition
        }
        & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds
    }
    $readyBefore = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($key in (Get-VLiteS8CampaignReady $before $null).list) { $null = $readyBefore.Add($key) }
    $sent = [Collections.Generic.List[object]]::new()
    $responses = [Collections.Generic.List[object]]::new()
    foreach ($action in $actions) {
        $marker = "/revisions/$script:VLiteS8RevisionPlaceholder/"
        $at = $action.path.IndexOf($marker, [StringComparison]::Ordinal)
        if ($at -lt 0 -or $action.path.IndexOf($marker, $at + 1, [StringComparison]::Ordinal) -ge 0) { throw 's8_campaign_refused: fault action' }
        $path = $action.path.Substring(0, $at) + "/revisions/$($revision.name)/" + $action.path.Substring($at + $marker.Length)
        $sent.Add([ordered]@{ method = 'POST'; path = $path })
        $repetition.actions = $sent.ToArray()
        $response = Invoke-VLiteS8CampaignSeam $repetition $Seams.Fault @{ method = 'POST'; path = $path }
        $code = $null
        if ($response -is [Collections.IDictionary] -and ($response['StatusCode'] -is [int] -or $response['StatusCode'] -is [long])) { $code = [long]$response['StatusCode'] }
        $responses.Add($code)
        $repetition.responses = $responses.ToArray()
        if ($null -ne $code -and [long]$code -ge 400 -and [long]$code -le 499) { $repetition.reason = "the fault was refused with $code"; return $repetition }
        if ($null -eq $code -or [Array]::IndexOf([long[]]@(200, 202, 204), [long]$code) -lt 0) {
            $repetition.reason = 'the fault''s outcome is unknown'
            throw "the $Fault fault's outcome is unknown, so no further fault is sent"
        }
        # Scale 0 then 1: the replicas leave before the revision is activated again.
        if ($action.path.EndsWith('/deactivate?api-version=' + $script:VLiteS8ArmApi['Microsoft.App/containerApps'], [StringComparison]::Ordinal)) {
            $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
            while ($true) {
                $now = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
                if ($null -ne $now -and $now.Count -eq 0) { break }
                if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) { $repetition.reason = 'w0 kept a replica after deactivate'; return $repetition }
                & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds
            }
        }
    }
    $faultAt = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
    $from = $start.AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds)
    $after = [long]$faultAt.AddSeconds($script:VLiteS8CampaignUncertaintySeconds).UtcTicks
    $deadline = [long]$faultAt.AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
    $fresh = [Collections.Generic.List[string]]::new()
    $verdict = $null
    $next = [long]0
    while ($true) {
        $now = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
        if ($null -ne $now) {
            Update-VLiteS8CampaignReplicas $repetition $now $names $fresh
            if ((Get-VLiteS8CampaignReady $now $readyBefore).new -gt 0) { $repetition.status = 'FAIL'; $repetition.reason = 'a w0 container answered ready after the fault'; return $repetition }
        }
        $clock = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        if ([long]$clock.UtcTicks -ge $next) {
            $read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $from $Context.identity -Holder $repetition
            $verdict = Get-VLiteS8CampaignWindowVerdict $read.lines $from $Context.servingAttempt
            $repetition.lineCount = @($verdict.lines).Count
            $repetition.lines = @(@($verdict.claims) + @($verdict.capped) | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
            if (@($verdict.claims).Count -gt 0) { $repetition.status = 'FAIL'; $repetition.reason = 'a w0 replica claimed after the fault'; return $repetition }
            $refusals = @(@($verdict.lines) | Where-Object { -not $names.Contains([string]$_.replica) -and [long]$_.time.UtcTicks -gt $after -and
                    (Test-VLiteS8CampaignRefusalIs $_ $script:VLiteS8CampaignClaimed) })
            if ($refusals.Count -gt 0) { $repetition.refusal = Get-VLiteS8CampaignObservation $refusals[0]; break }
            $next = [long]$clock.AddSeconds($script:VLiteS8CampaignConsolePollSeconds).UtcTicks
        }
        if ([long]$clock.UtcTicks -ge $deadline) { break }
        & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds
    }
    # The window closed: w0's readiness once more, then gw's identity at the same repetition.
    $last = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
    $ready = $null
    if ($null -ne $last) {
        Update-VLiteS8CampaignReplicas $repetition $last $names $fresh
        $ready = Get-VLiteS8CampaignReady $last $readyBefore
        if ($ready.new -gt 0) { $repetition.status = 'FAIL'; $repetition.reason = 'a w0 container answered ready after the fault'; return $repetition }
    }
    $gwApp = "vha-s8-$($plan.runId)-gw"
    $gwRevision = Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $repetition $Seams.ArmGet @{ kind = 'revisions'; role = 'gw' }) $gwApp $plan.image.reference
    $gwReason = ''
    if ($null -eq $gwRevision) { $gwReason = 'gw''s revisions are unreadable' }
    elseif ($null -ne $gwRevision.violation) { $repetition.status = 'FAIL'; $repetition.reason = $gwRevision.violation; return $repetition }
    else {
        $gwReplicas = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $repetition $Seams.ReadReplicas @{ role = 'gw'; revision = $gwRevision.name }) $gwRevision.name
        if ($null -eq $gwReplicas) { $gwReason = 'gw''s replicas are unreadable' }
        else { $repetition.gw = [ordered]@{ revision = $gwRevision.name; replicas = $gwReplicas } }
    }
    if ($null -eq $last) { $repetition.reason = 'w0''s replicas are unreadable at the end of the window' }
    elseif (@($verdict.capped).Count -gt 0) { $repetition.reason = 'an unreadable witness line or a quarantine at stage restored in the window, which may hide a claim (AD-C7, AD-C8)' }
    elseif ($null -eq $repetition.refusal) { $repetition.reason = 'no writer_authority_claimed line from a replica listed after the fault, by the bound' }
    elseif ($ready.kept -gt 0) { $repetition.reason = 'a container ready before the fault still is: the fault never took it down (AD-C11)' }
    elseif ($gwReason.Length -gt 0) { $repetition.reason = $gwReason }
    else {
        $repetition.status = 'PENDING'
        $repetition.reason = 'the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
    }
    return $repetition
}
function ConvertFrom-VLiteS8CampaignExecutions($Read) {
    # Row 14's read of one request job's executions (coordinator, the readings of 2fe27f76): ArmGet's 'executions' answer,
    # judged from its bytes. A 404 is a job that is absent. Status 200 and one JSON object whose value lists every
    # execution by its string name, on one page (a nextLink is a list ARM pages), is the job's listing. Anything else is
    # unreadable. Returns {state = listed, absent or unreadable; names}. Paging (coordinator, from the review of S3's
    # 98100077): S3's seam returns a further page as it came, so this reader keeps a partial list from passing. One
    # complete page has exactly ARM's members, value and at most a null nextLink, by ordinal name; any other member, such
    # as another paging token or a member in another case, is unreadable.
    $result = [ordered]@{ state = 'unreadable'; names = [string[]]@() }
    if ($Read -is [Collections.IDictionary] -and ($Read['status'] -is [int] -or $Read['status'] -is [long]) -and $Read['status'] -eq 404) {
        $result.state = 'absent'
        return $result
    }
    $list = ConvertFrom-VLiteS8CampaignRead $Read
    if ($null -eq $list -or $list['value'] -isnot [array] -or ($list.Contains('nextLink') -and $null -ne $list['nextLink'])) { return $result }
    foreach ($key in @($list.PSBase.Keys)) {
        if (-not ([string]::Equals([string]$key, 'value', [StringComparison]::Ordinal) -or [string]::Equals([string]$key, 'nextLink', [StringComparison]::Ordinal))) { return $result }
    }
    $names = [Collections.Generic.List[string]]::new()
    foreach ($execution in $list['value']) {
        if ($execution -isnot [Collections.IDictionary] -or $execution['name'] -isnot [string] -or $execution['name'].Length -eq 0) { return $result }
        $names.Add($execution['name'])
    }
    $result.state = 'listed'
    $result.names = $names.ToArray()
    return $result
}
function Get-VLiteS8CampaignDriverRow($Ledger, $Executions, $Unreadable = @(), $Probe = $null) {
    # campaign-driver: every drv job the run started has exactly one execution with a terminal status (a Failed one is a
    # result). The latest record of each operation is its state. Executions maps each listed job's ID to the execution
    # names its list shows: any dictionary, each list strings only, its IDs read without regard to case, as ARM compares
    # them. A started job its own step deleted (Absent, cleanup Confirmed) was listed by that step before the delete; one
    # that still exists must be listed here (the review of 73b32006). Unreadable names the request jobs whose listing could
    # not be read: no PASS can rule out an execution there, so the row is INCOMPLETE once its FAILs are judged
    # (coordinator, the readings of 2fe27f76). Probe is phase 2's own capacity-probe job, by the plan's exact ID (section 8,
    # run E): phase 2's probe listed it with its one execution after its end, and no start of it can follow once an app
    # exists, so unlisted here it takes that listing. A listing of it here still judges it.
    if ($Executions -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: executions' }
    if ($null -ne $Probe -and ($Probe -isnot [string] -or $Probe.Length -eq 0)) { throw 's8_campaign_refused: probe' }
    $unreadableJobs = [Collections.Generic.List[string]]::new()
    foreach ($job in @($Unreadable)) {
        if ($job -isnot [string]) { throw 's8_campaign_refused: executions' }
        $unreadableJobs.Add($job)
    }
    $listed = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($job in @($Executions.PSBase.Keys)) {
        $list = $Executions[$job]
        if ($job -isnot [string] -or $list -isnot [array] -or @($list | Where-Object { $_ -isnot [string] }).Count -gt 0 -or $listed.ContainsKey($job)) {
            throw 's8_campaign_refused: executions'
        }
        $listed[$job] = [string[]]@($list)
    }
    $latest = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($record in @($Ledger)) {
        if ($record -isnot [Collections.IDictionary] -or $record['operationId'] -isnot [string]) { throw 's8_campaign_refused: ledger' }
        $latest[$record['operationId']] = $record
    }
    $started = [Collections.Generic.List[object]]::new()
    $unknown = [Collections.Generic.List[string]]::new()
    $foreign = [Collections.Generic.List[string]]::new()
    $unlisted = [Collections.Generic.List[string]]::new()
    $startedJobs = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($record in $latest.Values) {
        if (-not [string]::Equals([string]$record['resourceType'], 'Microsoft.App/jobs', [StringComparison]::Ordinal) -or $null -eq $record['executionStatus']) { continue }
        $job = [string]$record['resourceId']
        $null = $startedJobs.Add($job)
        $started.Add([ordered]@{ job = $job; execution = $record['executionName']; status = $record['executionStatus'] })
        if ([Array]::IndexOf([string[]]@('Succeeded', 'Failed'), [string]$record['executionStatus']) -lt 0) { $unknown.Add($job); continue }
        if ($listed.ContainsKey($job)) {
            $names = [string[]]$listed[$job]
            if ($names.Count -ne 1 -or -not [string]::Equals($names[0], [string]$record['executionName'], [StringComparison]::Ordinal)) { $foreign.Add($job) }
        } elseif ($null -ne $Probe -and [string]::Equals($job, $Probe, [StringComparison]::Ordinal)) {
            # Phase 2's own capacity-probe job: phase 2's listing stands for it.
        } elseif (-not ([string]::Equals([string]$record['result'], 'Absent', [StringComparison]::Ordinal) -and
                [string]::Equals([string]$record['cleanupState'], 'Confirmed', [StringComparison]::Ordinal))) { $unlisted.Add($job) }
    }
    foreach ($job in @($listed.Keys)) {
        if (-not $startedJobs.Contains($job) -and @($listed[$job]).Count -gt 0) { $foreign.Add($job) }
    }
    $observations = @{ executions = $started.ToArray(); unreadable = $unreadableJobs.ToArray() }
    if ($foreign.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a drv job shows an execution beside its one start, or without one' $observations) }
    if ($started.Count -eq 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no drv start was recorded' $observations) }
    if ($unknown.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' $observations) }
    if ($unreadableJobs.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a request job''s executions listing is unreadable' $observations) }
    if ($unlisted.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a started drv job that still exists has no executions listing' $observations) }
    return (New-VLiteS8CampaignOutcome 'PASS' 'every drv start has its one execution and a terminal status' $observations)
}
function New-VLiteS8CampaignRows($Landed) {
    # Every row of the table, in its order. The rows the campaign never drives are decided here: a blocked row is NOT
    # EXECUTED (33(d)); an offline, incomplete or not-passed row keeps its disposition; a live or refusal row whose
    # prerequisites haven't landed waits for them; the two AD-C6 rows are NOT EXECUTED with their residuals.
    $landedSet = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($item in @($Landed)) {
        if ($item -isnot [string] -or [Array]::IndexOf([string[]]$script:VLiteS8ScenarioPrerequisites, $item) -lt 0) { throw 's8_campaign_refused: landed' }
        $null = $landedSet.Add($item)
    }
    $table = Get-VLiteS8Scenarios
    Assert-VLiteS8Scenarios $table
    $rows = [Collections.Generic.List[object]]::new()
    foreach ($scenario in $table) {
        $row = [ordered]@{ id = $scenario.id; disposition = $scenario.disposition; status = $null; reason = ''; observations = $null; evidence = @() }
        $disposition = [string]$scenario.disposition
        if ([string]::Equals($disposition, 'blocked', [StringComparison]::Ordinal)) {
            $row.status = 'NOT EXECUTED'; $row.reason = 'blocked by decision 33(d)'
        } elseif ($script:VLiteS8CampaignCarried.Contains($disposition)) {
            $row.status = $script:VLiteS8CampaignCarried[$disposition]; $row.reason = 'not driven live: its disposition stands'
        } elseif ($script:VLiteS8CampaignResiduals.Contains([string]$scenario.id)) {
            $row.status = 'NOT EXECUTED'; $row.reason = $script:VLiteS8CampaignResiduals[[string]$scenario.id]
        } else {
            $waiting = @(@($scenario.requires) | Where-Object { -not $landedSet.Contains([string]$_) })
            if ($waiting.Count -gt 0) { $row.status = 'NOT EXECUTED'; $row.reason = 'waits for ' + ($waiting -join ', ') }
        }
        $rows.Add($row)
    }
    return ,$rows.ToArray()
}

# ---------------------------------------------------------------------------------------------------------------------
# Slice 2: the transfer (rows 4 to 10), S8-01's sequence (row 11) and the campaign.

# Decision 41 amendment A (S5, batch 73): transfer-report's line and the drv forms of work's, each printed first on every
# outcome in campaign-binding's grammar (campaign_binding.rs line()): "<marker> <JSON>", printable ASCII within MAX_LINE,
# the JSON a serde_json Value printed compact (its keys sorted at every depth), its schema the marker. Unlike C4's
# canonical profile it carries null: a member the run did not reach is null.
$script:VLiteS8CampaignLineMax = 16384
$script:VLiteS8CampaignReportMarker = 'vlite.dd009-transfer-report/1'
$script:VLiteS8CampaignReportMembers = @('acknowledgement', 'code', 'profile', 'report', 'schema', 'target', 'tenant', 'tenant_id')
$script:VLiteS8CampaignReportTarget = @('authority_prefix', 'authority_store_id', 'installation_id', 'lifecycle_generation', 'lineage', 'scope_id')
# The line's report: failover.rs's LossReport, its members sorted as serialized (its report_id is never empty here).
$script:VLiteS8CampaignLossReportMembers = @('archive_status', 'archived', 'archived_unix_ms', 'epoch', 'lineage', 'loss', 'observation', 'phase', 'report_id',
    'revision', 'scope_id', 'writer_id_prefix')
$script:VLiteS8CampaignWorkMarker = 'vlite.dd009-drv-work/1'
$script:VLiteS8CampaignWorkMembers = @('attempt', 'code', 'operation_id', 'outcome', 'schema', 'tenant_id', 'transfer')
$script:VLiteS8CampaignWorkTransfer = @('ended', 'epoch', 'journal_recorded', 'phase_two_operation_id', 'receipt_digest', 'suffix_pending')
$script:VLiteS8CampaignWorkOutcomes = @('blocked', 'transferred', 'unknown')
$script:VLiteS8CampaignStageMarker = 'vlite.dd009-c4-stage/1'
# AD-C9: a refused xfer or stage prints no line of its own, only tenant-deployment's one compact stderr line
# {"error":"<code>: <message>"} (vlite-server.rs), which the campaign reads through ReadConsole's job query.
$script:VLiteS8CampaignErrorMarker = '{"error":'
# Decision 23(d), its bytes as the coordinator ruled them (2026-12-05): a bootstrap transfer of a never-activated tenant
# binds SHA-256 over "vlite.not-activated/1", LF, and the seed receipt's digest as lowercase hex: SHA-256 over
# seed-receipt.json's exact bytes (batch 78), the value the /2 publish receipt carries as its seed_receipt_digest.
$script:VLiteS8CampaignNotActivated = 'vlite.not-activated/1'
# seed-receipt.json, the engine's create-only receipt of the seeded database (seed.rs SeedReceipt), as campaign-binding's
# product half carries it, and the seed intent that names it (no_readers_authorization.rs Intent): their schemas and their
# members, each in its declaration order.
$script:VLiteS8CampaignSeedReceiptSchema = 'vlite.tenant-seed-receipt/1'
$script:VLiteS8CampaignSeedReceiptMembers = @('schema', 'operation_id', 'configuration_digest', 'lineage', 'database_digest')
$script:VLiteS8CampaignSeedIntentSchema = 'vlite.seed-absent-intent/1'
$script:VLiteS8CampaignSeedIntentMembers = @('schema', 'tenant_id', 'installation_id', 'scope_id', 'seed_id', 'lineage', 'archive_target',
    'archive_target_sha256', 'seed_configuration_digest', 'database_digest', 'no_readers_approval', 'approval_request', 'seed_receipt')
# Operations::operation_id (tenant_provisioning.rs) for the command line's principal (admin.rs CLI_ACTOR).
$script:VLiteS8CampaignOperationSchema = 'vlite.tenant-operation/1'
$script:VLiteS8CampaignCliActor = 'cli:tenant-deployment'
# S5's retry-later codes. A step refused with one of them, or with a code naming an unavailable or indeterminate store,
# says nothing about the product: it takes its next n, at most once, and its row is INCOMPLETE if that fails too.
$script:VLiteS8CampaignRetryLater = @('admin_dir_busy', 'drv_request_missing', 'drv_request_unavailable')
$script:VLiteS8CampaignAttempts = 2
# This module's bounds: a refused step's line, w0's readiness from work's end, and the receipt with its S3 events.
$script:VLiteS8CampaignStepLineWaitSeconds = 900
$script:VLiteS8CampaignReadyWaitSeconds = 900
$script:VLiteS8CampaignReceiptWaitSeconds = 1200
# S8-01's faults, in the campaign's order (row 11).
$script:VLiteS8CampaignFaults = @('revision-restart', 'replica-deletion', 'emptydir-loss', 'scale-zero-one')
$script:VLiteS8CampaignSeams = @('ArmGet', 'Clock', 'CollectLive', 'D9Step', 'Fault', 'ReadConsole', 'ReadOutput', 'ReadReplicas',
    'RequestStep', 'Sleep', 'StepGate')

function ConvertFrom-VLiteS8CampaignLine($Line, [string]$Marker, [string[]]$Members) {
    # One line in campaign-binding's grammar: "<marker> <JSON>", printable ASCII within MAX_LINE, the JSON one object of
    # exactly these members, byte for byte its own canonical form, whose schema is the marker. Returns it, or $null.
    if ($Line -isnot [string] -or $Line.Length -gt $script:VLiteS8CampaignLineMax -or $Line -cmatch '[^\x20-\x7e]' -or
        -not $Line.StartsWith($Marker + ' ', [StringComparison]::Ordinal)) { return $null }
    $json = $Line.Substring($Marker.Length + 1)
    $value = ConvertFrom-VLiteS8CampaignObject $json $Members
    if ($null -eq $value) { return $null }
    $canonical = $null
    try { $canonical = ConvertTo-VLiteS8Canonical $value } catch { return $null }
    if (-not [string]::Equals($canonical, $json, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$value['schema'], $Marker, [StringComparison]::Ordinal)) { return $null }
    return $value
}

function Test-VLiteS8CampaignIdentity($Value, $Identity) {
    # installation_id, scope_id and lineage: exactly the run identity's.
    foreach ($pair in @(@('installation_id', 'installationId'), @('scope_id', 'scopeId'), @('lineage', 'lineage'))) {
        if ($Value[$pair[0]] -isnot [string] -or -not [string]::Equals($Value[$pair[0]], [string]$Identity[$pair[1]], [StringComparison]::Ordinal)) { return $false }
    }
    return $true
}

function Test-VLiteS8CampaignPrefix($Prefix) {
    # failover_operations.rs valid_prefix: empty, or slash-ended components of [A-Za-z0-9._-], none . or ..
    if ($Prefix -isnot [string]) { return $false }
    if ($Prefix.Length -eq 0) { return $true }
    if ($Prefix -cnotmatch '\A(?:[A-Za-z0-9._-]+/)+\z') { return $false }
    foreach ($component in $Prefix.Substring(0, $Prefix.Length - 1).Split([char]'/')) {
        if ([string]::Equals($component, '.', [StringComparison]::Ordinal) -or [string]::Equals($component, '..', [StringComparison]::Ordinal)) { return $false }
    }
    return $true
}

function Get-VLiteS8CampaignOperationId([string]$Key) {
    # The operation an xfer with this idempotency key accepts, known before the step runs: the first 32 hex of
    # SHA-256("vlite.tenant-operation/1" NUL "cli:tenant-deployment" NUL key).
    if ($Key -cnotmatch '\A[A-Za-z0-9._-]{1,256}\z') { throw 's8_campaign_refused: idempotency key' }
    $text = $script:VLiteS8CampaignOperationSchema + [char]0 + $script:VLiteS8CampaignCliActor + [char]0 + $Key
    return (Get-VLiteS8Sha256 ([Text.Encoding]::UTF8.GetBytes($text))).Substring(0, 32)
}

function Get-VLiteS8CampaignRouteReceiptDigest([string]$SeedReceiptDigest) {
    # Decision 23(d): lowercase hex SHA-256 over the ASCII bytes of "vlite.not-activated/1", LF, and the seed receipt's digest.
    if ($SeedReceiptDigest -cnotmatch '\A[0-9a-f]{64}\z') { throw 's8_campaign_refused: seed receipt digest' }
    return (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($script:VLiteS8CampaignNotActivated + "`n" + $SeedReceiptDigest)))
}

function Get-VLiteS8CampaignSeedReceiptDigest($Product, [string]$TenantId, $Identity) {
    # Decision 23(d)'s seed receipt digest (batch 78; run B, 2ab6c08d5013): SHA-256 over seed-receipt.json's exact bytes,
    # LF included. The product half is phase 2's, as ConvertFrom-VLiteS8C4ProductLines returns it: its scope this tenant and
    # run identity in C4's form; the receipt where WP-B1 keeps it, <authority prefix>seed-origins/v1/<tenant>/
    # seed-receipt.json, strict UTF-8 and byte for byte the engine's own form of exactly its members (serde_json's compact
    # form in their declaration order, then LF), its lineage a nonzero u64 whose 16-hex form is the identity's, exact over
    # the whole range and never read through a JSON number; and the seed intent naming exactly that object, its name, ETag
    # and digest. Every failure refuses.
    $refusal = 's8_campaign_refused: seed receipt'
    $scope = $null; $receipt = $null; $intent = $null
    if ($Product -is [Collections.IDictionary]) { $scope = $Product['scope']; $receipt = $Product['seed_receipt']; $intent = $Product['seed_intent'] }
    try { Assert-VLiteS8C4Schema $scope 'scope' } catch { throw $refusal }
    if (-not [string]::Equals([string]$scope['tenant_id'], $TenantId, [StringComparison]::Ordinal) -or $Identity -isnot [Collections.IDictionary] -or
        -not (Test-VLiteS8CampaignIdentity $scope $Identity) -or
        $receipt -isnot [Collections.IDictionary] -or $receipt['bytes'] -isnot [byte[]] -or $intent -isnot [Collections.IDictionary] -or $intent['bytes'] -isnot [byte[]] -or
        -not [string]::Equals([string]$receipt['name'], "$($scope['authority']['prefix'])seed-origins/v1/$TenantId/seed-receipt.json", [StringComparison]::Ordinal)) {
        throw $refusal
    }
    $strict = [Text.UTF8Encoding]::new($false, $true)
    $text = $null; $intentText = $null
    try { $text = $strict.GetString($receipt['bytes']); $intentText = $strict.GetString($intent['bytes']) } catch { throw $refusal }
    $value = ConvertFrom-VLiteS8CampaignObject $text $script:VLiteS8CampaignSeedReceiptMembers
    if ($null -eq $value -or $value['operation_id'] -cnotmatch '\A[0-9a-f]{32}\z' -or $value['configuration_digest'] -cnotmatch '\A[0-9a-f]{64}\z' -or
        $value['database_digest'] -cnotmatch '\A[0-9a-f]{64}\z') {
        throw $refusal
    }
    # The engine's form (serde_json's compact form of SeedReceipt, then LF): the text around the lineage rebuilt from the
    # parsed values, so only that member order, no whitespace, one LF and this schema are equal; between them, the
    # lineage's decimal digits as the engine writes a u64, read from the text and never through a JSON number (pwsh reads
    # one at or above 2^63 as a BigInteger, Windows PowerShell 5.1 as a Decimal). As the product's reader checks it
    # (no_readers_authorization.rs): a u64, nonzero, whose 16-hex form (cloud_backup.rs lineage_hex) is the identity's.
    $head = '{"schema":"' + $script:VLiteS8CampaignSeedReceiptSchema + '","operation_id":"' + $value['operation_id'] + '","configuration_digest":"' +
        $value['configuration_digest'] + '","lineage":'
    $tail = ',"database_digest":"' + $value['database_digest'] + '"}' + "`n"
    $digits = ''
    if ($text.StartsWith($head, [StringComparison]::Ordinal) -and $text.EndsWith($tail, [StringComparison]::Ordinal)) {
        $digits = $text.Substring($head.Length, $text.Length - $head.Length - $tail.Length)
    }
    $lineage = [UInt64]0
    if ($digits -cnotmatch '\A[1-9][0-9]{0,19}\z' -or
        -not [UInt64]::TryParse($digits, [Globalization.NumberStyles]::None, [Globalization.CultureInfo]::InvariantCulture, [ref]$lineage) -or
        -not [string]::Equals($lineage.ToString('x16', [Globalization.CultureInfo]::InvariantCulture), [string]$Identity['lineage'], [StringComparison]::Ordinal)) {
        throw $refusal
    }
    $digest = Get-VLiteS8Sha256 $receipt['bytes']
    $named = ConvertFrom-VLiteS8CampaignObject $intentText $script:VLiteS8CampaignSeedIntentMembers
    if ($null -eq $named -or $named['schema'] -isnot [string] -or -not [string]::Equals($named['schema'], $script:VLiteS8CampaignSeedIntentSchema, [StringComparison]::Ordinal) -or
        -not [string]::Equals((ConvertTo-VLiteS8Canonical $named['seed_receipt']), (ConvertTo-VLiteS8Canonical ([ordered]@{ etag = $receipt['etag']; name = $receipt['name']; sha256 = $digest })),
            [StringComparison]::Ordinal)) {
        throw $refusal
    }
    return $digest
}

function ConvertFrom-VLiteS8CampaignReport($Line, [string]$TenantId, $Identity) {
    # transfer-report's line (amendment A) for the bootstrap transfer: exactly its members; no code; the disposable-v1
    # profile; this tenant, neither routed nor reserved; the run identity at epoch 1 and lifecycle generation 1, as the
    # decimal text DecimalU64 writes; and an acknowledgement that is the loss report's own ID, epoch and revision. The
    # report is exactly the loss report's members, by count as well as by name (a member's name may hold the join's
    # comma), diagnostic-free as transfer.rs's reported() writes it (report_from with no archive status and no
    # observation): no archive status or archive time, no observation, and an unknown loss. Each text member the handler
    # reads is a JSON string, not an array of one. Returns the acknowledgement and the six target fields, as xfer's
    # request copies them.
    $value = ConvertFrom-VLiteS8CampaignLine $Line $script:VLiteS8CampaignReportMarker $script:VLiteS8CampaignReportMembers
    $ack = $null; $target = $null; $report = $null; $tenant = $null
    if ($null -ne $value) { $ack = $value['acknowledgement']; $target = $value['target']; $report = $value['report']; $tenant = $value['tenant'] }
    if ($null -eq $value -or $null -ne $value['code'] -or $value['schema'] -isnot [string] -or
        $value['profile'] -isnot [string] -or -not [string]::Equals($value['profile'], 'disposable-v1', [StringComparison]::Ordinal) -or
        $value['tenant_id'] -isnot [string] -or -not [string]::Equals($value['tenant_id'], $TenantId, [StringComparison]::Ordinal) -or
        $tenant -isnot [Collections.IDictionary] -or -not [string]::Equals((Get-VLiteS8SortedKeys $tenant), 'reserved,routed', [StringComparison]::Ordinal) -or
        $tenant['reserved'] -isnot [bool] -or $tenant['reserved'] -or $tenant['routed'] -isnot [bool] -or $tenant['routed'] -or
        $ack -isnot [Collections.IDictionary] -or
        -not [string]::Equals((Get-VLiteS8SortedKeys $ack), 'expected_epoch,expected_revision,report_id', [StringComparison]::Ordinal) -or
        $ack['expected_epoch'] -isnot [string] -or -not [string]::Equals($ack['expected_epoch'], '1', [StringComparison]::Ordinal) -or
        $ack['expected_revision'] -isnot [string] -or $ack['expected_revision'] -cnotmatch '\A[0-9a-f]{32}\z' -or
        $ack['report_id'] -isnot [string] -or $ack['report_id'] -cnotmatch '\A[0-9a-f]{64}\z' -or
        $target -isnot [Collections.IDictionary] -or
        -not [string]::Equals((Get-VLiteS8SortedKeys $target), ($script:VLiteS8CampaignReportTarget -join ','), [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8CampaignIdentity $target $Identity) -or
        $target['authority_store_id'] -isnot [string] -or $target['authority_store_id'] -cnotmatch '\A[\x21-\x7e]{1,512}\z' -or
        -not (Test-VLiteS8CampaignPrefix $target['authority_prefix']) -or
        $target['lifecycle_generation'] -isnot [string] -or -not [string]::Equals($target['lifecycle_generation'], '1', [StringComparison]::Ordinal) -or
        $report -isnot [Collections.IDictionary] -or
        -not [string]::Equals((Get-VLiteS8SortedKeys $report), ($script:VLiteS8CampaignLossReportMembers -join ','), [StringComparison]::Ordinal) -or
        $report.PSBase.Count -ne $script:VLiteS8CampaignLossReportMembers.Count -or
        $null -ne $report['archive_status'] -or $null -ne $report['archived_unix_ms'] -or $null -ne $report['observation'] -or
        -not [string]::Equals((ConvertTo-VLiteS8Canonical $report['loss']), '{"kind":"unknown"}', [StringComparison]::Ordinal) -or
        $report['report_id'] -isnot [string] -or -not [string]::Equals($report['report_id'], $ack['report_id'], [StringComparison]::Ordinal) -or
        ($report['epoch'] -isnot [int] -and $report['epoch'] -isnot [long]) -or [long]$report['epoch'] -ne 1 -or
        $report['revision'] -isnot [string] -or -not [string]::Equals($report['revision'], $ack['expected_revision'], [StringComparison]::Ordinal) -or
        $report['scope_id'] -isnot [string] -or -not [string]::Equals($report['scope_id'], $target['scope_id'], [StringComparison]::Ordinal) -or
        $report['lineage'] -isnot [string] -or -not [string]::Equals($report['lineage'], $target['lineage'], [StringComparison]::Ordinal)) {
        throw 's8_campaign_refused: transfer report'
    }
    $copy = [ordered]@{}
    foreach ($field in $script:VLiteS8CampaignReportTarget) { $copy[$field] = [string]$target[$field] }
    return [ordered]@{ acknowledgement = [ordered]@{ expected_epoch = [string]$ack['expected_epoch']; expected_revision = [string]$ack['expected_revision']
            report_id = [string]$ack['report_id'] }; target = $copy }
}

function New-VLiteS8CampaignTransferRequest($Report, $Plan, [string]$RouteReceiptDigest, [string]$Key) {
    # xfer's TransferRequest (S5's contract; the coordinator's rulings of 2026-12-05): transfer-report's acknowledgement and
    # six target fields, then the four the plan fixes: w0's app by its name and by its ARM ID, the qual environment's ARM
    # ID, and decision 23(d)'s route receipt digest. The plan names the environment as a JSON string, in any case as ARM
    # compares it; the request carries the harness's own spelling, as the product compares it exactly (failover_proof.rs
    # check_target). Returns the request's canonical bytes.
    $ids = $null
    try { $ids = Get-VLiteS8RunIds ([string]$Plan.runId) } catch { throw 's8_campaign_refused: transfer request' }
    $environment = $Plan.environmentId
    if ($Report -isnot [Collections.IDictionary] -or $Report['acknowledgement'] -isnot [Collections.IDictionary] -or $Report['target'] -isnot [Collections.IDictionary] -or
        $Plan.tenantId -isnot [string] -or $Plan.tenantId -cnotmatch '\A[0-9a-f]{32}\z' -or
        $environment -isnot [string] -or -not [string]::Equals($environment, $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or
        $RouteReceiptDigest -cnotmatch '\A[0-9a-f]{64}\z' -or $Key -cnotmatch '\A[A-Za-z0-9._-]{1,256}\z') {
        throw 's8_campaign_refused: transfer request'
    }
    $target = $Report['target']
    $submission = [ordered]@{ contents = @(); idempotency_key = $Key
        request = [ordered]@{ acknowledgement = $Report['acknowledgement']; kind = 'transfer'
            target = [ordered]@{ app_resource_id = [string]$ids.apps['w0']; authority_prefix = $target['authority_prefix']
                authority_store_id = $target['authority_store_id']; environment_resource_id = $script:VLiteS8EnvironmentId; installation_id = $target['installation_id']
                lifecycle_generation = $target['lifecycle_generation']; lineage = $target['lineage']; route_receipt_digest = $RouteReceiptDigest
                scope_id = $target['scope_id']; target_id = "vha-s8-$($Plan.runId)-w0" }
            tenant_id = $Plan.tenantId } }
    return ,([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8Canonical $submission)))
}

function ConvertFrom-VLiteS8CampaignWork($Line) {
    # work's drv-form line (amendment A, admin.rs WorkLine): exactly its members, each in its form or null where the run
    # didn't reach it, and consistent as WorkLine writes them: an attempt only with its operation; a refusal before the
    # operation is named carries its code alone; a null code only on a run with its operation, tenant and outcome; and a
    # transfer only for a transferred outcome. Returns the object, or $null.
    $value = ConvertFrom-VLiteS8CampaignLine $Line $script:VLiteS8CampaignWorkMarker $script:VLiteS8CampaignWorkMembers
    if ($null -eq $value) { return $null }
    $attempt = $value['attempt']; $code = $value['code']; $operation = $value['operation_id']; $outcome = $value['outcome']
    $tenant = $value['tenant_id']; $transfer = $value['transfer']
    if (($null -ne $attempt -and ($attempt -isnot [string] -or $attempt -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z')) -or
        ($null -ne $code -and ($code -isnot [string] -or $code -cnotmatch '\A[a-z0-9_]{1,64}\z')) -or
        ($null -ne $operation -and ($operation -isnot [string] -or $operation -cnotmatch '\A[0-9a-f]{32}\z')) -or
        ($null -ne $outcome -and [Array]::IndexOf([string[]]$script:VLiteS8CampaignWorkOutcomes, [string]$outcome) -lt 0) -or
        ($null -ne $tenant -and ($tenant -isnot [string] -or $tenant -cnotmatch '\A[0-9a-f]{32}\z')) -or
        (($null -eq $attempt) -xor ($null -eq $operation)) -or
        ($null -eq $code -and ($null -eq $operation -or $null -eq $outcome -or $null -eq $tenant)) -or
        ($null -eq $operation -and ($null -eq $code -or $null -ne $outcome -or $null -ne $tenant -or $null -ne $transfer))) {
        return $null
    }
    if ($null -ne $transfer -and ($transfer -isnot [Collections.IDictionary] -or
            -not [string]::Equals((Get-VLiteS8SortedKeys $transfer), ($script:VLiteS8CampaignWorkTransfer -join ','), [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$outcome, 'transferred', [StringComparison]::Ordinal) -or
            $transfer['ended'] -isnot [bool] -or $transfer['journal_recorded'] -isnot [bool] -or
            ($transfer['epoch'] -isnot [int] -and $transfer['epoch'] -isnot [long]) -or [long]$transfer['epoch'] -lt 1 -or
            $transfer['phase_two_operation_id'] -isnot [string] -or $transfer['phase_two_operation_id'] -cnotmatch '\A[0-9a-f]{64}\z' -or
            $transfer['receipt_digest'] -isnot [string] -or $transfer['receipt_digest'] -cnotmatch '\A[0-9a-f]{64}\z' -or
            ($null -ne $transfer['suffix_pending'] -and ($transfer['suffix_pending'] -isnot [string] -or $transfer['suffix_pending'] -cnotmatch '\A[\x20-\x7e]{1,256}\z')))) {
        return $null
    }
    return $value
}

function Get-VLiteS8CampaignWorkOutcome($Step, $Read, [string]$OperationId, [string]$TenantId) {
    # One work or suffix run, from its execution's final status and its drv-work line, printed on every outcome: landed (T
    # landed and this operation's journal records it, production's routed exit-1 qualification_missing included),
    # unrecorded (T landed, but the journal does not record it, so the transfer stays reserved), blocked (T was not
    # dispatched and cannot be), unknown (T may have been dispatched, or no line came), refused (before T ran), or
    # unreadable (a line that doesn't parse, contradicts the exit status, or names another operation or tenant).
    $result = [ordered]@{ outcome = 'unknown'; code = $null; reason = ''; line = $null }
    $status = ''
    if ($Step -is [Collections.IDictionary]) { $status = [string]$Step['status'] }
    $succeeded = [string]::Equals($status, 'Succeeded', [StringComparison]::Ordinal)
    if (-not $succeeded -and -not [string]::Equals($status, 'Failed', [StringComparison]::Ordinal)) {
        $result.reason = 'its execution has no terminal status'
        return $result
    }
    if ($Read -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$Read['status'], 'Found', [StringComparison]::Ordinal) -or
        $Read['lines'] -isnot [Collections.IDictionary]) {
        $result.reason = 'no drv-work line came within the log bound'
        return $result
    }
    $result.outcome = 'unreadable'
    $value = $null
    if (@($Read['lines'].PSBase.Keys).Count -eq 1) { $value = ConvertFrom-VLiteS8CampaignWork $Read['lines'][$script:VLiteS8CampaignWorkMarker] }
    if ($null -eq $value) { $result.reason = 'its drv-work line is unreadable'; return $result }
    $result.line = $value
    $result.code = $value['code']
    if ($succeeded -xor ($null -eq $value['code'])) { $result.reason = 'its drv-work line contradicts its exit status'; return $result }
    if (($null -ne $value['operation_id'] -and -not [string]::Equals([string]$value['operation_id'], $OperationId, [StringComparison]::Ordinal)) -or
        ($null -ne $value['tenant_id'] -and -not [string]::Equals([string]$value['tenant_id'], $TenantId, [StringComparison]::Ordinal))) {
        $result.reason = 'its drv-work line names another operation or tenant'
        return $result
    }
    if ($null -eq $value['outcome']) { $result.outcome = 'refused'; $result.reason = "refused $($value['code'])"; return $result }
    if ([string]::Equals([string]$value['outcome'], 'transferred', [StringComparison]::Ordinal)) {
        if ($null -eq $value['transfer']) { $result.reason = 'its drv-work line says transferred without T'; return $result }
        # Section J: T landed when the outcome is transferred and this operation's journal records it.
        if (-not $value['transfer']['journal_recorded']) {
            $result.outcome = 'unrecorded'; $result.reason = 'T landed, but this operation''s journal does not record it'; return $result
        }
        $result.outcome = 'landed'
        $result.reason = 'T landed'
        return $result
    }
    $result.outcome = [string]$value['outcome']
    if ([string]::Equals($result.outcome, 'blocked', [StringComparison]::Ordinal)) { $result.reason = 'T was not dispatched and cannot be' }
    else { $result.reason = 'T may have been dispatched' }
    return $result
}

function Get-VLiteS8CampaignStepRefusalQuery($JobName, $ExecutionName) {
    # AD-C9: a Failed xfer's or stage's refusal, tenant-deployment's one compact stderr line, among that execution's rows,
    # in the log channel's execution query, its projection and its order.
    try { Assert-VLiteS8LogExecution $JobName $ExecutionName } catch { throw 's8_campaign_refused: step query' }
    return (Get-VLiteS8LogExecutionQuery $JobName $ExecutionName (" | where Log startswith_cs '" + $script:VLiteS8CampaignErrorMarker + "'"))
}

function ConvertFrom-VLiteS8CampaignStepRefusal($Rows, [string]$JobName, [string]$ExecutionName) {
    # The execution's rows: each this environment's, the job's and one of the execution's replicas, or the read refuses.
    # Its refusal is one line of exactly {error}, the error "<code>: <message>". Returns Found and its code, None before it
    # arrives, or Unreadable: a refusal line that doesn't parse, or more than one.
    $codes = [Collections.Generic.List[string]]::new()
    $unreadable = $false
    foreach ($row in @($Rows)) {
        if ($row -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: step row' }
        foreach ($column in @('TimeGenerated', 'JobName', 'ContainerGroupName', 'Log', '_ResourceId')) {
            if ($row[$column] -isnot [string]) { throw 's8_campaign_refused: step row' }
        }
        if (-not [string]::Equals($row['_ResourceId'], $script:VLiteS8EnvironmentId, [StringComparison]::OrdinalIgnoreCase) -or
            -not [string]::Equals($row['JobName'], $JobName, [StringComparison]::Ordinal) -or
            -not $row['ContainerGroupName'].StartsWith($ExecutionName + '-', [StringComparison]::Ordinal) -or
            $row['ContainerGroupName'].Length -le $ExecutionName.Length + 1) {
            throw 's8_campaign_refused: step row'
        }
        $log = $row['Log']
        if (-not $log.StartsWith($script:VLiteS8CampaignErrorMarker, [StringComparison]::Ordinal)) { continue }
        $value = ConvertFrom-VLiteS8CampaignObject $log.TrimEnd() @('error')
        $match = $null
        if ($null -ne $value -and $value['error'] -is [string]) { $match = [regex]::Match($value['error'], '\A([a-z0-9_]{1,64}): ') }
        if ($null -eq $match -or -not $match.Success) { $unreadable = $true; continue }
        $codes.Add($match.Groups[1].Value)
    }
    if ($unreadable -or $codes.Count -gt 1) { return [ordered]@{ status = 'Unreadable'; code = $null } }
    if ($codes.Count -eq 0) { return [ordered]@{ status = 'None'; code = $null } }
    return [ordered]@{ status = 'Found'; code = $codes[0] }
}

function Read-VLiteS8CampaignStepRefusal($Seams, $Step, $NotBeforeUtc, $Holder = $null) {
    # A Failed xfer's or stage's refusal line through ReadConsole's job query, polled every ConsolePollSeconds until it
    # reads or the bound. Returns its status, its code and every read's evidence. Each read's evidence joins Holder's (the
    # step's record) as it arrives, before its rows are read, so a stop keeps it (B2).
    if ($null -eq $Holder) { $Holder = [ordered]@{ evidence = @() } }
    $job = [string]$Step['job']
    $name = $job.Substring($job.LastIndexOf([char]'/') + 1)
    $query = Get-VLiteS8CampaignStepRefusalQuery $name $Step['execution']
    $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignStepLineWaitSeconds).UtcTicks
    while ($true) {
        $read = & $Seams.ReadConsole @{ job = $name; execution = $Step['execution']; query = $query; notBeforeUtc = (ConvertTo-VLiteS8CampaignTime $NotBeforeUtc) }
        Add-VLiteS8CampaignEvidence $Holder $read
        Assert-VLiteS8CampaignConsoleRead $read
        $found = ConvertFrom-VLiteS8CampaignStepRefusal $read['rows'] $name $Step['execution']
        if (-not [string]::Equals($found.status, 'None', [StringComparison]::Ordinal) -or
            [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) {
            $found['evidence'] = @($Holder.evidence)
            return $found
        }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
    }
}

function Test-VLiteS8CampaignIndeterminate([string]$Code) {
    # A code that says nothing about the product: S5's retry-later codes, and an unavailable or indeterminate store or slot.
    return ([Array]::IndexOf([string[]]$script:VLiteS8CampaignRetryLater, $Code) -ge 0 -or $Code -cmatch '_(?:unavailable|indeterminate)\z')
}

function Get-VLiteS8CampaignRefusalVerdict([string]$Step, $Refusal) {
    # A Failed xfer or stage, from its refusal line: a code that says nothing about the product takes the next n, and is
    # INCOMPLETE if it was the last; any other code is the product's refusal, a FAIL. No line, or an unreadable one, is
    # INCOMPLETE.
    if ([string]::Equals([string]$Refusal.status, 'None', [StringComparison]::Ordinal)) {
        return [ordered]@{ retry = $false; status = 'INCOMPLETE'; reason = "$Step failed with no refusal line" }
    }
    if (-not [string]::Equals([string]$Refusal.status, 'Found', [StringComparison]::Ordinal)) {
        return [ordered]@{ retry = $false; status = 'INCOMPLETE'; reason = "$Step failed with an unreadable refusal line" }
    }
    if (Test-VLiteS8CampaignIndeterminate $Refusal.code) {
        return [ordered]@{ retry = $true; status = 'INCOMPLETE'; reason = "$Step refused $($Refusal.code), which says nothing about the product" }
    }
    return [ordered]@{ retry = $false; status = 'FAIL'; reason = "$Step refused $($Refusal.code)" }
}

function Invoke-VLiteS8CampaignRequest($Seams, [string]$Step, $Values, $Steps, $Collections = $null) {
    # One request step: the caller's gate, then RequestStep (Invoke-VLiteS8RequestStep: the request published, the job's
    # one start, its end), recorded in Steps from before its start. A throw (an Unknown start, a broken invariant) or a
    # malformed result stops the campaign. Collections, the suffix's live packet checks (batch 80), go on its record.
    $null = & $Seams.StepGate $Step
    $start = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
    $record = [ordered]@{ step = $Step; n = $null; job = $null; execution = $null; status = $null; request = $null; outcome = 'started'; code = $null
        reason = ''; evidence = @() }
    if ($null -ne $Collections) { $record['collections'] = $Collections }
    $Steps.Add($record)
    $result = & $Seams.RequestStep $Step $Values
    if ($result -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$result['step'], $Step, [StringComparison]::Ordinal) -or
        ($result['n'] -isnot [int] -and $result['n'] -isnot [long]) -or $result['n'] -lt 0 -or $result['n'] -gt 9 -or
        $result['job'] -isnot [string] -or $result['execution'] -isnot [string] -or $result['status'] -isnot [string]) {
        throw "the $Step step's result is malformed"
    }
    foreach ($field in @('n', 'job', 'execution', 'status', 'request')) { $record[$field] = $result[$field] }
    return [ordered]@{ record = $record; result = $result; start = $start }
}

function Read-VLiteS8CampaignOutput($Seams, $Attempt, [string]$Marker) {
    # A request step's marker line through ReadOutput (Read-VLiteS8StepOutput over the run's channel), read from the step's
    # start as a UTC DateTime, as that reader takes it. Its query and response refs join the step's evidence.
    $job = [string]$Attempt.result['job']
    $read = & $Seams.ReadOutput @{ job = $job.Substring($job.LastIndexOf([char]'/') + 1); execution = $Attempt.result['execution']; markers = @($Marker)
        notBeforeUtc = $Attempt.start.UtcDateTime }
    if ($read -is [Collections.IDictionary]) { $Attempt.record['evidence'] = @(@($read['query'], $read['response']) | Where-Object { $null -ne $_ }) }
    return $read
}

function Invoke-VLiteS8CampaignReadiness($Context, $Seams, $Result = $null) {
    # AD-C3 with R-C3: w0's replicas every ReadinessSeconds from work's end, until a ready sample taken at least 2U after
    # the first ready answer, so one falls after the confirmation plus U; at most ReadyWaitSeconds. Each sample keeps its
    # request and response times, since the platform's ready can lag w0's /ready by seconds (R-C3). Every read's evidence
    # joins Result's as it arrives, in call order, so a stop keeps it (B2); Result is the work run's own, on its step record
    # (B1). workEnded is the clock as sampling begins, when work's RequestStep returned: its execution's end as the campaign
    # saw it, since RequestStep's result carries no end time (R-C6).
    $plan = $Context.plan
    if ($null -eq $Result) { $Result = [ordered]@{ workEnded = $null; revision = $null; samples = @(); reason = ''; evidence = @() } }
    $started = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
    $Result.workEnded = Get-VLiteS8CampaignTimeText $started
    $revision = Get-VLiteS8CampaignRevision (Invoke-VLiteS8CampaignSeam $Result $Seams.ArmGet @{ kind = 'revisions'; role = 'w0' }) "vha-s8-$($plan.runId)-w0" $plan.image.reference
    if ($null -eq $revision -or $null -ne $revision.violation) {
        $Result.reason = 'w0''s revision is unreadable or not its one active revision'
        return $Result
    }
    $samples = [Collections.Generic.List[object]]::new()
    $deadline = [long]$started.AddSeconds($script:VLiteS8CampaignReadyWaitSeconds).UtcTicks
    $firstReady = $null
    while ($true) {
        $request = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        $replicas = Get-VLiteS8CampaignReplicas (Invoke-VLiteS8CampaignSeam $Result $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
        $response = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        $ready = ($null -ne $replicas -and @($replicas | Where-Object { @($_.containers | Where-Object { $_.ready -eq $true }).Count -gt 0 }).Count -gt 0)
        $samples.Add([ordered]@{ requestUtc = $request; responseUtc = $response; readable = ($null -ne $replicas); ready = $ready; replicas = $replicas })
        if ($ready -and $null -eq $firstReady) { $firstReady = $response }
        if ($ready -and [long]$request.UtcTicks -ge [long]$firstReady.AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds).UtcTicks) { break }
        if ([long]$response.UtcTicks -ge $deadline) { break }
        & $Seams.Sleep $script:VLiteS8CampaignReadinessSeconds
    }
    $Result.revision = $revision.name
    $Result.samples = $samples.ToArray()
    return $Result
}

function Invoke-VLiteS8CampaignTransfer($Context, $Seams, $State, $Steps) {
    # Rows 5 to 8 (AD-C5; S5's contract): xfer, work (T) with w0's readiness, stage, then the suffix. Every xfer names the
    # one retained TransferRequest, so a retry accepts the same operation; work is one-shot once it reaches its transfer;
    # the suffix runs once, and its state is recorded, never judged (33(b)). Returns where the transfer got: landed or not,
    # its verdict when T did not land, T's epoch, the last work run's readiness and the suffix's state.
    $plan = $Context.plan
    $transfer = [ordered]@{ key = $State.key; operationId = $State.operationId; request = $null; landed = $false; status = 'INCOMPLETE'; reason = ''
        epoch = $null; phaseTwo = $null; receipt = $null; readiness = $null; suffixState = 'not run' }
    $bytes = New-VLiteS8CampaignTransferRequest $State.report $plan $State.routeReceiptDigest $State.key
    $transfer.request = New-VLiteS8C4Artifact $bytes 'application/json' $Seams.Retention
    $accepted = $false
    $verdict = $null
    for ($i = 1; [int]$i -le [int]$script:VLiteS8CampaignAttempts; $i++) {
        $attempt = Invoke-VLiteS8CampaignRequest $Seams 'xfer' ([ordered]@{ request = $transfer.request }) $Steps
        $status = [string]$attempt.result['status']
        if ([string]::Equals($status, 'Succeeded', [StringComparison]::Ordinal)) {
            # xfer exits 0 only after its reserve and its bind (admin.rs Command::Transfer): accepted, reserved and bound.
            $attempt.record.outcome = 'accepted'; $accepted = $true; break
        }
        if (-not [string]::Equals($status, 'Failed', [StringComparison]::Ordinal)) {
            $attempt.record.outcome = 'unknown'; $transfer.reason = 'xfer''s execution has no terminal status'; return $transfer
        }
        $refusal = Read-VLiteS8CampaignStepRefusal $Seams $attempt.result $attempt.start $attempt.record
        $verdict = Get-VLiteS8CampaignRefusalVerdict 'xfer' $refusal
        $attempt.record.outcome = 'refused'; $attempt.record.code = $refusal.code; $attempt.record.reason = $verdict.reason
        if (-not $verdict.retry) { break }
    }
    if (-not $accepted) { $transfer.status = $verdict.status; $transfer.reason = $verdict.reason; return $transfer }
    $work = $null
    for ($i = 1; [int]$i -le [int]$script:VLiteS8CampaignAttempts; $i++) {
        $attempt = Invoke-VLiteS8CampaignRequest $Seams 'work' ([ordered]@{ operation_id = $State.operationId }) $Steps
        # AD-C10 (coordinator-confirmed, 2026-12-06): T lands inside the run, and the log's ingestion delay outlasts the
        # receipt-to-confirmation window, so w0's readiness is sampled from the run's end, before its line is read. The
        # run's poll is RequestStep's, so the samples can't interleave with it; S8-04's coverage rule decides whether they
        # cover the window.
        # B1 (the review of 6559039a): each run's readiness is its own, on its step record before its first read, so a
        # retry keeps the first run's samples and reads, and a stop keeps the reads so far. The transfer's is the last
        # run's, the one S8-04 judges.
        $transfer.readiness = $null
        if ([Array]::IndexOf([string[]]@('Succeeded', 'Failed'), [string]$attempt.result['status']) -ge 0) {
            $attempt.record['readiness'] = [ordered]@{ workEnded = $null; revision = $null; samples = @(); reason = ''; evidence = @() }
            $transfer.readiness = Invoke-VLiteS8CampaignReadiness $Context $Seams $attempt.record['readiness']
        }
        $work = Get-VLiteS8CampaignWorkOutcome $attempt.result (Read-VLiteS8CampaignOutput $Seams $attempt $script:VLiteS8CampaignWorkMarker) $State.operationId $plan.tenantId
        $attempt.record.outcome = $work.outcome; $attempt.record.code = $work.code; $attempt.record.reason = $work.reason
        # work is one-shot once it reaches its transfer. A refusal before that (its line's null outcome: work_transfer sets
        # worked.outcome whenever it runs, admin.rs) with a code that says nothing about the product takes the next n, as
        # xfer's and stage's do (F13a, coordinator, 2026-12-09).
        if (-not ([string]::Equals($work.outcome, 'refused', [StringComparison]::Ordinal) -and
                (Test-VLiteS8CampaignIndeterminate $work.code))) { break }
    }
    if ([Array]::IndexOf([string[]]@('landed', 'unrecorded'), [string]$work.outcome) -ge 0) {
        $line = $work.line['transfer']
        $transfer.epoch = [long]$line['epoch']; $transfer.phaseTwo = $line['phase_two_operation_id']; $transfer.receipt = $line['receipt_digest']
        # T at an epoch other than 2 FAILs row 6, whatever journal_recorded says (N7, the review of d511bed0).
        if ([long]$transfer.epoch -ne 2) { $transfer.status = 'FAIL'; $transfer.reason = "T landed at epoch $($transfer.epoch), not 2"; return $transfer }
    }
    if (-not [string]::Equals($work.outcome, 'landed', [StringComparison]::Ordinal)) {
        $transfer.status = 'INCOMPLETE'
        if ([string]::Equals($work.outcome, 'blocked', [StringComparison]::Ordinal) -or
            ([string]::Equals($work.outcome, 'refused', [StringComparison]::Ordinal) -and -not (Test-VLiteS8CampaignIndeterminate $work.code))) { $transfer.status = 'FAIL' }
        $transfer.reason = "work: $($work.reason)"
        return $transfer
    }
    $transfer.landed = $true
    $stage = $null
    for ($i = 1; [int]$i -le [int]$script:VLiteS8CampaignAttempts; $i++) {
        $attempt = Invoke-VLiteS8CampaignRequest $Seams 'stage' ([ordered]@{ operation_id = $State.operationId }) $Steps
        $status = [string]$attempt.result['status']
        if ([string]::Equals($status, 'Succeeded', [StringComparison]::Ordinal)) {
            $read = Read-VLiteS8CampaignOutput $Seams $attempt $script:VLiteS8CampaignStageMarker
            $attempt.record.outcome = 'pending'
            if ($read -is [Collections.IDictionary] -and [string]::Equals([string]$read['status'], 'Found', [StringComparison]::Ordinal) -and
                $read['lines'] -is [Collections.IDictionary] -and $read['lines'].Contains($script:VLiteS8CampaignStageMarker)) {
                $attempt.record.outcome = 'unreadable'
                try { $stage = ConvertFrom-VLiteS8C4StageLine ([string[]]@($read['lines'][$script:VLiteS8CampaignStageMarker])) $State.binding $State.operationId } catch { $stage = $null }
                if ($null -ne $stage) { $attempt.record.outcome = 'staged' }
            }
            if ($null -eq $stage) { $transfer.suffixState = "stage $($attempt.record.outcome)" }
            break
        }
        if (-not [string]::Equals($status, 'Failed', [StringComparison]::Ordinal)) { $attempt.record.outcome = 'unknown'; $transfer.suffixState = 'stage unknown'; break }
        $refusal = Read-VLiteS8CampaignStepRefusal $Seams $attempt.result $attempt.start $attempt.record
        $verdict = Get-VLiteS8CampaignRefusalVerdict 'stage' $refusal
        $attempt.record.outcome = 'refused'; $attempt.record.code = $refusal.code; $attempt.record.reason = $verdict.reason
        $transfer.suffixState = $verdict.reason
        if (-not $verdict.retry) { break }
    }
    if ($null -eq $stage) { return $transfer }
    # The suffix (S5's section 4): its successor route names w0's FQDN at T's epoch, its live C4 packet this stage. F12
    # (coordinator ruling, 2026-12-09): the suffix is only recorded (33(b)), so the harness's own failure while preparing it,
    # before its request is dispatched, or while reading a run of it that ended (Succeeded or Failed), is contained:
    # "suffix <phase> failed: <message>" becomes its state and its step's record, and the campaign goes on to S8-03. Its
    # request step's own throw (an Unknown start or status) and a failed read of a run with no terminal status still stop.
    # Batch 80 (coordinator ruling 3): the live packet must be fresh by the campaign's clock, read last before the request
    # step: at most 180 s past its observed_from (Get-VLiteS8C4LiveCheck, s8-c4-evidence.ps1). A stale one, retained by
    # the collector, is recorded and collected again, at most twice; a stale packet is never dispatched. Three stale ones
    # are the harness's own failure before dispatch (s8_c4_live_stale, naming B's 300 s window), which F12 contains.
    $phase = 'route'
    $collections = [Collections.Generic.List[object]]::new()
    try {
        $route = ConvertTo-VLiteS8SuccessorRoute $plan.tenantId ('https://' + $Context.successor.fqdn) $Context.successor.audience $State.lineage $transfer.epoch $State.appResourceId
        $routeRef = New-VLiteS8C4Artifact $route 'application/json' $Seams.Retention
        $phase = 'live'
        $live = $null
        while ($null -eq $live) {
            $packet = & $Seams.CollectLive (New-VLiteS8C4SuffixLiveStage $stage $Seams.Retention)
            if ($packet -isnot [Collections.IDictionary] -or $packet['Ref'] -isnot [Collections.IDictionary] -or $packet['Bytes'] -isnot [byte[]] -or
                -not [string]::Equals((Get-VLiteS8Sha256 $packet['Bytes']), [string]$packet['Ref']['raw_sha256'], [StringComparison]::Ordinal)) {
                throw 'the suffix''s live C4 packet is malformed'
            }
            $check = Get-VLiteS8C4LiveCheck $packet['Bytes'] (& $Seams.Clock)
            $collections.Add([ordered]@{ c4_packet = $packet['Ref']; observed_from = $check.observed_from; observed_to = $check.observed_to
                checked_at = $check.checked_at; age_seconds = $check.age_seconds; verdict = $check.verdict })
            if ([string]::Equals($check.verdict, 'fresh', [StringComparison]::Ordinal)) { $live = $packet }
            elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) { throw "s8_c4_live_stale: $(Get-VLiteS8C4LiveStaleReason)" }
        }
    } catch {
        $transfer.suffixState = "suffix $phase failed: $($_.Exception.Message)"
        $Steps.Add([ordered]@{ step = 'suffix'; n = $null; job = $null; execution = $null; status = $null; request = $null; outcome = 'failed'; code = $null
            reason = $transfer.suffixState; evidence = @(); collections = $collections })
        return $transfer
    }
    $values = [ordered]@{ operation_id = $State.operationId; suffix_attempt = $stage.attempt_id; suffix_fence = [long]$stage.fence; campaign_binding = $Context.bindingRef
        c4_foundation = $State.foundationRef; c4_live = $live['Ref']; successor_route = $routeRef }
    $attempt = Invoke-VLiteS8CampaignRequest $Seams 'suffix' $values $Steps $collections
    $suffix = $null
    try { $suffix = Get-VLiteS8CampaignWorkOutcome $attempt.result (Read-VLiteS8CampaignOutput $Seams $attempt $script:VLiteS8CampaignWorkMarker) $State.operationId $plan.tenantId }
    catch {
        if ([Array]::IndexOf([string[]]@('Succeeded', 'Failed'), [string]$attempt.result['status']) -lt 0) { throw }
        $attempt.record.outcome = 'failed'; $attempt.record.reason = "suffix read failed: $($_.Exception.Message)"
        $transfer.suffixState = $attempt.record.reason
        return $transfer
    }
    $attempt.record.outcome = $suffix.outcome; $attempt.record.code = $suffix.code; $attempt.record.reason = $suffix.reason
    $transfer.suffixState = "suffix $($suffix.outcome)"
    if ([string]::Equals($suffix.outcome, 'refused', [StringComparison]::Ordinal)) { $transfer.suffixState = "suffix refused $($suffix.code)" }
    elseif ([string]::Equals($suffix.outcome, 'landed', [StringComparison]::Ordinal)) {
        $line = $suffix.line['transfer']
        if ($null -ne $line['suffix_pending']) { $transfer.suffixState = [string]$line['suffix_pending'] }
        elseif ($line['ended']) { $transfer.suffixState = 'ended' }
        else { $transfer.suffixState = 'suffix landed, not ended' }
    }
    return $transfer
}

function Read-VLiteS8CampaignServing($Context, $Seams, $Holder = $null, $Transfer = $null, $Seed = $null) {
    # Rows 9 and 10: w0's witness lines and its S3 lines since phase 2 began, in two of S3's admitted console reads each
    # poll, (w0, witness) then (w0, admission) (coordinator, item 1), polled until a receipt at E=2 and the baseline
    # confirmation of its attempt are both read, or the bound. Each read keeps only its own marker's lines, an unreadable
    # one included, so no line is read twice. The last poll decides both rows: its witness lines, then its S3 lines, each
    # in log order. Its span ends at through, the clock after that poll (N2). Every read's evidence joins Holder's as it
    # arrives (B2), and the result's evidence is all of it. With Transfer, Holder keeps S8-03's judgment over the reads so
    # far, each marker's latest (judged), so a stop keeps a FAIL no later line can undo (ruling 6, the review of 2fe27f76).
    # With Seed (D-N4, the review of 75c4e78b), S8-03's lines (s803) are those at or after b, Seed's before: only they end
    # the poll or are judged. Each witness read's earlier lines are rows 1 and 2's, which lower them as the read arrives.
    # The result's lines are every line read, which S8-04 judges.
    if ($null -eq $Holder) { $Holder = [ordered]@{ evidence = @() } }
    $since = $null
    if ($null -ne $Seed) { $since = $Seed.before }
    $app = "vha-s8-$($Context.plan.runId)-w0"
    $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignReceiptWaitSeconds).UtcTicks
    $latest = [ordered]@{ witness = @(); admission = @() }
    while ($true) {
        $all = [Collections.Generic.List[object]]::new()
        $lines = [Collections.Generic.List[object]]::new()
        foreach ($name in @('witness', 'admission')) {
            $read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers[$name]) $Context.notBeforeUtc $Context.identity -Holder $Holder
            $own = @(@($read.lines) | Where-Object { [string]::Equals([string]$_.marker, $name, [StringComparison]::Ordinal) })
            $mine = @($own | Where-Object { $null -eq $since -or [long]$_.time.UtcTicks -ge [long]$since.UtcTicks })
            foreach ($line in $own) { $all.Add($line) }
            foreach ($line in $mine) { $lines.Add($line) }
            $latest[$name] = $mine
            if ($null -ne $Seed -and [string]::Equals($name, 'witness', [StringComparison]::Ordinal)) {
                Update-VLiteS8CampaignSeedRows $Seed @($own | Where-Object { [long]$_.time.UtcTicks -lt [long]$Seed.before.UtcTicks }) $read 'the serving reads'
            }
            if ($null -ne $Transfer) { $Holder['judged'] = Get-VLiteS8CampaignS803 $Transfer (@($latest.witness) + @($latest.admission)) }
        }
        $receipt = @($lines | Where-Object { [string]::Equals([string]$_.kind, 'witness', [StringComparison]::Ordinal) -and
            [string]::Equals([string]$_.event.event, 'writer_image_receipt', [StringComparison]::Ordinal) -and [long]$_.event.E -eq 2 }) | Select-Object -First 1
        $done = $false
        if ($null -ne $receipt) {
            $prefix = ([string]$receipt.event.nonce).Substring(0, 8)
            $done = @($lines | Where-Object { [string]::Equals([string]$_.kind, 'admission', [StringComparison]::Ordinal) -and
                [string]::Equals([string]$_.admission.event, 'writer_archive_baseline_confirmed', [StringComparison]::Ordinal) -and
                [string]::Equals([string]$_.admission.attemptPrefix, $prefix, [StringComparison]::Ordinal) }).Count -gt 0
        }
        $polled = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        if ($done -or [long]$polled.UtcTicks -ge $deadline) {
            return [ordered]@{ lines = $all.ToArray(); s803 = $lines.ToArray(); evidence = @($Holder.evidence); through = (Get-VLiteS8CampaignTimeText $polled) }
        }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
    }
}

function Get-VLiteS8CampaignS803($Transfer, $Lines) {
    # S8-03 (decision 23(c)): T landed at E=2, then w0 restored the seed's base and claimed exactly once at E=2 (the
    # witness parser holds the base below the claim's epoch, so at E=1). A claim at another epoch, a second attempt's, or
    # a claim without its receipt FAILs. The suffix's state is recorded, never judged (33(b)). Returns the row, and the
    # receipt line when the row passes. A quarantine at stage restored may be a landed claim (AD-C8), so it leaves the row
    # INCOMPLETE, as an unreadable witness line does. The campaign records the span its reads judged (judged), and S8-01's
    # final sweep may lower the row (Update-VLiteS8CampaignS803, N2).
    $claims = @(@($Lines) | Where-Object { Test-VLiteS8CampaignClaim $_ })
    $hidden = @(@($Lines) | Where-Object { Test-VLiteS8CampaignUnreadable $_ 'witness' })
    $maybe = @(@($Lines) | Where-Object { Test-VLiteS8CampaignMaybeClaim $_ })
    $observations = @{ operationId = $Transfer.operationId; epoch = $Transfer.epoch; phaseTwoOperationId = $Transfer.phaseTwo; transferReceipt = $Transfer.receipt
        suffix = $Transfer.suffixState; claims = @($claims | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
        unreadable = @($hidden | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); maybeClaims = @($maybe | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
        receipt = $null; base = $null; judged = $null; sweep = $null }
    if (-not $Transfer.landed) { return [ordered]@{ row = (New-VLiteS8CampaignOutcome $Transfer.status $Transfer.reason $observations); receipt = $null; stands = $false } }
    $atTwo = @($claims | Where-Object { [long]$_.event.E -eq 2 })
    $attempts = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($claim in $atTwo) { $null = $attempts.Add([string]$claim.event.nonce) }
    $receipt = @($atTwo | Where-Object { [string]::Equals([string]$_.event.event, 'writer_image_receipt', [StringComparison]::Ordinal) }) | Select-Object -First 1
    if ($null -ne $receipt) { $observations.receipt = Get-VLiteS8CampaignObservation $receipt; $observations.base = $receipt.event.base }
    $row = $null
    # stands: a FAIL no later line can undo, which a stop keeps (ruling 6, the review of 2fe27f76). A claim at another
    # epoch, or a second attempt's, stays whatever arrives later. A claim without its receipt does not: image.rs claimed()
    # logs the receipt, then writes image.json at stage claimed, and a failure there quarantines the attempt at that stage
    # after its receipt line, which the log may deliver later.
    $stands = $false
    if ($atTwo.Count -lt $claims.Count) { $row = New-VLiteS8CampaignOutcome 'FAIL' 'a claim at another epoch' $observations; $stands = $true }
    elseif ($attempts.Count -gt 1) { $row = New-VLiteS8CampaignOutcome 'FAIL' 'a second claim at E=2' $observations; $stands = $true }
    elseif ($atTwo.Count -gt 0 -and $null -eq $receipt) { $row = New-VLiteS8CampaignOutcome 'FAIL' 'w0 claimed E=2 without its receipt' $observations }
    elseif ($hidden.Count -gt 0) { $row = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'an unreadable witness line' $observations }
    elseif ($maybe.Count -gt 0) { $row = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a quarantine at stage restored, which may be a landed claim (AD-C8)' $observations }
    elseif ($null -eq $receipt) { $row = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no receipt at E=2 by the bound' $observations }
    else { $row = New-VLiteS8CampaignOutcome 'PASS' 'T landed at E=2, and w0 restored the seed''s base and claimed once' $observations }
    if (-not [string]::Equals([string]$row.status, 'PASS', [StringComparison]::Ordinal)) { $receipt = $null }
    return [ordered]@{ row = $row; receipt = $receipt; stands = $stands }
}

function Update-VLiteS8CampaignS803($Row, $Sweep) {
    # N2 (the review of d511bed0): S8-03's "its only claim" holds through the campaign's last console read, S8-01's final
    # sweep, which reads w0's lines from phase 2's start, the serving attempt's own excluded. C2 (the review of 2fe27f76):
    # S8-03 judges the sweep's lines before S8-01's first window less U (before), and S8-01 those from there on, so each
    # line is one row's. Another attempt's claim in S8-03's span FAILs the row, and a line that may hide one (AD-C7, AD-C8)
    # leaves a PASS INCOMPLETE; a FAIL keeps its reason. The row records the span it was judged over, the sweep's lines in
    # it, and the sweep's evidence after its own.
    $judged = $Sweep.s803
    $Row.observations.judged = [ordered]@{ by = 'the final sweep'; from = $judged.from; before = $judged.before }
    $Row.observations.sweep = [ordered]@{ lineCount = $judged.lineCount; claims = $judged.claims; capped = $judged.capped }
    Add-VLiteS8CampaignEvidence $Row $Sweep
    if (@($judged.claims).Count -gt 0) {
        if (-not [string]::Equals([string]$Row.status, 'FAIL', [StringComparison]::Ordinal)) {
            $Row.status = 'FAIL'; $Row.reason = 'the final sweep: another attempt claimed, so w0 did not claim once'
        }
    } elseif (@($judged.capped).Count -gt 0 -and [string]::Equals([string]$Row.status, 'PASS', [StringComparison]::Ordinal)) {
        $Row.status = 'INCOMPLETE'; $Row.reason = 'the final sweep: an unreadable witness line or a quarantine at stage restored, which may hide another claim (AD-C7, AD-C8)'
    }
}

function Get-VLiteS8CampaignUncovered($Samples, [DateTimeOffset]$From, [DateTimeOffset]$Through) {
    # AD-C10's coverage rule (coordinator, 2026-12-06): PASS claims only what was sampled. The readable samples, in the
    # order taken, cover [From, Through] when one was requested at or before From and, from the last such on, each next
    # one within U of the one before, up to one at or after Through. A gap wholly before From is outside the window.
    # Returns $null when covered, else the time the window's coverage ends: From, or the last sample before the gap or
    # the end.
    $gap = [long][TimeSpan]::FromSeconds($script:VLiteS8CampaignUncertaintySeconds).Ticks
    $readable = @(@($Samples) | Where-Object { $_.readable -eq $true })
    $start = -1
    for ($i = 0; [int]$i -lt [int]$readable.Count; $i++) {
        if ([long]$readable[$i].requestUtc.UtcTicks -le [long]$From.UtcTicks) { $start = $i }
    }
    if ($start -lt 0) { return $From }
    $previous = $readable[$start].requestUtc
    for ($i = $start + 1; [int]$i -lt [int]$readable.Count; $i++) {
        if ([long]$readable[$i].requestUtc.UtcTicks - [long]$previous.UtcTicks -gt [long]$gap) { break }
        $previous = $readable[$i].requestUtc
    }
    if ([long]$previous.UtcTicks -ge [long]$Through.UtcTicks) { return $null }
    if ([long]$previous.UtcTicks -lt [long]$From.UtcTicks) { return $From }
    return $previous
}

function Get-VLiteS8CampaignS804($Receipt, $Lines, $Readiness) {
    # S8-04 (AD-C3; R-C3): after the receipt, S3's latch events for its attempt at E=2, its first head then its baseline
    # confirmed; a not-ready sample inside [receipt + U, confirmation - U], none ready before confirmation - U, and a ready
    # one at or after confirmation + U. The platform's ready can lag w0's /ready, so the row corroborates S3's offline latch
    # tests and does not replace them (R-C3). It passes only on what was sampled: readable samples no more than U apart
    # from receipt + U through confirmation + U (AD-C10's coverage rule); otherwise it is INCOMPLETE from where that ends,
    # every sample still recorded. It records work's end (the judged run's workEnded), the receipt and the confirmation
    # beside the samples, so a window that closed before sampling began shows as such (R-C6).
    $u = $script:VLiteS8CampaignUncertaintySeconds
    $samples = @()
    $sampling = 'no readiness sampled'
    $workEnded = $null
    if ($null -ne $Readiness) { $samples = @($Readiness.samples); $sampling = [string]$Readiness.reason; $workEnded = $Readiness.workEnded }
    $observations = @{ residual = 'R-C3: the platform''s ready can lag w0''s /ready, so this row corroborates S3''s offline latch tests and does not replace them'
        sampling = $sampling; workEnded = $workEnded; receipt = $null; firstHead = $null; confirmed = $null
        samples = @($samples | ForEach-Object { [ordered]@{ requestUtc = (Get-VLiteS8CampaignTimeText $_.requestUtc); responseUtc = (Get-VLiteS8CampaignTimeText $_.responseUtc)
                    readable = $_.readable; ready = $_.ready } }) }
    if ($null -eq $Receipt) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no receipt at E=2 to time the latch from' $observations) }
    $observations.receipt = Get-VLiteS8CampaignObservation $Receipt
    $prefix = ([string]$Receipt.event.nonce).Substring(0, 8)
    $admissions = @(@($Lines) | Where-Object { [string]::Equals([string]$_.kind, 'admission', [StringComparison]::Ordinal) })
    $elsewhere = @($admissions | Where-Object { [long]$_.admission.epoch -ne 2 -or -not [string]::Equals([string]$_.admission.attemptPrefix, $prefix, [StringComparison]::Ordinal) })
    if ($elsewhere.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'an S3 event at another epoch or attempt' $observations) }
    $head = @($admissions | Where-Object { [string]::Equals([string]$_.admission.event, 'writer_first_head_published', [StringComparison]::Ordinal) }) | Select-Object -First 1
    $confirmed = @($admissions | Where-Object { [string]::Equals([string]$_.admission.event, 'writer_archive_baseline_confirmed', [StringComparison]::Ordinal) }) | Select-Object -First 1
    if ($null -ne $head) { $observations.firstHead = Get-VLiteS8CampaignTimeText $head.time }
    if ($null -ne $confirmed) {
        $observations.confirmed = Get-VLiteS8CampaignTimeText $confirmed.time
        $early = [long]$confirmed.time.AddSeconds(-$u).UtcTicks
        if (@($samples | Where-Object { $_.ready -eq $true -and [long]$_.responseUtc.UtcTicks -lt $early }).Count -gt 0) {
            return (New-VLiteS8CampaignOutcome 'FAIL' 'w0 answered ready before its baseline was confirmed' $observations)
        }
    }
    if (@(@($Lines) | Where-Object { Test-VLiteS8CampaignUnreadable $_ 'admission' }).Count -gt 0) {
        return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'an unreadable S3 line' $observations)
    }
    if ($null -eq $head -or $null -eq $confirmed) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no first head or baseline confirmation at E=2 by the bound' $observations) }
    if ([long]$confirmed.time.UtcTicks -lt [long]$head.time.UtcTicks) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'the baseline confirmation precedes its first head' $observations) }
    $uncovered = Get-VLiteS8CampaignUncovered $samples $Receipt.time.AddSeconds($u) $confirmed.time.AddSeconds($u)
    if ($null -ne $uncovered) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' "window not covered from $(Get-VLiteS8CampaignTimeText $uncovered)" $observations) }
    $from = [long]$Receipt.time.AddSeconds($u).UtcTicks
    $until = [long]$confirmed.time.AddSeconds(-$u).UtcTicks
    $after = [long]$confirmed.time.AddSeconds($u).UtcTicks
    if (@($samples | Where-Object { $_.readable -eq $true -and $_.ready -eq $false -and [long]$_.requestUtc.UtcTicks -ge $from -and [long]$_.responseUtc.UtcTicks -le $until }).Count -eq 0) {
        return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no not-ready sample between the receipt and the confirmation' $observations)
    }
    if (@($samples | Where-Object { $_.ready -eq $true -and [long]$_.requestUtc.UtcTicks -ge $after }).Count -eq 0) {
        return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'no ready sample after the confirmation' $observations)
    }
    return (New-VLiteS8CampaignOutcome 'PASS' 'w0 stayed not ready from its receipt until its baseline was confirmed, then served (R-C3: corroborates S3''s offline latch tests)' $observations)
}

function Split-VLiteS8CampaignSweep($Lines, $Since, $First, $Serving, $Before = $null) {
    # C2 (the review of 2fe27f76; coordinator, single attribution): each of the final sweep's lines is judged by exactly
    # one row. S8-03 judges those from Since, its start, up to First, S8-01's first window less U; S8-01 those from First
    # on. With no window (First $null) S8-03 judges them all, to the sweep's end. The serving attempt's own lines are
    # neither row's claim (the window verdict). D-N4 (the review of 75c4e78b): with Before, b, which is then Since too,
    # the lines before it are rows 1 and 2's (seed), for the caller to lower them with. Returns the three, s801 $null
    # without a window.
    $own = @(@($Lines) | Where-Object { $null -eq $First -or [long]$_.time.UtcTicks -lt [long]$First.UtcTicks })
    $s801 = $null
    if ($null -ne $First) { $s801 = Get-VLiteS8CampaignWindowVerdict $Lines $First $Serving }
    $seed = @()
    if ($null -ne $Before) { $seed = @(@($Lines) | Where-Object { [long]$_.time.UtcTicks -lt [long]$Before.UtcTicks }) }
    return [ordered]@{ s801 = $s801; s803 = (Get-VLiteS8CampaignWindowVerdict $own $Since $Serving); seed = $seed }
}

function Wait-VLiteS8CampaignUntil($Seams, $Until) {
    # Waits on the injected clock until strictly after Until, a DateTimeOffset: unless the clock already reads later, one
    # sleep of the whole seconds still to go plus one, so the caller's next clock read is later than Until.
    $now = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
    if ([long]$now.UtcTicks -le [long]$Until.UtcTicks) { & $Seams.Sleep ([int][Math]::Floor(($Until - $now).TotalSeconds) + 1) }
}

function Invoke-VLiteS8CampaignS801($State, $Seams, $Repetitions = $null, $SweepHolder = $null) {
    # Row 11: S8-01's repetitions on w0 in their order, each behind the caller's gate and PENDING at best (AD-C4). The
    # first that isn't PENDING ends the row, since w0 is then no longer in the state the next fault starts from. Each
    # repetition joins Repetitions, the row's live observations, before its first call. Then a sweep reads w0's lines once
    # more, a poll later, from phase 2's start (N2, the review of d511bed0). S8-01 judges them from the first fault's window
    # less U on: a claim whose line arrived after its own repetition closed FAILs the row, and a line that may hide one
    # leaves a PENDING row INCOMPLETE (the review of 73b32006). S8-03 judges those before it (s803;
    # Update-VLiteS8CampaignS803), so each line is one row's (C2). The sweep's read is S8-01's last call, and joins
    # SweepHolder, the caller's, as it arrives, so a stop keeps it (B2).
    $list = $Repetitions
    if ($null -eq $list) { $list = [Collections.Generic.List[object]]::new() }
    $status = 'PENDING'
    $reason = 'every repetition''s restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
    # C2's edge (coordinator, the review of 75c4e78b, ruling 3 with D-N1's bound): the first repetition starts strictly
    # after S8-03's last serving read plus 2U. The workspace's clock may lead the harness's by up to U (AD-C3), so a line
    # that read returned can carry a time up to U past it, and the first window opens at its start less U: only a start
    # later than the read plus 2U keeps every line those reads judged out of the window, so single attribution holds
    # without condition. The wait follows the first gate, which a human paces, so it is free in practice; it is on the
    # injected clock, and only when the caller names that read's time (servingThrough; the campaign always does).
    $attributed = $null
    if ($null -ne $State.servingThrough) { $attributed = (ConvertTo-VLiteS8CampaignTime $State.servingThrough).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds) }
    # G (the live shape probe's R2): only the first repetition faults S8-03's serving writer, so only it waits for w0 to
    # settle. Each later one starts where the PENDING one before left w0: its restarted writer refused, so not ready, and
    # no writer is left that may answer ready after the next fault but one that served after that refusal, which FAILs.
    $settle = $true
    foreach ($fault in $script:VLiteS8CampaignFaults) {
        $null = & $Seams.StepGate $fault
        if ($null -ne $attributed) { Wait-VLiteS8CampaignUntil $Seams $attributed; $attributed = $null }
        $repetition = Invoke-VLiteS8CampaignFault $State $Seams $fault $list -Settle:$settle
        $settle = $false
        if (-not [string]::Equals([string]$repetition.status, 'PENDING', [StringComparison]::Ordinal)) {
            $status = [string]$repetition.status; $reason = "${fault}: $($repetition.reason)"; break
        }
    }
    $sweep = $null
    $faulted = @(@($list) | Where-Object { @($_.actions).Count -gt 0 })
    if ($faulted.Count -gt 0) {
        $hold = $SweepHolder
        if ($null -eq $hold) { $hold = [ordered]@{ evidence = @() } }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
        $from = (ConvertTo-VLiteS8CampaignTime $faulted[0].windowStart).AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds)
        # The campaign's last console read: lines logged between S8-03's last read and the first window are read here.
        $since = ConvertTo-VLiteS8CampaignTime $State.notBeforeUtc
        $read = Read-VLiteS8CampaignConsole $Seams "vha-s8-$($State.plan.runId)-w0" @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $since $State.identity -Holder $hold
        # D-N4 (the review of 75c4e78b): when rows 1 and 2 had their poll, their lines are those before b, which they judge
        # here too, and S8-03's span starts at b; the read is still from phase 2's start.
        $from803 = $since
        $before = $null
        if ($null -ne $State.seed) { $from803 = $State.seed.before; $before = $State.seed.before }
        $split = Split-VLiteS8CampaignSweep $read.lines $from803 $from $State.servingAttempt $before
        Update-VLiteS8CampaignSeedRows $State.seed $split.seed $read 'the final sweep'
        $verdict = $split.s801
        $verdict803 = $split.s803
        $sweep = [ordered]@{ from = (Get-VLiteS8CampaignTimeText $from); lineCount = @($verdict.lines).Count
            lines = @(@($verdict.claims) + @($verdict.capped) | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); evidence = @($hold.evidence)
            s803 = [ordered]@{ from = (Get-VLiteS8CampaignTimeText $from803); before = (Get-VLiteS8CampaignTimeText $from); lineCount = @($verdict803.lines).Count
                claims = @(@($verdict803.claims) | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); capped = @(@($verdict803.capped) | ForEach-Object { Get-VLiteS8CampaignObservation $_ }) } }
        if (@($verdict.claims).Count -gt 0) {
            if (-not [string]::Equals($status, 'FAIL', [StringComparison]::Ordinal)) { $status = 'FAIL'; $reason = 'the final sweep: a w0 replica claimed during S8-01' }
        } elseif (@($verdict.capped).Count -gt 0 -and [string]::Equals($status, 'PENDING', [StringComparison]::Ordinal)) {
            $status = 'INCOMPLETE'; $reason = 'the final sweep: an unreadable witness line or a quarantine at stage restored, which may hide a claim (AD-C7, AD-C8)'
        }
    }
    return (New-VLiteS8CampaignOutcome $status $reason ([ordered]@{ repetitions = $list.ToArray(); sweep = $sweep }))
}
function Get-VLiteS8CampaignReportLine($Phase2) {
    # The report driver step's line (S7a, batch 73): phase 2's report step output, and transferReport, its retained
    # ArtifactRef, which names exactly the line's bytes.
    $ref = $null; $line = $null
    if ($Phase2 -is [Collections.IDictionary]) {
        $ref = $Phase2['transferReport']
        $output = $null
        if ($Phase2['report'] -is [Collections.IDictionary]) { $output = $Phase2['report']['output'] }
        if ($output -is [Collections.IDictionary] -and $output['lines'] -is [Collections.IDictionary]) { $line = $output['lines'][$script:VLiteS8CampaignReportMarker] }
    }
    if ($line -isnot [string] -or $ref -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: transfer report' }
    $bytes = [Text.Encoding]::UTF8.GetBytes($line)
    if (-not [string]::Equals([string]$ref['raw_sha256'], (Get-VLiteS8Sha256 $bytes), [StringComparison]::Ordinal) -or
        ($ref['byte_length'] -isnot [int] -and $ref['byte_length'] -isnot [long]) -or [long]$ref['byte_length'] -ne $bytes.Length) {
        throw 's8_campaign_refused: transfer report'
    }
    return $line
}

function Assert-VLiteS8CampaignInputs($Context, $Seams) {
    # Every seam and Context field, before the campaign's first call (section 1): a missing or malformed one refuses with
    # its name, and nothing has been sent. xfer's request and the suffix's route are built here once, so a field out of its
    # form refuses now. Returns what the transfer derives from them.
    if ($Seams -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: seams' }
    foreach ($name in $script:VLiteS8CampaignSeams) { if ($Seams[$name] -isnot [scriptblock]) { throw "s8_campaign_refused: $name" } }
    $retention = $Seams['Retention']
    if ($retention -isnot [Collections.IDictionary] -or $retention['Publish'] -isnot [scriptblock] -or $retention['refs'] -isnot [Collections.IDictionary] -or
        $retention['artifacts'] -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: Retention' }
    if ($Context -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: context' }
    $plan = $Context['plan']
    if ($plan -isnot [Collections.IDictionary] -or $plan['runId'] -isnot [string] -or $plan['runId'] -cnotmatch '\A[0-9a-f]{12}\z' -or
        $plan['tenantId'] -isnot [string] -or $plan['tenantId'] -cnotmatch '\A[0-9a-f]{32}\z' -or $plan['image'] -isnot [Collections.IDictionary] -or
        $plan['image']['reference'] -isnot [string]) { throw 's8_campaign_refused: plan' }
    if ($Context['ledger'] -isnot [Collections.Generic.List[object]]) { throw 's8_campaign_refused: ledger' }
    try { Assert-VLiteS8RunIdentity $Context['identity'] } catch { throw 's8_campaign_refused: identity' }
    $null = ConvertTo-VLiteS8CampaignTime $Context['notBeforeUtc']
    if ($Context['bindingRef'] -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: bindingRef' }
    $phase2 = $Context['phase2']
    $foundation = $null
    if ($phase2 -is [Collections.IDictionary]) { $foundation = $phase2['foundation'] }
    if ($foundation -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$foundation['result'], 'CANDIDATE', [StringComparison]::Ordinal) -or
        $foundation['packet'] -isnot [Collections.IDictionary] -or $foundation['binding'] -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: phase2' }
    # Rows 1 and 2's seed window is phase 2's seed step's execution: its result's startTime and endTime, as ARM prints
    # them (S7a, batch 73).
    $seed = $phase2['seed']
    if ($seed -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: seed window' }
    $window = [ordered]@{ startUtc = $seed['startTime']; endUtc = $seed['endTime'] }
    if ([long](ConvertTo-VLiteS8CampaignTime $window['endUtc']).UtcTicks -lt [long](ConvertTo-VLiteS8CampaignTime $window['startUtc']).UtcTicks) {
        throw 's8_campaign_refused: seed window'
    }
    $identity = $Context['identity']
    $app = [string](Get-VLiteS8RunIds $plan['runId']).apps['w0']
    $successor = $Context['successor']
    if ($successor -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: successor' }
    # CR-I8-2's two checks on the route the suffix will send: w0's FQDN, the audience, at T's epoch 2.
    try { $null = ConvertTo-VLiteS8SuccessorRoute $plan['tenantId'] ('https://' + [string]$successor['fqdn']) $successor['audience'] ([string]$identity['lineage']) 2 $app }
    catch { throw 's8_campaign_refused: successor' }
    $report = ConvertFrom-VLiteS8CampaignReport (Get-VLiteS8CampaignReportLine $phase2) $plan['tenantId'] $identity
    $route = Get-VLiteS8CampaignRouteReceiptDigest (Get-VLiteS8CampaignSeedReceiptDigest $phase2['product'] $plan['tenantId'] $identity)
    $key = "vlite-s8-$($plan['runId'])-bootstrap"
    $null = New-VLiteS8CampaignTransferRequest $report $plan $route $key
    return [ordered]@{ plan = $plan; identity = $identity; report = $report; routeReceiptDigest = $route; key = $key
        operationId = (Get-VLiteS8CampaignOperationId $key); lineage = [string]$identity['lineage']; appResourceId = $app; binding = $foundation['binding']
        foundationRef = $foundation['packet']; suffixState = 'not run'; servingAttempt = $null; servingThrough = $null; seed = $null; notBeforeUtc = $Context['notBeforeUtc']; seedWindow = $window }
}

function Invoke-VLiteS8Campaign {
    # The campaign (dd009-s8-campaign.md): its inputs checked before any call, then rows 1-2, S8-02, D9's acceptance, the
    # transfer, S8-03, S8-04 and S8-01, then campaign-driver closed, each driven only while its row is undecided. Result is
    # filled as it goes. A stop (a seam's throw, D9's stop, a request step's Unknown start, a contract defect) throws
    # s8_campaign_stopped: <where>: <message>; F12 contains the suffix's own failures, before its request or in reading a run
    # of it that ended, in the transfer's suffix state. S8-01, once a repetition began, is FAIL when a repetition FAILed, else
    # INCOMPLETE (N1). Every other undecided row keeps the evidence read for it before the stop (B2): a FAIL its reads
    # already decided, which no later read could undo, stands (ruling 6, the review of 2fe27f76); otherwise, with any
    # evidence it ran, so it is INCOMPLETE with the stop as its reason, and with none it is NOT EXECUTED (reading 4,
    # refined: coordinator, the readings of 2fe27f76). The result records the shell whose JSON reader parsed the product's
    # lines (R-C4).
    param($Context, $Seams, [Collections.IDictionary]$Result = [ordered]@{})
    $state = Assert-VLiteS8CampaignInputs $Context $Seams
    $rows = New-VLiteS8CampaignRows $Context['landed']
    $steps = [Collections.Generic.List[object]]::new()
    $campaign = [ordered]@{ schema = $script:VLiteS8CampaignSchema; shell = "$($PSVersionTable.PSEdition) $($PSVersionTable.PSVersion)"; rows = $rows
        steps = $steps; transfer = $null; d9At = $null; stop = $null }
    $Result['campaign'] = $campaign
    $byId = @{}
    foreach ($row in $rows) { $byId[[string]$row.id] = $row }
    $open = { param([string]$Id) return ($null -eq $byId[$Id].status) }
    $set = { param([string]$Id, $Outcome, $Evidence = $null)
        $target = $byId[$Id]
        $target.status = $Outcome.status; $target.reason = $Outcome.reason; $target.observations = $Outcome.observations
        if ($null -ne $Evidence) { $target.evidence = @($Evidence) }
    }
    # B2 (the review of 6559039a): each read's evidence joins its holder as it arrives, and a stop attaches every open holder
    # to the undecided rows it serves (the catch). The steps' records, each work run's readiness on its record among them,
    # are holders too, in the result from before their first call.
    $seedHold = [ordered]@{ evidence = @() }
    $read802 = [ordered]@{ evidence = @() }
    $servingHold = [ordered]@{ evidence = @() }
    $sweepHold = [ordered]@{ evidence = @() }
    $driverHold = [ordered]@{ evidence = @() }
    # D-N4 (coordinator, the review of 75c4e78b): the rows 1 and 2 that this run's poll decided, which later reads lower.
    $seedPolled = [ordered]@{}
    $at = 'S8-03-authority-missing'
    try {
        $lines = $null
        $seedRead = $null
        if ((& $open 'S8-03-authority-missing') -or (& $open 'S8-03-seed-claimed')) {
            $seedRead = Invoke-VLiteS8CampaignSeedRefusals $state $Seams $seedHold
            $lines = $seedRead.lines
            foreach ($id in @('S8-03-authority-missing', 'S8-03-seed-claimed')) {
                if (& $open $id) {
                    & $set $id $seedRead.rows[$id] $seedRead.evidence
                    $seedPolled[$id] = $byId[$id]
                    # The span the poll judged, from phase 2's start through the clock after its last read, until D9's start
                    # places b (D-N4).
                    $byId[$id].observations['judged'] = [ordered]@{ by = 'the poll'; from = (Get-VLiteS8CampaignTimeText (ConvertTo-VLiteS8CampaignTime $state.notBeforeUtc)); through = $seedRead.through }
                }
            }
        }
        if (& $open 'S8-02') {
            $at = 'S8-02'
            # S8-02's evidence: every read of rows 1 and 2's poll (it judges the last one's lines), or its own read when an
            # earlier run decided those rows, then its two app readbacks.
            if ($null -eq $lines) {
                $lines = (Read-VLiteS8CampaignConsole $Seams "vha-s8-$($state.plan.runId)-w0" @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $state.notBeforeUtc $state.identity -Holder $read802).lines
            } else { Add-VLiteS8CampaignEvidence $read802 $seedRead }
            $apps = @{}
            foreach ($role in @('w0', 'gw')) {
                # Each role read keeps its entry, $null when its answer isn't one JSON object, so S8-02 records it as
                # unreadable; a role never read has none, and is unread (E-N1, the review of 750c2554).
                $apps[$role] = ConvertFrom-VLiteS8CampaignRead (Invoke-VLiteS8CampaignSeam $read802 $Seams.ArmGet @{ kind = 'app'; role = $role })
                # Ruling 2 (coordinator, the review of 75c4e78b): S8-02's judgment over the readbacks so far, which a stop
                # consults: a rule broken in a readback that was read stands.
                $read802['judged'] = Get-VLiteS8CampaignS802 $apps $state.plan $lines $Context.phase2['writerImageCapacity']
            }
            & $set 'S8-02' (Get-VLiteS8CampaignS802 $apps $state.plan $lines $Context.phase2['writerImageCapacity']) $read802.evidence
        }
        if ((& $open 'S8-03') -or (& $open 'S8-04') -or (& $open 'S8-01')) {
            $at = 'd9'
            # D-N4 (coordinator, the review of 75c4e78b): D9 begins strictly after rows 1 and 2's last read plus 2U, and b,
            # D9's first clock read less U, divides their lines from S8-03's. The workspace's clock may lead or lag the
            # harness's by U (AD-C3), so every line their poll returned is before b, and every line logged once D9 began is
            # at or after it. Without a poll in this run there is no b, and S8-03 judges from phase 2's start.
            if ($seedPolled.Count -gt 0) {
                Wait-VLiteS8CampaignUntil $Seams (ConvertTo-VLiteS8CampaignTime $seedRead.through).AddSeconds(2 * $script:VLiteS8CampaignUncertaintySeconds)
                $d9At = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
                $campaign.d9At = Get-VLiteS8CampaignTimeText $d9At
                $state.seed = [ordered]@{ before = $d9At.AddSeconds(-$script:VLiteS8CampaignUncertaintySeconds); window = $state.seedWindow; rows = $seedPolled }
                foreach ($id in @($seedPolled.Keys)) {
                    $seedPolled[$id].observations['judged'] = [ordered]@{ by = 'the poll and later reads'; from = $seedPolled[$id].observations['judged'].from
                        before = (Get-VLiteS8CampaignTimeText $state.seed.before) }
                }
            }
            $null = & $Seams.StepGate 'd9'
            $d9 = & $Seams.D9Step
            $d9Record = [ordered]@{ step = 'd9'; outcome = 'unaccepted'; result = $d9 }
            $steps.Add($d9Record)
            if ($d9 -isnot [Collections.IDictionary] -or $d9['acceptance'] -isnot [Collections.IDictionary]) { throw 'D9 returned no acceptance' }
            $d9Record.outcome = 'accepted'
            $at = 'transfer'
            $transfer = Invoke-VLiteS8CampaignTransfer $Context $Seams $state $steps
            $campaign.transfer = $transfer
            $state.suffixState = $transfer.suffixState
            $at = 'S8-03'
            $serving = $null
            $servingLines = @()
            $servingOwn = @()
            if ($transfer.landed) { $serving = Read-VLiteS8CampaignServing $Context $Seams $servingHold -Transfer $transfer -Seed $state.seed; $servingLines = $serving.lines; $servingOwn = $serving.s803 }
            $s803 = Get-VLiteS8CampaignS803 $transfer $servingOwn
            # S8-03's evidence: its request steps' reads, then w0's serving reads. S8-04's: every work run's readiness reads,
            # in run order (B1), then the same serving reads; it judges the last run's samples.
            $evidence803 = [ordered]@{ evidence = @() }
            foreach ($record in $steps) { Add-VLiteS8CampaignEvidence $evidence803 $record }
            Add-VLiteS8CampaignEvidence $evidence803 $serving
            # The span S8-03's reads judged (N2): from b, or phase 2's start without one (D-N4), through the serving poll's
            # last read, until the final sweep judges it again.
            if ($null -ne $serving) {
                $from803 = Get-VLiteS8CampaignTimeText (ConvertTo-VLiteS8CampaignTime $state.notBeforeUtc)
                if ($null -ne $state.seed) { $from803 = Get-VLiteS8CampaignTimeText $state.seed.before }
                $s803.row.observations.judged = [ordered]@{ by = 'the serving reads'; from = $from803; through = $serving.through }
            }
            if (& $open 'S8-03') { & $set 'S8-03' $s803.row $evidence803.evidence }
            if (& $open 'S8-04') {
                $evidence804 = [ordered]@{ evidence = @() }
                foreach ($record in $steps) { if ($record.Contains('readiness')) { Add-VLiteS8CampaignEvidence $evidence804 $record['readiness'] } }
                Add-VLiteS8CampaignEvidence $evidence804 $serving
                if ($transfer.landed) { & $set 'S8-04' (Get-VLiteS8CampaignS804 $s803.receipt $servingLines $transfer.readiness) $evidence804.evidence }
                else {
                    # C3 (the review of 2fe27f76): a work run that ended was sampled, so the row that needs T keeps those
                    # reads though it stays NOT EXECUTED (section 2).
                    & $set 'S8-04' (New-VLiteS8CampaignOutcome 'NOT EXECUTED' 'needs T landed') $evidence804.evidence
                }
            }
            if (& $open 'S8-01') {
                $at = 'S8-01'
                if ($null -ne $s803.receipt) {
                    # S8-03's serving attempt's own lines are not S8-01's, and a stop keeps every repetition so far.
                    $state.servingAttempt = [string]$s803.receipt.event.nonce
                    # C2's edge: S8-01's first repetition waits until strictly after the last serving read plus 2U.
                    $state.servingThrough = $serving.through
                    $live = [Collections.Generic.List[object]]::new()
                    $byId['S8-01'].observations = [ordered]@{ repetitions = $live }
                    $s801 = Invoke-VLiteS8CampaignS801 $state $Seams $live $sweepHold
                    # S8-01's evidence: each repetition's reads in their order, then the sweep's.
                    $evidence801 = [ordered]@{ evidence = @() }
                    foreach ($repetition in $live) { Add-VLiteS8CampaignEvidence $evidence801 $repetition }
                    Add-VLiteS8CampaignEvidence $evidence801 $s801.observations.sweep
                    & $set 'S8-01' $s801 $evidence801.evidence
                    # S8-03's one claim holds through the sweep, the campaign's last console read (N2).
                    if ($null -ne $s801.observations.sweep) { Update-VLiteS8CampaignS803 $byId['S8-03'] $s801.observations.sweep }
                }
                else { & $set 'S8-01' (New-VLiteS8CampaignOutcome 'NOT EXECUTED' 'needs S8-03''s receipt: w0 must have served before it is faulted') }
            }
        }
        if (& $open 'campaign-driver') {
            $at = 'campaign-driver'
            # Row 14 (coordinator, the readings of 2fe27f76): each request job's executions listing, read through ArmGet's
            # 'executions' kind by the job's name, once each, in plan order, and judged from its bytes. Its reads are the
            # row's evidence, joined as each arrives (B2).
            $executions = [ordered]@{}
            $unreadable = [Collections.Generic.List[string]]::new()
            # Phase 2's own capacity-probe job, by the plan's own ID, as phase 2 names it: the seam lists only request jobs.
            $probeJob = [string](Get-VLiteS8RunIds ([string]$state.plan['runId'])).job
            foreach ($job in @(@($state.plan['resources']) | Where-Object { $_ -is [Collections.IDictionary] -and $null -ne $_['requestStep'] })) {
                $listing = ConvertFrom-VLiteS8CampaignExecutions (Invoke-VLiteS8CampaignSeam $driverHold $Seams.ArmGet @{ kind = 'executions'; job = [string]$job['name'] })
                if ([string]::Equals($listing.state, 'listed', [StringComparison]::Ordinal)) { $executions[[string]$job['id']] = $listing.names }
                elseif ([string]::Equals($listing.state, 'unreadable', [StringComparison]::Ordinal)) { $unreadable.Add([string]$job['id']) }
                # Ruling 6: the row's judgment over the listings so far, which a stop consults; its FAIL is a listing's own.
                $driverHold['judged'] = Get-VLiteS8CampaignDriverRow $Context.ledger $executions $unreadable.ToArray() $probeJob
            }
            & $set 'campaign-driver' (Get-VLiteS8CampaignDriverRow $Context.ledger $executions $unreadable.ToArray() $probeJob) $driverHold.evidence
        }
    } catch {
        $message = "s8_campaign_stopped: ${at}: $($_.Exception.Message)"
        # X1's detail (coordinator, 2026-12-06): a stop inside S8-01 once a repetition began is no NOT EXECUTED, since it ran.
        # N1 (the review of d511bed0) derives the row from its repetitions so far: a FAIL stands, the stop added to its
        # reason; otherwise INCOMPLETE, the stop its reason. Its repetitions and their evidence are kept.
        $live801 = $null
        if ($byId['S8-01'].observations -is [Collections.IDictionary]) { $live801 = $byId['S8-01'].observations['repetitions'] }
        if ([string]::Equals($at, 'S8-01', [StringComparison]::Ordinal) -and $null -eq $byId['S8-01'].status -and
            $live801 -is [Collections.Generic.List[object]] -and $live801.Count -gt 0) {
            $failed = @(@($live801) | Where-Object { [string]::Equals([string]$_.status, 'FAIL', [StringComparison]::Ordinal) })
            $byId['S8-01'].status = 'INCOMPLETE'; $byId['S8-01'].reason = $message
            if ($failed.Count -gt 0) { $byId['S8-01'].status = 'FAIL'; $byId['S8-01'].reason = "$($failed[0].fault): $($failed[0].reason); then $message" }
            $byId['S8-01'].observations = [ordered]@{ repetitions = $live801.ToArray(); sweep = $null }
            foreach ($repetition in $live801) { Add-VLiteS8CampaignEvidence $byId['S8-01'] $repetition }
            Add-VLiteS8CampaignEvidence $byId['S8-01'] $sweepHold
        }
        # B2 (the review of 6559039a): what was read before the stop joins every undecided row it serves, in the order the
        # rows list it when the campaign goes on: rows 1 and 2 their poll's reads; S8-02 its own; S8-03 its steps' reads,
        # then the serving reads; S8-04 every work run's readiness reads, then the serving reads; campaign-driver its
        # listings.
        $keep = { param([string]$Id, $Holder) if ($null -eq $byId[$Id].status) { Add-VLiteS8CampaignEvidence $byId[$Id] $Holder } }
        foreach ($id in @('S8-03-authority-missing', 'S8-03-seed-claimed')) { & $keep $id $seedHold }
        & $keep 'S8-02' $read802
        foreach ($record in $steps) { & $keep 'S8-03' $record }
        foreach ($record in $steps) { if ($record.Contains('readiness')) { & $keep 'S8-04' $record['readiness'] } }
        foreach ($id in @('S8-03', 'S8-04')) { & $keep $id $servingHold }
        & $keep 'campaign-driver' $driverHold
        # Ruling 6 (the review of 2fe27f76; N1's principle), as ruling 1 (the review of 75c4e78b) words it: a FAIL the reads
        # so far already decide stands, the stop added to its reason, only on a monotonic criterion, one no later read could
        # undo (section 5's table): rows 1 and 2's claim or wrong refusal, S8-02's broken rule in a readback that was read,
        # S8-03's claim at another epoch or second claim at E=2 (stands), a listing's execution beside its start. A
        # criterion a later read could undo never stands: S8-03's claim without its receipt, and S8-04's, which is judged
        # against S8-03's receipt and so is held nowhere. Otherwise (reading 4, refined: coordinator, the readings of
        # 2fe27f76; X1's principle) an undecided row read for before the stop ran, so it is INCOMPLETE with the stop as its
        # reason; only a row with nothing read for it is NOT EXECUTED.
        $standing = @{}
        if ($seedHold['rows'] -is [Collections.IDictionary]) { foreach ($id in @('S8-03-authority-missing', 'S8-03-seed-claimed')) { $standing[$id] = $seedHold['rows'][$id] } }
        if ($null -ne $read802['judged']) { $standing['S8-02'] = $read802['judged'] }
        if ($null -ne $servingHold['judged'] -and $servingHold['judged'].stands -eq $true) { $standing['S8-03'] = $servingHold['judged'].row }
        if ($null -ne $driverHold['judged']) { $standing['campaign-driver'] = $driverHold['judged'] }
        foreach ($row in $rows) {
            if ($null -ne $row.status) { continue }
            $fail = $standing[[string]$row.id]
            if ($null -ne $fail -and [string]::Equals([string]$fail.status, 'FAIL', [StringComparison]::Ordinal)) {
                $row.status = 'FAIL'; $row.reason = "$($fail.reason); then $message"; $row.observations = $fail.observations
            } elseif (@($row.evidence).Count -gt 0) { $row.status = 'INCOMPLETE'; $row.reason = $message }
            else { $row.status = 'NOT EXECUTED'; $row.reason = "stopped at $at" }
        }
        $campaign.stop = $message
        throw $message
    }
    return $Result
}

# ---------------------------------------------------------------------------------------------------------------------
# -Mode Plan (the CI child's admission, 2026-12-05): the campaign's own requests, each a New-VLiteS8ArmCommand or
# New-VLiteS8UrlCommand entry, phase run, step the row it serves, no body. Assert-VLiteS8CommandScope -Campaign compares
# exact strings, so its queries are a fixed set for the plan, by their URL templates.

function Get-VLiteS8CampaignQueryUrl($Plan, [string]$Query, [string]$Execution) {
    # One query's URL template, as Get-VLiteS8ProbeQueryUrl builds its own: the timespan, and an execution's name in a
    # step's query, exist only at run time.
    $url = Get-VLiteS8LogUrl $Plan.logWorkspaceCustomerId $Query 'T'
    $url = $url.Substring(0, $url.LastIndexOf('&timespan=', [StringComparison]::Ordinal))
    if ($Execution.Length -gt 0) { $url = $url.Replace("$Execution-", "$script:VLiteS8ExecutionPlaceholder-") }
    return $url + "&timespan=$script:VLiteS8TimespanPlaceholder"
}

function Get-VLiteS8CampaignQueryUrls($Plan) {
    # Every Log Analytics query the campaign sends, a pure function of the plan: w0's console, as rows 1-3 and S8-01 read
    # it, and its witness and S3 lines, as rows 9-10 read them (S3's three admitted console reads, in their order); a
    # Failed xfer's or stage's refusal line (AD-C9), and work's, stage's and the suffix's marker lines
    # (Read-VLiteS8StepOutput), on each of their request jobs, any of which the step may start. Returns name -> URL
    # template, in send order.
    $urls = [ordered]@{}
    $w0 = "vha-s8-$($Plan.runId)-w0"
    $urls['w0-console'] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)) ''
    $urls['w0-witness'] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.witness)) ''
    $urls['w0-admission'] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignConsoleQuery $w0 @($script:VLiteS8CampaignMarkers.admission)) ''
    $outputs = [ordered]@{ work = $script:VLiteS8CampaignWorkMarker; stage = $script:VLiteS8CampaignStageMarker; suffix = $script:VLiteS8CampaignWorkMarker }
    foreach ($entry in @(@($Plan.resources) | Where-Object { $_ -is [Collections.IDictionary] -and $null -ne $_['requestStep'] })) {
        $job = [string]$entry['name']
        $step = [string]$entry['requestStep']
        if ([Array]::IndexOf([string[]]@('xfer', 'stage'), $step) -ge 0) {
            $urls["$job-refusal"] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8CampaignStepRefusalQuery $job "$job-0") "$job-0"
        }
        if ($outputs.Contains($step)) { $urls["$job-output"] = Get-VLiteS8CampaignQueryUrl $Plan (Get-VLiteS8LogQuery $job "$job-0" @($outputs[$step])) "$job-0" }
    }
    return $urls
}

function Get-VLiteS8CampaignCommands($Plan) {
    # The campaign's own requests, through its seams: ArmGet (an app's exact GET; its revisions list; each request job's
    # executions list), ReadReplicas (a revision's replicas, <revision> its run-time name), Fault (exactly
    # Get-VLiteS8FaultActions' paths, on w0), ReadConsole and ReadOutput (their URL templates) and the retention's
    # publishes. Only w0's and gw's apps are read, and the request jobs' lists. RequestStep, D9Step and CollectLive send
    # their owners' listed commands.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
    $urls = Get-VLiteS8CampaignQueryUrls $Plan
    $revisions = @{}; $replicas = @{}
    foreach ($role in @('w0', 'gw')) {
        $revisions[$role] = "$($ids.apps[$role])/revisions?api-version=$api"
        $replicas[$role] = "$($ids.apps[$role])/revisions/$script:VLiteS8RevisionPlaceholder/replicas?api-version=$api"
    }
    $commands = [Collections.Generic.List[object]]::new()
    $console = New-VLiteS8UrlCommand 'run' 'S8-03-authority-missing' 'GET' $urls['w0-console'] 'console'
    $console.when = 'from phase 2''s start: every 30 seconds while S8-03-seed-claimed is undecided, at most 15 minutes (AD-C2)'
    $commands.Add($console)
    foreach ($role in @('w0', 'gw')) { $commands.Add((New-VLiteS8ArmCommand 'run' 'S8-02' 'GET' (Get-VLiteS8ArmExactPath $ids.apps[$role]) 'app')) }
    $console = New-VLiteS8UrlCommand 'run' 'S8-02' 'GET' $urls['w0-console'] 'console'
    $console.when = 'once, only when rows 1 and 2 were not read'
    $commands.Add($console)
    foreach ($name in @($urls.Keys)) {
        if ($name.EndsWith('-refusal', [StringComparison]::Ordinal)) {
            $read = New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' $urls[$name] 'refusal-line'
            $read.when = 'after a Failed xfer or stage on this job: every 30 seconds until its line reads, at most 15 minutes (AD-C9)'
            $commands.Add($read)
        } elseif ($name.EndsWith('-output', [StringComparison]::Ordinal)) {
            $read = New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' $urls[$name] 'output'
            $read.when = 'after this job''s execution ends: Read-VLiteS8StepOutput''s bound'
            $commands.Add($read)
        }
    }
    # The retention's three publishes: xfer's request, the suffix's route, and the reservation claim its live stage
    # republishes (New-VLiteS8C4SuffixLiveStage; N8, the review of d511bed0).
    foreach ($object in @('the transfer request', 'the successor route', 'the reservation claim')) { foreach ($command in (Get-VLiteS8PublishCommands $Plan 'S8-03' $object)) { $commands.Add($command) } }
    $serving = New-VLiteS8UrlCommand 'run' 'S8-03' 'GET' $urls['w0-witness'] 'console'
    $serving.when = 'after T: every 30 seconds, then the S3 read, until a receipt at E=2 and its baseline confirmation read, at most 20 minutes'
    $commands.Add($serving)
    $serving = New-VLiteS8UrlCommand 'run' 'S8-04' 'GET' $urls['w0-admission'] 'console'
    $serving.when = 'after T: every 30 seconds, after the witness read, until a receipt at E=2 and its baseline confirmation read, at most 20 minutes'
    $commands.Add($serving)
    $commands.Add((New-VLiteS8ArmCommand 'run' 'S8-04' 'GET' $revisions['w0'] 'revisions'))
    $sample = New-VLiteS8ArmCommand 'run' 'S8-04' 'GET' $replicas['w0'] 'readiness'
    $sample.when = 'from work''s end: every 2 seconds until ready, at most 15 minutes (AD-C3, AD-C10)'
    $commands.Add($sample)
    foreach ($fault in $script:VLiteS8CampaignFaults) {
        foreach ($role in @('w0', 'gw')) { $commands.Add((New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' $revisions[$role] 'revisions')) }
        $read = New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' $replicas['w0'] 'replicas'
        $read.when = 'before the fault; every 10 seconds after it, at most 600 seconds; then once more'
        $commands.Add($read)
        foreach ($action in @(Get-VLiteS8FaultActions $Plan ([ordered]@{ fault = $fault; target = 'w0' }))) {
            $post = New-VLiteS8ArmCommand 'run' 'S8-01' 'POST' $action.path $fault
            $post.condition = 'After S8-03''s receipt, behind the run''s gate, on w0''s one active revision; an answer other than 200, 202, 204 or a 4xx stops the campaign with no further fault'
            $commands.Add($post)
        }
        $console = New-VLiteS8UrlCommand 'run' 'S8-01' 'GET' $urls['w0-console'] 'console'
        $console.when = 'every 30 seconds from the fault until its window closes, at most 600 seconds; once more after the last repetition'
        $commands.Add($console)
        $commands.Add((New-VLiteS8ArmCommand 'run' 'S8-01' 'GET' $replicas['gw'] 'replicas'))
    }
    foreach ($entry in @(@($Plan.resources) | Where-Object { $_ -is [Collections.IDictionary] -and $null -ne $_['requestStep'] })) {
        $commands.Add((New-VLiteS8ArmCommand 'run' 'campaign-driver' 'GET' (Get-VLiteS8ArmJobPath ([string]$entry['id']) 'executions') 'executions'))
    }
    return ,$commands.ToArray()
}
