#Requires -Version 5.1
<#
DD-009 S8 phase 2's checkpoint (h-wiring step 7; the coordinator's rulings on D4 and D6, 2026-12-04).

After the binding step, phase 2 retains what the foundation packet (New-VLiteS8C4Foundation, s8-c4-evidence.ps1) is
taken over, each object create-only in the run's evidence container through the C4 retention:
- each run identity's incarnation (D6): one fresh exact GET of w0's, gw's and drv's identity through the transport's
  GET-only ReadRaw, the request C4 makes for an identity (Microsoft.ManagedIdentity 2023-01-31). Its id must be the
  identity's, its properties.principalId and properties.clientId the ones its create ledgered, and its exact bytes are
  retained (application/json) for New-VLiteS8C4CampaignBinding. A read that fails, or names other IDs, stops phase 2;
- the seed's objects exactly as campaign-binding printed them (application/json): the authorization (the binding's
  second line, the foundation's SeedAuthorization), the intent and the receipt;
- the ledger's exact bytes through the checkpoint (application/x-ndjson), read as packet B reads them
  (Measure-VLiteS8C4Ledger), with their line count;
- both plans' exact canonical bytes (application/json; C3, foundation ruling (ii)): phase 1's manifest,
  image.phase1Inputs, which hashes to the receipt's phase1PlanSha256, then the s8-inputs, which hash to the plan's
  planSha256. They are the campaign binding's phase1_plan and phase2_plan;
- with producerPolicyApproval (D4), the producer policy document's bytes, as the start check read them from git at the
  approval's commit and checked them against its pin (application/json, the foundation's PolicyApproval).
The binding step's read has already retained its query and its deciding response.

Decision 41: the foundation fixes the admitted job set, so the checkpoint first requires every request step's pre-created
job (Invoke-VLiteS8RequestJobs) to be ledgered with its confirmed, matched create and no start, and refuses otherwise.
Get-VLiteS8C4ExpectedWorkloads gives the foundation's Expected apps, jobs and templates from the plan: the jobs are drv's
and every pre-created one, since the seed, binding, control and report step jobs are deleted by their steps.

After the checkpoint, phase 2 checks the platform (s8-foundation.ps1, foundation ruling (i)) in every run. Without the
approval only a rehearsal (-AllowNoProducerPolicy) reaches the checkpoint, and it stops there with D4's message. With the
approval, phase 2 takes the foundation packet (s8-foundation.ps1).

Batch 73 (S5's amendment A): before the checkpoint, phase 2 checks the report step's line, transfer-report's bootstrap
report, against the run (ConvertFrom-VLiteS8TransferReport) and keeps it as transferReport, xfer's transfer-request source.

This module runs after the seed step. A reader of the binding's scope lineage belongs here, never in a module that
runs before it (decision 35(h) ruling 3); qualify-disposable-writer.test.ps1 pins both lists. Its one reader is the
transfer report's check, whose target lineage is the binding scope's.
#>

# qualify-disposable-writer.ps1 loads this module, so it is imported only when this loads alone.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

$script:VLiteS8IncarnationRefusal = 'an identity''s fresh readback does not name the principal and client IDs its create ledgered (h-wiring D6); phase 2 stops before the foundation'
$script:VLiteS8NoPolicyCheckpoint = 'no producer policy approval: the foundation is not produced'
$script:VLiteS8RequestJobsMissing = 'a request step''s job is not ledgered with its confirmed, matched create and no start at the checkpoint, where the foundation fixes the admitted job set; no job is added after it (decision 41)'
# The identities whose incarnations the campaign binding takes, in its order.
$script:VLiteS8IncarnationRoles = @('w0', 'gw', 'drv')

# Batch 73 (S5's amendment A): a report line that is not this run's bootstrap report names the member it fails at,
# never a value.
$script:VLiteS8ReportMismatch = 'the report step''s transfer report does not match this run at {0} (S5 amendment A); phase 2 stops before the checkpoint'
# The line's closed members (S5, 2026-12-05). report is the loss report, an object whose own members are failover.rs's.
$script:VLiteS8ReportMembers = @{ top = @('acknowledgement', 'code', 'profile', 'report', 'schema', 'target', 'tenant', 'tenant_id')
    target = @('authority_prefix', 'authority_store_id', 'installation_id', 'lifecycle_generation', 'lineage', 'scope_id')
    tenant = @('reserved', 'routed'); acknowledgement = @('expected_epoch', 'expected_revision', 'report_id') }

function Stop-VLiteS8TransferReport([string]$Member) {
    throw ($script:VLiteS8ReportMismatch -f $Member)
}

function Test-VLiteS8TransferReportText($Value, $Expected) {
    return ($Value -is [string] -and $Expected -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal))
}

function Test-VLiteS8TransferReportMembers($Value, [string[]]$Members) {
    # Exactly these members, by their exact names.
    if ($Value -isnot [Collections.IDictionary]) { return $false }
    $names = [string[]]@($Members)
    [Array]::Sort($names, [StringComparer]::Ordinal)
    return [string]::Equals((Get-VLiteS8SortedKeys $Value), ($names -join ','), [StringComparison]::Ordinal)
}

function ConvertFrom-VLiteS8TransferReport([string]$Line, $Product, $Plan, $Identity) {
    # Batch 73 (S5's amendment A): the report step's line, checked as this run's bootstrap transfer report before anything
    # keeps it. It is "<marker> <JCS>": printable ASCII of at most the channel's MAX_LINE, and canonical JSON whose schema
    # is the marker. Unlike C4's marker lines (ConvertFrom-VLiteS8C4MarkerLine) it admits JSON null, since a success's
    # code is null and the loss report has null members. It has exactly S5's members and a null code. Its tenant is the
    # run's and the binding's (Product, the binding step's product half). Its target's installation, scope and lineage
    # are the binding scope's, and the first two also the run identity's. Its authority is the binding's authority scope
    # ({endpoint}/{container} and its prefix) and the plan's archive target (its account's blob endpoint, its
    # coordination container and its prefix), which the product derives from the same file (failover_lifecycle.rs
    # store_id; campaign_binding.rs authority_scope). For the bootstrap, the tenant is neither routed nor reserved and the
    # lifecycle generation is 1, since the control step's generation 1 has no tenant, and the acknowledgement is at the
    # seed's epoch 1 with the loss report's own report ID and revision. Returns the parsed line; a mismatch stops with
    # the pinned message naming its member, never a value.
    $value = $null
    $marker = $script:VLiteS8ReportMarker
    if ($Line.Length -le $script:VLiteS8LogMaxLine -and $Line -cnotmatch '[^\x20-\x7e]' -and $Line.StartsWith("$marker ", [StringComparison]::Ordinal)) {
        $json = $Line.Substring($marker.Length + 1)
        try {
            $parsed = ConvertFrom-VLiteS8Json $json
            if ($parsed -is [Collections.IDictionary] -and [string]::Equals((ConvertTo-VLiteS8Canonical $parsed), $json, [StringComparison]::Ordinal) -and
                (Test-VLiteS8TransferReportText $parsed['schema'] $marker)) { $value = $parsed }
        } catch { $value = $null }
    }
    if ($null -eq $value) { Stop-VLiteS8TransferReport 'line' }
    $members = $script:VLiteS8ReportMembers
    if (-not (Test-VLiteS8TransferReportMembers $value $members.top)) { Stop-VLiteS8TransferReport 'members' }
    if ($null -ne $value['code']) { Stop-VLiteS8TransferReport 'code' }
    $scope = $Product.scope
    if (-not (Test-VLiteS8TransferReportText $value['tenant_id'] $Identity.tenantId) -or
        -not (Test-VLiteS8TransferReportText $value['tenant_id'] $scope.tenant_id)) { Stop-VLiteS8TransferReport 'tenant_id' }
    if (-not (Test-VLiteS8TransferReportText $value['profile'] 'disposable-v1')) { Stop-VLiteS8TransferReport 'profile' }
    $target = $value['target']
    if (-not (Test-VLiteS8TransferReportMembers $target $members.target)) { Stop-VLiteS8TransferReport 'target' }
    foreach ($pair in @(@('installation_id', $Identity.installationId), @('scope_id', $Identity.scopeId))) {
        if (-not (Test-VLiteS8TransferReportText $target[$pair[0]] $scope[$pair[0]]) -or
            -not (Test-VLiteS8TransferReportText $target[$pair[0]] $pair[1])) { Stop-VLiteS8TransferReport "target.$($pair[0])" }
    }
    if (-not (Test-VLiteS8TransferReportText $target['lineage'] $scope.lineage)) { Stop-VLiteS8TransferReport 'target.lineage' }
    $authority = $scope.authority
    $archive = $Plan.documents['archive-target'].json
    if (-not (Test-VLiteS8TransferReportText $target['authority_store_id'] "$($authority.endpoint)/$($authority.container)") -or
        -not (Test-VLiteS8TransferReportText $target['authority_store_id'] "https://$($archive.account).blob.core.windows.net/$($archive.coordination_container)")) {
        Stop-VLiteS8TransferReport 'target.authority_store_id'
    }
    if (-not (Test-VLiteS8TransferReportText $target['authority_prefix'] $authority.prefix) -or
        -not (Test-VLiteS8TransferReportText $target['authority_prefix'] $archive.prefix)) { Stop-VLiteS8TransferReport 'target.authority_prefix' }
    if (-not (Test-VLiteS8TransferReportText $target['lifecycle_generation'] '1')) { Stop-VLiteS8TransferReport 'target.lifecycle_generation' }
    $tenant = $value['tenant']
    if (-not (Test-VLiteS8TransferReportMembers $tenant $members.tenant)) { Stop-VLiteS8TransferReport 'tenant' }
    foreach ($flag in 'routed', 'reserved') { if ($tenant[$flag] -isnot [bool] -or $tenant[$flag]) { Stop-VLiteS8TransferReport "tenant.$flag" } }
    $acknowledgement = $value['acknowledgement']
    if (-not (Test-VLiteS8TransferReportMembers $acknowledgement $members.acknowledgement)) { Stop-VLiteS8TransferReport 'acknowledgement' }
    $report = $value['report']
    if ($report -isnot [Collections.IDictionary]) { Stop-VLiteS8TransferReport 'report' }
    if (-not (Test-VLiteS8TransferReportText $acknowledgement['expected_epoch'] '1')) { Stop-VLiteS8TransferReport 'acknowledgement.expected_epoch' }
    foreach ($pair in @(@('report_id', 'report_id'), @('expected_revision', 'revision'))) {
        $text = $acknowledgement[$pair[0]]
        if ($text -isnot [string] -or $text.Length -eq 0 -or -not (Test-VLiteS8TransferReportText $report[$pair[1]] $text)) {
            Stop-VLiteS8TransferReport "acknowledgement.$($pair[0])"
        }
    }
    return $value
}

function Assert-VLiteS8RequestJobsCreated($Plan, $Ledger) {
    # Decision 41: every request step's pre-created job exists, as its create admitted it, and none has started.
    foreach ($entry in @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep })) {
        $records = @($Ledger | Where-Object { $_.resourceId -ceq $entry.id })
        if ($records.Count -eq 0 -or $records[-1].result -cne 'Confirmed' -or $records[-1].cleanupState -cne 'NotStarted' -or
            $records[-1].jobCreate -isnot [Collections.IDictionary] -or $records[-1].jobCreate.matched -ne $true -or
            $null -ne $records[-1].executionStatus) { throw $script:VLiteS8RequestJobsMissing }
    }
}

function Get-VLiteS8C4ExpectedWorkloads($Plan) {
    # The foundation's Expected workloads, from the plan's admitted bodies (s8-c4-evidence.ps1): the two apps, and the
    # jobs that exist from the checkpoint on, drv's and every request step's pre-created job (decision 41), each with
    # its template's C4 projection. The seed, binding, control and report step jobs are gone by then, deleted by their
    # steps.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $apps = [ordered]@{}
    $templates = [ordered]@{}
    foreach ($role in $script:VLiteS8AppRoles) {
        $apps[$role] = $ids.apps[$role]
        $templates[$ids.apps[$role]] = Get-VLiteS8C4Projection (Get-VLiteS8AppHashedBody $Plan (Get-VLiteS8OwnedEntry $Plan $ids.apps[$role])).properties.template
    }
    $jobs = @($ids.job) + @(@($Plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep } | ForEach-Object { $_.id })
    foreach ($id in $jobs) { $templates[$id] = Get-VLiteS8C4Projection (Get-VLiteS8AppHashedBody $Plan (Get-VLiteS8OwnedEntry $Plan $id)).properties.template }
    return [ordered]@{ apps = $apps; jobs = $jobs; templates = $templates }
}

function Get-VLiteS8Incarnations($Plan, $Ledger, [scriptblock]$ArmGet, $Retention) {
    # D6: one fresh exact GET per identity, never the create's readback. Returns role -> @{ ref; bytes }.
    $ids = Get-VLiteS8RunIds $Plan.runId
    $incarnations = [ordered]@{}
    foreach ($role in $script:VLiteS8IncarnationRoles) {
        $id = $ids.identities[$role]
        $created = @($Ledger | Where-Object { $_.resourceId -ceq $id -and $_.result -ceq 'Confirmed' })
        if ($created.Count -ne 1 -or [string]$created[0].principalId -cnotmatch $script:VLiteS8GuidPattern -or
            [string]$created[0].clientId -cnotmatch $script:VLiteS8GuidPattern) { throw $script:VLiteS8IncarnationRefusal }
        $document = $null
        try {
            $read = & $ArmGet (Get-VLiteS8C4Path 'identity' $id)
            if ($read -is [Collections.IDictionary] -and $read.status -eq 200 -and $read.bytes -is [byte[]]) {
                $document = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($read.bytes))
            }
        } catch { $document = $null }
        if ($document -isnot [Collections.IDictionary] -or $document.id -isnot [string] -or $document.id -ine $id -or
            $document.properties -isnot [Collections.IDictionary] -or $document.properties.principalId -cne $created[0].principalId -or
            $document.properties.clientId -cne $created[0].clientId) { throw $script:VLiteS8IncarnationRefusal }
        $incarnations[$role] = @{ ref = (New-VLiteS8C4Artifact $read.bytes 'application/json' $Retention); bytes = [byte[]]$read.bytes.Clone() }
    }
    return $incarnations
}

function Save-VLiteS8CheckpointObjects($Product, [byte[]]$LedgerBytes, $LedgerRecords, $Retention) {
    # The seed's three objects exactly as campaign-binding printed them, then the ledger's exact bytes as packet B
    # reads them.
    $lines = Measure-VLiteS8C4Ledger $LedgerBytes $LedgerRecords
    $objects = [ordered]@{}
    foreach ($pair in @(@('seedAuthorization', 'seed_authorization'), @('seedIntent', 'seed_intent'), @('seedReceipt', 'seed_receipt'))) {
        $objects[$pair[0]] = New-VLiteS8C4Artifact $Product[$pair[1]].bytes 'application/json' $Retention
    }
    $objects.ledger = New-VLiteS8C4Artifact $LedgerBytes 'application/x-ndjson' $Retention
    $objects.ledgerLines = $lines
    return $objects
}

function Get-VLiteS8LatestByResource($Records) {
    # Packet B keys a ledger's latest line per resource, in first-seen order (Measure-VLiteS8C4Ledger), while
    # Read-VLiteS8Ledger keeps each operation's latest record. A job create's retry (coordinator ruling 2) is a later
    # operation on the same resource, opened only once its predecessor ended, so the latest record of a resource's last
    # operation is that resource's last line, at its first operation's place.
    $latest = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
    foreach ($record in $Records) { $latest[$record.resourceId] = $record }
    return ,@($latest.Values)
}

function Invoke-VLiteS8Checkpoint($Plan, $Ledger, [string]$LedgerPath, $Product, [scriptblock]$ArmGet, $Retention,
    [byte[]]$PhaseOneBytes, [byte[]]$PhaseTwoBytes, [byte[]]$PolicyBytes) {
    # Step 7's inputs in order: the incarnations (D6), the seed's objects and the ledger through the checkpoint, both
    # plans' bytes (C3), then the policy approval when the run has one (D4). Returns them for the phase-2 result. Every
    # request step's job must exist first (decision 41).
    Assert-VLiteS8RequestJobsCreated $Plan $Ledger
    $checkpoint = [ordered]@{ incarnations = (Get-VLiteS8Incarnations $Plan $Ledger $ArmGet $Retention) }
    $bytes = [IO.File]::ReadAllBytes($LedgerPath)
    $records = Read-VLiteS8Ledger $LedgerPath $Plan
    $objects = Save-VLiteS8CheckpointObjects $Product $bytes (Get-VLiteS8LatestByResource $records) $Retention
    foreach ($key in @($objects.Keys)) { $checkpoint[$key] = $objects[$key] }
    $checkpoint.phase1Plan = New-VLiteS8C4Artifact $PhaseOneBytes 'application/json' $Retention
    $checkpoint.phase2Plan = New-VLiteS8C4Artifact $PhaseTwoBytes 'application/json' $Retention
    $checkpoint.policyApproval = $null
    if ($null -ne $PolicyBytes) { $checkpoint.policyApproval = New-VLiteS8C4Artifact $PolicyBytes 'application/json' $Retention }
    return $checkpoint
}
