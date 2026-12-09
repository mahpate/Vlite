#Requires -Version 5.1
<#
DD-009 S8 D9 step: decision 41's B-D9 part 2. D9's acceptance runs as the post-checkpoint request step d9
(dd009-d9-v1-values.md, sections B to E): tenant-deployment d9-accept in its pre-created job, its values in its request.
The step checks the candidate against every trusted input of that request (section D) before any write, and retains the
candidate once. Then, for at most the plan's d9 pool, each attempt collects a FRESH seed-preflight C4 live packet (B
consumes each one), retains it, builds the values and, if the packet is fresh by the step's clock (batch 80: at most
180 s past its observed_from), runs the request step (Invoke-VLiteS8RequestStep, s8-driver-steps.ps1), which publishes
the request and starts the job at its next n; a stale packet is collected again, at most twice, with no n consumed.
S5's d9-accept contract (2026-12-04) classifies each attempt. dd009-s8-d9-step.md describes it.

Get-VLiteS8D9StepCandidate Candidate          -> the candidate's bytes and record, G's digest, G's key and its stem
New-VLiteS8D9StepValues ...                   -> d9's values {c4_packet, candidate, expected_candidate_digest, idempotency_key}
New-VLiteS8D9StepReader Channel NotBeforeUtc Retention -> the ReadOutput: the one marker line the final status calls for
Get-VLiteS8D9StepOutcome Result Anchors       -> one attempt under the contract: accepted, retry or defect
Invoke-VLiteS8D9Step ...                      -> the step: the acceptance and its attempts, or a stop

It imports only s8-d9-candidate.ps1 (G's key, and through it the C4 module). qualify-disposable-writer.ps1 is to load
this module, so neither it nor s8-driver-steps.ps1 is imported: the request step is injected, and by default it is
Invoke-VLiteS8RequestStep, resolved when the step runs. Refusals throw `s8_d9_step_refused: <rule>` before the write
they guard; stops throw `s8_d9_step_stopped: <outcome> (<reason>) ...`. Neither echoes a value or an output line.
#>
if (-not (Test-Path Function:\New-VLiteS8D9Candidate)) { . (Join-Path $PSScriptRoot 's8-d9-candidate.ps1') }

# S5's d9-accept contract (2026-12-04; amendment 2 of dd009-d9-v1-values.md), in ONE table, the one place to edit:
# - Exit 0 is the execution's final status Succeeded. It calls for the accepted marker line, any other status for the
#   refused one, and the reader asks for that one marker alone. A line is "<marker> <JCS>" whose schema is the marker,
#   with exactly these members.
# - A row is [status, what was read, outcome, an exhausted pool's stop]. status is Succeeded or * (any other). What was
#   read: acceptance (an accepted line that verifies), unverified acceptance (one that fails parsing or verification),
#   pending (no line within the log bound), refused <code> (a refused line that verifies; refused * is any other code)
#   or unreadable refusal (a refused line that fails parsing or verification, whose code is not taken). The first row
#   that matches decides, and a result no row matches is a defect.
# - A retry takes the next n, a fresh live packet and the same candidate, digest and key. A defect stops the run, never
#   retried.
$script:VLiteS8D9StepContract = [ordered]@{
    succeeded = 'Succeeded'
    acceptedMarker = 'vlite.dd009-d9-accepted/1'
    refusedMarker = 'vlite.dd009-d9-refused/1'
    acceptedMembers = @('accepted_at_unix_ms', 'byte_length', 'candidate_digest', 'etag', 'name', 'raw_sha256', 'schema', 'tenant_id')
    refusedMembers = @('code', 'schema', 'status')
    rows = @(
        @('Succeeded', 'acceptance', 'accepted', ''),
        @('Succeeded', 'unverified acceptance', 'defect', ''),
        @('Succeeded', 'pending', 'retry', 'exhausted'),
        @('*', 'refused invalid_arguments', 'defect', ''),
        @('*', 'refused drv_request_missing', 'defect', ''),
        @('*', 'refused drv_request_invalid', 'defect', ''),
        @('*', 'refused drv_request_mismatch', 'defect', ''),
        @('*', 'refused drv_request_consumed', 'defect', ''),
        @('*', 'refused drv_request_unavailable', 'retry', 'exhausted'),
        @('*', 'refused qualification_missing', 'retry', 'G-refused'),
        @('*', 'refused *', 'retry', 'exhausted'),
        @('*', 'unreadable refusal', 'retry', 'exhausted'),
        @('*', 'pending', 'retry', 'exhausted')
    )
}
# G's acceptance key (Get-VLiteS8D9AcceptanceKey): its 64-hex stem is d9's idempotency key.
$script:VLiteS8D9StepKeyPattern = '\Add009-d9/acceptances/([0-9a-f]{64})\.json\z'

function Stop-VLiteS8D9Step([string]$Rule) {
    throw "s8_d9_step_refused: $Rule"
}

function Test-VLiteS8D9StepSame($Left, $Right) {
    # One canonical form (C4's profile), compared ordinally. A value outside the profile is never the same.
    try { return [string]::Equals((ConvertTo-VLiteS8C4Canonical $Left), (ConvertTo-VLiteS8C4Canonical $Right), [StringComparison]::Ordinal) }
    catch { return $false }
}

function Test-VLiteS8D9StepRef($Ref) {
    # An ArtifactRef in d9's values (the addendum's section B), as G's artifact() and the request's own check admit it:
    # exactly its members, objects/<raw SHA-256>, 1 byte to 1 MiB, application/json, and an ETag of 1 to 128 visible
    # ASCII characters as its retention revision.
    return ((Test-VLiteS8D9Members $Ref @('name', 'raw_sha256', 'byte_length', 'media_type', 'retention_revision')) -and
        (Test-VLiteS8D9Text $Ref['raw_sha256'] '\A[0-9a-f]{64}\z') -and $Ref['name'] -is [string] -and
        [string]::Equals($Ref['name'], "objects/$($Ref['raw_sha256'])", [StringComparison]::Ordinal) -and
        (Test-VLiteS8D9Count $Ref['byte_length'] 1) -and $Ref['byte_length'] -le [long]$script:VLiteS8D9MaxRecord -and
        $Ref['media_type'] -is [string] -and [string]::Equals($Ref['media_type'], 'application/json', [StringComparison]::Ordinal) -and
        (Test-VLiteS8D9Text $Ref['retention_revision'] '\A[\x21-\x7e]{1,128}\z'))
}

function Copy-VLiteS8D9StepRef($Ref) {
    return [ordered]@{ byte_length = [long]$Ref['byte_length']; media_type = [string]$Ref['media_type']; name = [string]$Ref['name']
        raw_sha256 = [string]$Ref['raw_sha256']; retention_revision = [string]$Ref['retention_revision'] }
}

function Get-VLiteS8D9StepCandidate($Candidate) {
    # The candidate as d9-accept reads it (the addendum's section C): 1 byte to 1 MiB of strict UTF-8 in G's restricted
    # profile, canonical, of G's candidate schema; G's candidate digest of exactly those bytes; G's acceptance key of its
    # binding, and that key's 64-hex stem, the idempotency key. Candidate is New-VLiteS8D9Candidate's result, whose digest
    # and idempotency key must then be these, or the candidate's bytes alone.
    $result = $Candidate -is [Collections.IDictionary]
    $bytes = $Candidate
    if ($result) { $bytes = $Candidate['bytes'] }
    if ($bytes -isnot [byte[]]) { Stop-VLiteS8D9Step 'candidate' }
    $record = $null
    if ($bytes.Length -ge 1 -and $bytes.Length -le $script:VLiteS8D9MaxRecord) {
        try {
            $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes)
            $decoded = ConvertFrom-VLiteS8Json $text
            Assert-VLiteS8S7Profile $decoded
            if ($decoded -is [Collections.IDictionary] -and [string]::Equals((ConvertTo-VLiteS8C4Canonical $decoded), $text, [StringComparison]::Ordinal) -and
                $decoded['schema'] -is [string] -and [string]::Equals($decoded['schema'], $script:VLiteS8D9CandidateSchema, [StringComparison]::Ordinal)) {
                $record = $decoded
            }
        } catch { $record = $null }
    }
    if ($null -eq $record) { Stop-VLiteS8D9Step 'candidate bytes' }
    $digest = [ordered]@{ algorithm = 'sha256'; domain = $script:VLiteS8D9CandidateSchema
        value = (Get-VLiteS8C4Digest $script:VLiteS8D9CandidateSchema $bytes) }
    $key = ''
    try { $key = [string](Get-VLiteS8D9AcceptanceKey $record['binding']) } catch { $key = '' }
    $match = [regex]::Match($key, $script:VLiteS8D9StepKeyPattern)
    if (-not $match.Success) { Stop-VLiteS8D9Step 'acceptance key' }
    $stem = $match.Groups[1].Value
    if ($result) {
        if (-not (Test-VLiteS8D9StepSame $Candidate['digest'] $digest)) { Stop-VLiteS8D9Step 'expected_candidate_digest' }
        if ($Candidate['idempotency_key'] -isnot [string] -or -not [string]::Equals($Candidate['idempotency_key'], $stem, [StringComparison]::Ordinal)) {
            Stop-VLiteS8D9Step 'idempotency_key'
        }
    }
    return [ordered]@{ bytes = $bytes; candidate = $record; digest = $digest; acceptance_key = $key; idempotency_key = $stem }
}

function New-VLiteS8D9StepValues {
    # d9's values (the addendum's section C), each anchored to its trusted input (section D) as d9-accept checks it, so a
    # mismatch refuses here, before any write, never as the product's 409 drv_request_mismatch:
    # - tenant_id: the plan's tenant (the job's --tenant) is candidate.binding.scope.tenant_id;
    # - run_id: the plan's run is candidate.binding.run_id;
    # - binding_digest: the campaign binding the request step digests is candidate.binding, and its C4 tagged digest is
    #   candidate.c4.binding_digest;
    # - expected_candidate_digest and idempotency_key: G's digest of the candidate's bytes and the stem of G's key.
    # CandidateRef must name exactly the candidate's bytes; LiveRef is the fresh live packet's reference.
    param($Candidate, $CandidateRef, $LiveRef, $RunId, $TenantId, $Binding)
    $info = Get-VLiteS8D9StepCandidate $Candidate
    $bound = $info.candidate.binding
    if ($TenantId -isnot [string] -or $TenantId -cnotmatch '\A[0-9a-f]{32}\z' -or $bound.scope.tenant_id -isnot [string] -or
        -not [string]::Equals($TenantId, $bound.scope.tenant_id, [StringComparison]::Ordinal)) { Stop-VLiteS8D9Step 'tenant_id' }
    if ($RunId -isnot [string] -or $RunId -cnotmatch '\A[0-9a-f]{12}\z' -or $bound.run_id -isnot [string] -or
        -not [string]::Equals($RunId, $bound.run_id, [StringComparison]::Ordinal)) { Stop-VLiteS8D9Step 'run_id' }
    if ($Binding -isnot [Collections.IDictionary] -or -not (Test-VLiteS8D9StepSame $Binding $bound)) { Stop-VLiteS8D9Step 'binding' }
    $digest = $null
    try { $digest = Get-VLiteS8C4Tagged 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Binding) } catch { $digest = $null }
    if (-not (Test-VLiteS8D9StepSame $digest $info.candidate.c4.binding_digest)) { Stop-VLiteS8D9Step 'binding_digest' }
    if (-not (Test-VLiteS8D9StepRef $CandidateRef) -or
        -not [string]::Equals($CandidateRef['raw_sha256'], (Get-VLiteS8Sha256 $info.bytes), [StringComparison]::Ordinal) -or
        $CandidateRef['byte_length'] -ne $info.bytes.Length) { Stop-VLiteS8D9Step 'candidate ref' }
    if (-not (Test-VLiteS8D9StepRef $LiveRef)) { Stop-VLiteS8D9Step 'c4_packet' }
    return [ordered]@{ c4_packet = (Copy-VLiteS8D9StepRef $LiveRef); candidate = (Copy-VLiteS8D9StepRef $CandidateRef)
        expected_candidate_digest = $info.digest; idempotency_key = $info.idempotency_key }
}

function New-VLiteS8D9StepReader($Channel, $NotBeforeUtc, $Retention) {
    # The d9 step's ReadOutput under S5's contract: the one marker line its execution's final status calls for (accepted for
    # Succeeded, refused otherwise), read through the log channel (Read-VLiteS8StepOutput, s8-log-channel.ps1) for the job
    # named by the last segment of the result's job ID and its execution, from NotBeforeUtc, a UTC time captured just
    # before the request step, with the query and its deciding response retained. The read is returned as it is:
    # @{ status = Found|Pending; lines = marker -> line; query; response; attempts }. The closure carries what it calls,
    # since it runs where this file's functions and script variables are out of scope.
    $read = ${function:Read-VLiteS8StepOutput}
    if ($null -eq $read -or $NotBeforeUtc -isnot [DateTime] -or [int]$NotBeforeUtc.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8D9Step 'reader' }
    $succeeded = [string]$script:VLiteS8D9StepContract.succeeded
    $accepted = [string]$script:VLiteS8D9StepContract.acceptedMarker
    $refused = [string]$script:VLiteS8D9StepContract.refusedMarker
    return {
        param($Result)
        $marker = $refused
        if ($Result.status -is [string] -and [string]::Equals($Result.status, $succeeded, [StringComparison]::Ordinal)) { $marker = $accepted }
        $job = [string]$Result.job
        & $read $Channel $job.Substring($job.LastIndexOf([char]'/') + 1) $Result.execution @($marker) $NotBeforeUtc $Retention
    }.GetNewClosure()
}

function ConvertFrom-VLiteS8D9StepLine($Line, [string]$Marker) {
    # One "<marker> <JCS>" line (ConvertFrom-VLiteS8C4MarkerLine: printable ASCII, at most 16 KiB, canonical, its schema
    # the marker), or $null. Its refusal is never echoed.
    try { return (ConvertFrom-VLiteS8C4MarkerLine $Line $Marker) } catch { return $null }
}

function Test-VLiteS8D9StepAccepted($Value, $Anchors) {
    # S5's accepted line: exactly its members, the acceptance this request is for (the operations root, then G's key of the
    # idempotency key), the request's candidate digest and the plan's tenant.
    $contract = $script:VLiteS8D9StepContract
    return ((Test-VLiteS8D9Members $Value $contract.acceptedMembers) -and (Test-VLiteS8D9Count $Value['accepted_at_unix_ms'] 1) -and
        (Test-VLiteS8D9Count $Value['byte_length'] 1) -and $Value['byte_length'] -le [long]$script:VLiteS8D9MaxRecord -and
        (Test-VLiteS8D9StepSame $Value['candidate_digest'] $Anchors.candidate_digest) -and
        (Test-VLiteS8D9Text $Value['etag'] '\A[\x21-\x7e]{1,128}\z') -and
        $Value['name'] -is [string] -and [string]::Equals($Value['name'], [string]$Anchors.name, [StringComparison]::Ordinal) -and
        (Test-VLiteS8D9Text $Value['raw_sha256'] '\A[0-9a-f]{64}\z') -and
        $Value['schema'] -is [string] -and [string]::Equals($Value['schema'], [string]$contract.acceptedMarker, [StringComparison]::Ordinal) -and
        $Value['tenant_id'] -is [string] -and [string]::Equals($Value['tenant_id'], [string]$Anchors.tenant_id, [StringComparison]::Ordinal))
}

function Test-VLiteS8D9StepRefused($Value) {
    # S5's refused line: exactly its members, a code of [a-z0-9_]{1,64} and an HTTP error status, 400 to 599.
    $contract = $script:VLiteS8D9StepContract
    return ((Test-VLiteS8D9Members $Value $contract.refusedMembers) -and (Test-VLiteS8D9Text $Value['code'] '\A[a-z0-9_]{1,64}\z') -and
        $Value['schema'] -is [string] -and [string]::Equals($Value['schema'], [string]$contract.refusedMarker, [StringComparison]::Ordinal) -and
        ($Value['status'] -is [int] -or $Value['status'] -is [long]) -and $Value['status'] -ge 400 -and $Value['status'] -le 599)
}

function Get-VLiteS8D9StepOutcome($Result, $Anchors) {
    # One attempt under S5's contract (the table above), from Invoke-VLiteS8RequestStep's result: its final status, its n
    # (one digit), and the reader's read of the marker that status calls for. Anchors are the plan's tenant, the
    # acceptance's name and the request's candidate digest. A result or read of another shape matches no row: a
    # malformed result, a defect. Returns outcome, read, code (a refused line's), stop (an exhausted pool's name after
    # this attempt) and the acceptance record, never a line.
    $contract = $script:VLiteS8D9StepContract
    $status = '*'
    $read = 'malformed result'
    $code = $null
    $acceptance = $null
    $output = $null
    if ($Result -is [Collections.IDictionary] -and $Result['status'] -is [string] -and ($Result['n'] -is [int] -or $Result['n'] -is [long]) -and
        $Result['n'] -ge 0 -and $Result['n'] -le 9 -and $Result['output'] -is [Collections.IDictionary]) { $output = $Result['output'] }
    if ($null -ne $output) {
        $marker = [string]$contract.refusedMarker
        if ([string]::Equals($Result['status'], [string]$contract.succeeded, [StringComparison]::Ordinal)) {
            $status = [string]$contract.succeeded
            $marker = [string]$contract.acceptedMarker
        }
        $lines = $output['lines']
        $keys = @()
        if ($lines -is [Collections.IDictionary]) { $keys = @($lines.get_Keys()) }
        if ($output['status'] -is [string] -and [string]::Equals($output['status'], 'Pending', [StringComparison]::Ordinal) -and
            $lines -is [Collections.IDictionary] -and $keys.Count -eq 0) {
            $read = 'pending'
        } elseif ($output['status'] -is [string] -and [string]::Equals($output['status'], 'Found', [StringComparison]::Ordinal) -and
            $keys.Count -eq 1 -and $keys[0] -is [string] -and [string]::Equals($keys[0], $marker, [StringComparison]::Ordinal)) {
            $value = ConvertFrom-VLiteS8D9StepLine $lines[$marker] $marker
            if ([string]::Equals($status, [string]$contract.succeeded, [StringComparison]::Ordinal)) {
                $read = 'unverified acceptance'
                if ($null -ne $value -and (Test-VLiteS8D9StepAccepted $value $Anchors)) {
                    $read = 'acceptance'
                    $acceptance = [ordered]@{ name = $value['name']; etag = $value['etag']; raw_sha256 = $value['raw_sha256']
                        byte_length = $value['byte_length']; accepted_at_unix_ms = $value['accepted_at_unix_ms'] }
                }
            } else {
                $read = 'unreadable refusal'
                if ($null -ne $value -and (Test-VLiteS8D9StepRefused $value)) { $code = [string]$value['code']; $read = "refused $code" }
            }
        }
    }
    foreach ($row in $contract.rows) {
        if ([string]::Equals($row[0], $status, [StringComparison]::Ordinal) -and ([string]::Equals($row[1], $read, [StringComparison]::Ordinal) -or
            ([string]::Equals($row[1], 'refused *', [StringComparison]::Ordinal) -and $null -ne $code))) {
            return [ordered]@{ outcome = $row[2]; read = $read; code = $code; stop = $row[3]; acceptance = $acceptance }
        }
    }
    return [ordered]@{ outcome = 'defect'; read = $read; code = $code; stop = ''; acceptance = $null }
}

function Invoke-VLiteS8D9Step {
    # Decision 41's D9 step end to end (dd009-s8-d9-step.md). Everything that can refuse does so before any write: the
    # plan's d9 pool, the ledger, the retention and every callback, the reader, the request step, and every section-D
    # equality, through New-VLiteS8D9StepValues over dry references. Then the candidate is retained once. Each attempt, at
    # most the pool's, collects a FRESH seed-preflight C4 live packet (B consumes it), retains it, builds the values (the
    # same candidate artifact, digest and key every time: a regenerated candidate would collide with an acceptance an
    # unknown attempt may have published, and G would refuse it) and runs the request step, which publishes the request
    # at its next n and starts that job. S5's contract decides: accepted returns, a defect stops unretried, a retry goes
    # on. A throw from the request step (an Unknown start, a broken invariant) stops the run as it is. ReadOutput is the
    # suites' reader; without it each attempt reads through Channel from its clock's time just before the request step.
    # Result, when given, is filled as the step goes, so a caller that catches a stop holds the attempts made.
    # Batch 80 (coordinator ruling 3, 2026-12-09): immediately before each request step the attempt's live packet must be
    # fresh by its clock (Clock, or Channel's): at most 180 s past its observed_from (Get-VLiteS8C4LiveCheck,
    # s8-c4-evidence.ps1). A stale one is retained and recorded, then collected again with no n consumed: no request
    # published, no job started, at most twice more per attempt; then the run stops (stale), naming B's 300 s window. Each
    # collection's window and verdict is recorded on its attempt.
    param($Plan, $Ledger, $Candidate, $Binding, $Retention, [scriptblock]$CollectLive, [scriptblock]$Publish, [scriptblock]$Transport,
        [scriptblock]$Persist, $Channel, [scriptblock]$ReadOutput, [scriptblock]$RequestStep, [Collections.IDictionary]$Result,
        [scriptblock]$Clock)
    $definitions = @(@($Plan.requestSteps) | Where-Object { $_ -is [Collections.IDictionary] -and $_['step'] -is [string] -and
        [string]::Equals($_['step'], 'd9', [StringComparison]::Ordinal) })
    $pool = $null
    if ($definitions.Count -eq 1) { $pool = $definitions[0]['pool'] }
    if (($pool -isnot [int] -and $pool -isnot [long]) -or $pool -lt 1 -or $pool -gt 10) { Stop-VLiteS8D9Step 'plan' }
    if ($Ledger -isnot [Collections.Generic.List[object]]) { Stop-VLiteS8D9Step 'ledger' }
    if ($Retention -isnot [Collections.IDictionary] -or $Retention['Publish'] -isnot [scriptblock]) { Stop-VLiteS8D9Step 'retention' }
    if ($null -eq $CollectLive) { Stop-VLiteS8D9Step 'collector' }
    if ($null -eq $Publish -or $null -eq $Transport -or $null -eq $Persist) { Stop-VLiteS8D9Step 'request callbacks' }
    if ($null -eq $ReadOutput) {
        $readable = $false
        try { Assert-VLiteS8LogChannel $Channel; $readable = $null -ne ${function:Read-VLiteS8StepOutput} } catch { $readable = $false }
        if (-not $readable) { Stop-VLiteS8D9Step 'reader' }
    }
    if ($null -eq $RequestStep) { $RequestStep = ${function:Invoke-VLiteS8RequestStep} }
    if ($null -eq $RequestStep) { Stop-VLiteS8D9Step 'request step' }
    if ($null -eq $Clock -and $Channel -is [Collections.IDictionary] -and $Channel['Clock'] -is [scriptblock]) { $Clock = $Channel['Clock'] }
    if ($null -eq $Clock) { Stop-VLiteS8D9Step 'clock' }
    # Section D before any write: the values over dry references, the candidate's own content address, never published.
    $info = Get-VLiteS8D9StepCandidate $Candidate
    $sha = Get-VLiteS8Sha256 $info.bytes
    $dry = [ordered]@{ byte_length = [long]$info.bytes.Length; media_type = 'application/json'; name = "objects/$sha"; raw_sha256 = $sha
        retention_revision = '"dry"' }
    $null = New-VLiteS8D9StepValues $Candidate $dry $dry $Plan.runId $Plan.tenantId $Binding
    $anchors = [ordered]@{ tenant_id = $Plan.tenantId; candidate_digest = $info.digest
        name = [string]$info.candidate.binding.scope.operations.prefix + $info.acceptance_key }
    if ($null -eq $Result) {
        $Result = [ordered]@{ candidate = $null; expected_candidate_digest = $null; idempotency_key = $null; attempts = $null; acceptance = $null }
    }
    $attempts = [Collections.Generic.List[object]]::new()
    $Result['attempts'] = $attempts
    $Result['expected_candidate_digest'] = $info.digest
    $Result['idempotency_key'] = $info.idempotency_key
    # The candidate, once: every attempt names this one artifact.
    $candidateRef = New-VLiteS8C4Artifact $info.bytes 'application/json' $Retention
    $Result['candidate'] = $candidateRef
    # A live packet is never reused, nor is the candidate taken for one, and no n is used twice.
    $packets = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $null = $packets.Add([string]$candidateRef['raw_sha256'])
    $used = [Collections.Generic.HashSet[long]]::new()
    $last = $null
    for ($attempt = 1; $attempt -le [long]$pool; $attempt++) {
        $collections = [Collections.Generic.List[object]]::new()
        $record = [ordered]@{ attempt = $attempt; c4_packet = $null; n = $null; job = $null; operationId = $null; request = $null
            execution = $null; status = $null; outcome = 'collecting'; read = $null; code = $null; collections = $collections }
        $values = $null
        $now = $null
        while ($null -eq $values) {
            $live = @(& $CollectLive)
            if ($live.Count -ne 1 -or $live[0] -isnot [byte[]] -or $live[0].Length -lt 1 -or $live[0].Length -gt $script:VLiteS8D9MaxRecord) {
                Stop-VLiteS8D9Step 'c4_packet bytes'
            }
            $liveRef = New-VLiteS8C4Artifact $live[0] 'application/json' $Retention
            if (-not $packets.Add([string]$liveRef['raw_sha256'])) { Stop-VLiteS8D9Step 'c4_packet is not fresh' }
            $built = New-VLiteS8D9StepValues $Candidate $candidateRef $liveRef $Plan.runId $Plan.tenantId $Binding
            # The guard, on the clock read last before the request step.
            $now = & $Clock
            $check = $null
            try { $check = Get-VLiteS8C4LiveCheck $live[0] $now } catch { $check = $null }
            if ($null -eq $check) { Stop-VLiteS8D9Step 'c4_packet window' }
            $collections.Add([ordered]@{ c4_packet = $built.c4_packet; observed_from = $check.observed_from; observed_to = $check.observed_to
                checked_at = $check.checked_at; age_seconds = $check.age_seconds; verdict = $check.verdict })
            if ($collections.Count -eq 1) { $attempts.Add($record) }
            if ([string]::Equals($check.verdict, 'fresh', [StringComparison]::Ordinal)) { $values = $built }
            elseif ($collections.Count -gt [int]$script:VLiteS8C4LiveRecollections) {
                $record['outcome'] = 'stale'
                throw "s8_d9_step_stopped: stale ($(Get-VLiteS8C4LiveStaleReason)) at d9 attempt $attempt of ${pool}: the run stops"
            }
        }
        $reader = $ReadOutput
        if ($null -eq $reader) { $reader = New-VLiteS8D9StepReader $Channel $now $Retention }
        $record['c4_packet'] = $values.c4_packet
        $record['outcome'] = 'started'
        $step = & $RequestStep -Plan $Plan -Ledger $Ledger -Step 'd9' -Values $values -Binding $Binding -Publish $Publish -Transport $Transport `
            -Persist $Persist -ReadOutput $reader
        $outcome = Get-VLiteS8D9StepOutcome $step $anchors
        if ($step -is [Collections.IDictionary]) {
            foreach ($field in @('n', 'job', 'operationId', 'request', 'execution', 'status')) { $record[$field] = $step[$field] }
        }
        if (-not [string]::Equals($outcome.read, 'malformed result', [StringComparison]::Ordinal) -and
            ($step['n'] -ge [long]$pool -or -not $used.Add([long]$step['n']))) {
            $outcome = [ordered]@{ outcome = 'defect'; read = 'n not fresh'; code = $null; stop = ''; acceptance = $null }
        }
        $record['outcome'] = $outcome.outcome
        $record['read'] = $outcome.read
        $record['code'] = $outcome.code
        if ([string]::Equals($outcome.outcome, 'accepted', [StringComparison]::Ordinal)) {
            $Result['acceptance'] = $outcome.acceptance
            return $Result
        }
        if (-not [string]::Equals($outcome.outcome, 'retry', [StringComparison]::Ordinal)) {
            throw "s8_d9_step_stopped: defect ($($outcome.read)) at d9 attempt $attempt of ${pool}: never retried; the run stops"
        }
        $last = $outcome
    }
    if ([string]::Equals($last.stop, 'G-refused', [StringComparison]::Ordinal)) {
        throw "s8_d9_step_stopped: G-refused (qualification_missing) after $pool d9 attempts, the pool's bound; the run stops"
    }
    throw "s8_d9_step_stopped: exhausted ($($last.read)) after $pool d9 attempts, the pool's bound; the run stops"
}
