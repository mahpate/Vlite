#Requires -Version 5.1
<#
DD-009 S8 scenario table (coordinator decision 21 slice E4).

Each case of the S8 protocol matrix (dd009-s8-protocol.md section 5, S8-01 to S8-14) has at least
one row, saying how this campaign qualifies it under the coordinator's rulings:
- live: S8 runs it after the go, once each prerequisite in `requires` has landed;
- refusal: live too, and it passes only on one exact fail-closed refusal, its one code in `codes`.
  Each is derived from the product's source order, which s8-scenarios.test.ps1 drift-guards (E4
  rulings 2 and 4, rulings A and B). A case's refusal rows are listed in the order the run
  observes them;
- offline: no live S8 step. `coveredBy` names the suite and its scenarios, or the gap where it has
  none yet. Decision 20(b) keeps barriers and fault injection out of every deployed image;
- incomplete: S8 cannot evidence it inside the approved boundary, so the run reports INCOMPLETE;
- not-passed: a product gate the campaign reports NOT PASSED. No S8 result claims it;
- blocked: decision 33(d) blocks it in this delivery, so it is NOT EXECUTED. It uses no app and
  names no prerequisite, fault, code or covering suite.
Campaign rows are not protocol cases: the driver job's executions and the NOT PASSED gates.
`transfer` names the tenant transfer a row runs at or after: none, the bootstrap transfer (E=1 to
E=2, S8-03) or the second, which decision 33(d) blocks.
The rulings are checked from each row's fields, not row by row:
- every second transfer of the tenant is blocked, and only a second transfer is (decision 33(d),
  amending 23(f)). On Container Apps the seeded bootstrap stays Pending with custody held (33(b)),
  so the held slot refuses the next transfer, and slice E alone does not unblock it;
- every driver (drv) execution waits for S5 slice E (D3 rulings 3 and 4), so a row that uses drv
  requires it, and every transfer a row runs is on the driver;
- no row uses the reader app (rd): readers on seeded tenants are absent in this delivery (decision
  32; boundary CR-HA-R1), so rd stays refused and uncreated, and S8-09 is NOT PASSED. The
  bootstrap transfer runs the no-reader path. Its closure's only source is decision 32(b)'s
  authentic seeded-ABSENT proof, valid only while C1-C6 hold; without it the closure stays Pending;
- no row uses the second writer (w1): the seeded bootstrap is the tenant's only transfer, so w1 is
  deferred with the blocked second-transfer rows (decision 35(h); boundary CR-HA-R3, which adds it
  back), and the table refuses a row that uses it;
- a platform fault (decision 20(b)) targets w0 or gw, never the driver job (F6). ARM has no
  replica delete (replicas are get and list only), and the EmptyDir volume lives with its replica,
  so replica deletion and EmptyDir loss are revision restarts; scale 0<->1 is deactivate, then
  activate, of the same revision.
w0 is the one writer, disposable-v1 on the one seeded tenant (ruling A), and it alone contends for
the bootstrap transfer's claim. The writer a second transfer would start is w1, deferred with the
rows that need that transfer.
-Mode Plan prints the table with each row's status in this harness version. Run refuses until the
go, so every live and refusal row waits for it and for its own prerequisites.
Capacity terms (readiness section 8; the coordinator's capacity rows ruling, 2026-12-05): every live
or refusal row that uses w0 declares, in `capacity`, what one w0 volume's attempt is charged for:
retainedSpools (S), snapshots, checkpoints and failedAppends; every other row declares none. Each
writer volume holds one attempt at most, from the bootstrap claim to the first S8-01 fault: a fault
restarts w0 on a fresh EmptyDir, which refuses writer_authority_claimed before any attempt (33(b)),
and both S8-03 refusals refuse in prepare_image before any attempt, so they charge nothing. A
serving row charges the whole attempt: S is 1 (decision 31(c) reclaims each superseded spool, and
no row plans a failed or unknown snapshot), snapshots are the baseline plus one per snapshot
interval and checkpoints one per archive interval over the active window, and no append fails.
ValidateInputs refuses a run beyond the window or below either interval, so no attempt can exceed
the counts; if a window or interval below changes, recompute the rows.
#>

$script:VLiteS8ScenarioCases = @('S8-01', 'S8-02', 'S8-03', 'S8-04', 'S8-05', 'S8-06', 'S8-07', 'S8-08', 'S8-09', 'S8-10',
    'S8-11', 'S8-12', 'S8-13', 'S8-14', 'campaign')
$script:VLiteS8ScenarioDispositions = @('live', 'refusal', 'offline', 'incomplete', 'not-passed', 'blocked')
# rd and w1 stay known names, so a row that uses either refuses with its own decision (32, 35(h)).
$script:VLiteS8ScenarioRoles = @('w0', 'w1', 'rd', 'gw', 'drv')
# Prerequisites beyond the go itself. K1b was the reader's alone (decision 32).
$script:VLiteS8ScenarioPrerequisites = @('S5 slice E', 'K2b')
$script:VLiteS8ScenarioTransfers = @('none', 'bootstrap', 'second')
$script:VLiteS8ScenarioFields = @('id', 'case', 'title', 'disposition', 'uses', 'requires', 'transfer', 'faults', 'codes', 'coveredBy',
    'capacity', 'note')
# Section 8: a writer row's capacity terms, in Measure-VLiteS8CapacityBudget's names (S as retainedSpools), and the
# window and intervals they are derived for: protocol section 9's 8 h active cap, and the archive policy's shortest
# snapshot (interval_secs) and checkpoint (archive.interval_secs) intervals the run admits.
$script:VLiteS8CapacityRowTerms = @('retainedSpools', 'snapshots', 'checkpoints', 'failedAppends')
$script:VLiteS8CapacityActiveSeconds = 28800
$script:VLiteS8CapacitySnapshotSeconds = 3600
$script:VLiteS8CapacityCheckpointSeconds = 300
# The scenarios each covering suite names: S7's matrix (dd009-s7-harness.md section 2), the
# decision-23 crash table and race tests (dd009-s5-prefix.md 23.3; protocol section 3, S5 row),
# S6's failing-first tests (dd009-s6-quarantine.md) and S2's fresh-install refusal
# (writer_authority/disposable/tests.rs).
$script:VLiteS8ScenarioSuites = [ordered]@{
    S2 = @('disposable-fresh-install')
    S5 = @('decision-23-crash-table', 'transfer-hold-races')
    S6 = @('T1', 'T2', 'T3', 'T4', 'T5', 'T6', 'T7', 'T8', 'T9', 'T10', 'T11', 'T12', 'T13')
    S7 = @('B01', 'B02', 'B03', 'B04', 'B05', 'B06', 'B07', 'B08', 'B09', 'B10', 'B11', 'C01', 'R01', 'R02', 'R03', 'N01',
        'F01', 'F02', 'A01', 'A02')
}
$script:VLiteS8FaultTargets = @('w0', 'gw')
$script:VLiteS8PlatformFaults = [ordered]@{
    'revision-restart' = @('restart')
    'replica-deletion' = @('restart')
    'emptydir-loss' = @('restart')
    'scale-zero-one' = @('deactivate', 'activate')
}
$script:VLiteS8RevisionPlaceholder = '<revision>'

function New-VLiteS8Scenario([string]$Id, [string]$Case, [string]$Title, [string]$Disposition, [string]$Note, [string[]]$Uses = @(),
    [string[]]$Requires = @(), [string]$Transfer = 'none', [object[]]$Faults = @(), [string[]]$Codes = @(), $CoveredBy = $null,
    $Capacity = $null) {
    return [ordered]@{ id = $Id; case = $Case; title = $Title; disposition = $Disposition; uses = @($Uses); requires = @($Requires)
        transfer = $Transfer; faults = @($Faults); codes = @($Codes); coveredBy = $CoveredBy; capacity = $Capacity; note = $Note }
}

function New-VLiteS8ScenarioCapacity([int]$RetainedSpools, [int]$Snapshots, [int]$Checkpoints, [int]$FailedAppends) {
    # Section 8: one writer row's capacity terms (this file's header).
    return [ordered]@{ retainedSpools = $RetainedSpools; snapshots = $Snapshots; checkpoints = $Checkpoints; failedAppends = $FailedAppends }
}

function New-VLiteS8Fault([string]$Fault, [string]$Target) { return [ordered]@{ fault = $Fault; target = $Target } }

function New-VLiteS8Coverage([string]$Suite, [string[]]$Scenarios = @(), [string]$Gap = '') {
    return [ordered]@{ suite = $Suite; scenarios = @($Scenarios); gap = $Gap }
}

function Get-VLiteS8Scenarios {
    # A fresh table on every call, so no caller can change another's.
    $slice = 'S5 slice E'
    # Decision 35(h): each blocked second-transfer row records the deferred second writer.
    $deferred = ' w1, the second writer this transfer would start, is deferred with the row (decision 35(h)); CR-HA-R3 adds w1 back.'
    $allFaults = @(foreach ($fault in $script:VLiteS8PlatformFaults.Keys) { New-VLiteS8Fault $fault 'w0' })
    return ,@(
        (New-VLiteS8Scenario 'campaign-driver' 'campaign' 'Driver job executions' 'live' -Uses 'drv' -Requires $slice -Note (
            'D3 creates the job and cleanup deletes it by exact ID. Every execution (seed-publish, the transfer verbs, authority ' +
            'show, set_readers) waits for S5 slice E (D3 rulings 3 and 4), and the job is never faulted (F6).')),
        (New-VLiteS8Scenario 'campaign-create-primitive' 'campaign' 'The product''s create-only ARM primitive' 'not-passed' -Codes 'create_primitive_unproven' -Note (
            'The harness creates every app with its own exact-ID PUT (D3), and never the reader app (decision 32), so no S8 result ' +
            'proves the product''s create-only primitive (tenant_provisioning/arm.rs, aca.rs, worker/readers.rs).')),
        (New-VLiteS8Scenario 'campaign-od-006' 'campaign' 'Profile, quota and budget sources (OD-006)' 'not-passed' -Codes @(
            'qualification_missing', 'quota_unproven', 'budget_unapproved') -Note (
            'The tenant-provisioning PRD''s OD-006: with no profile schema, quota or budget source and no qualification, the ' +
            'product''s preflight refuses (aca.rs preflight), and the qualification protocol''s quota_storage gate stays ' +
            'quota_unproven. S8-11''s isolated disk-full quota is the same open decision. Live, set_readers refuses before ' +
            'preflight (S8-09-set-readers), so no S8 step reaches it (ruling B).')),
        (New-VLiteS8Scenario 'S8-01' 'S8-01' 'Image, app, revision, replica, head and attempt identity' 'live' -Uses @('w0', 'gw', 'drv') `
            -Requires $slice -Transfer 'bootstrap' -Faults $allFaults -Capacity (New-VLiteS8ScenarioCapacity 1 9 96 0) -Note (
            'Every app runs the phase-1 receipt''s digest. App, revision, replica and container identity are captured at each ' +
            'observation; writer_image_receipt and writer_image_quarantined come from the logs (decisions 20(c), 25(c)); ' +
            'claim.json and first-head.json from {prefix}writer-attempts/v1/e-{E:020}/ (decision 26). After a fault the ' +
            'restarted writer refuses writer_authority_claimed (explicit failover is required, 33(b)), and no transfer ' +
            'follows: decision 33(d) blocks the second. Each fault repetition records the exact app, revision, replica and ' +
            'container identities and Pending, the bootstrap suffix''s state; nothing is inferred as disposal (33(a), 33(d)).')),
        (New-VLiteS8Scenario 'S8-02' 'S8-02' 'Private volume and no key: the ARM projections' 'live' -Uses @('w0', 'gw') `
            -Capacity (New-VLiteS8ScenarioCapacity 1 9 96 0) -Note (
            'Each app''s template, identity, volumes and environment-variable names: no Azure Files or NFS volume, no ' +
            'environment storage binding and no shared key; secrets only as /run/vlite files. Each writer start checks its ' +
            'capacity file, whose filesystem is the private volume''s statfs name (decision 24(d)).')),
        (New-VLiteS8Scenario 'S8-02-isolation' 'S8-02' 'Private volume: markers and open descriptors' 'incomplete' -Note (
            'The old attempt''s marker, the successor''s marker and the open database and sidecar descriptors need an ' +
            'in-container read, and no exec, relay or supervisor is approved (decisions 20(b) and 20(c), E4 ruling 5). A ' +
            'later proposal would be a non-interactive, read-only observation through the server''s own endpoints or logs.')),
        (New-VLiteS8Scenario 'S8-03' 'S8-03' 'Seeded install' 'live' -Uses @('w0', 'drv') -Requires $slice -Transfer 'bootstrap' `
            -Capacity (New-VLiteS8ScenarioCapacity 1 9 96 0) -Note (
            'Decision 23(c): the seed, then authority seed-publish (the E=1 head), then tenant-deployment transfer-report | ' +
            'transfer --request-file | work moves E=1 to E=2 and hands the guard off; w0 restores the seed set and claims ' +
            '(S2c), as the plan''s one writer, so it alone contends (ruling A). Route activation, which ends the ' +
            'protocol''s one approved first install, is slice E''s (23.5(d)); until then S8 observes w0 directly. The ' +
            'bootstrap lands and w0 serves, but its suffix stays Pending with custody held (33(b)), so no row expects it ' +
            'to complete. Decision 32(b): its no-reader closure''s only source is the authentic seeded-ABSENT proof, valid ' +
            'only while C1-C6 hold; without it the closure fails closed and stays Pending, never success by omission.')),
        (New-VLiteS8Scenario 'S8-03-authority-missing' 'S8-03' 'Writer start before any authority record' 'refusal' -Uses 'w0' `
            -Codes 'writer_authority_missing' -Capacity (New-VLiteS8ScenarioCapacity 0 0 0 0) -Note (
            'The first of S8-03''s two refusals. w0 starts when D3 creates it, before any driver execution: no record ' +
            'exists, so prepare_image''s authority read refuses before anything is allocated.')),
        (New-VLiteS8Scenario 'S8-03-seed-claimed' 'S8-03' 'Writer start between seed-publish and the bootstrap transfer' 'refusal' `
            -Uses @('w0', 'drv') -Requires $slice -Codes 'writer_authority_claimed' -Capacity (New-VLiteS8ScenarioCapacity 0 0 0 0) -Note (
            'The second, after S8-03-authority-missing (E4 ruling 2): the seed-publisher holds the claim, and only T clears ' +
            'it (dd009-s5-prefix.md 23.3). prepare_image (writer_authority/disposable.rs) reads the authority, then checks ' +
            'the profile, the claim and the base, in that order, so w0 refuses writer_authority_claimed, not ' +
            'writer_image_base_missing.')),
        (New-VLiteS8Scenario 'S8-03-fresh-install' 'S8-03' 'True fresh install' 'offline' -Codes 'writer_image_base_missing' `
            -CoveredBy (New-VLiteS8Coverage 'S2' 'disposable-fresh-install' (
                'Not live-qualified (E4 ruling 1): a live run would need a second tenant, and none is provisioned for it; the ' +
                'run''s one authority target is the seeded tenant''s.')) -Note (
            'authority init --writer-profile disposable-v1, then a disposable writer: refused, the PRD''s fresh-install ' +
            'boundary (decisions 20(a), 23(c)).')),
        (New-VLiteS8Scenario 'S8-03-interruptions' 'S8-03' 'Interruptions of the seeded install' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S5' 'decision-23-crash-table') -Note (
            'Before the seed receipt, after the seed but before the claim, and after the claim but before the first head (the ' +
            'headless transfer) are rows of the 23.3 crash table. Stopping the driver at such a point needs a barrier, and ' +
            'the driver job is never faulted (F6).')),
        (New-VLiteS8Scenario 'S8-04' 'S8-04' 'First-head admission latch at the bootstrap claim' 'live' -Uses @('w0', 'drv') -Requires $slice `
            -Transfer 'bootstrap' -Capacity (New-VLiteS8ScenarioCapacity 1 9 96 0) -Note (
            'From the claim until its first E=2 head is confirmed, /ready and every tenant write are refused; then w0 is ready.')),
        (New-VLiteS8Scenario 'S8-04-faults' 'S8-04' 'First-head failures and suppressed responses' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S7' @('B04', 'B05', 'A01') (
                'Failed or mismatched snapshot uploads, a head CAS conflict and a suppressed head response need the fault ' +
                'transport; dd009-s7-harness.md section 2 defers its Applied and Unresolved cases. A recorded gap (E4 ruling ' +
                '3), on S7''s row backlog.')) -Note (
            'Fault injection and barriers stay out of deployed images (decision 20(b)).')),
        (New-VLiteS8Scenario 'S8-05' 'S8-05' 'Restart from the selected base' 'blocked' -Transfer 'second' -Note (
            'Decision 33(d), amending 23(f): BLOCKED / NOT EXECUTED in this delivery. The case needs a second transfer, and ' +
            'on Container Apps the seeded bootstrap stays Pending with custody held (33(b)), so the held slot refuses the ' +
            'next transfer. Slice E alone does not unblock it. Its design: crash only the writer, then transfer-report | ' +
            'transfer | work; w1 restores the selected base with the route withheld (23.5(d)). The restarted writer''s ' +
            'writer_authority_claimed refusal is observed in S8-01.' + $deferred)),
        (New-VLiteS8Scenario 'S8-05-interruptions' 'S8-05' 'Interrupted replay and a kill after the claim' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S7' @('B11', 'C01')) -Note 'A process stop at a precise point needs a barrier (decision 20(b)).'),
        (New-VLiteS8Scenario 'S8-06A' 'S8-06' 'Transfer ordering, case A' 'blocked' -Transfer 'second' -Note (
            'Decision 33(d): BLOCKED / NOT EXECUTED in this delivery. Case A needs a second transfer, which the seeded ' +
            'bootstrap''s held custody blocks (33(b)). Slice E alone does not unblock it. Its design: w0 stays alive and its ' +
            'staged head CAS finishes before the transfer; the base includes exactly that publication (23.5(d)).' + $deferred)),
        (New-VLiteS8Scenario 'S8-06B' 'S8-06' 'Transfer ordering, case B and transfer between restore and claim' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S7' @('B01', 'B03')) -Note 'They need barriers, so they run only in S7 (23.5(d)).'),
        (New-VLiteS8Scenario 'S8-07' 'S8-07' 'Paused writer, open handles and the orphan' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S7' @('B06', 'B08', 'B09', 'B10')) -Note (
            'A paused old writer needs barriers (decision 20(b)). Reader enrollment beside a newer Published orphan belongs ' +
            'to the reader rows (S8-09, NOT PASSED by decision 32).')),
        (New-VLiteS8Scenario 'S8-08' 'S8-08' 'Acknowledgement after the transfer, live part' 'blocked' -Transfer 'second' -Note (
            'Decision 33(d): BLOCKED / NOT EXECUTED in this delivery. Its transfer is the tenant''s second, which the seeded ' +
            'bootstrap''s held custody blocks (33(b)). Slice E alone does not unblock it. Its design: the production verb; ' +
            'the recheck observes E+1, and new checks refuse acknowledgement (23.5(d)).' + $deferred)),
        (New-VLiteS8Scenario 'S8-08-residual' 'S8-08' 'Acknowledgement residual' 'offline' -CoveredBy (New-VLiteS8Coverage 'S7' @('B02', 'B07')) `
            -Note 'The paused acknowledgement needs barriers, so it runs in S7 (23.5(d)).'),
        (New-VLiteS8Scenario 'S8-09' 'S8-09' 'Reader new-epoch reseed' 'not-passed' -Codes @('reader_enrollment_unproven',
            'pin_scope_unproven', 'reader_secret_source_unproven', 'create_primitive_unproven', 'projection_freshness_unproven') -Note (
            'Decision 32: readers on seeded tenants are absent in this delivery, so rd stays refused and uncreated, and there is ' +
            'no reader-bytes CLI or driver step; the boundary is CR-HA-R1. A binding alone would not help (pool report ' +
            'b641e9d6): a production reader also stops at these gates, the last the binary''s own. The bootstrap transfer ' +
            'runs the no-reader path. Decision 32(b): its closure''s only source is the authentic seeded-ABSENT proof, valid ' +
            'only while C1-C6 hold (WP-B3''s evidence, WP-B1''s approval record and WP-B4''s adapter); without it the closure ' +
            'fails closed and stays Pending, never success by omission.')),
        (New-VLiteS8Scenario 'S8-09-set-readers' 'S8-09' 'The product''s set_readers path, to its first gate' 'refusal' -Uses 'drv' `
            -Requires @($slice, 'K2b') -Transfer 'bootstrap' -Codes 'archive_target_unbound' -Note (
            'Driven only to its first gate (ruling B), after S8-03''s bootstrap transfer, which needs a published control ' +
            'state: tenant-deployment readers --request-file, then work --operation with its ID, since plain work selects ' +
            'only creates. The tenant is seeded, not created (23(c)), so no create bound an archive target, and ' +
            'archive_target::for_reader refuses archive_target_unbound before reader_inputs::dispatch and aca::preflight. ' +
            'The run requires Blocked with nothing claimed, reserved or dispatched. Re-derive this row if slice E ever ' +
            'binds an archive target to a seeded tenant. It claims no live K2 actuator qualification.')),
        (New-VLiteS8Scenario 'S8-10' 'S8-10' 'Unknown outcomes' 'offline' -CoveredBy (New-VLiteS8Coverage 'S7' -Gap (
            'S7''s matrix has no response-suppression scenario yet; dd009-s7-harness.md section 2 defers its Applied and ' +
            'Unresolved fault cases. A recorded gap (E4 ruling 3), on S7''s row backlog.')) -Note (
            'Suppressing a real response needs the S7 fault transport (23.5(d)), and a controller crash between T and the ' +
            'guard handoff is never injected (F6).')),
        (New-VLiteS8Scenario 'S8-11' 'S8-11' 'Cold restore and readiness' 'blocked' -Transfer 'second' -Note (
            'Decision 33(d): BLOCKED / NOT EXECUTED in this delivery. It measures each claim after a transfer, through the ' +
            'second, which the seeded bootstrap''s held custody blocks (33(b)). Slice E alone does not unblock it. Its ' +
            'design: restore and readiness intervals at each claim, with the capacity file''s budgets from an approved ' +
            'measurement manifest, never fixture numbers (decision 24(d)).' + $deferred)),
        (New-VLiteS8Scenario 'S8-11-disk-full' 'S8-11' 'Full volume during download or replay' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S7' @('F01', 'F02')) -Note (
            'The one-shot StorageFull injection stays out of deployed images (D-S8-1). An isolated live quota is OD-006 ' +
            '(campaign-od-006).')),
        (New-VLiteS8Scenario 'S8-12' 'S8-12' 'Disclosed loss' 'blocked' -Transfer 'second' -Note (
            'Decision 33(d): BLOCKED / NOT EXECUTED in this delivery. A nonempty acknowledged suffix needs a serving writer, ' +
            'so its transfer is the tenant''s second, which the seeded bootstrap''s held custody blocks (33(b)). Slice E ' +
            'alone does not unblock it. Its design: the loss report is transfer-report''s output; the transfer request ' +
            'acknowledges it, and T requires that exact acknowledgement (23.5(d)).' + $deferred)),
        (New-VLiteS8Scenario 'S8-13' 'S8-13' 'Admission budget' 'offline' -CoveredBy (New-VLiteS8Coverage 'S7' @('A01', 'A02')) -Note (
            'A stopped archive needs the fault seam (decision 20(b)).')),
        (New-VLiteS8Scenario 'S8-14' 'S8-14' 'Quarantine and lifecycle: no destructive collection' 'live' -Uses @('w0', 'drv') -Requires $slice `
            -Transfer 'bootstrap' -Capacity (New-VLiteS8ScenarioCapacity 1 9 96 0) -Note (
            'With w0 serving after the seeded install, its scheduled collection is refused for the disposable target, and no ' +
            'archive object disappears between the run''s inventories of its containers. R1/F3 restore cases stay offline ' +
            '(protocol S8-14).')),
        (New-VLiteS8Scenario 'S8-14-classification' 'S8-14' 'Dry-run classification of retention candidates' 'offline' `
            -CoveredBy (New-VLiteS8Coverage 'S6' @('T3', 'T4', 'T5', 'T8', 'T10') (
                'S6 has no production adapter or live path yet (dd009-s6-wiring.md); its unit evidence is not live proof.')) -Note (
            'Head and base, reader pins, unresolved claims, missing provenance, unreadable authority and age-only candidates ' +
            'classify with zero destructive effects.')),
        (New-VLiteS8Scenario 'S8-14-races' 'S8-14' 'Hold and reservation races' 'offline' -CoveredBy (New-VLiteS8Coverage 'S5' 'transfer-hold-races') `
            -Note 'Stale work stays refused (S5''s transfer and hold race tests).')
    )
}

function Test-VLiteS8ScenarioNames($Values, [string[]]$Allowed) {
    # A list of distinct names, each from its closed set.
    if ($Values -isnot [array]) { return $false }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($value in $Values) { if ($value -isnot [string] -or ([Array]::IndexOf([string[]]$Allowed, [string]$value) -lt 0) -or -not $seen.Add($value)) { return $false } }
    return $true
}

function Assert-VLiteS8Scenarios($Rows) {
    # The table's invariants and the coordinator's rulings, as listed in this file's header.
    if ($Rows -isnot [array] -or $Rows.Count -eq 0) { throw 'the scenario table must be a list of rows' }
    $ids = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $cases = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($row in $Rows) {
        if ($row -isnot [Collections.IDictionary]) { throw 'scenario rows must be maps' }
        $label = "scenario $($row.id)"
        $fields = [string[]]@($script:VLiteS8ScenarioFields)
        [Array]::Sort($fields, [StringComparer]::Ordinal)
        if (-not [string]::Equals((Get-VLiteS8SortedKeys $row), ($fields -join ','), [StringComparison]::Ordinal)) {
            throw "$label must have exactly the fields $($script:VLiteS8ScenarioFields -join ', ')"
        }
        if ($row.case -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8ScenarioCases, [string]$row.case) -lt 0)) { throw "$label names an unknown case" }
        if ($row.id -isnot [string] -or $row.id -cnotmatch '\A(?:S8-\d\d|campaign)[A-Z]?(?:-[a-z0-9]+)*\z' -or
            -not $row.id.StartsWith($row.case, [StringComparison]::Ordinal) -or -not $ids.Add($row.id)) {
            throw "$label needs a unique id that starts with its case"
        }
        foreach ($field in 'title', 'note') {
            if ($row[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($row[$field])) { throw "$label needs a $field" }
        }
        if ($row.disposition -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8ScenarioDispositions, [string]$row.disposition) -lt 0)) { throw "$label has an unknown disposition" }
        if (-not (Test-VLiteS8ScenarioNames $row.uses $script:VLiteS8ScenarioRoles)) { throw "$label uses an unknown or repeated app" }
        # Decision 32, before any prerequisite, so no requirement can admit the absent reader.
        if (([Array]::IndexOf([string[]]$row.uses, [string]'rd') -ge 0)) {
            throw "$label uses the reader app, which is absent by decision 32: readers on seeded tenants (boundary CR-HA-R1)"
        }
        # Decision 35(h), likewise: the seeded bootstrap is the tenant's only transfer, so no row starts w1.
        if (([Array]::IndexOf([string[]]$row.uses, [string]'w1') -ge 0)) {
            throw "$label uses the second writer w1, which is deferred by decision 35(h): the seeded bootstrap is the tenant's only transfer (boundary CR-HA-R3)"
        }
        if (-not (Test-VLiteS8ScenarioNames $row.requires $script:VLiteS8ScenarioPrerequisites)) { throw "$label requires an unknown or repeated prerequisite" }
        if ($row.transfer -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8ScenarioTransfers, [string]$row.transfer) -lt 0)) { throw "$label has an unknown transfer" }
        if ($row.faults -isnot [array]) { throw "$label faults must be a list" }
        foreach ($fault in $row.faults) {
            if ((-not [string]::Equals((Get-VLiteS8SortedKeys $fault), 'fault,target', [StringComparison]::Ordinal)) -or
                $fault.fault -isnot [string] -or ([Array]::IndexOf([string[]]@($script:VLiteS8PlatformFaults.Keys), [string]$fault.fault) -lt 0)) {
                throw "$label has an unknown platform fault"
            }
            if ($fault.target -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8FaultTargets, [string]$fault.target) -lt 0) -or ([Array]::IndexOf([string[]]$row.uses, [string]$fault.target) -lt 0)) {
                throw "$label faults an app it does not use, or the driver job (F6)"
            }
        }
        $codeNames = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        if ($row.codes -isnot [array] -or @($row.codes | Where-Object {
            $_ -isnot [string] -or $_ -cnotmatch '\A[a-z][a-z0-9_]*\z' -or -not $codeNames.Add($_)
        }).Count -ne 0) {
            throw "$label codes must be distinct product codes"
        }
        # The rulings, from the row's own fields. Decision 33(d) first: a second transfer is blocked,
        # whatever else the row says, and only a second transfer is.
        if ([string]::Equals($row.transfer, 'second', [StringComparison]::Ordinal) -and (-not [string]::Equals($row.disposition, 'blocked', [StringComparison]::Ordinal))) {
            throw "$label transfers the tenant a second time, which decision 33(d) blocks: the seeded bootstrap stays Pending with custody held (33(b))"
        }
        if ([string]::Equals($row.disposition, 'blocked', [StringComparison]::Ordinal) -and (-not [string]::Equals($row.transfer, 'second', [StringComparison]::Ordinal))) { throw "$label is blocked, but decision 33(d) blocks only the second-transfer rows" }
        if (([Array]::IndexOf([string[]]$row.uses, [string]'drv') -ge 0) -and ([Array]::IndexOf([string[]]$row.requires, [string]'S5 slice E') -lt 0)) { throw "$label uses the driver before S5 slice E (D3 rulings 3 and 4)" }
        if ((-not [string]::Equals($row.transfer, 'none', [StringComparison]::Ordinal)) -and (-not [string]::Equals($row.disposition, 'blocked', [StringComparison]::Ordinal)) -and ([Array]::IndexOf([string[]]$row.uses, [string]'drv') -lt 0)) { throw "$label transfers without the driver" }
        $live = ([Array]::IndexOf([string[]]@('live', 'refusal'), [string]$row.disposition) -ge 0)
        if ($live) {
            if ($row.uses.Count -eq 0 -or $null -ne $row.coveredBy) { throw "$label runs live on its apps and names no covering suite" }
        } elseif ($row.uses.Count -or $row.requires.Count) {
            # A transfer needs the driver and a fault needs its app, so neither gets this far.
            throw "$label has no live step, so it uses no app or prerequisite"
        }
        # Section 8 (the capacity rows ruling): a live or refusal row on w0 declares its four capacity terms, each a
        # non-negative integer; no other row declares any.
        if ($live -and ([Array]::IndexOf([string[]]$row.uses, [string]'w0') -ge 0)) {
            $capacity = $row.capacity
            if ($capacity -isnot [Collections.IDictionary] -or
                -not [string]::Equals((Get-VLiteS8SortedKeys $capacity), 'checkpoints,failedAppends,retainedSpools,snapshots', [StringComparison]::Ordinal) -or
                @($script:VLiteS8CapacityRowTerms | Where-Object { $capacity[$_] -isnot [int] -or $capacity[$_] -lt 0 }).Count) {
                throw "$label runs w0, so it declares its capacity terms: retainedSpools, snapshots, checkpoints and failedAppends, each a non-negative integer (section 8)"
            }
        } elseif ($null -ne $row.capacity) {
            throw "$label runs no live w0 step, so it declares no capacity terms (section 8)"
        }
        if ([string]::Equals($row.disposition, 'live', [StringComparison]::Ordinal)) { if ($row.codes.Count) { throw "$label is live, not a refusal" } }
        elseif ([string]::Equals($row.disposition, 'refusal', [StringComparison]::Ordinal)) {
            # E4 rulings 2 and 4: one exact code, derived from the product's order, never one the run records.
            if ($row.codes.Count -ne 1 -or $row.faults.Count) {
                throw "$label passes only on its exact code: one code and no fault"
            }
        }
        elseif ([string]::Equals($row.disposition, 'offline', [StringComparison]::Ordinal)) {
            $suite = $row.coveredBy
            if ((-not [string]::Equals((Get-VLiteS8SortedKeys $suite), 'gap,scenarios,suite', [StringComparison]::Ordinal)) -or
                $suite.suite -isnot [string] -or ([Array]::IndexOf([string[]]@($script:VLiteS8ScenarioSuites.Keys), [string]$suite.suite) -lt 0) -or $suite.gap -isnot [string] -or
                -not (Test-VLiteS8ScenarioNames $suite.scenarios $script:VLiteS8ScenarioSuites[$suite.suite]) -or
                ($suite.scenarios.Count -eq 0 -and [string]::IsNullOrWhiteSpace($suite.gap))) {
                throw "$label needs the suite and scenarios that cover it, or its gap"
            }
        }
        elseif ([string]::Equals($row.disposition, 'incomplete', [StringComparison]::Ordinal)) { if ($row.codes.Count -or $null -ne $row.coveredBy) { throw "$label is incomplete, with no code or covering suite" } }
        elseif ([string]::Equals($row.disposition, 'not-passed', [StringComparison]::Ordinal)) { if ($row.codes.Count -eq 0 -or $null -ne $row.coveredBy) { throw "$label needs the gate's codes" } }
        elseif ([string]::Equals($row.disposition, 'blocked', [StringComparison]::Ordinal)) { if ($row.codes.Count -or $null -ne $row.coveredBy) { throw "$label is blocked, with no code or covering suite" } }
        $null = $cases.Add($row.case)
    }
    $missing = @($script:VLiteS8ScenarioCases | Where-Object { -not $cases.Contains($_) })
    if ($missing.Count) { throw "the scenario table has no row for $($missing -join ', ')" }
}

function Get-VLiteS8FaultActions($Plan, $Fault) {
    # The exact ARM revision actions of one platform fault on a run-owned app, one per pipeline
    # item. The run reads the app's active revision first; it is a placeholder here.
    if ($Fault.target -isnot [string] -or ([Array]::IndexOf([string[]]$script:VLiteS8FaultTargets, [string]$Fault.target) -lt 0)) { throw 'a platform fault targets w0 or gw' }
    if ($Fault.fault -isnot [string] -or ([Array]::IndexOf([string[]]@($script:VLiteS8PlatformFaults.Keys), [string]$Fault.fault) -lt 0)) { throw "unknown platform fault '$($Fault.fault)'" }
    $id = (Get-VLiteS8RunIds $Plan.runId).apps[$Fault.target]
    $api = $script:VLiteS8ArmApi['Microsoft.App/containerApps']
    foreach ($action in $script:VLiteS8PlatformFaults[$Fault.fault]) {
        [ordered]@{ method = 'POST'; path = "$id/revisions/$script:VLiteS8RevisionPlaceholder/$action`?api-version=$api" }
    }
}

function Assert-VLiteS8FaultActionScope($Plan, $Actions) {
    # Decision 21: a fault reaches only w0 or gw of this run, by exact ID, through one of the three
    # revision actions; never the driver job, the reader, the deferred w1, an original or another group.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $api = [regex]::Escape($script:VLiteS8ArmApi['Microsoft.App/containerApps'])
    $apps = @(foreach ($role in $script:VLiteS8FaultTargets) { [regex]::Escape($ids.apps[$role]) })
    $pattern = "\A(?:$($apps -join '|'))/revisions/$([regex]::Escape($script:VLiteS8RevisionPlaceholder))/(?:restart|activate|deactivate)\?api-version=$api\z"
    foreach ($action in @($Actions)) {
        if ($action -isnot [Collections.IDictionary] -or (-not [string]::Equals($action.method, 'POST', [StringComparison]::Ordinal)) -or $action.path -isnot [string] -or $action.path -cnotmatch $pattern) {
            throw "a platform fault reaches beyond w0 and gw of this run: $($action.method) $($action.path)"
        }
    }
}

function Get-VLiteS8ScenarioTable($Plan, [scriptblock]$Rows = { Get-VLiteS8Scenarios }) {
    # The table -Mode Plan prints: each row, its faults' exact actions and its status here.
    $table = & $Rows
    Assert-VLiteS8Scenarios $table
    return ,@(foreach ($row in $table) {
        $entry = [ordered]@{}
        foreach ($field in $script:VLiteS8ScenarioFields) { $entry[$field] = $row[$field] }
        $entry.actions = @(foreach ($fault in $row.faults) { Get-VLiteS8FaultActions $Plan $fault })
        Assert-VLiteS8FaultActionScope $Plan $entry.actions
        if (([Array]::IndexOf([string[]]@('live', 'refusal'), [string]$row.disposition) -ge 0)) {
            $entry.status = 'refused'
            $entry.waitsFor = @('go') + @($row.requires)
        } else {
            $entry.status = $row.disposition
            $entry.waitsFor = @()
        }
        $entry
    })
}
