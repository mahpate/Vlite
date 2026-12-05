#Requires -Version 5.1
<#
Rehearsal slice R1: the S8 safety probes (dd009-s8-safety.md, "Live verification still required", subsection "The
rehearsal's safety probes"). Probes run after the planned stop and before cleanup. After an unplanned stop no probe
runs: the run goes straight to export, cleanup and postflight. This
module chooses the targets, derives the identical body, runs one probe and turns the ledgers and probe records into
the safety table's rows. Every cell it fills is labelled rehearsal and counts toward no gate or row.

Seams only: ArmGet(path) -> @{ status; bytes }, ArmList(path) -> items, ArmProbePut(id, headerName, headerValue,
bodyBytes) -> @{ status; bytes; errorCode } and Persist(record) are the caller's. This module builds no sender; the
transport behind the seams names the S8 subscription, and every path here is an exact ID under $script:VLiteS8Root.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }

# The safety table's rows, in its order: one target of each type.
$script:VLiteS8SafetyProbeTypes = @('Microsoft.ContainerRegistry/registries', 'Microsoft.ManagedIdentity/userAssignedIdentities',
    'Microsoft.Storage/storageAccounts', 'Microsoft.Storage/storageAccounts/blobServices/containers',
    'Microsoft.Authorization/roleAssignments', 'Microsoft.App/containerApps', 'Microsoft.App/jobs')
$script:VLiteS8SafetyTableTypeColumn = 'ARM type created by the harness'
$script:VLiteS8SafetyTableColumns = @('accepts the conditional headers without an error', 'honours If-None-Match', 'honours If-Match',
    'returns systemData', 'createdAt == lastModifiedAt on a genuine create', 'returns an operation header on DELETE',
    'operation header kind on create and DELETE (S1)')
# The identical body is the readback less exactly these members, each spelled exactly so (a dot is one level down), and
# nothing else: the one place the rule lives.
$script:VLiteS8SafetyProbeDropped = @('id', 'name', 'type', 'etag', 'systemData', 'properties.provisioningState')
# What ARM stamps on any accepted write; a change to anything else is an effect.
$script:VLiteS8SafetyProbeStamps = @('systemData', 'etag')
# Each kind's one header: If-None-Match * on an existing resource, If-Match with an ETag no resource has.
$script:VLiteS8SafetyProbeHeaders = [ordered]@{ IfNoneMatch = @('If-None-Match', '*'); IfMatch = @('If-Match', '"vlite-s8-probe-mismatch"') }
# Each outcome and its label in the table.
$script:VLiteS8SafetyProbeLabels = [ordered]@{ 'honoured' = 'yes'; 'not honoured' = 'no'; 'not honoured with effect' = 'no, with effect'
    'inconclusive' = 'inconclusive'; 'answer' = 'answer' }
$script:VLiteS8SafetyProbeSchema = 'vlite.s8-safety-probe/1'
$script:VLiteS8SafetyProbeJobNote = 'Microsoft.App/jobs has no revisions: its execution count is recorded instead'
$script:VLiteS8SafetyProbeStop = 's8_probe_stop: a safety probe changed a run-owned resource beyond systemData and etag; the run stops, with its record written'
$script:VLiteS8SafetyUnverified = 'unverified (offline)'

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
        $targets.Add([ordered]@{ type = $type; id = $entry.id; operationId = $latest.operationId; planSha256 = $creationPlan
            bodySha256 = $latest.desiredBodySha256; createdAt = $latest.createdAt })
    }
    return ,$targets.ToArray()
}

function New-VLiteS8SafetyProbeSeams {
    param([scriptblock]$Transport, [scriptblock]$Persist)
    if ($null -eq $Transport -or $null -eq $Persist) { throw 's8_probe_refused: seams' }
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
        ArmProbePut = {
            param($Id, $HeaderName, $HeaderValue, $BodyBytes)
            $answer = & $Transport @{ action = 'ProbePut'; method = 'PUT'; id = $Id; headerName = $HeaderName
                headerValue = $HeaderValue; bodyBytes = $BodyBytes; subscriptionId = $subscription; resourceGroup = $group }
            return @{ status = $answer.status; bytes = $answer.bytes; errorCode = $answer.errorCode }
        }.GetNewClosure()
        Persist = { param($Record) $null = & $Persist $Record }.GetNewClosure()
    }
}

function Invoke-VLiteS8SafetyProbes {
    param($Plan, $Ledger, $Seams)
    $records = [Collections.Generic.List[object]]::new()
    foreach ($target in (Get-VLiteS8SafetyProbeTargets $Plan $Ledger)) {
        foreach ($kind in @('IfNoneMatch', 'IfMatch')) {
            $records.Add((Invoke-VLiteS8SafetyProbe $target $kind $Seams))
        }
    }
    return ,$records.ToArray()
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

function Get-VLiteS8SafetyProbeBody([string]$Type, $ReadbackBytes) {
    # The identical body (coordinator condition): the confirmed readback's own bytes less exactly the dropped members,
    # every other member and value as read back, in canonical form (UTF-8, no BOM). A secret the readback lacks stays
    # absent: nothing is added.
    $document = ConvertFrom-VLiteS8SafetyProbeReadback $Type $ReadbackBytes
    foreach ($path in $script:VLiteS8SafetyProbeDropped) {
        $segments = $path.Split([char]'.')
        $parent = $document
        for ($i = 0; $i -lt [int]($segments.Count - 1) -and $null -ne $parent; $i++) {
            $key = Get-VLiteS8SafetyProbeKey $parent $segments[$i]
            $parent = if ($null -ne $key -and $parent[$key] -is [Collections.IDictionary]) { $parent[$key] } else { $null }
        }
        if ($null -ne $parent) {
            $key = Get-VLiteS8SafetyProbeKey $parent $segments[$segments.Count - 1]
            if ($null -ne $key) { $parent.Remove($key) }
        }
    }
    return ,([Text.UTF8Encoding]::new($false).GetBytes((ConvertTo-VLiteS8Canonical $document)))
}

function Test-VLiteS8SafetyProbeTarget($Target) {
    # A target as Get-VLiteS8SafetyProbeTargets returns it: an exact S8 ID of its type, no original and no driver step job.
    if ($Target -isnot [Collections.IDictionary] -or -not [string]::Equals((Get-VLiteS8SortedKeys $Target), 'bodySha256,createdAt,id,operationId,planSha256,type', [StringComparison]::Ordinal)) {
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
    return ($null -eq $Target['createdAt'] -or $Target['createdAt'] -is [string])
}

function Read-VLiteS8SafetyProbeState($Target, $Seams) {
    # One readback: the exact GET (its status, its bytes' hash, its document and systemData.createdAt) and, for an app,
    # latestRevisionName and its revisions, for a job its executions. Readable only if every part is; a part that
    # fails keeps what was read before it.
    $state = @{ readable = $false; status = $null; bytes = $null; sha256 = $null; document = $null; createdAt = $null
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

function Test-VLiteS8SafetyProbeOwned($Target, $State) {
    # The readback before is the target's own: the markers its create left (Get-VLiteS8ArmMarkers) and, where the
    # ledger recorded one, the same incarnation (systemData.createdAt).
    if (-not $State.readable) { return $false }
    try { $markers = Get-VLiteS8ArmMarkers $Target.type $State.document (ConvertTo-VLiteS8ArmTags $State.document['tags']) } catch { return $false }
    if (-not [string]::Equals($markers.operationId, $Target.operationId, [StringComparison]::Ordinal) -or -not [string]::Equals($markers.planSha256, $Target.planSha256, [StringComparison]::Ordinal) -or
        -not [string]::Equals($markers.bodySha256, $Target.bodySha256, [StringComparison]::Ordinal)) { return $false }
    return ($null -eq $Target.createdAt -or [string]::Equals($State.createdAt, $Target.createdAt, [StringComparison]::Ordinal))
}

function Get-VLiteS8SafetyProbeComparable($Document) {
    # A readback less ARM's stamps, canonical: what two readbacks compare.
    $copy = [Collections.Hashtable]::new([StringComparer]::Ordinal)
    foreach ($key in @($Document.PSBase.Keys)) { if ([Array]::IndexOf($script:VLiteS8SafetyProbeStamps, [string]$key) -lt 0) { $copy[[string]$key] = $Document[$key] } }
    return (ConvertTo-VLiteS8Canonical $copy)
}

function Invoke-VLiteS8SafetyProbe($Target, [string]$Kind, $Seams) {
    # One probe: the readback before (which must be the target's own, or nothing is sent), one PUT of the identical body
    # with the kind's one header, the readback after, then the record, written before anything else happens. A change
    # beyond systemData and etag (or a readback after that can't be read) is "not honoured with effect": the record,
    # then the pinned stop. Otherwise 412 is honoured, 2xx not honoured, and anything else, no answer included,
    # inconclusive; a role assignment's answer is recorded as it is (answer).
    if ($Seams -isnot [Collections.IDictionary]) { throw 's8_probe_refused: seams' }
    foreach ($name in @('ArmGet', 'ArmList', 'ArmProbePut', 'Persist')) { if ($Seams[$name] -isnot [scriptblock]) { throw 's8_probe_refused: seams' } }
    if ([Array]::IndexOf([string[]]@($script:VLiteS8SafetyProbeHeaders.Keys), $Kind) -lt 0) { throw 's8_probe_refused: kind' }
    if (-not (Test-VLiteS8SafetyProbeTarget $Target)) { throw 's8_probe_refused: target' }
    $header = $script:VLiteS8SafetyProbeHeaders[$Kind]
    $before = Read-VLiteS8SafetyProbeState $Target $Seams
    if (-not (Test-VLiteS8SafetyProbeOwned $Target $before)) { throw 's8_probe_refused: readback' }
    $body = Get-VLiteS8SafetyProbeBody $Target.type $before.bytes
    # No answer (the seam threw, or answered no status) leaves status null: the readback after decides.
    $answer = $null
    $refusal = $null
    try { $answer = & $Seams.ArmProbePut $Target.id $header[0] $header[1] $body } catch {
        $answer = $null
        if ($_.Exception.Message.StartsWith('s8_probe_refused', [StringComparison]::Ordinal)) { $refusal = $_ }
    }
    $status = $null
    $errorCode = $null
    $answerSha256 = $null
    if ($answer -is [Collections.IDictionary] -and $answer['status'] -is [int]) {
        $status = $answer['status']
        if ($answer['errorCode'] -is [string]) { $errorCode = $answer['errorCode'] }
        if ($answer['bytes'] -is [byte[]]) { $answerSha256 = Get-VLiteS8Sha256 $answer['bytes'] }
    }
    $after = Read-VLiteS8SafetyProbeState $Target $Seams
    $changes = [Collections.Generic.List[string]]::new()
    if (-not $after.readable) {
        $changes.Add('readback')
    } else {
        if (-not [string]::Equals((Get-VLiteS8SafetyProbeComparable $after.document), (Get-VLiteS8SafetyProbeComparable $before.document), [StringComparison]::Ordinal)) { $changes.Add('document') }
        if ($null -ne $before.createdAt -and -not [string]::Equals($after.createdAt, $before.createdAt, [StringComparison]::Ordinal)) { $changes.Add('createdAt') }
        if ([string]::Equals($Target.type, 'Microsoft.App/containerApps', [StringComparison]::Ordinal)) {
            if (-not [string]::Equals($after.latestRevisionName, $before.latestRevisionName, [StringComparison]::Ordinal)) { $changes.Add('latestRevisionName') }
            if ($after.listCount -ne [int]$before.listCount) { $changes.Add('revisionCount') }
        }
        if ([string]::Equals($Target.type, 'Microsoft.App/jobs', [StringComparison]::Ordinal) -and $after.listCount -ne [int]$before.listCount) { $changes.Add('executionCount') }
    }
    $outcome = 'inconclusive'
    if ($changes.Count -gt 0) { $outcome = 'not honoured with effect' }
    elseif ([string]::Equals($Target.type, 'Microsoft.Authorization/roleAssignments', [StringComparison]::Ordinal)) { $outcome = 'answer' }
    elseif ($status -eq 412) { $outcome = 'honoured' }
    elseif ($null -ne $status -and $status -ge 200 -and $status -le 299) { $outcome = 'not honoured' }
    $record = [ordered]@{ schema = $script:VLiteS8SafetyProbeSchema; type = $Target.type; id = $Target.id; kind = $Kind
        headerName = $header[0]; headerValue = $header[1]; probeBodySha256 = (Get-VLiteS8Sha256 $body); status = $status
        errorCode = $errorCode; answerSha256 = $answerSha256; beforeSha256 = $before.sha256; afterStatus = $after.status
        afterSha256 = $after.sha256; latestRevisionNameBefore = $null; latestRevisionNameAfter = $null; revisionCountBefore = $null
        revisionCountAfter = $null; executionCountBefore = $null; executionCountAfter = $null; countNote = $null
        changes = [string[]]$changes.ToArray(); outcome = $outcome }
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
    $null = & $Seams.Persist $record
    if ($changes.Count -gt 0) { throw $script:VLiteS8SafetyProbeStop }
    if ($null -ne $refusal) { throw $refusal }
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
    if ($null -ne $probe[0]['status']) { $answer = ('HTTP ' + $probe[0]['status'] + ' ' + $probe[0]['errorCode']).TrimEnd() }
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
            ($null -ne $probe['errorCode'] -and $probe['errorCode'] -isnot [string]) -or -not $seen.Add($probe['type'] + '|' + $probe['kind'])) {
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
