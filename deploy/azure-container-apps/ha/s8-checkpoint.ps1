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
and every pre-created one, since the seed, binding and control step jobs are deleted by their steps.

After the checkpoint, phase 2 checks the platform (s8-foundation.ps1, foundation ruling (i)) in every run. Without the
approval only a rehearsal (-AllowNoProducerPolicy) reaches the checkpoint, and it stops there with D4's message. With the
approval, phase 2 takes the foundation packet (s8-foundation.ps1).

This module runs after the seed step. A reader of the binding's scope lineage belongs here, never in a module that
runs before it (decision 35(h) ruling 3); qualify-disposable-writer.test.ps1 pins both lists.
#>

# qualify-disposable-writer.ps1 loads this module, so it is imported only when this loads alone.
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

$script:VLiteS8IncarnationRefusal = 'an identity''s fresh readback does not name the principal and client IDs its create ledgered (h-wiring D6); phase 2 stops before the foundation'
$script:VLiteS8NoPolicyCheckpoint = 'no producer policy approval: the foundation is not produced'
$script:VLiteS8RequestJobsMissing = 'a request step''s job is not ledgered with its confirmed, matched create and no start at the checkpoint, where the foundation fixes the admitted job set; no job is added after it (decision 41)'
# The identities whose incarnations the campaign binding takes, in its order.
$script:VLiteS8IncarnationRoles = @('w0', 'gw', 'drv')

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
    # its template's C4 projection. The seed, binding and control step jobs are gone by then, deleted by their steps.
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
