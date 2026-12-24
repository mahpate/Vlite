$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -match $Pattern) "Expected $Pattern, got '$message'"
}
# Slice E4 (decision 21): the scenario table -Mode Plan prints after the command list. Every
# protocol case has a row; the coordinator's rulings hold; each code is the product's, and each
# refusal's code is drift-guarded against the product's source order; faults reach only w0 and gw
# of this run; no row runs before the go. qualify-disposable-writer.test.ps1 tests the Plan wiring.
$faultActions = ${function:Get-VLiteS8FaultActions}
try {
    $repoRoot = (& git -C $PSScriptRoot rev-parse --show-toplevel).Trim()
    $runId = '123456abcdef'
    $plan = @{ runId = $runId }
    $group = '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/vlite-ha-test-20261126'
    $appId = @{}
    # The deferred w1 and the absent rd keep fabricated IDs: the scope check must refuse both.
    foreach ($role in 'w0', 'w1', 'rd', 'gw') { $appId[$role] = "$group/providers/Microsoft.App/containerApps/vha-s8-$runId-$role" }
    $jobId = "$group/providers/Microsoft.App/jobs/vha-s8-$runId-drv"
    # Decision 35(h): the pinned refusal of a row that uses the deferred second writer.
    $deferredWriter = ' uses the second writer w1, which is deferred by decision 35\(h\): the seeded bootstrap is the tenant''s only transfer \(boundary CR-HA-R3\)\z'
    $rows = Get-VLiteS8Scenarios
    Assert-VLiteS8Scenarios $rows
    foreach ($codepoint in 0x200B, 0xFEFF) {
        Assert (-not (Test-VLiteS8ScenarioNames @('live' + [char]$codepoint) @('live'))) 'Zero-width disposition alias admitted'
        Assert (-not (Test-VLiteS8BuildCcName ('CL' + [char]$codepoint))) 'Zero-width compiler variable alias admitted'
        $inputs = @{ schema = 's8-image-inputs' + [char]$codepoint; version = 1; createdAt = $null
            runId = $null; candidateSha = $null; harnessSha = $null; infrastructure = $null }
        $validation = Test-VLiteS8ImageInputs $inputs @{}
        Assert ([string]::Equals($validation.Reasons[0], 'unknown s8-image-inputs schema/version (version 1 required)', [StringComparison]::Ordinal)) 'Zero-width image schema was not refused at schema admission'
    }
    $row = @{}
    foreach ($entry in $rows) { $row[$entry.id] = $entry }
    # The whole table, pinned: a change to any row is deliberate. Titles and notes are free text
    # and stay unpinned.
    $projection = @(foreach ($entry in $rows) {
        $faults = @($entry.faults | ForEach-Object { "$($_.fault)@$($_.target)" }) -join '+'
        $covered = if ($null -ne $entry.coveredBy) { "$($entry.coveredBy.suite):$(@($entry.coveredBy.scenarios) -join '+')" } else { '' }
        "$($entry.id) $($entry.disposition) uses=$(@($entry.uses) -join '+') requires=$(@($entry.requires) -join '+') transfer=$($entry.transfer) faults=$faults codes=$(@($entry.codes) -join '+') covered=$covered"
    })
    $offline = 'uses= requires= transfer=none faults= codes='
    Assert (($projection -join "`n") -ceq (@(
        'campaign-driver live uses=drv requires=S5 slice E transfer=none faults= codes= covered=',
        'campaign-create-primitive not-passed uses= requires= transfer=none faults= codes=create_primitive_unproven covered=',
        'campaign-od-006 not-passed uses= requires= transfer=none faults= codes=qualification_missing+quota_unproven+budget_unapproved covered=',
        'S8-01 live uses=w0+gw+drv requires=S5 slice E transfer=bootstrap faults=revision-restart@w0+replica-deletion@w0+emptydir-loss@w0+scale-zero-one@w0 codes= covered=',
        'S8-02 live uses=w0+gw requires= transfer=none faults= codes= covered=',
        "S8-02-isolation incomplete $offline covered=",
        'S8-03 live uses=w0+drv requires=S5 slice E transfer=bootstrap faults= codes= covered=',
        'S8-03-authority-missing refusal uses=w0 requires= transfer=none faults= codes=writer_authority_missing covered=',
        'S8-03-seed-claimed refusal uses=w0+drv requires=S5 slice E transfer=none faults= codes=writer_authority_claimed covered=',
        'S8-03-fresh-install offline uses= requires= transfer=none faults= codes=writer_image_base_missing covered=S2:disposable-fresh-install',
        "S8-03-interruptions offline $offline covered=S5:decision-23-crash-table",
        'S8-04 live uses=w0+drv requires=S5 slice E transfer=bootstrap faults= codes= covered=',
        "S8-04-faults offline $offline covered=S7:B04+B05+A01",
        'S8-05 blocked uses= requires= transfer=second faults= codes= covered=',
        "S8-05-interruptions offline $offline covered=S7:B11+C01",
        'S8-06A blocked uses= requires= transfer=second faults= codes= covered=',
        "S8-06B offline $offline covered=S7:B01+B03",
        "S8-07 offline $offline covered=S7:B06+B08+B09+B10",
        'S8-08 blocked uses= requires= transfer=second faults= codes= covered=',
        "S8-08-residual offline $offline covered=S7:B02+B07",
        'S8-09 not-passed uses= requires= transfer=none faults= codes=reader_enrollment_unproven+pin_scope_unproven+reader_secret_source_unproven+create_primitive_unproven+projection_freshness_unproven covered=',
        'S8-09-set-readers refusal uses=drv requires=S5 slice E+K2b transfer=bootstrap faults= codes=archive_target_unbound covered=',
        "S8-10 offline $offline covered=S7:",
        'S8-11 blocked uses= requires= transfer=second faults= codes= covered=',
        "S8-11-disk-full offline $offline covered=S7:F01+F02",
        'S8-12 blocked uses= requires= transfer=second faults= codes= covered=',
        "S8-13 offline $offline covered=S7:A01+A02",
        'S8-14 live uses=w0+drv requires=S5 slice E transfer=bootstrap faults= codes= covered=',
        "S8-14-classification offline $offline covered=S6:T3+T4+T5+T8+T10",
        "S8-14-races offline $offline covered=S5:transfer-hold-races"
    ) -join "`n")) "The scenario table changed:`n$($projection -join "`n")"
    # Drift guards: the cases are the protocol matrix's; each suite's scenarios are its own
    # document's; dd009-s8-readiness.md section 6 mirrors each row's disposition, transfer, apps,
    # what it waits for beyond the go, and its codes (each in backticks in the last cell).
    $design = Join-Path $repoRoot 'docs/projects/feature-aca-ha/design-tenant-provisioning'
    $protocol = @([IO.File]::ReadAllLines((Join-Path $design 'dd009-s8-protocol.md')) | ForEach-Object { if ($_ -cmatch '^\| (S8-\d\d) ') { $Matches[1] } })
    Assert (($protocol -join ',') -ceq (@($script:VLiteS8ScenarioCases | Where-Object { $_ -cne 'campaign' }) -join ',')) "The scenario cases are not the protocol matrix's: $($protocol -join ',')"
    $s7 = @([IO.File]::ReadAllLines((Join-Path $design 'dd009-s7-harness.md')) | ForEach-Object { if ($_ -cmatch '^\| ([A-Z]\d\d) [A-Za-z]') { $Matches[1] } })
    Assert (($s7 -join ',') -ceq ($script:VLiteS8ScenarioSuites.S7 -join ',')) "The S7 scenarios are not S7's matrix: $($s7 -join ',')"
    $s6 = @([IO.File]::ReadAllLines((Join-Path $design 'dd009-s6-quarantine.md')) | ForEach-Object { if ($_ -cmatch '^\| (T\d+) \| `dd009_s6_') { $Matches[1] } })
    Assert (($s6 -join ',') -ceq ($script:VLiteS8ScenarioSuites.S6 -join ',')) "The S6 scenarios are not S6's failing-first tests: $($s6 -join ',')"
    $inSection = $false
    $mirror = @(foreach ($line in [IO.File]::ReadAllLines((Join-Path $design 'dd009-s8-readiness.md'))) {
        if ($line -cmatch '^## ') { $inSection = $line -ceq '## 6. The scenario table (slice E4)'; continue }
        if ($inSection -and $line -cmatch '^\| (?:S8-\d\d|campaign)') {
            $cells = @($line.Split('|') | ForEach-Object { $_.Trim() })
            $kind = @($cells[2] -csplit ', ')
            $transfer = if ($kind.Count -gt 1 -and $kind[1] -cmatch '\A(bootstrap|second) transfer\z') { $Matches[1] } else { 'none' }
            $codes = @([regex]::Matches($cells[5], '`([a-z][a-z0-9_]*)`') | ForEach-Object { $_.Groups[1].Value }) -join '+'
            "$($cells[1]) $($kind[0]) transfer=$transfer uses=$($cells[3]) requires=$($cells[4]) codes=$codes"
        }
    })
    $expected = @(foreach ($entry in $rows) {
        "$($entry.id) $($entry.disposition) transfer=$($entry.transfer) uses=$(@($entry.uses) -join ', ') requires=$(@($entry.requires) -join ', ') codes=$(@($entry.codes) -join '+')"
    })
    Assert (($mirror -join "`n") -ceq ($expected -join "`n")) "dd009-s8-readiness.md section 6 no longer mirrors the table:`n$($mirror -join "`n")"
    # Slice F2: section 1 mirrors the plan. Each planned resource's exact ID under ROOT/providers/
    # (R for the run ID), whether it is tagged and its cleanup rank, in creation order; and each
    # identity's grants, then the run actor's (decision 36 item 6): AcrPull on the registry, then
    # the containers per Blob role. Every row of the grants table is read, so a row for an identity
    # the plan no longer has fails too (F2f), and every planned grant's assignee has a row.
    $subsection = ''
    $resourceRows = [Collections.Generic.List[string]]::new()
    $grantRows = [Collections.Generic.List[string]]::new()
    $containerNames = { param($Cell) @([regex]::Matches($Cell, '`([a-z0-9-]+)`') | ForEach-Object { $_.Groups[1].Value }) -join '+' }
    foreach ($line in [IO.File]::ReadAllLines((Join-Path $design 'dd009-s8-readiness.md'))) {
        if ($line -cmatch '^#{2,3} ') { $subsection = $line; continue }
        if ($line -cnotmatch '^\| [^-]') { continue }
        $cells = @($line.Split('|') | ForEach-Object { $_.Trim() })
        if ($subsection -ceq '### The planned temporaries' -and $cells[2] -cmatch '\A`([^`]+)`\z') {
            $resourceRows.Add("$($Matches[1]) tagged=$($cells[3]) rank=$($cells[4])")
        } elseif ($subsection -ceq '### Grants' -and $cells[1] -cne 'Assignee') {
            $grantRows.Add("$($cells[1]) acr=$($cells[2]) contributor=$(& $containerNames $cells[3]) reader=$(& $containerNames $cells[4])")
        }
    }
    $providers = "$group/providers/"
    $expectedResources = @(foreach ($entry in (Get-VLiteS8PlanResources $runId)) {
        $tagged = if ($entry.type -ceq 'Microsoft.Storage/storageAccounts/blobServices/containers') { 'no' } else { 'yes' }
        "$($entry.id.Substring($providers.Length).Replace($runId, 'R')) tagged=$tagged rank=$(Get-VLiteS8CleanupRank $entry.id)"
    })
    Assert (($resourceRows -join "`n") -ceq ($expectedResources -join "`n")) "dd009-s8-readiness.md section 1 no longer mirrors the planned resources:`n$($resourceRows -join "`n")"
    $planGrants = Get-VLiteS8PlanGrants $runId @{ objectId = (New-VLiteS8Guid 'fixture-run-actor'); principalType = 'User' }
    $assigneeRoles = @($script:VLiteS8IdentityRoles) + @('run')
    Assert (@($planGrants | Where-Object { $_.assigneeRole -cnotin $assigneeRoles }).Count -eq 0) 'A planned grant''s assignee has no row in the grants table'
    $expectedGrants = @(foreach ($assigneeRole in $assigneeRoles) {
        $mine = @($planGrants | Where-Object { $_.assigneeRole -ceq $assigneeRole })
        $acr = if (@($mine | Where-Object { $_.roleName -ceq 'AcrPull' }).Count) { 'yes' } else { '' }
        $scoped = foreach ($roleName in 'Storage Blob Data Contributor', 'Storage Blob Data Reader') {
            @(foreach ($container in $script:VLiteS8Containers) {
                if (@($mine | Where-Object { $_.roleName -ceq $roleName -and $_.scope.EndsWith("/containers/$container", [StringComparison]::Ordinal) }).Count) { $container }
            }) -join '+'
        }
        $label = if ($assigneeRole -ceq 'run') { 'run actor' } else { $assigneeRole }
        "$label acr=$acr contributor=$($scoped[0]) reader=$($scoped[1])"
    })
    Assert (($grantRows -join "`n") -ceq ($expectedGrants -join "`n")) "dd009-s8-readiness.md section 1 no longer mirrors the grants:`n$($grantRows -join "`n")"
    # Decision 23(c) and 23.5(d): S8-03 is a seeded install with a bootstrap transfer; its
    # interruption points are the crash table's; a true fresh install stays a refusal, covered
    # offline because the plan has one tenant. The two live refusals on the seeded path.
    $seeded = $row['S8-03']
    Assert ($seeded.disposition -ceq 'live' -and $seeded.transfer -ceq 'bootstrap' -and (@($seeded.uses) -join ',') -ceq 'w0,drv') 'S8-03 is not the seeded install'
    Assert ($row['S8-03-fresh-install'].disposition -ceq 'offline' -and (@($row['S8-03-fresh-install'].codes) -join ',') -ceq 'writer_image_base_missing' -and
        $row['S8-03-fresh-install'].coveredBy.suite -ceq 'S2') 'The fresh install is not the writer_image_base_missing refusal'
    Assert ($row['S8-03-interruptions'].coveredBy.suite -ceq 'S5' -and (@($row['S8-03-interruptions'].coveredBy.scenarios) -join ',') -ceq 'decision-23-crash-table') 'S8-03''s interruption points are not the crash table''s'
    Assert ($row['S8-03-authority-missing'].disposition -ceq 'refusal' -and (@($row['S8-03-authority-missing'].codes) -join ',') -ceq 'writer_authority_missing' -and
        @($row['S8-03-authority-missing'].requires).Count -eq 0 -and (@($row['S8-03-authority-missing'].uses) -join ',') -ceq 'w0') 'w0''s start before any record is not a refusal that needs no driver'
    Assert ((@($row['S8-03-seed-claimed'].codes) -join ',') -ceq 'writer_authority_claimed') 'w0''s start after seed-publish is not writer_authority_claimed'
    # Ruling A and E4 ruling 2: S8-03's refusals, in the order the run observes them, are w0's
    # writer_authority_missing before seed-publish, then writer_authority_claimed until T. The fresh
    # install is recorded as not live-qualified (E4 ruling 1).
    $s803 = @($rows | Where-Object { $_.case -ceq 'S8-03' -and $_.disposition -ceq 'refusal' } | ForEach-Object { "$($_.id)=$(@($_.codes) -join '+')@$(@($_.uses) -join '+')" })
    Assert (($s803 -join ',') -ceq 'S8-03-authority-missing=writer_authority_missing@w0,S8-03-seed-claimed=writer_authority_claimed@w0+drv') "S8-03's refusals are not w0's writer_authority_missing, then writer_authority_claimed: $($s803 -join ',')"
    Assert ($row['S8-03-fresh-install'].coveredBy.gap -cmatch '\ANot live-qualified \(E4 ruling 1\)') 'The fresh install is not recorded as not live-qualified'
    # Section 8 (the coordinator's capacity rows ruling, 2026-12-05): one w0 volume holds one attempt at most, from the
    # bootstrap claim to the first S8-01 fault, charged over the active window at the shortest intervals the run admits.
    # The counts are re-derived here from the constants: snapshots are the baseline plus one per snapshot interval,
    # checkpoints one per archive interval, S is 1 (decision 31(c) reclaims each superseded spool) and no append fails.
    # The two S8-03 refusals refuse before any attempt and charge nothing, and every other row declares none.
    Assert ($script:VLiteS8CapacityActiveSeconds -eq 28800 -and $script:VLiteS8CapacitySnapshotSeconds -eq 3600 -and
        $script:VLiteS8CapacityCheckpointSeconds -eq 300) 'The capacity window or intervals changed: recompute the rows (readiness section 8) for the coordinator''s ruling'
    $attempt = [ordered]@{ retainedSpools = 1
        snapshots = 1 + [int][Math]::Ceiling($script:VLiteS8CapacityActiveSeconds / $script:VLiteS8CapacitySnapshotSeconds)
        checkpoints = [int][Math]::Ceiling($script:VLiteS8CapacityActiveSeconds / $script:VLiteS8CapacityCheckpointSeconds); failedAppends = 0 }
    Assert ("$($attempt.retainedSpools),$($attempt.snapshots),$($attempt.checkpoints),$($attempt.failedAppends)" -ceq '1,9,96,0') 'The derived attempt is not the ruling''s 1, 9, 96 and 0'
    $none = New-VLiteS8ScenarioCapacity 0 0 0 0
    $declared = @($rows | Where-Object { $null -ne $_.capacity } | ForEach-Object { "$($_.id)=$(ConvertTo-VLiteS8Canonical $_.capacity)" })
    $expected = @(foreach ($id in 'S8-01', 'S8-02', 'S8-03', 'S8-03-authority-missing', 'S8-03-seed-claimed', 'S8-04', 'S8-14') {
        $terms = if ($id.StartsWith('S8-03-', [StringComparison]::Ordinal)) { $none } else { $attempt }
        "$id=$(ConvertTo-VLiteS8Canonical $terms)" })
    Assert (($declared -join "`n") -ceq ($expected -join "`n")) "The rows' capacity terms are not the ruling's:`n$($declared -join "`n")"
    Assert ((@($rows | Where-Object { $null -ne $_.capacity } | ForEach-Object { (@($_.capacity.Keys) -join ',') } | Sort-Object -Unique) -join ';') -ceq
        ($script:VLiteS8CapacityRowTerms -join ',')) 'A row''s capacity terms are not Measure-VLiteS8CapacityBudget''s names, in order'
    # The attempt's work journal, as s8-capacity.ps1 charges it: N = 5*9 + 2*96 = 237 lines and 14 rotations.
    Assert ([string](Get-VLiteS8JournalBytes '9' '96' '0') -ceq '250413056') 'The attempt''s journal charge J is not 237 lines and 14 summaries (250413056 bytes)'
    # Drift guards on the product's source order, which the refusal rows are derived from.
    function Get-RustFunction([string]$Path, [string]$Signature) {
        # The trimmed lines of the one function whose first line starts with $Signature, through the
        # closing brace at its indentation.
        $lines = [IO.File]::ReadAllLines((Join-Path $repoRoot $Path))
        $starts = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ($lines[$i].StartsWith($Signature, [StringComparison]::Ordinal)) { $i } })
        if ($starts.Count -ne 1) { throw "$Path has $($starts.Count) functions starting '$Signature'" }
        $close = $Signature.Substring(0, $Signature.Length - $Signature.TrimStart().Length) + '}'
        for ($j = $starts[0] + 1; $j -lt $lines.Count; $j++) {
            if ($lines[$j] -ceq $close) { return ,@($lines[$starts[0]..$j] | ForEach-Object { $_.Trim() }) }
        }
        throw "$Path '$Signature' does not close"
    }
    function Get-SourceLines([string[]]$Body, [string[]]$Anchors) {
        # Each anchor's line in the body, or -1 unless exactly one line holds it.
        $at = @(foreach ($anchor in $Anchors) {
            $hits = @(for ($i = 0; $i -lt $Body.Count; $i++) { if ($Body[$i].Contains($anchor)) { $i } })
            if ($hits.Count -eq 1) { $hits[0] } else { -1 }
        })
        return ,$at
    }
    function Test-SourceOrder([string[]]$Body, [string[]]$Anchors) {
        $at = Get-SourceLines $Body $Anchors
        for ($i = 0; $i -lt $at.Count; $i++) { if ($at[$i] -lt 0 -or ($i -gt 0 -and $at[$i] -le $at[$i - 1])) { return $false } }
        return $true
    }
    function Get-SourceCodes([string[]]$Body) {
        # The snake_case string literals in a body: the codes it raises.
        return ,@($Body | ForEach-Object { [regex]::Matches($_, '"([a-z][a-z0-9]*(?:_[a-z0-9]+)+)"') } | ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique)
    }
    function Get-FirstFallible([string[]]$Body) {
        # The body's first statement that can return early with ?, comments aside.
        return @($Body | Select-Object -Skip 1 | Where-Object { -not $_.StartsWith('//') -and $_.Contains('?') })[0]
    }
    function Get-SourceExits([string[]]$Body, [int]$From, [int]$To) {
        # E4c: the lines from $From up to, not including, $To that can leave the function early (a
        # return, or the ? operator), comments aside. A guard that pins them fails on any new gate.
        return ,@(for ($i = [Math]::Max($From, 0); $i -lt $To; $i++) {
            if (-not $Body[$i].StartsWith('//') -and ($Body[$i] -cmatch '\breturn\b' -or $Body[$i].Contains('?'))) { $Body[$i] }
        })
    }
    # Ruling A: prepare_image reads the authority (a missing record is writer_authority_missing),
    # then checks the profile, the claim and the base. The gates before the read are w0's own
    # configuration: the policy, budget, memory-binding and authority-binding gates, which body admission checks; since
    # keyed HA archive convergence (70557662), the encrypted-database gate, which S8-03's plaintext w0
    # never reaches (derived below); and, since C2d part 1 (decision 24(d)), the capacity flag and
    # file, its platform check and its ledger open. Readiness section 8's generator writes that file
    # from phase 2's probe of this binary on the writers' volume spec, so on a fresh EmptyDir the
    # platform matches and the ledger initializes:
    # w0's first refusal is still the read's once that wiring lands, and no live row runs before it.
    $plain = Get-RustFunction 'src/server/writer_authority/disposable.rs' '    pub fn prepare_image('
    Assert (($plain[1..($plain.Count - 2)] -join ' ') -ceq 'self.prepare_image_with(root, None)') 'The plaintext writer now passes a managed context: re-derive S8-03''s refusals'
    $prepare = Get-RustFunction 'src/server/writer_authority/disposable.rs' '    fn prepare_image_with('
    $restore = Get-RustFunction 'src/server/writer_authority/disposable.rs' '    fn restore_attempt('
    $pendingCheck = 'writer.check(&self.store, &observed, &self.target)?;'
    $handoff = 'let (mut image, report) = self.restore_attempt(root, volume, observed)?;'
    $checkAt = (Get-SourceLines $prepare @($pendingCheck))[0]
    Assert ($checkAt -gt 0 -and $prepare[$checkAt - 1] -ceq 'if let Some(writer) = &pending {' -and $prepare[$checkAt + 1] -ceq '}') 'The managed writer check is no longer conditional on pending startup'
    Assert (Test-SourceOrder $prepare @('let observed = self.store.read()', 'error => describe(error),', $handoff,
        'self.image = Some(image);')) 'prepare_image no longer passes the authority read to restore_attempt: re-derive S8-03''s refusals'
    Assert (Test-SourceOrder $restore @('let record = &observed.record;', 'check_profile(record, Some(WriterProfile::DisposableV1))?;',
        'if record.writer_id.is_some() {', '"writer_authority_claimed:', 'let Some(base) = record.base.clone() else {',
        'return Err(image::base_missing());')) 'restore_attempt no longer checks the observed profile, claim and base in order: re-derive S8-03''s refusals'
    # E4c: and it has no other gate up to the base check, so w0's first refusal is the read's.
    $prepareExits = Get-SourceExits $prepare 1 ((Get-SourceLines $prepare @($handoff))[0] + 1)
    $prepareExits += Get-SourceExits $restore 1 ((Get-SourceLines $restore @('return Err(image::base_missing());'))[0] + 1)
    Assert (($prepareExits -join "`n") -ceq (@('return Err(base_refusal(', 'None => return Err(NEEDS_POLICY.into()),',
        'Some(policy) if policy.disposable_writer.is_none() => return Err(NEEDS_BUDGET.into()),', 'return Err(memory_bindings_unsupported());',
        'return Err(base_refusal(', 'return Err(base_refusal(', 'None => return Err(NEEDS_CAPACITY.into()),', 'Some(path) => CapacityFile::load(path)?,',
        'let root = image::validate_root(root)?;', '})?;', '})?;', '})?;', $pendingCheck, $handoff, 'check_profile(record, Some(WriterProfile::DisposableV1))?;', 'return Err(',
        'return Err(image::base_missing());') -join "`n")) "prepare_image's gates up to the base check changed: re-derive S8-03's refusals:`n$($prepareExits -join "`n")"
    # The plain disposable path rejects an authority binding and a database key before loading
    # capacity. The exact w0 command checked below supplies neither.
    $gateAt = Get-SourceLines $prepare @('if self.memory_bindings {', 'let capacity = match &self.capacity_file {')
    $gate = @(if ($gateAt[0] -ge 0 -and $gateAt[1] -gt $gateAt[0]) { $prepare[$gateAt[0]..($gateAt[1] - 1)] | Where-Object { -not $_.StartsWith('//') } })
    Assert (($gate -join "`n") -ceq (@('if self.memory_bindings {', 'return Err(memory_bindings_unsupported());', '}',
        'if self.binding.is_some() {', 'return Err(base_refusal(', '"writer_authority_binding_mismatch",',
        '"a disposable writer does not support --authority-binding",', '));', '}',
        'if self.encryption_key.is_some() != pending.is_some() {', 'return Err(base_refusal(', '"writer_authority_base_unverified",',
        '"an encrypted disposable writer requires managed pending startup with --archive-before-ack",', '));', '}') -join "`n")) "prepare_image's authority-binding or database-key gate changed: re-derive S8-03's refusals:`n$($gate -join "`n")"
    $readAt = (Get-SourceLines $prepare @('let observed = self.store.read()'))[0]
    Assert ($readAt -gt 0 -and ((Get-SourceCodes ($prepare[0..($readAt - 1)])) -join ',') -ceq 'writer_authority_base_unverified,writer_authority_binding_mismatch,writer_authority_conflict') "prepare_image's codes before the authority read changed: re-derive S8-03's refusals"
    Assert ((Get-RustFunction 'src/server/writer_authority.rs' 'fn base_refusal(') -ccontains 'format!("{}: {}", error.code, error.message)') 'A base refusal no longer starts with its code'
    # S8-03's w0 is plaintext, so that gate never fires there and its first refusal is still the
    # read's. Its key is the binary's: startup hands prepare_image config's key alone, the only
    # assignment of the authority's key, and config holds one only from --encryption-key-file,
    # VLITE_ENCRYPTION_KEY or VLITE_ENCRYPTION_KEY_HEX (the production image sets neither variable).
    Assert (Test-SourceOrder (Get-RustFunction 'src/bin/vlite-server.rs' 'async fn run() -> Result<i32, Box<dyn Error>> {') @('startup.set_encryption_key(config.encryption_key.clone());',
        'Some(root) if opening.archive_before_ack => Some(', 'startup.prepare_pending_image(',
        'Some(root) => Some(startup.prepare_image(root)?),')) 'Writer startup no longer hands prepare_image only the configured database key: re-derive S8-03''s plaintext w0'
    Assert (((Get-RustFunction 'src/server/writer_authority.rs' '    pub fn set_encryption_key(') -join ' ') -ceq
        'pub fn set_encryption_key(&mut self, key: Option<crate::EncryptionKey>) { self.encryption_key = key; }') 'set_encryption_key no longer only records the configured key'
    $keyWrites = @(@(Get-Item -LiteralPath (Join-Path $repoRoot 'src/server/writer_authority.rs')) + @(Get-ChildItem -LiteralPath (Join-Path $repoRoot 'src/server/writer_authority') -Recurse -File -Filter '*.rs') |
        Select-String -SimpleMatch -CaseSensitive 'self.encryption_key =')
    Assert ($keyWrites.Count -eq 1) "The writer authority's key has $($keyWrites.Count) assignments, not set_encryption_key's alone: re-derive S8-03's plaintext w0"
    $serverConfig = Get-RustFunction 'src/bin/vlite-server.rs' 'fn config() -> Result<Config, Box<dyn Error>> {'
    Assert (Test-SourceOrder $serverConfig @('let mut authority_binding: Option<String> = None;', '"--authority-binding" if authority_binding.is_none() => {',
        'authority_binding = Some(value);', 'if writer_profile == WriterProfile::DisposableV1 && authority_binding.is_some() {',
        '"invalid_arguments: --authority-binding is not supported with --writer-profile disposable-v1"', 'let config = Config {', 'authority_binding,')) 'Disposable startup no longer rejects a configured authority binding: re-derive S8-03''s refusals'
    Assert (Test-SourceOrder $serverConfig @('Some("--encryption-key-file") if encryption_key_file.is_none() => {', 'let env_key = std::env::var_os("VLITE_ENCRYPTION_KEY");',
        'let env_hex = std::env::var_os("VLITE_ENCRYPTION_KEY_HEX");', 'let encryption_key = if let Some(path) = encryption_key_file {', '} else if let Some(hex) = env_hex {',
        '} else if let Some(passphrase) = env_key {', 'let config = Config {', 'encryption_key,')) 'The server''s database key no longer comes only from --encryption-key-file, VLITE_ENCRYPTION_KEY or VLITE_ENCRYPTION_KEY_HEX: re-derive S8-03''s plaintext w0'
    $passphraseAt = (Get-SourceLines $serverConfig @('} else if let Some(passphrase) = env_key {'))[0]
    Assert ($passphraseAt -ge 0 -and (@($serverConfig[($passphraseAt + 4)..($passphraseAt + 6)]) -join ' ') -ceq '} else { None };') 'The server no longer has no database key without one of its three sources: re-derive S8-03''s plaintext w0'
    Assert (-not [IO.File]::ReadAllText((Join-Path $repoRoot 'Dockerfile')).Contains('VLITE_ENCRYPTION_KEY')) 'The production image now names an encryption key variable: re-derive S8-03''s plaintext w0'
    # Admission keeps all three off w0. Its args are exactly templates.ps1's disposable-v1 writer
    # command line, compared ordinally, whose flags hold no key file.
    $admission = 'deploy/azure-container-apps/ha/qualify-disposable-writer.ps1'
    Assert ((Get-RustFunction $admission 'function Assert-VLiteS8Body(') -ccontains 'Assert-VLiteS8BodyShape $Role $Body $Context $label') 'Body admission no longer ends with the shape gate, which holds w0''s exact args'
    $shape = Get-RustFunction $admission 'function Assert-VLiteS8BodyShape('
    $argsAt = Get-SourceLines $shape @('if (-not $job) {', '$expectedArgs = @(''--writer-profile'', ', 'ConvertTo-VLiteS8Canonical $expectedArgs')
    Assert ((Test-SourceOrder $shape @('if (-not $job) {', '$expectedArgs = @(''--writer-profile'', ', 'ConvertTo-VLiteS8Canonical $expectedArgs')) -and
        $shape[$argsAt[1] - 1] -ceq 'if ([string]::Equals($Role, ''w0'', [StringComparison]::Ordinal)) {' -and
        $shape[$argsAt[2]] -ceq 'if (-not [string]::Equals((ConvertTo-VLiteS8Canonical @($container.args)), (ConvertTo-VLiteS8Canonical $expectedArgs), [StringComparison]::Ordinal)) {') 'The shape gate no longer compares w0''s args ordinally with its exact list: re-derive S8-03''s plaintext w0'
    $w0Flags = @($shape[$argsAt[1]..($argsAt[2] - 1)] | ForEach-Object { [regex]::Matches($_, "'(--[a-z][a-z0-9-]*)'") } | ForEach-Object { $_.Groups[1].Value })
    Assert (($w0Flags -join ',') -ceq '--writer-profile,--writer-image-root,--writer-image-capacity-file,--serve-mode,--bind,--allow-remote,--gateway-trust-file,--token-file,--durability,--authority-target-file,--archive-policy-file') "w0's exact args are no longer templates.ps1's keyless flags: re-derive S8-03's plaintext w0: $($w0Flags -join ',')"
    # And its env refuses either key variable, from a secret or as a value, after the four
    # projection witnesses with this run's values: a body's env refusals come first, and this w0
    # without a key passes them all.
    $keylessIds = Get-VLiteS8RunIds $runId
    $keylessContext = @{ ids = $keylessIds; imageReference = "vhas8$runId.azurecr.io/vlite-s8@sha256:$('ab' * 32)"; maxReplicas = 2; admitted = @{}; deploymentId = 'deployment-1' }
    $witnesses = @(@{ name = 'VLITE_HA_PROJECTION_DEPLOYMENT_ID'; value = 'deployment-1' }, @{ name = 'VLITE_HA_PROJECTION_APP_NAME'; value = "vha-s8-$runId-w0" },
        @{ name = 'VLITE_HA_PROJECTION_ROLE'; value = 'writer' }, @{ name = 'VLITE_HA_PROJECTION_GENERATION'; value = '1' })
    function New-KeylessW0([object[]]$Entries) {
        return @{ name = "vha-s8-$runId-w0"; location = $script:VLiteS8Location
            identity = @{ type = 'UserAssigned'; userAssignedIdentities = @{ $keylessIds.identities.w0 = @{} } }
            properties = @{ managedEnvironmentId = $script:VLiteS8EnvironmentId; configuration = @{ secrets = @() }
                template = @{ scale = @{ maxReplicas = 1 }; containers = @(@{ name = 'vlite'; image = $keylessContext.imageReference
                    command = @($script:VLiteS8ServerCommand); env = $Entries }) } } }
    }
    $envRefusals = @('bodies.w0 must not read a secret from env (secrets are files under /run/vlite)',
        'bodies.w0 env may set only the four VLITE_HA_PROJECTION_* variables templates.ps1 generates for this role: no other variable is admitted, so no credential reaches a body, the plan or evidence (pre-go review F2)')
    $keyless = ''
    try { Assert-VLiteS8Body 'w0' (New-KeylessW0 $witnesses) $keylessContext } catch { $keyless = $_.Exception.Message }
    Assert ($keyless.StartsWith('bodies.w0 ', [StringComparison]::Ordinal) -and $keyless -cnotmatch '\benv\b') "The keyless w0 did not pass env admission to a later refusal: '$keyless'"
    foreach ($keyVariable in 'VLITE_ENCRYPTION_KEY', 'VLITE_ENCRYPTION_KEY_HEX') {
        foreach ($keySource in @(@{ secretRef = 'encryption-key-g1' }, @{ value = 'x' })) {
            $keyMessage = ''
            try { Assert-VLiteS8Body 'w0' (New-KeylessW0 ($witnesses + @(@{ name = $keyVariable } + $keySource))) $keylessContext } catch { $keyMessage = $_.Exception.Message }
            $keyRefusal = $envRefusals[[int]$keySource.Contains('value')]
            Assert ([string]::Equals($keyMessage, $keyRefusal, [StringComparison]::Ordinal)) "w0's env with $keyVariable from $(@($keySource.Keys)[0]) was not refused as '$keyRefusal': '$keyMessage'"
        }
    }
    # C2d part 1: the three closures ending in })?; are, in order, the platform check, the capacity
    # ledger open and the authority read, so both capacity gates come before the read.
    Assert (Test-SourceOrder $prepare @('None => return Err(NEEDS_CAPACITY.into()),', 'Some(path) => CapacityFile::load(path)?,',
        'let root = image::validate_root(root)?;', 'capacity.check_platform(&root)', 'let volume = Volume::open(&root, &capacity)',
        'let observed = self.store.read()')) 'prepare_image no longer checks the capacity file, its platform and its ledger before the authority read: re-derive S8-03''s refusals'
    Assert (Test-SourceOrder (Get-RustFunction 'src/server/authority.rs' 'impl From<AuthorityError> for ApiError {') @('AuthorityError::Missing => (',
        '"writer_authority_missing",', 'AuthorityError::Exists => (')) 'A missing authority record is no longer writer_authority_missing'
    Assert (Test-SourceOrder (Get-RustFunction 'src/server/writer_authority.rs' 'fn describe(') @('let error = ApiError::from(error);',
        'format!("{}: {}", error.code, error.message)')) 'A refused authority read no longer starts with its code'
    Assert (((Get-SourceCodes (Get-RustFunction 'src/server/writer_authority/image.rs' 'pub(in crate::server) fn base_missing(')) -join ',') -ceq 'writer_image_base_missing') 'A missing base is no longer writer_image_base_missing'
    # Ruling B: set_readers' first gate for the seeded tenant, from the code order.
    # (1) The work verb without --authority-target-file is Command::Work, which runs work: a thin
    # wrapper that hands work_with no transfer authority (S5's transfer verbs, decision 23(a)).
    # Since production preflight evidence (556355a4) the arm also takes the locked admin directory
    # and builds its per-profile preflight proofs and production ARM adapter in work's arguments,
    # none of which can exit.
    # The command line's verbs are run_to's arms (run is run_to writing to stdout; decision 41
    # amendment A), and work also hands work_with a fresh sink that only a transfer's work fills.
    # work_with sweeps cancelled releases, reading the published control state, then routes only
    # a Transfer away (work_transfer, or transfer_cli_only without an authority), then selects. Its
    # only other exit before worker::work is a malformed ID's refusal, before the sweep (E4c).
    # worker::work loads a named operation of any kind but selects only creates without one, so
    # the row names --operation, and it runs a selected reader change through readers::run, with
    # no exit in between.
    $admin = 'src/server/tenant_provisioning/admin.rs'
    $verbs = Get-RustFunction $admin 'pub(super) fn run_to('
    $workArm = Get-SourceLines $verbs @('Command::Work {', 'Command::TransferWork {')
    Assert ($workArm[0] -ge 0 -and $workArm[1] -gt $workArm[0] -and (@($verbs[$workArm[0]..($workArm[0] + 5)]) -join ' ') -ceq 'Command::Work { operation, attempt, client_id, preflight, } => work(' -and
        (Get-SourceExits $verbs $workArm[0] $workArm[1]).Count -eq 0) "The work verb no longer runs work: re-derive S8-09-set-readers:`n$((Get-SourceExits $verbs $workArm[0] $workArm[1]) -join "`n")"
    $wrapper = Get-RustFunction $admin 'pub(super) fn work('
    $delegation = (Get-SourceLines $wrapper @(') -> Result<Value, ApiError> {'))[0]
    Assert ($delegation -ge 0 -and (@($wrapper | Select-Object -Skip ($delegation + 1)) -join ' ') -ceq
        'work_with( deployments, log, proofs, adapter, operation, None, attempt, &transfer::Unqualified, now, &mut Worked::default(), ) }') 'work no longer only hands work_with no transfer authority and the refusing production suffix runner: re-derive S8-09-set-readers'
    $workWith = Get-RustFunction $admin 'fn work_with('
    $withAnchors = @('super::worker::release_cancelled(', 'match (intent.kind() == Kind::Transfer, authority) {', '(false, None) => {}', 'let Some(done) = super::worker::work(')
    Assert (Test-SourceOrder $workWith $withAnchors) 'work_with no longer sweeps, then routes only a Transfer away, then selects: re-derive S8-09-set-readers'
    $withLines = Get-SourceLines $workWith $withAnchors
    $withExits = Get-SourceExits $workWith 1 $withLines[3]
    Assert (($withExits -join "`n") -ceq (@('return Err(ApiError::new(', 'return Err(error);', 'let intent = deployments.ops.load(id).map_err(decorate)?.intent;', 'return work_transfer(',
        '(true, None) => return Err(decorate(transfer::cli_only())),', '(false, Some(_)) => return Err(decorate(not_a_transfer())),',
        'return Err(decorate(not_a_transfer()));') -join "`n")) "work_with's exits before worker::work changed: re-derive S8-09-set-readers:`n$($withExits -join "`n")"
    $malformed = (Get-SourceLines $workWith @('if operation.is_some_and(|id| !is_hex(id, 32)) {'))[0]
    Assert ($malformed -ge 0 -and $malformed -lt $withLines[0] -and (@($workWith[$malformed..($malformed + 3)]) -join ' ') -ceq
        'if operation.is_some_and(|id| !is_hex(id, 32)) { return Err(ApiError::new( StatusCode::NOT_FOUND, "operation_not_found",') 'work_with''s first exit is no longer only a malformed ID''s, before the sweep: re-derive S8-09-set-readers'
    Assert ((Get-RustFunction 'src/server/tenant_provisioning/worker.rs' 'pub(super) fn release_cancelled(') -ccontains 'let (snapshot, _) = objects.read()?;') 'The release sweep no longer reads the published control state'
    $select = Get-RustFunction 'src/server/tenant_provisioning/worker.rs' 'fn select('
    Assert ($select -ccontains 'return ops.load(id).map(Some);' -and
        $select -ccontains 'if loaded.intent.kind() == Kind::Create && provisionable(&snapshot, &loaded.intent) {') 'work no longer loads a named operation of any kind, or selects only creates without one'
    $workerWork = Get-RustFunction 'src/server/tenant_provisioning/worker.rs' 'pub(super) fn work('
    Assert (Test-SourceOrder $workerWork @('let Some(loaded) = select(objects, ops, operation)? else {',
        'Kind::SetReaders => (', 'readers::run(')) 'work no longer runs a selected reader change through readers::run'
    $workerExits = Get-SourceExits $workerWork 1 (Get-SourceLines $workerWork @('readers::run('))[0]
    Assert (($workerExits -join "`n") -ceq (@('let Some(loaded) = select(objects, ops, operation)? else {', 'return Ok(None);') -join "`n")) "worker::work's exits before readers::run changed: re-derive S8-09-set-readers:`n$($workerExits -join "`n")"
    # (2) startable reads the published control state and passes a fresh present-fleet change: its
    # own codes need an ended, withdrawn, cancelled or foreign-claimed operation, or a removal.
    $startable = Get-RustFunction 'src/server/tenant_provisioning/worker/readers.rs' 'fn startable('
    Assert ($startable -ccontains 'let (snapshot, _) = objects.read().map_err(blocked)?;') 'startable no longer reads the published control state'
    Assert (((Get-SourceCodes $startable) -join ',') -ceq 'actuator_fence_unproven,operation_not_provisionable,profile_unsupported') "startable's gates changed: $((Get-SourceCodes $startable) -join ',')"
    # (3) run checks the tenant's archive binding right after startable, before reader_inputs::dispatch_change
    # and aca::preflight, which run reaches through its proofs (556355a4) whether fixed or resolved
    # per profile.
    $proofsPreflight = Get-RustFunction 'src/server/tenant_provisioning/worker.rs' '    pub(super) fn preflight('
    Assert ($proofsPreflight -ccontains 'None => aca::preflight(' -and @($proofsPreflight | Where-Object { $_.Contains('aca::preflight(') }).Count -eq 2) 'The proofs'' preflight is no longer aca::preflight, fixed or resolved per profile: re-derive S8-09-set-readers'
    $runAnchors = @('= startable(objects, ops, loaded, attempt)?;', 'let reader = archive_target::for_reader(ops, intent).map_err(blocked)?;',
        'reader_inputs::dispatch_change(', 'let preflighted = proofs.preflight(resolved.profile).map_err(blocked)?;')
    $runBody = Get-RustFunction 'src/server/tenant_provisioning/worker/readers.rs' 'pub(super) fn run('
    $runLines = Get-SourceLines $runBody $runAnchors
    Assert ((Test-SourceOrder $runBody $runAnchors) -and $runLines[1] -eq $runLines[0] + 1) 'readers::run no longer checks the archive binding right after startable, before dispatch and preflight: re-derive S8-09-set-readers'
    # (4) for_reader first reads the tenant's create-time binding, and binding() refuses
    # archive_target_unbound when none exists. Only a create binds one (bind and expected()).
    $archiveTarget = 'src/server/tenant_provisioning/archive_target.rs'
    Assert ((Get-FirstFallible (Get-RustFunction $archiveTarget 'pub(super) fn for_reader(')) -ceq 'let binding = binding(ops, &intent.tenant_id)?;') 'for_reader no longer reads the tenant''s binding first'
    Assert ((Get-FirstFallible (Get-RustFunction $archiveTarget 'fn binding(')) -ceq 'let generation = newest(ops, tenant)?.ok_or_else(unbound)?;') 'binding() no longer refuses an unbound tenant first'
    Assert (((Get-SourceCodes (Get-RustFunction $archiveTarget 'fn unbound(')) -join ',') -ceq 'archive_target_unbound') 'An unbound tenant is no longer archive_target_unbound'
    $expectedFn = Get-RustFunction $archiveTarget 'fn expected('
    Assert ($expectedFn -ccontains 'let Payload::Create {' -and $expectedFn -ccontains 'archive_target: Some(target),' -and
        (Get-RustFunction $archiveTarget 'pub(super) fn bind(') -ccontains 'let Some((target, bytes)) = expected(intent) else {') 'Something other than a create''s own target can now bind one: re-derive S8-09-set-readers'
    # Decision 33(d), amending 23(f): on Container Apps the seeded bootstrap stays Pending with
    # custody held (33(b)), so the second-transfer rows are BLOCKED / NOT EXECUTED, and slice E
    # alone does not unblock them. No row expects the bootstrap's suffix to complete: S8-01's
    # repetitions record Pending, and the no-reader closure's only source is decision 32(b)'s
    # seeded-ABSENT proof. S7 covers case B, the acknowledgement residual and unknown outcomes
    # (S8-10 with its gap: S7 names no case yet).
    Assert ((@($rows | Where-Object { $_.transfer -ceq 'second' -or $_.disposition -ceq 'blocked' } | ForEach-Object { "$($_.id)=$($_.disposition)/$($_.transfer)" }) -join ',') -ceq
        'S8-05=blocked/second,S8-06A=blocked/second,S8-08=blocked/second,S8-11=blocked/second,S8-12=blocked/second') 'The blocked rows are not exactly the five second-transfer rows decision 33(d) names'
    foreach ($id in 'S8-05', 'S8-06A', 'S8-08', 'S8-11', 'S8-12') {
        Assert ($row[$id].note -cmatch 'Decision 33\(d\)' -and $row[$id].note -cmatch 'NOT EXECUTED' -and $row[$id].note -cmatch 'Slice E alone does not unblock') "$id does not say why decision 33(d) blocks it"
        # Decision 35(h): w1 is deferred with the blocked rows, and CR-HA-R3 adds it back.
        Assert ($row[$id].note.EndsWith(' w1, the second writer this transfer would start, is deferred with the row (decision 35(h)); CR-HA-R3 adds w1 back.', [StringComparison]::Ordinal)) "$id does not record the second writer w1 as deferred with it (decision 35(h))"
    }
    # Decision 35(h): the seeded bootstrap is the tenant's only transfer, so no row starts w1: no row
    # uses or faults it, S8-01 and S8-02 observe w0 and gw only, and a fault targets w0 or gw.
    Assert ((@($rows | Where-Object { @($_.uses) -ccontains 'w1' -or @($_.faults | Where-Object { $_.target -ceq 'w1' }).Count } | ForEach-Object { $_.id }) -join ',') -ceq '') 'A row uses or faults the second writer w1, which decision 35(h) defers'
    Assert ((@($row['S8-01'].uses) -join ',') -ceq 'w0,gw,drv' -and (@($row['S8-02'].uses) -join ',') -ceq 'w0,gw') 'S8-01 or S8-02 still observes the deferred second writer w1 (decision 35(h))'
    Assert ((@($script:VLiteS8FaultTargets) -join ',') -ceq 'w0,gw') 'A platform fault can still target the deferred second writer w1 (decision 35(h))'
    Assert ((@($rows | Where-Object { $_.disposition -cne 'blocked' -and ($_.note -cmatch '\bw1\b' -or ($null -ne $_.coveredBy -and $_.coveredBy.gap -cmatch '\bw1\b')) } | ForEach-Object { $_.id }) -join ',') -ceq '') 'A row that is not blocked still names the deferred second writer w1, as at 0 replicas (decision 35(h))'
    Assert ($row['S8-01'].note -cmatch 'explicit failover is required' -and $row['S8-01'].note -cmatch 'records the exact app, revision, replica and container identities and Pending' -and
        $row['S8-01'].note -cmatch 'nothing is inferred as disposal' -and $row['S8-01'].note -cnotmatch 'until a transfer') 'S8-01''s fault repetitions do not record exact identities and Pending (33(d))'
    foreach ($id in 'S8-03', 'S8-09') {
        Assert ($row[$id].note -cmatch 'Decision 32\(b\)' -and $row[$id].note -cmatch 'seeded-ABSENT proof' -and $row[$id].note -cmatch 'C1-C6' -and
            $row[$id].note -cmatch 'stays Pending' -and $row[$id].note -cnotmatch 'whose closure slice E supplies') "$id does not name decision 32(b)'s closure source"
    }
    Assert ($row['S8-03'].note -cmatch 'custody held \(33\(b\)\)') 'S8-03 does not say the seeded bootstrap stays Pending with custody held'
    foreach ($id in 'S8-06B', 'S8-08-residual', 'S8-10') {
        Assert ($row[$id].disposition -ceq 'offline' -and $row[$id].coveredBy.suite -ceq 'S7') "$id is not covered by S7"
    }
    Assert (@($row['S8-10'].coveredBy.scenarios).Count -eq 0 -and $row['S8-10'].coveredBy.gap -cmatch 'no response-suppression scenario') 'S8-10 does not record that S7 names no case for it'
    # Decision 32, the D3 rulings and ruling B: readers on seeded tenants are absent in this delivery,
    # so no row uses the reader app and S8-09 is NOT PASSED at the gates a production reader stops
    # at; set_readers is driven to its first gate, archive_target_unbound, after the bootstrap
    # transfer; the driver job is created only; the NOT PASSED gates.
    Assert ((@($rows | Where-Object { @($_.uses) -ccontains 'rd' } | ForEach-Object { $_.id }) -join ',') -ceq '') 'A row uses the reader app, which decision 32 makes absent'
    $reseed = $row['S8-09']
    Assert ($reseed.disposition -ceq 'not-passed' -and (@($reseed.codes) -join ',') -ceq
        'reader_enrollment_unproven,pin_scope_unproven,reader_secret_source_unproven,create_primitive_unproven,projection_freshness_unproven' -and
        $reseed.note -cmatch 'Decision 32' -and $reseed.note -cmatch 'CR-HA-R1' -and $reseed.note -cmatch 'no-reader path') 'S8-09 is not NOT PASSED at decision 32''s reader gates'
    Assert ((@($script:VLiteS8ScenarioPrerequisites) -join ',') -ceq 'S5 slice E,K2b') 'A row can still wait for K1b, which only the absent reader needed'
    $readers = $row['S8-09-set-readers']
    Assert ($readers.disposition -ceq 'refusal' -and (@($readers.codes) -join ',') -ceq 'archive_target_unbound' -and (@($readers.uses) -join ',') -ceq 'drv' -and
        $readers.transfer -ceq 'bootstrap' -and $readers.note -cmatch 'work --operation' -and
        $readers.note -cmatch 'Re-derive this row if slice E ever binds an archive target to a seeded tenant' -and
        $readers.note -cmatch 'claims no live K2 actuator qualification') 'set_readers is not driven to its first gate, archive_target_unbound, after the bootstrap transfer'
    Assert ($row['campaign-driver'].disposition -ceq 'live' -and (@($row['campaign-driver'].uses) -join ',') -ceq 'drv' -and
        (@($row['campaign-driver'].requires) -join ',') -ceq 'S5 slice E' -and @($row['campaign-driver'].faults).Count -eq 0) 'The driver job''s executions do not wait for S5 slice E'
    Assert (@($rows | Where-Object { @($_.uses) -ccontains 'drv' -and @($_.requires) -cnotcontains 'S5 slice E' }).Count -eq 0) 'A row runs the driver before S5 slice E'
    Assert ((@($rows | Where-Object { $_.disposition -ceq 'not-passed' } | ForEach-Object { "$($_.id)=$(@($_.codes) -join '+')" }) -join ',') -ceq
        ('campaign-create-primitive=create_primitive_unproven,campaign-od-006=qualification_missing+quota_unproven+budget_unapproved,' +
        'S8-09=reader_enrollment_unproven+pin_scope_unproven+reader_secret_source_unproven+create_primitive_unproven+projection_freshness_unproven')) 'The NOT PASSED records changed'
    # Every code the table names is a whole word in the product's source.
    foreach ($code in @($rows | ForEach-Object { @($_.codes) } | Sort-Object -Unique)) {
        $null = & git -C $repoRoot grep --quiet --word-regexp --fixed-strings -e $code -- src
        Assert ($LASTEXITCODE -eq 0) "The table names $code, which the product never raises"
    }
    # The table Plan prints: each row's fields, its faults' exact actions and its status here. Every
    # live and refusal row waits for the go and its own prerequisites.
    $table = Get-VLiteS8ScenarioTable $plan
    Assert ((@($table | ForEach-Object { $_.id }) -join ',') -ceq (@($rows | ForEach-Object { $_.id }) -join ',')) 'The printed table is not the scenario table'
    for ($index = 0; $index -lt $table.Count; $index++) {
        $entry = $table[$index]
        Assert ((@($entry.Keys) -join ',') -ceq 'id,case,title,disposition,uses,requires,transfer,faults,codes,coveredBy,capacity,note,actions,status,waitsFor') "$($entry.id) has other fields"
        foreach ($field in $script:VLiteS8ScenarioFields) {
            Assert ((ConvertTo-VLiteS8Canonical $entry[$field]) -ceq (ConvertTo-VLiteS8Canonical $rows[$index][$field])) "$($entry.id) prints another $field"
        }
        if ($entry.disposition -cin @('live', 'refusal')) {
            Assert ($entry.status -ceq 'refused' -and (@($entry.waitsFor) -join ',') -ceq ((@('go') + @($entry.requires)) -join ',')) "$($entry.id) does not wait for the go and its prerequisites"
        } else {
            Assert ($entry.status -ceq $entry.disposition -and $entry.waitsFor -is [array] -and $entry.waitsFor.Count -eq 0) "$($entry.id) has a live status"
        }
    }
    $fault = "$($appId.w0)/revisions/<revision>"
    Assert ((@($table | Where-Object { $_.actions -isnot [array] -or $_.actions.Count } | ForEach-Object { "$($_.id)=$(@($_.actions).Count)" }) -join ',') -ceq 'S8-01=5') 'Another row has platform faults'
    Assert ((@($row['S8-01'].faults | ForEach-Object { $_.fault }) -join ',') -ceq 'revision-restart,replica-deletion,emptydir-loss,scale-zero-one') 'S8-01 does not inject the four platform faults in order'
    Assert ((@(@($table | Where-Object { $_.id -ceq 'S8-01' })[0].actions | ForEach-Object { "$($_.method) $($_.path)" }) -join "`n") -ceq (@(
        "POST $fault/restart?api-version=2024-03-01", "POST $fault/restart?api-version=2024-03-01", "POST $fault/restart?api-version=2024-03-01",
        "POST $fault/deactivate?api-version=2024-03-01", "POST $fault/activate?api-version=2024-03-01") -join "`n")) 'S8-01''s platform faults are not restart x3, then deactivate and activate, on w0'
    # Get-VLiteS8FaultActions on each target, and only on w0 or gw with a known fault.
    foreach ($role in 'w0', 'gw') {
        $actions = @(Get-VLiteS8FaultActions $plan (New-VLiteS8Fault 'scale-zero-one' $role))
        Assert ((@($actions | ForEach-Object { "$($_.method) $($_.path)" }) -join ',') -ceq "POST $($appId[$role])/revisions/<revision>/deactivate?api-version=2024-03-01,POST $($appId[$role])/revisions/<revision>/activate?api-version=2024-03-01") "scale 0<->1 on $role is not deactivate, then activate"
        Assert-VLiteS8FaultActionScope $plan $actions
        foreach ($name in 'revision-restart', 'replica-deletion', 'emptydir-loss') {
            $actions = @(Get-VLiteS8FaultActions $plan (New-VLiteS8Fault $name $role))
            Assert ((@($actions | ForEach-Object { "$($_.method) $($_.path)" }) -join ',') -ceq "POST $($appId[$role])/revisions/<revision>/restart?api-version=2024-03-01") "$name on $role is not one revision restart"
        }
    }
    foreach ($role in 'drv', 'rd', 'w1', 'W0', '') { Refuses { Get-VLiteS8FaultActions $plan (New-VLiteS8Fault 'revision-restart' $role) } 'targets w0 or gw\z' }
    Refuses { Get-VLiteS8FaultActions $plan ([ordered]@{ fault = 'revision-restart'; target = @('w0') }) } 'targets w0 or gw\z'
    foreach ($name in 'replica-kill', 'Revision-Restart', '') { Refuses { Get-VLiteS8FaultActions $plan (New-VLiteS8Fault $name 'w0') } 'unknown platform fault' }
    Refuses { Get-VLiteS8FaultActions $plan ([ordered]@{ fault = @('revision-restart'); target = 'w0' }) } 'unknown platform fault'
    # The scope check: only POST, by exact ID of this run's w0 or gw, one of the three revision
    # actions on the placeholder revision, at the containerApps API version.
    foreach ($case in @(
        @('the driver job', 'POST', "$jobId/revisions/<revision>/restart?api-version=2024-03-01"),
        @('the reader app', 'POST', "$($appId.rd)/revisions/<revision>/restart?api-version=2024-03-01"),
        @('the deferred second writer', 'POST', "$($appId.w1)/revisions/<revision>/restart?api-version=2024-03-01"),
        @('the original app', 'POST', "$group/providers/Microsoft.App/containerApps/vlite-ha-test-20261126/revisions/<revision>/restart?api-version=2024-03-01"),
        @('another run', 'POST', "$group/providers/Microsoft.App/containerApps/vha-s8-000000000000-w0/revisions/<revision>/restart?api-version=2024-03-01"),
        @('another group', 'POST', "/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourceGroups/other/providers/Microsoft.App/containerApps/vha-s8-$runId-w0/revisions/<revision>/restart?api-version=2024-03-01"),
        @('a prefix before the ID', 'POST', "/x$fault/restart?api-version=2024-03-01"),
        @('a query beyond the API version', 'POST', "$fault/restart?api-version=2024-03-01&x=1"),
        @('another action', 'POST', "$fault/stop?api-version=2024-03-01"),
        @('another API version', 'POST', "$fault/restart?api-version=2023-05-01"),
        @('a concrete revision', 'POST', "$($appId.w0)/revisions/vha-s8-$runId-w0--abc1234/restart?api-version=2024-03-01"),
        @('a case variant of w0', 'POST', "$($appId.w0.ToUpperInvariant())/revisions/<revision>/restart?api-version=2024-03-01"),
        @('another method', 'DELETE', "$fault/restart?api-version=2024-03-01"),
        @('a lowercase method', 'post', "$fault/restart?api-version=2024-03-01"),
        @('a path that is not text', 'POST', @("$fault/restart?api-version=2024-03-01"))
    )) {
        Refuses { Assert-VLiteS8FaultActionScope $plan @([ordered]@{ method = $case[1]; path = $case[2] }) } 'reaches beyond w0 and gw of this run'
    }
    Refuses { Assert-VLiteS8FaultActionScope $plan @("POST $fault/restart") } 'reaches beyond w0 and gw of this run'
    Refuses { Assert-VLiteS8FaultActionScope $plan @([pscustomobject]@{ method = 'POST'; path = "$fault/restart?api-version=2024-03-01" }) } 'reaches beyond w0 and gw of this run'
    # Each invariant refuses on its own: one change to a fresh table per case.
    function Test-Mutation([string]$Label, [scriptblock]$Change, [string]$Pattern) {
        $rows = Get-VLiteS8Scenarios
        $byId = @{}
        foreach ($row in $rows) { $byId[$row.id] = $row }
        $changed = & $Change $rows $byId
        if ($null -ne $changed) { $rows = $changed }
        $message = ''
        try { Assert-VLiteS8Scenarios $rows } catch { $message = $_.Exception.Message }
        Assert ($message -cmatch $Pattern) "Scenario mutation '$Label': expected $Pattern, got '$message'"
    }
    foreach ($case in @(
        @('a missing case', { param($r, $b) ,@($r | Where-Object { $_.id -cne 'S8-10' }) }, 'no row for S8-10'),
        @('not a list', { param($r, $b) ,$b['S8-01'] }, 'must be a list of rows'),
        @('an empty table', { param($r, $b) ,@() }, 'must be a list of rows'),
        @('a row that is not a map', { param($r, $b) ,(@($r) + @('S8-15')) }, 'rows must be maps'),
        @('a repeated id', { param($r, $b) $b['S8-06B'].id = 'S8-06A' }, 'unique id that starts with its case'),
        @('an id outside its case', { param($r, $b) $b['S8-05'].case = 'S8-04' }, 'unique id that starts with its case'),
        @('a lowercase case letter', { param($r, $b) $b['S8-06A'].id = 'S8-06a' }, 'unique id that starts with its case'),
        @('an unknown case', { param($r, $b) $b['S8-05'].case = 'S8-15'; $b['S8-05'].id = 'S8-15' }, 'unknown case'),
        @('an extra field', { param($r, $b) $b['S8-02'].owner = 'x' }, 'exactly the fields'),
        @('a missing field', { param($r, $b) $b['S8-02'].Remove('note') }, 'exactly the fields'),
        @('a field in another case', { param($r, $b) $b['S8-02'].Remove('note'); $b['S8-02'].Note = 'x' }, 'exactly the fields'),
        @('an empty title', { param($r, $b) $b['S8-02'].title = ' ' }, 'needs a title'),
        @('a missing note', { param($r, $b) $b['S8-02'].note = $null }, 'needs a note'),
        @('an unknown disposition', { param($r, $b) $b['S8-02'].disposition = 'passed' }, 'unknown disposition'),
        @('an unknown app', { param($r, $b) $b['S8-02'].uses = @('w0', 'w2') }, 'unknown or repeated app'),
        @('a repeated app', { param($r, $b) $b['S8-02'].uses = @('w0', 'w0') }, 'unknown or repeated app'),
        @('apps that are not a list', { param($r, $b) $b['S8-02'].uses = 'w0' }, 'unknown or repeated app'),
        @('an unknown prerequisite', { param($r, $b) $b['S8-02'].requires = @('S5 slice F') }, 'unknown or repeated prerequisite'),
        @('a repeated prerequisite', { param($r, $b) $b['S8-03'].requires = @('S5 slice E', 'S5 slice E') }, 'unknown or repeated prerequisite'),
        @('an unknown transfer', { param($r, $b) $b['S8-03'].transfer = 'third' }, 'unknown transfer'),
        @('a live second transfer', { param($r, $b) $s = $b['S8-05']; $s.disposition = 'live'; $s.uses = @('w0', 'drv'); $s.requires = @('S5 slice E') },
            'transfers the tenant a second time, which decision 33\(d\) blocks'),
        @('a second transfer as a refusal', { param($r, $b) $s = $b['S8-12']; $s.disposition = 'refusal'; $s.uses = @('w0', 'drv'); $s.requires = @('S5 slice E')
            $s.codes = @('writer_authority_claimed') }, 'transfers the tenant a second time, which decision 33\(d\) blocks'),
        @('a second transfer offline', { param($r, $b) $b['S8-06B'].transfer = 'second' }, 'transfers the tenant a second time, which decision 33\(d\) blocks'),
        @('a blocked row that is not a second transfer', { param($r, $b) $b['S8-02-isolation'].disposition = 'blocked' }, 'decision 33\(d\) blocks only the second-transfer rows'),
        @('a blocked bootstrap transfer', { param($r, $b) $b['S8-05'].transfer = 'bootstrap' }, 'decision 33\(d\) blocks only the second-transfer rows'),
        @('a blocked row with an app', { param($r, $b) $b['S8-05'].uses = @('w0') }, 'has no live step'),
        @('a blocked row with the driver', { param($r, $b) $b['S8-08'].uses = @('drv'); $b['S8-08'].requires = @('S5 slice E') }, 'has no live step'),
        @('a blocked row with a prerequisite', { param($r, $b) $b['S8-11'].requires = @('S5 slice E') }, 'has no live step'),
        @('a blocked row with a fault', { param($r, $b) $b['S8-05'].faults = @((New-VLiteS8Fault 'revision-restart' 'w0')) }, 'faults an app it does not use'),
        @('a blocked row with a code', { param($r, $b) $b['S8-05'].codes = @('lifecycle_reserved') }, 'is blocked, with no code or covering suite'),
        @('a blocked row with a suite', { param($r, $b) $b['S8-06A'].coveredBy = (New-VLiteS8Coverage 'S7' 'B01') }, 'is blocked, with no code or covering suite'),
        @('the driver before slice E', { param($r, $b) $b['S8-03'].requires = @() }, 'driver before S5 slice E'),
        @('a transfer without the driver', { param($r, $b) $b['S8-02'].transfer = 'bootstrap' }, 'transfers without the driver'),
        @('a live row on the reader app', { param($r, $b) $b['S8-01'].uses = @('rd', 'w0', 'gw', 'drv') }, 'reader app, which is absent by decision 32'),
        @('a refusal on the reader app', { param($r, $b) $b['S8-09-set-readers'].uses = @('rd', 'drv') }, 'reader app, which is absent by decision 32'),
        @('the reseed live again', { param($r, $b) $s = $b['S8-09']; $s.disposition = 'live'; $s.codes = @(); $s.uses = @('rd', 'w0', 'drv')
            $s.requires = @('S5 slice E', 'K2b'); $s.transfer = 'second' }, 'reader app, which is absent by decision 32'),
        @('the reseed with its old prerequisites', { param($r, $b) $s = $b['S8-09']; $s.disposition = 'live'; $s.codes = @(); $s.uses = @('rd', 'w0', 'drv')
            $s.requires = @('S5 slice E', 'K1b', 'K2b'); $s.transfer = 'second' }, 'reader app, which is absent by decision 32'),
        # Decision 35(h): a row that uses the deferred second writer refuses before any other rule
        # but the reader's, whatever its disposition.
        @('a live row on the deferred second writer', { param($r, $b) $b['S8-01'].uses = @('w0', 'w1', 'gw', 'drv') }, "\Ascenario S8-01$deferredWriter"),
        @('S8-02 observing the deferred second writer', { param($r, $b) $b['S8-02'].uses = @('w0', 'w1', 'gw') }, "\Ascenario S8-02$deferredWriter"),
        @('a refusal on the deferred second writer', { param($r, $b) $b['S8-03-authority-missing'].uses = @('w1') }, "\Ascenario S8-03-authority-missing$deferredWriter"),
        @('a blocked row on the deferred second writer', { param($r, $b) $b['S8-05'].uses = @('w1') }, "\Ascenario S8-05$deferredWriter"),
        @('a fault on the deferred second writer', { param($r, $b) $b['S8-02'].faults = @((New-VLiteS8Fault 'revision-restart' 'w1')) }, 'faults an app it does not use, or the driver job'),
        @('a row waiting for K1b', { param($r, $b) $b['S8-03'].requires = @('S5 slice E', 'K1b') }, 'unknown or repeated prerequisite'),
        @('faults that are not a list', { param($r, $b) $b['S8-01'].faults = $b['S8-01'].faults[0] }, 'faults must be a list'),
        @('an unknown fault', { param($r, $b) $b['S8-01'].faults[0].fault = 'replica-kill' }, 'unknown platform fault'),
        @('a fault in another case', { param($r, $b) $b['S8-01'].faults[0].fault = 'Revision-Restart' }, 'unknown platform fault'),
        @('a fault with another field', { param($r, $b) $b['S8-01'].faults[0].revision = 'x' }, 'unknown platform fault'),
        @('a fault on the driver job', { param($r, $b) $b['S8-01'].faults[0].target = 'drv' }, 'or the driver job'),
        @('a fault on an app the row does not use', { param($r, $b) $b['S8-03'].faults = @((New-VLiteS8Fault 'revision-restart' 'gw')) }, 'faults an app it does not use'),
        @('a fault on the reader', { param($r, $b) $b['S8-09'].faults = @((New-VLiteS8Fault 'revision-restart' 'rd')) }, 'or the driver job'),
        @('a code that is not the product''s form', { param($r, $b) $b['campaign-od-006'].codes = @('Quota-Unproven') }, 'distinct product codes'),
        @('a repeated code', { param($r, $b) $b['campaign-od-006'].codes = @('quota_unproven', 'quota_unproven') }, 'distinct product codes'),
        @('codes that are not a list', { param($r, $b) $b['campaign-od-006'].codes = 'quota_unproven' }, 'distinct product codes'),
        @('the retired recordCode field', { param($r, $b) $b['S8-09-set-readers'].recordCode = $true }, 'exactly the fields'),
        @('a live row with no app', { param($r, $b) $b['S8-02'].uses = @() }, 'runs live on its apps'),
        @('a live row with a covering suite', { param($r, $b) $b['S8-02'].coveredBy = (New-VLiteS8Coverage 'S7' 'B01') }, 'runs live on its apps'),
        @('a live row with a code', { param($r, $b) $b['S8-02'].codes = @('writer_fenced') }, 'is live, not a refusal'),
        @('a refusal with no code', { param($r, $b) $b['S8-03-authority-missing'].codes = @() }, 'passes only on its exact code'),
        @('a refusal with two codes', { param($r, $b) $b['S8-09-set-readers'].codes = @('archive_target_unbound', 'quota_unproven') }, 'passes only on its exact code'),
        @('a refusal with a fault', { param($r, $b) $b['S8-03-authority-missing'].faults = @((New-VLiteS8Fault 'revision-restart' 'w0')) }, 'passes only on its exact code'),
        @('an offline row with an app', { param($r, $b) $b['S8-06B'].uses = @('w0') }, 'has no live step'),
        @('an offline row with a prerequisite', { param($r, $b) $b['S8-06B'].requires = @('K2b') }, 'has no live step'),
        @('an offline row with a transfer', { param($r, $b) $b['S8-06B'].transfer = 'bootstrap' }, 'transfers without the driver'),
        @('an offline row with a fault', { param($r, $b) $b['S8-06B'].faults = @((New-VLiteS8Fault 'revision-restart' 'w0')) }, 'faults an app it does not use'),
        @('an offline row with no suite', { param($r, $b) $b['S8-07'].coveredBy = $null }, 'needs the suite'),
        @('an unknown suite', { param($r, $b) $b['S8-07'].coveredBy.suite = 'S9' }, 'needs the suite'),
        @('a suite in another case', { param($r, $b) $b['S8-07'].coveredBy.suite = 's7' }, 'needs the suite'),
        @('an unknown S7 scenario', { param($r, $b) $b['S8-07'].coveredBy.scenarios = @('B12') }, 'needs the suite'),
        @('another suite''s scenario', { param($r, $b) $b['S8-07'].coveredBy.scenarios = @('decision-23-crash-table') }, 'needs the suite'),
        @('a repeated scenario', { param($r, $b) $b['S8-07'].coveredBy.scenarios = @('B06', 'B06') }, 'needs the suite'),
        @('a coverage with another field', { param($r, $b) $b['S8-07'].coveredBy.owner = 'x' }, 'needs the suite'),
        @('a gap that is not text', { param($r, $b) $b['S8-07'].coveredBy.gap = $null }, 'needs the suite'),
        @('no scenario and no gap', { param($r, $b) $b['S8-10'].coveredBy.gap = ' ' }, 'needs the suite'),
        @('an incomplete row with a code', { param($r, $b) $b['S8-02-isolation'].codes = @('writer_fenced') }, 'is incomplete'),
        @('an incomplete row with a suite', { param($r, $b) $b['S8-02-isolation'].coveredBy = (New-VLiteS8Coverage 'S7' 'N01') }, 'is incomplete'),
        @('a NOT PASSED row with no code', { param($r, $b) $b['campaign-od-006'].codes = @() }, 'needs the gate''s codes'),
        @('a NOT PASSED row with a suite', { param($r, $b) $b['campaign-od-006'].coveredBy = (New-VLiteS8Coverage 'S7' 'F01') }, 'needs the gate''s codes'),
        # A one-element list passes -cnotin and slices a map, so each name must be text.
        @('an id that is not text', { param($r, $b) $b['S8-05'].id = @('S8-05') }, 'unique id that starts with its case'),
        @('a case that is not text', { param($r, $b) $b['S8-05'].case = @('S8-05') }, 'unknown case'),
        @('a title that is not text', { param($r, $b) $b['S8-02'].title = @('x') }, 'needs a title'),
        @('a disposition that is not text', { param($r, $b) $b['S8-02'].disposition = @('live') }, 'unknown disposition'),
        @('an app that is not text', { param($r, $b) $b['S8-02'].uses = @(, @('w0')) }, 'unknown or repeated app'),
        @('a transfer that is not text', { param($r, $b) $b['S8-03'].transfer = @('bootstrap') }, 'unknown transfer'),
        @('a fault name that is not text', { param($r, $b) $b['S8-01'].faults[0].fault = @('revision-restart') }, 'unknown platform fault'),
        @('a fault target that is not text', { param($r, $b) $b['S8-01'].faults[0].target = @('w0') }, 'or the driver job'),
        @('a code that is not text', { param($r, $b) $b['campaign-od-006'].codes = @(, @('quota_unproven')) }, 'distinct product codes'),
        @('a suite name that is not text', { param($r, $b) $b['S8-03-fresh-install'].coveredBy.suite = @('S2') }, 'needs the suite'),
        # Section 8 (the capacity rows ruling): a live or refusal row on w0 declares exactly its four terms, each a
        # non-negative integer, and no other row declares any.
        @('a w0 row without capacity terms', { param($r, $b) $b['S8-03'].capacity = $null }, 'runs w0, so it declares its capacity terms'),
        @('a w0 refusal without capacity terms', { param($r, $b) $b['S8-03-authority-missing'].capacity = $null }, 'runs w0, so it declares its capacity terms'),
        @('a w0 row missing a term', { param($r, $b) $b['S8-04'].capacity.Remove('failedAppends') }, 'runs w0, so it declares its capacity terms'),
        @('a w0 row with another term', { param($r, $b) $b['S8-14'].capacity.window = 28800 }, 'runs w0, so it declares its capacity terms'),
        @('a negative term', { param($r, $b) $b['S8-01'].capacity.snapshots = -1 }, 'runs w0, so it declares its capacity terms'),
        @('a term that is text', { param($r, $b) $b['S8-02'].capacity.checkpoints = '96' }, 'runs w0, so it declares its capacity terms'),
        @('a fractional term', { param($r, $b) $b['S8-02'].capacity.checkpoints = 96.5 }, 'runs w0, so it declares its capacity terms'),
        @('capacity terms that are not a map', { param($r, $b) $b['S8-03'].capacity = @(1, 9, 96, 0) }, 'runs w0, so it declares its capacity terms'),
        @('terms on a live row without w0', { param($r, $b) $b['campaign-driver'].capacity = (New-VLiteS8ScenarioCapacity 0 0 0 0) }, 'runs no live w0 step, so it declares no capacity terms'),
        @('terms on an offline row', { param($r, $b) $b['S8-03-fresh-install'].capacity = (New-VLiteS8ScenarioCapacity 1 9 96 0) }, 'runs no live w0 step, so it declares no capacity terms'),
        @('terms on a blocked row', { param($r, $b) $b['S8-05'].capacity = (New-VLiteS8ScenarioCapacity 1 9 96 0) }, 'runs no live w0 step, so it declares no capacity terms')
    )) {
        Test-Mutation $case[0] $case[1] $case[2]
    }
    # The table refuses a table that breaks an invariant, and a fault action that leaves the run.
    Refuses { Get-VLiteS8ScenarioTable $plan { $all = Get-VLiteS8Scenarios; ,@($all | Where-Object { $_.id -cne 'S8-13' }) } } 'no row for S8-13'
    ${function:Get-VLiteS8FaultActions} = { param($Plan, $Fault) [ordered]@{ method = 'POST'; path = "$jobId/revisions/<revision>/restart?api-version=2024-03-01" } }
    Refuses { Get-VLiteS8ScenarioTable $plan } 'reaches beyond w0 and gw of this run'
    ${function:Get-VLiteS8FaultActions} = $faultActions
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-scenarios: $script:Checks checks passed"
} finally {
    ${function:Get-VLiteS8FaultActions} = $faultActions
}
