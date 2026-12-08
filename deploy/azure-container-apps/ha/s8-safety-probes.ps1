#Requires -Version 5.1
<#
Rehearsal slice R1: the S8 safety probes (dd009-s8-safety.md, "Live verification still required", subsection "The
rehearsal's safety probes"). Probes run after the planned stop and before cleanup. After an unplanned stop no probe
runs: the run goes straight to export, cleanup and postflight. This
module chooses the targets, runs one probe and turns the ledgers and probe records into the safety table's rows. Every
cell it fills is labelled rehearsal and counts toward no gate or row.

The R2b live-safety review's fixes (findings 1 to 5): a probe runs only under the eligibility New-VLiteS8ProbeEligibility
issues at the planned stop after a clean C4; its PUT carries the target's own creation bytes, which only the transport
holds (an ID it created and confirmed in this process); the readback before is checked as cleanup would check it;
any PUT exception is recorded with an unknown outcome and propagated; and a role assignment's answer needs a real one.
The live shape probe (M6, coordinator ruling 2026-12-08) replaced the residual "any 2xx ends the probing": no provider
honoured either header, so a 2xx whose readback differs from the one before only in its provider's stamps is recorded
ignored and the probing goes on; a change beyond them still stops the run, and an unknown outcome still stops the probing.
Each record names where its two readbacks differ, paths only (changedPaths, M10), so a stop names its cause.

Seams only: ArmGet(path) -> @{ status; bytes }, ArmList(path) -> items, ArmCreation(id) -> the creation's markers
@{ operationId; planSha256; bodySha256 } or nothing, ArmProbePut(id, operationId, headerName, headerValue) ->
@{ status; bytes; errorCode; operation }, Persist(record) and TargetGate(@{ index; type; id }) are the caller's.
TargetGate is the rehearsal's step gate (lane 1, L1-F6), run before each target's first call; its throw stops the
probes. This module builds no sender and sees no body it sends; the transport behind the seams names the S8
subscription, and every path here is an exact ID under $script:VLiteS8Root.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

# The safety table's rows, in its order: one target of each type.
$script:VLiteS8SafetyProbeTypes = @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
    'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
    'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
# The type the runner probes last (coordinator, call 4); the others keep the table's order. A role assignment's identical
# re-PUT is the likeliest to answer a 2xx, which then ended the probing: run last, it left no other type unprobed. Since
# the shape probe (M6) such a 2xx ends nothing, and the grant stays last. The table keeps its own row order.
$script:VLiteS8SafetyProbeLast = 'Microsoft.Authorization/roleAssignments'
$script:VLiteS8SafetyTableTypeColumn = 'ARM type created by the harness'
$script:VLiteS8SafetyTableColumns = @('accepts the conditional headers without an error', 'honours If-None-Match', 'honours If-Match',
    'returns systemData', 'createdAt == lastModifiedAt on a genuine create', 'returns an operation header on DELETE',
    'operation header kind on create and DELETE (S1)')
# What ARM stamps on any accepted write, at the top of any readback; each provider's own stamps besides are in
# Get-VLiteS8SafetyProbeComparable. A change to anything else is an effect.
$script:VLiteS8SafetyProbeStamps = @('systemData', 'etag')
# The types whose containers' ephemeralStorage "", null and no key are one value (Get-VLiteS8SafetyProbeComparable): jobs
# (the coordinator's amendment of M6) and apps (M10).
$script:VLiteS8SafetyProbeStorageTypes = @('Microsoft.App/containerApps', 'Microsoft.App/jobs')
# Each kind's one header: If-None-Match * on an existing resource, If-Match with an ETag no resource has.
$script:VLiteS8SafetyProbeHeaders = [ordered]@{ IfNoneMatch = @('If-None-Match', '*'); IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') }
# Each outcome and its label in the table. ignored (M6): a 2xx whose readback changed only in its provider's stamps.
$script:VLiteS8SafetyProbeLabels = [ordered]@{ 'honoured' = 'yes'; 'ignored' = 'no, ignored'; 'not honoured with effect' = 'no, with effect'
    'inconclusive' = 'inconclusive'; 'answer' = 'answer' }
$script:VLiteS8SafetyProbeSchema = 'vlite.s8-safety-probe/4'
# changedPaths (M10, coordinator ruling 2026-12-08): at most this many entries, the rest cut and the record says so. The
# live w0 app reads back 341 outboundIpAddresses (go-2 run 3), each index its own path, and status members such as
# runningStatus and template paths sort after them: a bound below a whole readback's paths would cut exactly those.
$script:VLiteS8SafetyProbePathLimit = 1024
$script:VLiteS8SafetyProbeJobNote = 'Microsoft.App/jobs has no revisions: its execution count is recorded instead'
$script:VLiteS8SafetyProbeStop = 's8_probe_stop: a safety probe changed a run-owned resource beyond its provider''s stamps; the run stops, with its record written'
$script:VLiteS8SafetyProbeUnknown = 's8_probe_stop: a safety probe''s PUT has an unknown outcome (no answer, a 5xx, or a 2xx whose operation is not known to have succeeded); probing stops, with its record written'
# Why a probe is recorded without a PUT: no creation of the target confirmed in this process (always the imported
# registry, which phase 1 created in another process).
$script:VLiteS8SafetyProbeNoCreation = 'no creation of this resource confirmed in this process: its creation bytes are not here, so no PUT'
$script:VLiteS8SafetyUnverified = 'unverified (offline)'
$script:VLiteS8ProbeEligibilitySchema = 'vlite.s8-probe-eligibility/1'
# The eligibilities this process issued and has not spent or revoked: nonce -> @{ binding; claimed }. Loading the module
# again (QDW loads it through s8-rehearsal.ps1) keeps them.
if ($script:VLiteS8ProbeEligibilities -isnot [Collections.Generic.Dictionary[string, object]]) {
    $script:VLiteS8ProbeEligibilities = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
}

function Get-VLiteS8SafetyProbeTargets($Plan, $Ledger) {
    # One target per type, in the table's order: the first planned resource of that type (plan order: resources, then
    # grants) that is not a driver step job. It must be plan-owned, and its latest
    # ledger record this run's Confirmed create with cleanup NotStarted and its ownership proved (systemData or
    # markers-only, never foreign). Anything else refuses: no other resource of the type stands in for it.
    $records = @(foreach ($record in $Ledger) { $record })
    $entries = @(foreach ($entry in @(@($Plan.resources) + @($Plan.grants))) { if ($entry -is [Collections.IDictionary]) { $entry } })
    $targets = [Collections.Generic.List[object]]::new()
    foreach ($type in $script:VLiteS8SafetyProbeTypes) {
        $candidates = @($entries | Where-Object { [string]::Equals($_.type, $type, [StringComparison]::Ordinal) -and $null -eq $_.step })
        if ($candidates.Count -eq 0) { throw 's8_probe_refused: target' }
        $entry = $candidates[0]
        try { $null = Get-VLiteS8OwnedEntry $Plan $entry.id } catch { throw 's8_probe_refused: target' }
        $latest = $null
        foreach ($record in $records) { if ($record -is [Collections.IDictionary] -and [string]::Equals($record['resourceId'], $entry.id, [StringComparison]::Ordinal)) { $latest = $record } }
        if ($null -eq $latest) { throw 's8_probe_refused: target' }
        try { Assert-VLiteS8LedgerRecord $latest 'the target''s ledger record' } catch { throw 's8_probe_refused: target' }
        if (-not [string]::Equals($latest.runId, $Plan.runId, [StringComparison]::Ordinal) -or -not [string]::Equals($latest.planSha256, $Plan.planSha256, [StringComparison]::Ordinal) -or -not [string]::Equals($latest.resourceType, $type, [StringComparison]::Ordinal) -or
            -not [string]::Equals($latest.result, 'Confirmed', [StringComparison]::Ordinal) -or -not [string]::Equals($latest.cleanupState, 'NotStarted', [StringComparison]::Ordinal) -or
            [Array]::IndexOf([string[]]@('systemData', 'markers-only'), [string]$latest.ownershipProof) -lt 0) { throw 's8_probe_refused: target' }
        # The registry's markers carry the plan that created it, phase 1's (Import-VLiteS8Registry).
        $creationPlan = $Plan.planSha256
        if ($Plan.imports -is [Collections.IDictionary] -and $Plan.imports.Contains($entry.id)) { $creationPlan = $Plan.imports[$entry.id].planSha256 }
        # What cleanup's Resolve-VLiteS8Operation checks again, from the same ledger record, checked before each PUT: a
        # planned resource's expected tags, an identity's principal and client, a grant's principal, role and scope.
        $tagsExpected = $null
        if (@(@($Plan.resources) | Where-Object { $_ -is [Collections.IDictionary] -and [string]::Equals($_.id, $entry.id, [StringComparison]::Ordinal) }).Count -gt 0) {
            if ($latest.tagsExpected -isnot [Collections.IDictionary]) { throw 's8_probe_refused: target' }
            $tagsExpected = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
            foreach ($key in @($latest.tagsExpected.Keys)) { $tagsExpected[[string]$key] = $latest.tagsExpected[$key] }
        }
        $principalId = $null; $clientId = $null; $roleDefinitionId = $null; $scope = $null
        if ([string]::Equals($type, 'Microsoft.ManagedIdentity/userAssignedIdentities', [StringComparison]::Ordinal)) {
            $principalId = $latest.principalId; $clientId = $latest.clientId
        } elseif ([string]::Equals($type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) {
            $principalId = $latest.principalId; $roleDefinitionId = $latest.roleDefinitionId; $scope = $latest.scope
        }
        $target = [ordered]@{ type = $type; id = $entry.id; operationId = $latest.operationId; planSha256 = $creationPlan
            bodySha256 = $latest.desiredBodySha256; createdAt = $latest.createdAt; tagsExpected = $tagsExpected; principalId = $principalId
            clientId = $clientId; roleDefinitionId = $roleDefinitionId; scope = $scope }
        if (-not (Test-VLiteS8SafetyProbeTarget $target)) { throw 's8_probe_refused: target' }
        $targets.Add($target)
    }
    return ,$targets.ToArray()
}

function New-VLiteS8SafetyProbeSeams {
    # TargetGate is the caller's step gate (lane 1, L1-F6): the runner calls it before each target, and its throw stops
    # the probes there.
    param([scriptblock]$Transport, [scriptblock]$Persist, [scriptblock]$TargetGate)
    if ($null -eq $Transport -or $null -eq $Persist -or $null -eq $TargetGate) { throw 's8_probe_refused: seams' }
    $subscription = $script:VLiteS8Subscription
    $group = $script:VLiteS8Group
    return @{
        ArmGet = {
            param($Path)
            $answer = & $Transport @{ action = 'ReadRaw'; method = 'GET'; path = $Path
                subscriptionId = $subscription; resourceGroup = $group }
            return @{ status = $answer.status; bytes = $answer.bytes }
        }.GetNewClosure()
        ArmList = {
            param($Path)
            & $Transport @{ action = 'ProbeList'; method = 'GET'; path = $Path
                subscriptionId = $subscription; resourceGroup = $group }
        }.GetNewClosure()
        ArmCreation = {
            param($Id)
            & $Transport @{ action = 'ProbeCreation'; id = $Id; subscriptionId = $subscription; resourceGroup = $group }
        }.GetNewClosure()
        ArmProbePut = {
            param($Id, $OperationId, $HeaderName, $HeaderValue)
            $answer = & $Transport @{ action = 'ProbePut'; method = 'PUT'; id = $Id; operationId = $OperationId; headerName = $HeaderName
                headerValue = $HeaderValue; subscriptionId = $subscription; resourceGroup = $group }
            return @{ status = $answer.status; bytes = $answer.bytes; errorCode = $answer.errorCode; operation = $answer.operation }
        }.GetNewClosure()
        Persist = { param($Record) $null = & $Persist $Record }.GetNewClosure()
        TargetGate = { param($Target) $null = & $TargetGate $Target }.GetNewClosure()
    }
}

function New-VLiteS8ProbeEligibility {
    # Coordinator rulings 3 and 15 (dd009-s8-rehearsal.md, section 8): probes run only at the planned stop, and never on a
    # group C4 hasn't passed. This is the only way to the capability. Phase 2's stop message names the stop, and C4's
    # verdict at it must be clean: the checkpoint stop (no producer policy approval) with the rehearsal's GET-only
    # collection (Invoke-VLiteS8RehearsalC4's result) scanning and finding nothing, or the foundation stop with its packet
    # CANDIDATE (phase 2's result.foundation). Anything else refuses. The capability is this process's alone: a nonce
    # bound to the run, its plan and the stop. Invoke-VLiteS8SafetyProbes checks it before any request, claims it, and
    # spends it when it returns; a single probe runs only under a claimed one, checks it again before its PUT, and spends
    # it on any exception after its PUT (N1); Revoke-VLiteS8ProbeEligibility withdraws it.
    param($Plan, [string]$StopMessage, $C4)
    if ($Plan -isnot [Collections.IDictionary] -or $Plan.runId -isnot [string] -or $Plan.runId -cnotmatch '\A[0-9a-f]{12}\z' -or
        $Plan.planSha256 -isnot [string] -or $Plan.planSha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw 's8_probe_refused: eligibility' }
    $stop = $null
    if ($script:VLiteS8NoPolicyCheckpoint -is [string] -and [string]::Equals($StopMessage, $script:VLiteS8NoPolicyCheckpoint, [StringComparison]::Ordinal)) {
        if ($C4 -isnot [Collections.IDictionary] -or -not ($C4['scans'] -is [int] -or $C4['scans'] -is [long]) -or $C4['scans'] -lt 1 -or
            $C4['codes'] -isnot [array] -or @($C4['codes']).Count -ne 0) { throw 's8_probe_refused: eligibility' }
        $stop = 'checkpoint'
    } elseif ($script:VLiteS8AfterFoundation -is [string] -and [string]::Equals($StopMessage, $script:VLiteS8AfterFoundation, [StringComparison]::Ordinal)) {
        if ($C4 -isnot [Collections.IDictionary] -or -not [string]::Equals([string]$C4['result'], 'CANDIDATE', [StringComparison]::Ordinal)) {
            throw 's8_probe_refused: eligibility'
        }
        $stop = 'foundation'
    } else { throw 's8_probe_refused: eligibility' }
    $bytes = [byte[]]::new(16)
    $random = [Security.Cryptography.RandomNumberGenerator]::Create()
    try { $random.GetBytes($bytes) } finally { $random.Dispose() }
    $nonce = [BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant()
    $script:VLiteS8ProbeEligibilities[$nonce] = @{ binding = ($Plan.runId + '|' + $Plan.planSha256 + '|' + $stop); claimed = $false }
    return [ordered]@{ schema = $script:VLiteS8ProbeEligibilitySchema; runId = $Plan.runId; planSha256 = $Plan.planSha256; stop = $stop; nonce = $nonce }
}

function Get-VLiteS8ProbeEligibilityState($Eligibility) {
    # The state of an eligibility this process issued and still holds, bound as its object says; otherwise nothing.
    if ($Eligibility -isnot [Collections.IDictionary] -or
        -not [string]::Equals((Get-VLiteS8SortedKeys $Eligibility), 'nonce,planSha256,runId,schema,stop', [StringComparison]::Ordinal) -or
        -not [string]::Equals($Eligibility['schema'], $script:VLiteS8ProbeEligibilitySchema, [StringComparison]::Ordinal) -or
        $Eligibility['nonce'] -isnot [string]) { return $null }
    $state = $null
    if (-not $script:VLiteS8ProbeEligibilities.TryGetValue($Eligibility['nonce'], [ref]$state)) { return $null }
    $binding = [string]$Eligibility['runId'] + '|' + [string]$Eligibility['planSha256'] + '|' + [string]$Eligibility['stop']
    if (-not [string]::Equals($state.binding, $binding, [StringComparison]::Ordinal)) { return $null }
    return $state
}

function Revoke-VLiteS8ProbeEligibility($Eligibility) {
    # Withdraws an eligibility, claimed or not: no probe runs under it again. Doing it twice is harmless.
    if ($Eligibility -is [Collections.IDictionary] -and $Eligibility['nonce'] -is [string]) {
        $null = $script:VLiteS8ProbeEligibilities.Remove($Eligibility['nonce'])
    }
}

function Invoke-VLiteS8SafetyProbes {
    param($Plan, $Ledger, $Seams, $Eligibility)
    # Ruling 3, enforced: only under this run's live, unclaimed eligibility, checked before any request. The runner
    # claims it, so no second run (nested or later) uses it, and spends it when it returns, whatever happens.
    $state = Get-VLiteS8ProbeEligibilityState $Eligibility
    if ($null -eq $state -or $state.claimed -or $Plan -isnot [Collections.IDictionary] -or
        -not [string]::Equals([string]$Eligibility['runId'], [string]$Plan.runId, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$Eligibility['planSha256'], [string]$Plan.planSha256, [StringComparison]::Ordinal)) {
        throw 's8_probe_refused: eligibility'
    }
    if ($Seams -isnot [Collections.IDictionary] -or $Seams['TargetGate'] -isnot [scriptblock]) { throw 's8_probe_refused: seams' }
    $state.claimed = $true
    try {
        $records = [Collections.Generic.List[object]]::new()
        $targets = Get-VLiteS8SafetyProbeTargets $Plan $Ledger
        $ordered = @(foreach ($target in $targets) { if (-not [string]::Equals($target.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal)) { $target } }) +
            @(foreach ($target in $targets) { if ([string]::Equals($target.type, $script:VLiteS8SafetyProbeLast, [StringComparison]::Ordinal)) { $target } })
        $index = 0
        foreach ($target in $ordered) {
            $index++
            # L1-F6: the caller's step gate before each target's first call, its output ignored. Its throw is the probe
            # stop: nothing more is sent or written, and its own exception goes to the caller.
            $null = & $Seams.TargetGate ([ordered]@{ index = $index; type = $target.type; id = $target.id })
            foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
                $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams $Eligibility))
            }
        }
        return ,$records.ToArray()
    } finally { Revoke-VLiteS8ProbeEligibility $Eligibility }
}

function Get-VLiteS8SafetyProbeKey($Map, [string]$Name) {
    # The member spelled exactly so: a parsed object's keys otherwise match without case.
    foreach ($key in @($Map.PSBase.Keys)) { if ([string]::Equals([string]$key, $Name, [StringComparison]::Ordinal)) { return [string]$key } }
    return $null
}

function ConvertFrom-VLiteS8SafetyProbeReadback([string]$Type, $Bytes) {
    # Exact readback bytes: strict UTF-8 (a byte order mark is a character before the object), one JSON object with no
    # key repeated in any case, whose member type, spelled so, names the type (ARM compares type names without case).
    if ([Array]::IndexOf($script:VLiteS8SafetyProbeTypes, $Type) -lt 0 -or $Bytes -isnot [byte[]]) { throw 's8_probe_refused: body' }
    try { $text = ConvertFrom-VLiteS8ArmBodyBytes $Bytes } catch { throw 's8_probe_refused: body' }
    if ($text -cnotmatch '\A[\x20\x09\x0A\x0D]*\{') { throw 's8_probe_refused: body' }
    try { $document = ConvertFrom-VLiteS8Json $text } catch { throw 's8_probe_refused: body' }
    if ($document -isnot [Collections.IDictionary]) { throw 's8_probe_refused: body' }
    $key = Get-VLiteS8SafetyProbeKey $document 'type'
    if ($null -eq $key -or $document[$key] -isnot [string] -or -not [string]::Equals($document[$key], $Type, [StringComparison]::OrdinalIgnoreCase)) { throw 's8_probe_refused: body' }
    return $document
}

function Get-VLiteS8SafetyProbeProperty($Document, [string]$Name) {
    # properties.<Name>, each member spelled exactly so, or nothing.
    $key = Get-VLiteS8SafetyProbeKey $Document 'properties'
    if ($null -eq $key -or $Document[$key] -isnot [Collections.IDictionary]) { return $null }
    $inner = Get-VLiteS8SafetyProbeKey $Document[$key] $Name
    if ($null -eq $inner) { return $null }
    return $Document[$key][$inner]
}

function Test-VLiteS8SafetyProbeTarget($Target) {
    # A target as Get-VLiteS8SafetyProbeTargets returns it: an exact S8 ID of its type, no original and no driver step job,
    # with the ownership cleanup checks: a resource's expected tags (text), an identity's principal and client (GUIDs), a
    # grant's principal (a GUID), role and scope, and nothing a type doesn't have.
    $keys = 'bodySha256,clientId,createdAt,id,operationId,planSha256,principalId,roleDefinitionId,scope,tagsExpected,type'
    if ($Target -isnot [Collections.IDictionary] -or -not [string]::Equals((Get-VLiteS8SortedKeys $Target), $keys, [StringComparison]::Ordinal)) {
        return $false
    }
    $type = $Target['type']
    $id = $Target['id']
    if ($type -isnot [string] -or [Array]::IndexOf($script:VLiteS8SafetyProbeTypes, $type) -lt 0 -or $id -isnot [string]) { return $false }
    try { $armType = Get-VLiteS8ArmType $id } catch { return $false }
    $originalIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($original in $script:VLiteS8Originals) { $null = $originalIds.Add($original.id) }
    if (-not [string]::Equals($armType, $type, [StringComparison]::Ordinal) -or $originalIds.Contains($id) -or
        $id -cmatch '/providers/Microsoft\.App/jobs/vha-s8-[0-9a-f]{12}-drv-[a-z0-9-]+\z') { return $false }
    if ($Target['operationId'] -isnot [string] -or $Target['operationId'] -cnotmatch '\A[A-Za-z0-9._-]{1,64}\z') { return $false }
    foreach ($field in 'planSha256', 'bodySha256') {
        if ($Target[$field] -isnot [string] -or $Target[$field] -cnotmatch '\A[0-9a-f]{64}\z') { return $false }
    }
    if ($null -ne $Target['createdAt'] -and $Target['createdAt'] -isnot [string]) { return $false }
    $role = [string]::Equals($type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)
    $identity = [string]::Equals($type, 'Microsoft.ManagedIdentity/userAssignedIdentities', [StringComparison]::Ordinal)
    if ($role) {
        if ($null -ne $Target['tagsExpected']) { return $false }
    } else {
        if ($Target['tagsExpected'] -isnot [Collections.IDictionary]) { return $false }
        foreach ($key in @($Target['tagsExpected'].Keys)) { if ($key -isnot [string] -or $Target['tagsExpected'][$key] -isnot [string]) { return $false } }
    }
    $guids = @()
    $names = @()
    if ($identity) { $guids = @('principalId', 'clientId') }
    if ($role) { $guids = @('principalId'); $names = @('roleDefinitionId', 'scope') }
    foreach ($field in 'principalId', 'clientId', 'roleDefinitionId', 'scope') {
        if ([Array]::IndexOf([string[]]$guids, $field) -ge 0) {
            if ($Target[$field] -isnot [string] -or $Target[$field] -cnotmatch $script:VLiteS8GuidPattern) { return $false }
        } elseif ([Array]::IndexOf([string[]]$names, $field) -ge 0) {
            if ($Target[$field] -isnot [string] -or $Target[$field].Length -eq 0) { return $false }
        } elseif ($null -ne $Target[$field]) { return $false }
    }
    return $true
}

function Read-VLiteS8SafetyProbeState($Target, $Seams) {
    # One readback: the exact GET (its status, its bytes' hash, its document and systemData.createdAt) and, for an app,
    # latestRevisionName and its revisions, for a job its executions. Readable only if every part is; a part that
    # fails keeps what was read before it.
    $state = @{ readable = $false; status = $null; bytes = $null; sha256 = $null; document = $null; createdAt = $null; systemData = $null
        latestRevisionName = $null; listCount = $null }
    try { $answer = & $Seams.ArmGet (Get-VLiteS8ArmExactPath $Target.id) } catch { return $state }
    if ($answer -isnot [Collections.IDictionary]) { return $state }
    if ($answer['status'] -is [int]) { $state.status = $answer['status'] }
    if ($answer['bytes'] -is [byte[]]) { $state.bytes = $answer['bytes']; $state.sha256 = Get-VLiteS8Sha256 $answer['bytes'] }
    if ($state.status -ne 200 -or $null -eq $state.bytes) { return $state }
    try { $document = ConvertFrom-VLiteS8SafetyProbeReadback $Target.type $state.bytes } catch { return $state }
    $key = Get-VLiteS8SafetyProbeKey $document 'id'
    if ($null -eq $key -or $document[$key] -isnot [string] -or -not [string]::Equals($document[$key], $Target.id, [StringComparison]::OrdinalIgnoreCase)) { return $state }
    $state.document = $document
    $key = Get-VLiteS8SafetyProbeKey $document 'systemData'
    if ($null -ne $key) {
        if ($document[$key] -isnot [Collections.IDictionary]) { return $state }
        try { $state.createdAt = ConvertTo-VLiteS8OwnershipTime $document[$key]['createdAt'] } catch { return $state }
        $state.systemData = $document[$key]
    }
    $list = ''
    if ([string]::Equals($Target.type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) { $list = 'revisions' }
    if ([string]::Equals($Target.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal)) { $list = 'executions' }
    if ($list) {
        if ([string]::Equals($list, 'revisions', [StringComparison]::Ordinal)) {
            $key = Get-VLiteS8SafetyProbeKey $document 'properties'
            if ($null -ne $key -and $document[$key] -is [Collections.IDictionary]) {
                $name = Get-VLiteS8SafetyProbeKey $document[$key] 'latestRevisionName'
                if ($null -ne $name) { $state.latestRevisionName = $document[$key][$name] }
            }
            if ($null -ne $state.latestRevisionName -and $state.latestRevisionName -isnot [string]) { return $state }
        }
        $path = "$($Target.id)/$($list)?api-version=$($script:VLiteS8ArmApi[$Target.type])"
        try { $items = @(foreach ($item in @(& $Seams.ArmList $path)) { $item }) } catch { return $state }
        foreach ($item in $items) { if ($item -isnot [Collections.IDictionary] -or $item['name'] -isnot [string]) { return $state } }
        $state.listCount = $items.Count
    }
    $state.readable = $true
    return $state
}

function Get-VLiteS8SafetyProbeTag($Tags, [string]$Name) {
    # A tag by name, which ARM compares without case; the readback repeats no key in any case.
    if ($Tags -isnot [Collections.IDictionary]) { return $null }
    foreach ($key in @($Tags.PSBase.Keys)) { if ([string]::Equals([string]$key, $Name, [StringComparison]::OrdinalIgnoreCase)) { return $Tags[$key] } }
    return $null
}

function Test-VLiteS8SafetyProbeOwned($Target, $State) {
    # The readback before is the target's own, as cleanup's Resolve-VLiteS8Operation would judge it: the markers its
    # create left (Get-VLiteS8ArmMarkers), the same incarnation where the ledger recorded one (systemData.createdAt) and,
    # where it recorded none, any systemData proving a genuine create (N2), every tag the ledger expects of a resource, an
    # identity's principal and client, and a grant's principal (exact), role and scope (ARM IDs, without case).
    if (-not $State.readable) { return $false }
    $key = Get-VLiteS8SafetyProbeKey $State.document 'tags'
    $tags = $null
    if ($null -ne $key) { $tags = $State.document[$key] }
    try { $markers = Get-VLiteS8ArmMarkers $Target.type $State.document (ConvertTo-VLiteS8ArmTags $tags) } catch { return $false }
    if (-not [string]::Equals($markers.operationId, $Target.operationId, [StringComparison]::Ordinal) -or -not [string]::Equals($markers.planSha256, $Target.planSha256, [StringComparison]::Ordinal) -or
        -not [string]::Equals($markers.bodySha256, $Target.bodySha256, [StringComparison]::Ordinal)) { return $false }
    if ($null -ne $Target.createdAt -and -not [string]::Equals($State.createdAt, $Target.createdAt, [StringComparison]::Ordinal)) { return $false }
    # N2: ownership proved by markers only. Cleanup then owns a readback with systemData only if it shows the create was
    # the last write (createdAt, by and type equal to lastModified's); here the creator and its type must be text too.
    if ($null -eq $Target.createdAt -and $null -ne $State.systemData) {
        $data = $State.systemData
        try { $modified = ConvertTo-VLiteS8OwnershipTime $data['lastModifiedAt'] } catch { return $false }
        if (-not [string]::Equals($State.createdAt, $modified, [StringComparison]::Ordinal)) { return $false }
        foreach ($pair in @(@('createdBy', 'lastModifiedBy'), @('createdByType', 'lastModifiedByType'))) {
            if ($data[$pair[0]] -isnot [string] -or $data[$pair[1]] -isnot [string] -or
                -not [string]::Equals($data[$pair[0]], $data[$pair[1]], [StringComparison]::Ordinal)) { return $false }
        }
    }
    if ($null -ne $Target.tagsExpected) {
        foreach ($name in @($Target.tagsExpected.Keys)) {
            $value = Get-VLiteS8SafetyProbeTag $tags ([string]$name)
            if ($value -isnot [string] -or -not [string]::Equals($value, [string]$Target.tagsExpected[$name], [StringComparison]::Ordinal)) { return $false }
        }
    }
    if ([string]::Equals($Target.type, 'Microsoft.ManagedIdentity/userAssignedIdentities', [StringComparison]::Ordinal)) {
        foreach ($field in 'principalId', 'clientId') {
            $value = Get-VLiteS8SafetyProbeProperty $State.document $field
            if ($value -isnot [string] -or -not [string]::Equals($value, [string]$Target[$field], [StringComparison]::Ordinal)) { return $false }
        }
    }
    if ([string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) {
        $principal = Get-VLiteS8SafetyProbeProperty $State.document 'principalId'
        $role = Get-VLiteS8SafetyProbeProperty $State.document 'roleDefinitionId'
        $scope = Get-VLiteS8SafetyProbeProperty $State.document 'scope'
        if ($principal -isnot [string] -or -not [string]::Equals($principal, $Target.principalId, [StringComparison]::Ordinal) -or
            $role -isnot [string] -or -not [string]::Equals($role, $Target.roleDefinitionId, [StringComparison]::OrdinalIgnoreCase) -or
            $scope -isnot [string] -or -not [string]::Equals($scope, $Target.scope, [StringComparison]::OrdinalIgnoreCase)) { return $false }
    }
    return $true
}

function Get-VLiteS8SafetyProbeComparable([string]$Type, $Document) {
    # A readback less its provider's stamps, canonical: what two readbacks compare. Every type's top-level systemData and
    # etag; and only these besides (the live shape probe, M6, coordinator ruling 2026-12-08), each member spelled exactly
    # so: a blob container's properties.lastModifiedTime and a role assignment's properties.updatedOn, whatever their
    # value; and a job's or an app's container's properties.template.containers[].resources.ephemeralStorage, removed
    # when it is "" or null, since "", null and no key are one value, the provider's default (the coordinator's amendment
    # of M6 for jobs: live, a re-PUT removed the "" a create read back; M10 for apps, whose readbacks show "" too), and
    # compared as it is otherwise. A deep copy is changed, never the readback.
    $copy = [Collections.Hashtable]::new([StringComparer]::Ordinal)
    foreach ($key in @($Document.PSBase.Keys)) { if ([Array]::IndexOf($script:VLiteS8SafetyProbeStamps, [string]$key) -lt 0) { $copy[[string]$key] = $Document[$key] } }
    $copy = ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $copy)
    $key = Get-VLiteS8SafetyProbeKey $copy 'properties'
    if ($null -ne $key -and $copy[$key] -is [Collections.IDictionary]) {
        $properties = $copy[$key]
        $stamp = $null
        if ([string]::Equals($Type, 'Microsoft.Storage/storageAccounts/blobServices/containers', [StringComparison]::Ordinal)) { $stamp = 'lastModifiedTime' }
        if ([string]::Equals($Type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $stamp = 'updatedOn' }
        if ($null -ne $stamp) {
            $key = Get-VLiteS8SafetyProbeKey $properties $stamp
            if ($null -ne $key) { $properties.Remove($key) }
        }
        if ([Array]::IndexOf($script:VLiteS8SafetyProbeStorageTypes, $Type) -ge 0) {
            $containers = @()
            $key = Get-VLiteS8SafetyProbeKey $properties 'template'
            if ($null -ne $key -and $properties[$key] -is [Collections.IDictionary]) {
                $template = $properties[$key]
                $key = Get-VLiteS8SafetyProbeKey $template 'containers'
                if ($null -ne $key) { $containers = @($template[$key]) }
            }
            foreach ($container in $containers) {
                if ($container -isnot [Collections.IDictionary]) { continue }
                $key = Get-VLiteS8SafetyProbeKey $container 'resources'
                if ($null -eq $key -or $container[$key] -isnot [Collections.IDictionary]) { continue }
                $resources = $container[$key]
                $key = Get-VLiteS8SafetyProbeKey $resources 'ephemeralStorage'
                if ($null -ne $key -and ($null -eq $resources[$key] -or ($resources[$key] -is [string] -and $resources[$key].Length -eq 0))) { $resources.Remove($key) }
            }
        }
    }
    return (ConvertTo-VLiteS8Canonical $copy)
}

function Get-VLiteS8SafetyProbePathStep([string]$Name) {
    # A member's step in a changed path: .name for an ASCII identifier, otherwise ["name"], the name as a JSON string.
    if ($Name -cmatch '\A[A-Za-z_][A-Za-z0-9_]*\z') { return '.' + $Name }
    return '[' + (ConvertTo-VLiteS8JsonString $Name) + ']'
}

function Add-VLiteS8SafetyProbeDifferences($Before, $After, [string]$Path, $Paths) {
    # Where two parsed comparables differ, each place once and never its value: a member or an index only one side has
    # is removed or added; one both have is compared within when both are objects (members by their exact spelling) or
    # both arrays (index by index), and is otherwise changed when its canonical form differs.
    if ($Before -is [Collections.IDictionary] -and $After -is [Collections.IDictionary]) {
        $beforeKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($key in @($Before.PSBase.Keys)) { $null = $beforeKeys.Add([string]$key) }
        $afterKeys = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
        foreach ($key in @($After.PSBase.Keys)) { $null = $afterKeys.Add([string]$key) }
        foreach ($key in $beforeKeys) {
            $step = $Path + (Get-VLiteS8SafetyProbePathStep $key)
            if ($afterKeys.Contains($key)) { Add-VLiteS8SafetyProbeDifferences $Before[$key] $After[$key] $step $Paths }
            else { $Paths.Add([ordered]@{ path = $step; kind = 'removed' }) }
        }
        foreach ($key in $afterKeys) {
            if (-not $beforeKeys.Contains($key)) { $Paths.Add([ordered]@{ path = $Path + (Get-VLiteS8SafetyProbePathStep $key); kind = 'added' }) }
        }
        return
    }
    if ($Before -is [array] -and $After -is [array]) {
        $shared = [Math]::Min($Before.Count, $After.Count)
        for ($i = 0; $i -lt [int]$shared; $i++) {
            Add-VLiteS8SafetyProbeDifferences $Before[$i] $After[$i] ($Path + '[' + $i.ToString([Globalization.CultureInfo]::InvariantCulture) + ']') $Paths
        }
        for ($i = [int]$shared; $i -lt $Before.Count; $i++) { $Paths.Add([ordered]@{ path = $Path + '[' + $i.ToString([Globalization.CultureInfo]::InvariantCulture) + ']'; kind = 'removed' }) }
        for ($i = [int]$shared; $i -lt $After.Count; $i++) { $Paths.Add([ordered]@{ path = $Path + '[' + $i.ToString([Globalization.CultureInfo]::InvariantCulture) + ']'; kind = 'added' }) }
        return
    }
    if (-not [string]::Equals((ConvertTo-VLiteS8Canonical $Before), (ConvertTo-VLiteS8Canonical $After), [StringComparison]::Ordinal)) {
        $Paths.Add([ordered]@{ path = $Path; kind = 'changed' })
    }
}

function Get-VLiteS8SafetyProbeChangedPaths([string]$Before, [string]$After) {
    # changedPaths (M10, coordinator ruling 2026-12-08): where two comparables (Get-VLiteS8SafetyProbeComparable) differ,
    # as JSONPath from the document's root $, each with its kind (added, removed or changed) and never a value: [] when
    # they are equal; sorted by ordinal path; at most the bound, the rest cut, and truncated then says so.
    $found = [Collections.Generic.List[object]]::new()
    Add-VLiteS8SafetyProbeDifferences (ConvertFrom-VLiteS8Json $Before) (ConvertFrom-VLiteS8Json $After) '$' $found
    # By path, so each is listed once. (PowerShell's [Array]::Sort(keys, items, comparer) leaves the items unsorted: the
    # paths alone are sorted, and their entries read back in that order.)
    $byPath = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    foreach ($entry in $found) { $byPath[[string]$entry['path']] = $entry }
    $keys = [string[]]@($byPath.Keys)
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    $entries = [object[]]@(foreach ($key in $keys) { $byPath[$key] })
    $truncated = $entries.Count -gt $script:VLiteS8SafetyProbePathLimit
    if ($truncated) { $entries = $entries[0..($script:VLiteS8SafetyProbePathLimit - 1)] }
    return @{ paths = [object[]]$entries; truncated = $truncated }
}

function Test-VLiteS8SafetyProbeSame($Value, $Expected) {
    return ($Value -is [string] -and $Expected -is [string] -and [string]::Equals($Value, $Expected, [StringComparison]::Ordinal))
}

function Invoke-VLiteS8SafetyProbe($Target, [string]$Kind, $Seams, $Eligibility) {
    # One probe, inside its runner: under the eligibility the runner claimed, checked before any call and again just before
    # the PUT (N1). First the creation the
    # transport holds: none (always the registry, which phase 1 created in another process) is recorded inconclusive,
    # with no PUT, and the run goes on; one naming another operation, plan or body refuses. Then the readback before,
    # which must still be the target's own as cleanup would judge it, or nothing is sent; one PUT of the creation's own
    # bytes, which only the transport holds, with the kind's one header; the readback after; then the record, written
    # before anything else happens, naming where the two readbacks' comparables differ (changedPaths, M10: null when no
    # readback after was read). A change beyond its provider's stamps (Get-VLiteS8SafetyProbeComparable), or a
    # readback after that can't be read, is "not honoured with effect": the record, then the pinned stop. Otherwise 412 is
    # honoured, 2xx ignored, anything else inconclusive, and a role assignment's real answer is recorded as it is (answer).
    # A PUT with no answer (any exception, or no status) is inconclusive with an unknown outcome: the record, then that
    # exception (or the pinned unknown stop); a 5xx answer is recorded as it is, its outcome unknown too, then the pinned
    # unknown stop, as is a 2xx whose operation is not known to have succeeded. A 2xx otherwise means the provider ignored
    # the conditional and changed nothing: the record, and the probing goes on (the live shape probe, M6). No PUT follows
    # a stop or an exception: from the PUT on, any exception spends the eligibility before it propagates (N1).
    if ($Seams -isnot [Collections.IDictionary]) { throw 's8_probe_refused: seams' }
    foreach ($name in @('ArmGet', 'ArmList', 'ArmCreation', 'ArmProbePut', 'Persist')) { if ($Seams[$name] -isnot [scriptblock]) { throw 's8_probe_refused: seams' } }
    if ([Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeHeaders.Keys), $Kind) -lt 0) { throw 's8_probe_refused: kind' }
    if (-not (Test-VLiteS8SafetyProbeTarget $Target)) { throw 's8_probe_refused: target' }
    # N1: only inside its runner, under the eligibility the runner claimed.
    $claim = Get-VLiteS8ProbeEligibilityState $Eligibility
    if ($null -eq $claim -or -not $claim.claimed) { throw 's8_probe_refused: eligibility' }
    $header = $script:VLiteS8SafetyProbeHeaders[$Kind]
    $record = [ordered]@{ schema = $script:VLiteS8SafetyProbeSchema; type = $Target.type; id = $Target.id; kind = $Kind
        headerName = $header[0]; headerValue = $header[1]; operationId = $Target.operationId; creationBodySha256 = $Target.bodySha256
        skipped = $null; status = $null; errorCode = $null; answerSha256 = $null; operationKind = $null; operationOutcome = $null
        operationError = $null; unknownOutcome = $false; error = $null; beforeSha256 = $null; afterStatus = $null; afterSha256 = $null
        latestRevisionNameBefore = $null; latestRevisionNameAfter = $null; revisionCountBefore = $null; revisionCountAfter = $null
        executionCountBefore = $null; executionCountAfter = $null; countNote = $null; changes = [string[]]@(); changedPaths = $null
        changedPathsTruncated = $null; outcome = 'inconclusive' }
    $creation = & $Seams.ArmCreation $Target.id
    if ($null -eq $creation) {
        $record['skipped'] = $script:VLiteS8SafetyProbeNoCreation
        $null = & $Seams.Persist $record
        return $record
    }
    if ($creation -isnot [Collections.IDictionary] -or -not (Test-VLiteS8SafetyProbeSame $creation['operationId'] $Target.operationId) -or
        -not (Test-VLiteS8SafetyProbeSame $creation['planSha256'] $Target.planSha256) -or
        -not (Test-VLiteS8SafetyProbeSame $creation['bodySha256'] $Target.bodySha256)) { throw 's8_probe_refused: creation' }
    $before = Read-VLiteS8SafetyProbeState $Target $Seams
    if (-not (Test-VLiteS8SafetyProbeOwned $Target $before)) { throw 's8_probe_refused: readback' }
    # Withdrawn meanwhile (the runner spent it, or Revoke-VLiteS8ProbeEligibility): nothing is sent.
    if ($null -eq (Get-VLiteS8ProbeEligibilityState -Eligibility $Eligibility)) { throw 's8_probe_refused: eligibility' }
    # N1: from the PUT on, any exception (a stop, the PUT's own, a failed read or record) spends the eligibility before it
    # propagates, so no PUT follows it under this eligibility, even in a caller that catches it.
    try {
        # Any exception is the PUT's outcome unknown, whatever its message: it may have taken effect before failing.
        $answer = $null
        $failure = $null
        try { $answer = & $Seams.ArmProbePut $Target.id $Target.operationId $header[0] $header[1] } catch { $failure = $_ }
        $status = $null
        $operation = $null
        if ($null -eq $failure -and $answer -is [Collections.IDictionary] -and $answer['status'] -is [int]) {
            $status = $answer['status']
            if ($answer['errorCode'] -is [string]) { $record['errorCode'] = $answer['errorCode'] }
            if ($answer['bytes'] -is [byte[]]) { $record['answerSha256'] = Get-VLiteS8Sha256 $answer['bytes'] }
            $operation = $answer['operation']
        }
        $record['status'] = $status
        # A 2xx naming an operation was waited out by the transport, with GETs only; Succeeded is the one known end.
        $settled = $true
        if ($null -ne $operation) {
            $settled = $false
            if ($operation -is [Collections.IDictionary]) {
                if ($operation['kind'] -is [string]) { $record['operationKind'] = $operation['kind'] }
                if ($operation['outcome'] -is [string]) { $record['operationOutcome'] = $operation['outcome'] }
                if ($operation['error'] -is [string]) { $record['operationError'] = $operation['error'] }
                $settled = Test-VLiteS8SafetyProbeSame $operation['outcome'] 'Succeeded'
            }
        }
        if ($null -ne $failure) { $record['error'] = $failure.Exception.Message }
        # A 5xx (a gateway timeout, say) is an answer that leaves the write's outcome unknown, like no answer at all.
        $unknown = $null -ne $failure -or $null -eq $status -or $status -ge 500
        $record['unknownOutcome'] = ($unknown -or -not $settled)
        $after = Read-VLiteS8SafetyProbeState $Target $Seams
        $changes = [Collections.Generic.List[string]]::new()
        if (-not $after.readable) {
            $changes.Add('readback')
        } else {
            $comparables = @((Get-VLiteS8SafetyProbeComparable $Target.type $before.document), (Get-VLiteS8SafetyProbeComparable $Target.type $after.document))
            if (-not [string]::Equals($comparables[1], $comparables[0], [StringComparison]::Ordinal)) { $changes.Add('document') }
            # M10: where the comparables differ, paths only, so a stop names its cause; nothing read after, nothing named.
            $paths = Get-VLiteS8SafetyProbeChangedPaths $comparables[0] $comparables[1]
            $record['changedPaths'] = $paths.paths
            $record['changedPathsTruncated'] = $paths.truncated
            if ($null -ne $before.createdAt -and -not [string]::Equals($after.createdAt, $before.createdAt, [StringComparison]::Ordinal)) { $changes.Add('createdAt') }
            if ([string]::Equals($Target.type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) {
                if (-not [string]::Equals($after.latestRevisionName, $before.latestRevisionName, [StringComparison]::Ordinal)) { $changes.Add('latestRevisionName') }
                if ($after.listCount -ne [int]$before.listCount) { $changes.Add('revisionCount') }
            }
            if ([string]::Equals($Target.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and $after.listCount -ne [int]$before.listCount) { $changes.Add('executionCount') }
        }
        $ignored = $null -ne $status -and $status -ge 200 -and $status -le 299
        $outcome = 'inconclusive'
        if ($changes.Count -gt 0) { $outcome = 'not honoured with effect' }
        elseif ($null -ne $failure -or $null -eq $status) { $outcome = 'inconclusive' }
        elseif ([string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $outcome = 'answer' }
        elseif ($status -eq 412) { $outcome = 'honoured' }
        elseif ($ignored) { $outcome = 'ignored' }
        $record['beforeSha256'] = $before.sha256
        $record['afterStatus'] = $after.status
        $record['afterSha256'] = $after.sha256
        if ([string]::Equals($Target.type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) {
            $record['latestRevisionNameBefore'] = $before.latestRevisionName
            $record['latestRevisionNameAfter'] = $after.latestRevisionName
            $record['revisionCountBefore'] = $before.listCount
            $record['revisionCountAfter'] = $after.listCount
        }
        if ([string]::Equals($Target.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal)) {
            $record['executionCountBefore'] = $before.listCount
            $record['executionCountAfter'] = $after.listCount
            $record['countNote'] = $script:VLiteS8SafetyProbeJobNote
        }
        $record['changes'] = [string[]]$changes.ToArray()
        $record['outcome'] = $outcome
        $null = & $Seams.Persist $record
        if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop }
        if ($null -ne $failure) { throw $failure }
        if ($unknown -or -not $settled) { throw $script:VLiteS8SafetyProbeUnknown }
    } catch { Revoke-VLiteS8ProbeEligibility $Eligibility; throw }
    return $record
}

function Format-VLiteS8SafetyCell($Values) {
    if ($Values.Count -eq 0) { return $script:VLiteS8SafetyUnverified }
    return 'rehearsal: ' + (@($Values) -join ' and ')
}

function Format-VLiteS8SafetyProbeCell($Probes, [string]$Type, [string]$Kind) {
    $probe = @($Probes | Where-Object { [string]::Equals($_['type'], $Type, [StringComparison]::Ordinal) -and [string]::Equals($_['kind'], $Kind, [StringComparison]::Ordinal) })
    if ($probe.Count -eq 0) { return $script:VLiteS8SafetyUnverified }
    $answer = 'no answer'
    if ($null -ne $probe[0]['skipped']) { $answer = 'not sent' }
    elseif ($null -ne $probe[0]['status']) { $answer = ('HTTP ' + $probe[0]['status'] + ' ' + $probe[0]['errorCode']).TrimEnd() }
    return 'rehearsal: ' + $script:VLiteS8SafetyProbeLabels[$probe[0]['outcome']] + " ($answer)"
}

function ConvertTo-VLiteS8SafetyTableRows($Ledger, $ProbeRecords) {
    # The safety table's rows, each column from its own source. A cell is 'rehearsal: ' and what the run observed
    # (distinct values in ordinal order, joined by ' and '), or 'unverified (offline)' when it observed nothing.
    # The ledger is every record the run appended, each file in order (phase 1's and phase 2's, either first), or
    # Read-VLiteS8Ledger's latest records, which show less: S2 clears a create's operation header once it is confirmed.
    $records = @(foreach ($record in $Ledger) { $record })
    $index = 0
    foreach ($record in $records) {
        $index++
        try { Assert-VLiteS8LedgerRecord $record "ledger record $index" } catch { throw 's8_probe_refused: ledger' }
    }
    $probes = @(foreach ($probe in $ProbeRecords) { $probe })
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($probe in $probes) {
        if ($probe -isnot [Collections.IDictionary] -or -not [string]::Equals($probe['schema'], $script:VLiteS8SafetyProbeSchema, [StringComparison]::Ordinal) -or
            [Array]::IndexOf($script:VLiteS8SafetyProbeTypes, [string]$probe['type']) -lt 0 -or [Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeHeaders.Keys), [string]$probe['kind']) -lt 0 -or
            [Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeLabels.Keys), [string]$probe['outcome']) -lt 0 -or
            ($null -ne $probe['status'] -and $probe['status'] -isnot [int] -and $probe['status'] -isnot [long]) -or
            ($null -ne $probe['errorCode'] -and $probe['errorCode'] -isnot [string]) -or ($null -ne $probe['skipped'] -and $probe['skipped'] -isnot [string]) -or
            -not $seen.Add($probe['type'] + '|' + $probe['kind'])) {
            throw 's8_probe_refused: records'
        }
    }
    # Each operation's records in order, keyed by its plan as well: phase 1's registry create and phase 2's import share
    # the operation ID.
    $operations = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)
    $order = [Collections.Generic.List[string]]::new()
    foreach ($record in $records) {
        $key = $record.planSha256 + '|' + $record.operationId
        if (-not $operations.ContainsKey($key)) { $operations[$key] = [Collections.Generic.List[object]]::new(); $order.Add($key) }
        $operations[$key].Add($record)
    }
    $rows = [Collections.Generic.List[object]]::new()
    foreach ($type in $script:VLiteS8SafetyProbeTypes) {
        $accepts = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        $systemData = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        $genuine = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        $deleteHeader = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        $createKinds = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        $deleteKinds = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
        foreach ($key in $order) {
            $history = $operations[$key]
            if (-not [string]::Equals($history[0].resourceType, $type, [StringComparison]::Ordinal)) { continue }
            $put = [string]::Equals($history[0].requestMethod, 'PUT', [StringComparison]::Ordinal)
            $dispatched = $false
            $kind = $false
            foreach ($record in $history) {
                # A readback the run resolved, a create's or the import's, proved ownership by systemData or markers only.
                if ([string]::Equals($record.ownershipProof, 'systemData', [StringComparison]::Ordinal)) { $null = $systemData.Add('yes') }
                elseif ([string]::Equals($record.ownershipProof, 'markers-only', [StringComparison]::Ordinal)) { $null = $systemData.Add('no') }
                if ($put) {
                    # The create PUT carries If-None-Match: *. Confirmed (or deleted since) or answered with an operation
                    # header, it was accepted; Resolve-VLiteS8Operation proves systemData on a create only if createdAt
                    # == lastModifiedAt; and Dispatched then Confirmed with no header between is a create without one.
                    if ([Array]::IndexOf([string[]]@('Confirmed', 'Absent'), [string]$record.result) -ge 0 -or $null -ne $record.operationKind) { $null = $accepts.Add('yes') }
                    if ([string]::Equals($record.ownershipProof, 'systemData', [StringComparison]::Ordinal)) { $null = $genuine.Add('yes') }
                    if ($null -ne $record.operationKind) { $null = $createKinds.Add($record.operationKind); $kind = $true }
                    if ([string]::Equals($record.result, 'Dispatched', [StringComparison]::Ordinal)) { $dispatched = $true }
                    elseif ([string]::Equals($record.result, 'Confirmed', [StringComparison]::Ordinal) -and $dispatched -and -not $kind) { $null = $createKinds.Add('none') }
                }
                # An accepted DELETE journals its operation header's kind, or none (New-VLiteS8AcceptedCallback).
                if ($record.deleteAccepted -eq $true) {
                    if ($null -ne $record.deleteOperationKind) { $null = $deleteHeader.Add('yes'); $null = $deleteKinds.Add($record.deleteOperationKind) }
                    else { $null = $deleteHeader.Add('no'); $null = $deleteKinds.Add('none') }
                }
            }
        }
        $kinds = $script:VLiteS8SafetyUnverified
        if ($createKinds.Count -gt 0 -or $deleteKinds.Count -gt 0) {
            $parts = foreach ($pair in @(@('create', $createKinds), @('DELETE', $deleteKinds))) {
                if ($pair[1].Count -eq 0) { $pair[0] + ' ' + $script:VLiteS8SafetyUnverified } else { $pair[0] + ' ' + (@($pair[1]) -join ' and ') }
            }
            $kinds = 'rehearsal: ' + ($parts -join '; ')
        }
        $cells = @((Format-VLiteS8SafetyCell $accepts), (Format-VLiteS8SafetyProbeCell $probes $type 'IfNoneMatch'),
            (Format-VLiteS8SafetyProbeCell $probes $type 'IfMatch'), (Format-VLiteS8SafetyCell $systemData), (Format-VLiteS8SafetyCell $genuine),
            (Format-VLiteS8SafetyCell $deleteHeader), $kinds)
        $row = [ordered]@{ $script:VLiteS8SafetyTableTypeColumn = $type }
        for ($i = 0; $i -lt $cells.Count; $i++) { $row[$script:VLiteS8SafetyTableColumns[$i]] = $cells[$i] }
        $rows.Add($row)
    }
    return ,$rows.ToArray()
}
