#Requires -Version 5.1
<#
DD-009 S8 campaign: the scenario driver (dd009-s8-campaign.md, accepted with the coordinator's rulings of 2026-12-05).
After -Mode Run's phase 2 ends with a CANDIDATE foundation packet, it drives the live and refusal rows of the scenario
table (dd009-s8-readiness.md section 6), in the order the run observes them. Every Azure effect goes through an injected
seam, so its suite runs offline.

ConvertFrom-VLiteS8CampaignRefusal Log         -> a writer's startup refusal line (WriterAuthority::refusal_line), or $null
ConvertFrom-VLiteS8CampaignAdmission Log       -> an S3 data-latch event line (writer_fence.rs archive_event), or $null
Get-VLiteS8CampaignConsoleQuery App Markers    -> the console query: an app's lines that start with the markers
ConvertFrom-VLiteS8CampaignConsole Rows App Identity -> the console rows, checked, classified and in log order
Get-VLiteS8CampaignSeedRows Lines SeedWindow   -> S8-03-authority-missing and S8-03-seed-claimed (AD-C1)
Test-VLiteS8CampaignApp App Role Plan          -> S8-02's rules on one app's live ARM readback: its violations
Get-VLiteS8CampaignS802 Apps Plan Lines Capacity -> S8-02: the ARM projections and the capacity file
Get-VLiteS8CampaignRevision Read App Image     -> an app's one active revision from its revisions list, and its image
Get-VLiteS8CampaignReplicas Read Revision      -> a revision's replicas and their containers
Invoke-VLiteS8CampaignFault Context Seams Fault -> one S8-01 repetition on w0 (AD-C4)
Get-VLiteS8CampaignDriverRow Ledger Executions -> campaign-driver: every drv execution the run started
New-VLiteS8CampaignRows Landed                 -> the table's rows, with each row the campaign never drives already decided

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
    # refusal, witness, admission, unreadable (a marked line that doesn't parse) or other. Log order is TimeGenerated,
    # then the order the workspace returned.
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
            $refusal = ConvertFrom-VLiteS8CampaignRefusal $log
            if ($null -eq $refusal) { $entry.kind = 'unreadable' } else { $entry.kind = 'refusal'; $entry.code = $refusal.code; $entry.status = $refusal.status }
        } elseif ($log.StartsWith($script:VLiteS8CampaignMarkers.witness, [StringComparison]::Ordinal)) {
            $events = $null
            try { $events = @(ConvertFrom-VLiteS8WitnessLog @($log) $row['ContainerGroupName'] $Identity $row['RevisionName']) } catch { $events = $null }
            if ($null -eq $events -or $events.Count -gt 1) { $entry.kind = 'unreadable' }
            elseif ($events.Count -eq 1 -and $events[0].interpreted -eq $true) { $entry.kind = 'witness'; $entry.event = $events[0] }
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

function Read-VLiteS8CampaignConsole($Seams, [string]$App, $Markers, $NotBeforeUtc, $Identity) {
    # One console read through ReadConsole: its rows (an array, possibly empty) and the evidence the seam retained.
    $query = Get-VLiteS8CampaignConsoleQuery $App $Markers
    $read = & $Seams.ReadConsole @{ app = $App; query = $query; notBeforeUtc = (ConvertTo-VLiteS8CampaignTime $NotBeforeUtc) }
    if ($read -isnot [Collections.IDictionary] -or -not $read.Contains('rows') -or $read['rows'] -isnot [array]) { throw 's8_campaign_refused: console read' }
    return [ordered]@{ lines = (ConvertFrom-VLiteS8CampaignConsole $read['rows'] $App $Identity); evidence = @(@($read['evidence']) | Where-Object { $null -ne $_ }) }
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
    return $observation
}

function New-VLiteS8CampaignOutcome([string]$Status, [string]$Reason, $Observations = $null) {
    if ([Array]::IndexOf([string[]]$script:VLiteS8CampaignStatuses, $Status) -lt 0) { throw 's8_campaign_refused: status' }
    return [ordered]@{ status = $Status; reason = $Reason; observations = $Observations }
}

function Get-VLiteS8CampaignSeedRows($Lines, $SeedWindow) {
    # AD-C1 (coordinator, 2026-12-05): w0's refusal lines are placed against the seed's execution, widened by M each way.
    # Lines inside [seed start - M, seed end + M] are recorded, not judged: a start between seed-publish's create and its
    # claim can print writer_image_base_missing. Every line was read before T, so a claim anywhere (a receipt, or a
    # quarantine at stage claimed) is a claim before T, and an unreadable witness line anywhere may hide one.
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
    foreach ($line in @($Lines)) {
        if (Test-VLiteS8CampaignClaim $line) { $claims.Add($line); continue }
        if (Test-VLiteS8CampaignUnreadable $line 'witness') { $hidden.Add($line); continue }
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
        $seen = @{ judged = @($judged | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); recorded = @($recorded | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
            claims = @($claims | ForEach-Object { Get-VLiteS8CampaignObservation $_ }); unreadable = @($hidden | ForEach-Object { Get-VLiteS8CampaignObservation $_ }) }
        $label = "$($expected[0]) $($expected[1])"
        if ($claims.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome 'FAIL' 'a claim before T' $seen }
        elseif (@($judged | Where-Object { [string]::Equals([string]$_.kind, 'refusal', [StringComparison]::Ordinal) -and -not (Test-VLiteS8CampaignRefusalIs $_ $expected) }).Count -gt 0) {
            $outcome = New-VLiteS8CampaignOutcome 'FAIL' "a refusal $where other than $label" $seen
        } elseif ($hidden.Count -gt 0) { $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' 'an unreadable witness line before T' $seen }
        elseif (@($judged | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $expected }).Count -eq 0) {
            $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' "no $label line $where" $seen
        } elseif (@($judged | Where-Object { Test-VLiteS8CampaignUnreadable $_ 'refusal' }).Count -gt 0) {
            $outcome = New-VLiteS8CampaignOutcome 'INCOMPLETE' "an unreadable refusal line $where" $seen
        } else { $outcome = New-VLiteS8CampaignOutcome 'PASS' "$label $where" $seen }
        $rows[$row[0]] = $outcome
    }
    return $rows
}

function Invoke-VLiteS8CampaignSeedRefusals($Context, $Seams) {
    # Rows 1 and 2 (AD-C1, AD-C2): w0's refusal and witness lines since phase 2 began, read before D9, so every line is
    # before T. Row 2 waits at most 15 minutes for a claimed line, polling; without one it stays INCOMPLETE, and the
    # campaign goes on. The last read decides both rows.
    $app = "vha-s8-$($Context.plan.runId)-w0"
    $markers = @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness)
    $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignClaimedWaitSeconds).UtcTicks
    $evidence = [Collections.Generic.List[object]]::new()
    while ($true) {
        $read = Read-VLiteS8CampaignConsole $Seams $app $markers $Context.notBeforeUtc $Context.identity
        foreach ($item in $read.evidence) { $evidence.Add($item) }
        $rows = Get-VLiteS8CampaignSeedRows $read.lines $Context.seedWindow
        if (-not [string]::Equals([string]$rows['S8-03-seed-claimed'].status, 'INCOMPLETE', [StringComparison]::Ordinal) -or
            [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) {
            return [ordered]@{ rows = $rows; lines = $read.lines; evidence = $evidence.ToArray() }
        }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
    }
}

function Test-VLiteS8CampaignApp($App, [string]$Role, $Plan) {
    # S8-02, the private volume and no key, on one app's live readback, by the rules body admission held its admitted
    # body to: only its run identity; only Secret and EmptyDir volumes, with no storage binding; its role's secrets as
    # files under /run/vlite and never from env; w0's one vlite-data EmptyDir at /data and its capacity flag once; gw
    # without it. Returns each broken rule once; none is a value.
    $violations = [Collections.Generic.List[string]]::new()
    $add = { param([string]$Rule) if (-not $violations.Contains($Rule)) { $violations.Add($Rule) } }
    if ([Array]::IndexOf([string[]]@('w0', 'gw'), $Role) -lt 0) { throw 's8_campaign_refused: role' }
    $ids = Get-VLiteS8RunIds $Plan.runId
    $label = "the live $Role"
    if ($App -isnot [Collections.IDictionary] -or $App['properties'] -isnot [Collections.IDictionary] -or
        $App['properties']['template'] -isnot [Collections.IDictionary] -or $App['properties']['configuration'] -isnot [Collections.IDictionary]) {
        & $add "$label readback has no template or configuration"
        return ,$violations.ToArray()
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
    foreach ($role in @('w0', 'gw')) {
        if ($Apps -isnot [Collections.IDictionary] -or $null -eq $Apps[$role]) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' "no readback of $role" $null) }
        foreach ($violation in (Test-VLiteS8CampaignApp $Apps[$role] $role $Plan)) { $violations.Add($violation) }
    }
    $reaching = @($script:VLiteS8CampaignMissing, $script:VLiteS8CampaignClaimed, $script:VLiteS8CampaignBaseMissing)
    $other = @(@($Lines) | Where-Object { $line = $_; [string]::Equals([string]$line.kind, 'refusal', [StringComparison]::Ordinal) -and
        @($reaching | Where-Object { Test-VLiteS8CampaignRefusalIs $line $_ }).Count -eq 0 })
    $observations = @{ violations = $violations.ToArray(); capacityFile = $null; otherRefusals = @($other | ForEach-Object { Get-VLiteS8CampaignObservation $_ }) }
    if ($violations.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a private-volume, no-key or capacity rule is broken' $observations) }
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
    # revisions; a substituted image is a FAIL). Returns {name, violation}, or $null when unreadable.
    $list = ConvertFrom-VLiteS8CampaignRead $Read
    if ($null -eq $list -or -not $list.Contains('value') -or ($null -ne $list['value'] -and $list['value'] -isnot [array] -and $list['value'] -isnot [Collections.IDictionary])) { return $null }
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
    # the replicas, or $null when unreadable.
    $list = ConvertFrom-VLiteS8CampaignRead $Read
    if ($null -eq $list -or -not $list.Contains('value')) { return $null }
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

function Get-VLiteS8CampaignReplicaKey($Replica) {
    # A replica's identity: its name and its containers' IDs, since a replica name alone does not tell a container
    # restart apart (protocol S8-01).
    return ($Replica.name + '|' + (@($Replica.containers | ForEach-Object { [string]$_.containerId }) -join ','))
}

function Invoke-VLiteS8CampaignFault($Context, $Seams, [string]$Fault) {
    # One S8-01 repetition on w0 (AD-C4): the active revision and its replicas, the fault's revision actions on exactly
    # that revision, then a post-fault replica and its refusal. PENDING is the expected end (33(d)): the bootstrap's
    # custody stays held, so nothing is inferred as disposal (33(a)). A receipt or a ready answer from a post-fault
    # replica is a FAIL; a missing observation is INCOMPLETE.
    $plan = $Context.plan
    $app = "vha-s8-$($plan.runId)-w0"
    $repetition = [ordered]@{ fault = $Fault; status = 'INCOMPLETE'; reason = ''; revision = $null; actions = @(); responses = @()
        before = @(); after = @(); lines = @(); refusal = $null; gw = $null; suffix = $Context.suffixState; evidence = @() }
    $actions = $null
    try { $actions = @(Get-VLiteS8FaultActions $plan ([ordered]@{ fault = $Fault; target = 'w0' })) } catch { throw 's8_campaign_refused: fault' }
    # Decision 21: only w0 and gw of this run, by exact ID, through the three revision actions.
    try { Assert-VLiteS8FaultActionScope $plan $actions } catch { throw 's8_campaign_refused: fault action' }
    $revision = Get-VLiteS8CampaignRevision (& $Seams.ArmGet @{ kind = 'revisions'; role = 'w0' }) $app $plan.image.reference
    if ($null -eq $revision) { $repetition.reason = 'w0''s revisions are unreadable'; return $repetition }
    if ($null -ne $revision.violation) { $repetition.status = 'FAIL'; $repetition.reason = $revision.violation; return $repetition }
    $repetition.revision = $revision.name
    $before = Get-VLiteS8CampaignReplicas (& $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
    if ($null -eq $before) { $repetition.reason = 'w0''s replicas are unreadable before the fault'; return $repetition }
    $repetition.before = $before
    $known = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($replica in $before) { $null = $known.Add((Get-VLiteS8CampaignReplicaKey $replica)) }
    $sent = [Collections.Generic.List[object]]::new()
    $responses = [Collections.Generic.List[object]]::new()
    $faultAt = $null
    foreach ($action in $actions) {
        $marker = "/revisions/$script:VLiteS8RevisionPlaceholder/"
        $at = $action.path.IndexOf($marker, [StringComparison]::Ordinal)
        if ($at -lt 0 -or $action.path.IndexOf($marker, $at + 1, [StringComparison]::Ordinal) -ge 0) { throw 's8_campaign_refused: fault action' }
        $path = $action.path.Substring(0, $at) + "/revisions/$($revision.name)/" + $action.path.Substring($at + $marker.Length)
        $sent.Add([ordered]@{ method = 'POST'; path = $path })
        $response = $null
        try { $response = & $Seams.Fault @{ method = 'POST'; path = $path } } catch { $response = $null }
        $faultAt = ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)
        $code = $null
        if ($response -is [Collections.IDictionary] -and ($response['StatusCode'] -is [int] -or $response['StatusCode'] -is [long])) { $code = [long]$response['StatusCode'] }
        $responses.Add($code)
        $repetition.actions = $sent.ToArray(); $repetition.responses = $responses.ToArray()
        if ($null -eq $code) { $repetition.reason = 'the fault''s outcome is unknown'; return $repetition }
        if ([Array]::IndexOf([long[]]@(200, 202, 204), [long]$code) -lt 0) { $repetition.reason = "the fault was refused with $code"; return $repetition }
        # Scale 0 then 1: the replicas leave before the revision is activated again.
        if ($action.path.EndsWith('/deactivate?api-version=' + $script:VLiteS8ArmApi['Microsoft.App/containerApps'], [StringComparison]::Ordinal)) {
            $deadline = [long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
            while ($true) {
                $now = Get-VLiteS8CampaignReplicas (& $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
                if ($null -ne $now -and $now.Count -eq 0) { break }
                if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) { $repetition.reason = 'w0 kept a replica after deactivate'; return $repetition }
                & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds
            }
        }
    }
    # A post-fault replica: one whose name or container IDs no replica before the fault had.
    $deadline = [long]$faultAt.AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
    $fresh = @()
    while ($true) {
        $now = Get-VLiteS8CampaignReplicas (& $Seams.ReadReplicas @{ role = 'w0'; revision = $revision.name }) $revision.name
        if ($null -ne $now) {
            $repetition.after = $now
            $fresh = @($now | Where-Object { -not $known.Contains((Get-VLiteS8CampaignReplicaKey $_)) })
            if (@($fresh | Where-Object { @($_.containers | Where-Object { $_.ready -eq $true }).Count -gt 0 }).Count -gt 0) {
                $repetition.status = 'FAIL'; $repetition.reason = 'a post-fault replica answered ready'; return $repetition
            }
            if ($fresh.Count -gt 0) { break }
        }
        if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) { $repetition.reason = 'no post-fault replica by the bound'; return $repetition }
        & $Seams.Sleep $script:VLiteS8CampaignReplicaPollSeconds
    }
    # Its refusal: a line from a post-fault replica, after the fault, widened by the clocks' uncertainty.
    $names = [string[]]@($fresh | ForEach-Object { $_.name })
    $knownNames = [string[]]@($before | ForEach-Object { $_.name })
    $after = [long]$faultAt.AddSeconds($script:VLiteS8CampaignUncertaintySeconds).UtcTicks
    $deadline = [long]$faultAt.AddSeconds($script:VLiteS8CampaignReplicaWaitSeconds).UtcTicks
    while ($true) {
        $read = Read-VLiteS8CampaignConsole $Seams $app @($script:VLiteS8CampaignMarkers.refusal, $script:VLiteS8CampaignMarkers.witness) $faultAt $Context.identity
        $lines = $read.lines
        $repetition.evidence = @($repetition.evidence) + @($read.evidence)
        $own = @($lines | Where-Object { [Array]::IndexOf($names, [string]$_.replica) -ge 0 -and
            ([Array]::IndexOf($knownNames, [string]$_.replica) -lt 0 -or [long]$_.time.UtcTicks -gt $after) })
        $repetition.lines = @($own | ForEach-Object { Get-VLiteS8CampaignObservation $_ })
        if (@($own | Where-Object { Test-VLiteS8CampaignClaim $_ }).Count -gt 0) {
            $repetition.status = 'FAIL'; $repetition.reason = 'a post-fault replica claimed again'; return $repetition
        }
        if (@($own | Where-Object { Test-VLiteS8CampaignUnreadable $_ 'witness' }).Count -gt 0) {
            $repetition.reason = 'an unreadable witness line from a post-fault replica'; return $repetition
        }
        $refusals = @($own | Where-Object { Test-VLiteS8CampaignRefusalIs $_ $script:VLiteS8CampaignClaimed })
        if ($refusals.Count -gt 0) { $repetition.refusal = Get-VLiteS8CampaignObservation $refusals[0]; break }
        if ([long](ConvertTo-VLiteS8CampaignTime (& $Seams.Clock)).UtcTicks -ge $deadline) { $repetition.reason = 'no writer_authority_claimed line from a post-fault replica by the bound'; return $repetition }
        & $Seams.Sleep $script:VLiteS8CampaignConsolePollSeconds
    }
    # gw's identity at the same repetition.
    $gwApp = "vha-s8-$($plan.runId)-gw"
    $gwRevision = Get-VLiteS8CampaignRevision (& $Seams.ArmGet @{ kind = 'revisions'; role = 'gw' }) $gwApp $plan.image.reference
    if ($null -eq $gwRevision) { $repetition.reason = 'gw''s revisions are unreadable'; return $repetition }
    if ($null -ne $gwRevision.violation) { $repetition.status = 'FAIL'; $repetition.reason = $gwRevision.violation; return $repetition }
    $gwReplicas = Get-VLiteS8CampaignReplicas (& $Seams.ReadReplicas @{ role = 'gw'; revision = $gwRevision.name }) $gwRevision.name
    if ($null -eq $gwReplicas) { $repetition.reason = 'gw''s replicas are unreadable'; return $repetition }
    $repetition.gw = [ordered]@{ revision = $gwRevision.name; replicas = $gwReplicas }
    $repetition.status = 'PENDING'
    $repetition.reason = 'the restarted writer refused writer_authority_claimed; the bootstrap stays Pending (33(b), 33(d))'
    return $repetition
}

function Get-VLiteS8CampaignDriverRow($Ledger, $Executions) {
    # campaign-driver: every drv job the run started has exactly one execution with a terminal status (a Failed one is a
    # result). Executions maps each still-existing job's ID to the execution names its list shows. The latest record of
    # each operation is its state.
    # Executions: a dictionary of each listed job's ID to its execution names, each list strings only.
    if ($Executions -isnot [Collections.IDictionary]) { throw 's8_campaign_refused: executions' }
    foreach ($job in @($Executions.PSBase.Keys)) {
        $list = $Executions[$job]
        if ($job -isnot [string] -or $list -isnot [array] -or @($list | Where-Object { $_ -isnot [string] }).Count -gt 0) { throw 's8_campaign_refused: executions' }
    }
    $latest = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($record in @($Ledger)) {
        if ($record -isnot [Collections.IDictionary] -or $record['operationId'] -isnot [string]) { throw 's8_campaign_refused: ledger' }
        $latest[$record['operationId']] = $record
    }
    $started = [Collections.Generic.List[object]]::new()
    $unknown = [Collections.Generic.List[string]]::new()
    $foreign = [Collections.Generic.List[string]]::new()
    $startedJobs = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($record in $latest.Values) {
        if (-not [string]::Equals([string]$record['resourceType'], 'Microsoft.App/jobs', [StringComparison]::Ordinal) -or $null -eq $record['executionStatus']) { continue }
        $null = $startedJobs.Add([string]$record['resourceId'])
        $observed = [ordered]@{ job = $record['resourceId']; execution = $record['executionName']; status = $record['executionStatus'] }
        $started.Add($observed)
        if ([Array]::IndexOf([string[]]@('Succeeded', 'Failed'), [string]$record['executionStatus']) -lt 0) { $unknown.Add([string]$record['resourceId']); continue }
        if ($Executions.Contains([string]$record['resourceId'])) {
            $names = [string[]]@($Executions[[string]$record['resourceId']])
            if ($names.Count -ne 1 -or -not [string]::Equals($names[0], [string]$record['executionName'], [StringComparison]::Ordinal)) { $foreign.Add([string]$record['resourceId']) }
        }
    }
    foreach ($job in @($Executions.PSBase.Keys)) {
        if (-not $startedJobs.Contains([string]$job) -and @($Executions[$job]).Count -gt 0) { $foreign.Add([string]$job) }
    }
    $observations = @{ executions = $started.ToArray() }
    if ($foreign.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'FAIL' 'a drv job shows an execution beside its one start, or without one' $observations) }
    if ($unknown.Count -gt 0) { return (New-VLiteS8CampaignOutcome 'INCOMPLETE' 'a drv start is Unknown or has no terminal status' $observations) }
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
