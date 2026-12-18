#Requires -Version 5.1
<#
DD-009 S8 D9 candidate: decision 41's B-D9 assembler. It composes the vlite.dd009-d9-candidate/1 record (G's
D9Candidate, qualification.rs) from the harness producers' outputs, checks every rule G checks without a live read,
and returns the candidate's canonical bytes, G's candidate digest and G's acceptance key. The key's hex stem is the
d9 request's idempotency_key (dd009-d9-v1-values.md section C). dd009-s8-d9-candidate.md describes it.

Get-VLiteS8D9FramedHash Fields       -> G's framed_hash: SHA-256 over each field's u64 big-endian length and bytes
Get-VLiteS8D9AcceptanceKey Binding   -> G's acceptance_key(binding): dd009-d9/acceptances/<hex>.json
New-VLiteS8D9Candidate ...           -> the candidate, its exact bytes, digest, acceptance key and idempotency key

It reads and retains nothing: the D9 step retains the bytes it returns. Refusals throw
`s8_d9_candidate_refused: <rule>`.
#>
if (-not (Test-Path Function:\Invoke-VLiteS8D9Prerequisites)) { . (Join-Path $PSScriptRoot 's8-d9-prerequisites.ps1') }

$script:VLiteS8D9CandidateSchema = 'vlite.dd009-d9-candidate/1'
# G's MAX_RECORD_BYTES: the candidate and every artifact it names are at most 1 MiB.
$script:VLiteS8D9MaxRecord = 1048576
$script:VLiteS8D9MaxSafe = [long]9007199254740991
# G's AcceptorPolicy (policy.rs), a closed record: these 12 members, each under its exact name (deny_unknown_fields).
$script:VLiteS8D9PolicyMembers = @('schema', 'status', 'domain', 'repository', 'resource_group_id', 'run_actor', 'acceptor', 'capacity', 's7',
    'capabilities', 'controls', 'locators')

function Stop-VLiteS8D9Candidate([string]$Rule) {
    throw "s8_d9_candidate_refused: $Rule"
}

function Get-VLiteS8D9FramedHash([object[]]$Fields) {
    $stream = [IO.MemoryStream]::new()
    try {
        foreach ($field in $Fields) {
            $bytes = [byte[]]$field
            $length = [BitConverter]::GetBytes([long]$bytes.Length)
            if ([BitConverter]::IsLittleEndian) { [Array]::Reverse($length) }
            $stream.Write($length, 0, 8)
            $stream.Write($bytes, 0, $bytes.Length)
        }
        return (Get-VLiteS8Sha256 $stream.ToArray())
    } finally { $stream.Dispose() }
}

function Get-VLiteS8D9AcceptanceKey($Binding) {
    # G's fields, in G's order: the key's domain, the campaign domain, the exact RG, the run, the installation, scope,
    # tenant and lineage, then the authority and operations roots as canonical bytes. No candidate, evidence or build.
    # G frames each string's UTF-8 bytes, so only printable-ASCII strings, whose ASCII bytes are those, have a key here.
    $ascii = [Text.Encoding]::ASCII
    $scope = $Binding.scope
    foreach ($text in @($Binding.resource_group_id, $Binding.run_id, $scope.installation_id, $scope.scope_id, $scope.tenant_id, $scope.lineage)) {
        if ($text -isnot [string] -or $text -cnotmatch '\A[\x20-\x7e]*\z') { Stop-VLiteS8D9Candidate 'acceptance key field is not a printable-ASCII string' }
    }
    $fields = @(
        $ascii.GetBytes('vlite.dd009-d9-acceptance-key/1'), $ascii.GetBytes('s8-campaign'),
        $ascii.GetBytes([string]$Binding.resource_group_id), $ascii.GetBytes([string]$Binding.run_id),
        $ascii.GetBytes([string]$scope.installation_id), $ascii.GetBytes([string]$scope.scope_id),
        $ascii.GetBytes([string]$scope.tenant_id), $ascii.GetBytes([string]$scope.lineage),
        (Get-VLiteS8C4CanonicalBytes $scope.authority), (Get-VLiteS8C4CanonicalBytes $scope.operations))
    return "dd009-d9/acceptances/$(Get-VLiteS8D9FramedHash $fields).json"
}

function Test-VLiteS8D9Members($Value, [string[]]$Names) {
    # A closed object: exactly these members, each under its exact name (serde's deny_unknown_fields).
    if ($Value -isnot [Collections.IDictionary] -or $Value.get_Count() -ne $Names.Count) { return $false }
    foreach ($key in @($Value.Keys)) {
        $known = $false
        foreach ($name in $Names) { if ([string]::Equals([string]$key, $name, [StringComparison]::Ordinal)) { $known = $true } }
        if (-not $known) { return $false }
    }
    return $true
}

function Test-VLiteS8D9Text($Value, [string]$Pattern) {
    return ($Value -is [string] -and $Value -cmatch $Pattern)
}

function Test-VLiteS8D9Count($Value, [long]$Minimum) {
    return (($Value -is [int] -or $Value -is [long]) -and $Value -ge ([decimal]$Minimum) -and $Value -le ([decimal]$script:VLiteS8D9MaxSafe))
}

function Assert-VLiteS8D9Artifact($Ref, [string]$Rule) {
    # G's check_artifact_ref: objects/<raw SHA-256>, 1 to 1 MiB, a media type and a retention revision.
    if (-not (Test-VLiteS8D9Members $Ref @('name', 'raw_sha256', 'byte_length', 'media_type', 'retention_revision')) -or
        -not (Test-VLiteS8D9Text $Ref['raw_sha256'] '\A[0-9a-f]{64}\z') -or
        -not [string]::Equals([string]$Ref['name'], "objects/$($Ref['raw_sha256'])", [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8D9Count $Ref['byte_length'] 1) -or $Ref['byte_length'] -gt ([decimal]$script:VLiteS8D9MaxRecord) -or
        -not (Test-VLiteS8D9Text $Ref['media_type'] '\A[\x20-\x7e]{1,4096}\z') -or
        -not (Test-VLiteS8D9Text $Ref['retention_revision'] '\A[\x20-\x7e]{1,4096}\z')) { Stop-VLiteS8D9Candidate $Rule }
}

function Assert-VLiteS8D9Names($Ref, [byte[]]$Bytes, [string]$Rule) {
    # The retained reference names exactly these bytes, as JSON (G compares the retained bytes with the compiled ones).
    Assert-VLiteS8D9Artifact $Ref $Rule
    if ($null -eq $Bytes -or $Bytes.Length -eq 0 -or
        -not [string]::Equals([string]$Ref['raw_sha256'], (Get-VLiteS8Sha256 $Bytes), [StringComparison]::Ordinal) -or
        $Ref['byte_length'] -ne $Bytes.Length -or
        -not [string]::Equals([string]$Ref['media_type'], 'application/json', [StringComparison]::Ordinal)) { Stop-VLiteS8D9Candidate $Rule }
}

function Assert-VLiteS8D9Tagged($Value, [string]$Domain, [string]$Rule) {
    if (-not (Test-VLiteS8D9Members $Value @('algorithm', 'domain', 'value')) -or
        -not [string]::Equals([string]$Value['algorithm'], 'sha256', [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$Value['domain'], $Domain, [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8D9Text $Value['value'] '\A[0-9a-f]{64}\z')) { Stop-VLiteS8D9Candidate $Rule }
}

function Test-VLiteS8D9StorePrefix([string]$Prefix) {
    # G's trusted_store prefix: a byte-exact root ending in '/', not absolute, with no '\', '.' or '..' segment.
    if (-not $Prefix.EndsWith('/', [StringComparison]::Ordinal) -or $Prefix.StartsWith('/', [StringComparison]::Ordinal) -or
        $Prefix.Contains('\')) { return $false }
    foreach ($part in $Prefix.Split('/')) {
        if ([string]::Equals($part, '.', [StringComparison]::Ordinal) -or [string]::Equals($part, '..', [StringComparison]::Ordinal)) { return $false }
    }
    return $true
}

function Read-VLiteS8D9Policy([byte[]]$Policy) {
    # W1b as the producers read it, plus the fields the candidate must agree with.
    try {
        $s7 = Get-VLiteS8S7Expectation $Policy 's7'
        $null = Get-VLiteS8D9PrerequisiteExpectations $Policy
        $document = ConvertFrom-VLiteS8Json ([Text.UTF8Encoding]::new($false, $true).GetString($Policy))
        $group = Get-VLiteS8S7Member $document 'resource_group_id' 'policy resource group'
    } catch { Stop-VLiteS8D9Candidate "acceptor policy: $($_.Exception.Message)" }
    # G decodes W1b as its closed AcceptorPolicy: exactly its members, each under its exact name. The decoded map's
    # own keys (PSBase): a member named Keys would shadow them.
    $members = [string[]]@($document.PSBase.Keys)
    if ($members.Count -ne $script:VLiteS8D9PolicyMembers.Count) { Stop-VLiteS8D9Candidate 'acceptor policy members' }
    foreach ($member in $members) {
        $known = $false
        foreach ($name in $script:VLiteS8D9PolicyMembers) { if ([string]::Equals($member, $name, [StringComparison]::Ordinal)) { $known = $true } }
        if (-not $known) { Stop-VLiteS8D9Candidate 'acceptor policy members' }
    }
    return @{ s7 = $s7; resource_group_id = $group; required_cases_sha256 = (Get-VLiteS8S7RequiredCasesSha256 $s7.required) }
}

function New-VLiteS8D9Candidate {
    param($Binding, $ArchiveTarget, $Capacity, $S7, $Prerequisites, $WpB1, $C4, $AcceptorPolicy, [byte[]]$AcceptorPolicyBytes,
        [byte[]]$ProducerPolicyBytes, $ValidFrom, $Expires, [scriptblock]$Clock)
    $policy = Read-VLiteS8D9Policy $AcceptorPolicyBytes
    # The binding: C4's closed shape and formats (with the harness's own subscription and RG), G's restricted profile
    # (C4's canonical form doesn't bound a string's length) and G's check_binding.
    try { Assert-VLiteS8C4Schema $Binding 'binding'; Assert-VLiteS8S7Profile $Binding } catch { Stop-VLiteS8D9Candidate 'binding' }
    if (-not [string]::Equals([string]$Binding.resource_group_id, [string]$policy.resource_group_id, [StringComparison]::Ordinal)) {
        Stop-VLiteS8D9Candidate 'binding resource group is not the acceptor policy''s'
    }
    foreach ($store in @($Binding.scope.authority, $Binding.scope.operations, $Binding.archive)) {
        if (-not (Test-VLiteS8D9StorePrefix ([string]$store.prefix))) { Stop-VLiteS8D9Candidate 'binding store prefix' }
    }
    foreach ($ref in @($Binding.phase1_plan, $Binding.phase2_plan, $Binding.principals.drv.incarnation, $Binding.principals.gw.incarnation,
        $Binding.principals.w0.incarnation)) { Assert-VLiteS8D9Artifact $ref 'binding artifact' }
    $commit = [string]$Binding.candidate_commit
    # G's verify_target: the retained target's bytes are the ones whose SHA-256 the binding carries.
    Assert-VLiteS8D9Artifact $ArchiveTarget 'archive target'
    if (-not [string]::Equals([string]$ArchiveTarget['raw_sha256'], [string]$Binding.archive_target_digest.value, [StringComparison]::Ordinal)) {
        Stop-VLiteS8D9Candidate 'archive target is not the binding''s'
    }
    if (-not (Test-VLiteS8D9Members $Capacity @('file', 'measurement', 'approved_record'))) { Stop-VLiteS8D9Candidate 'capacity' }
    foreach ($name in @('file', 'measurement', 'approved_record')) { Assert-VLiteS8D9Artifact $Capacity[$name] 'capacity' }
    # S7: G's checks, and W1b's job and required cases (verify_s7 reads them from the compiled policy).
    if (-not (Test-VLiteS8D9Members $S7 @('repository', 'implementation_commit', 'workflow_commit', 'ci_run_id', 'run_attempt', 'job_id',
        'job_name', 'conclusion', 'counts', 'required_cases_sha256', 'retained_result')) -or
        -not (Test-VLiteS8D9Members $S7['counts'] @('expected', 'passed', 'failed', 'ignored'))) { Stop-VLiteS8D9Candidate 's7' }
    $counts = $S7['counts']
    if (-not [string]::Equals([string]$S7['repository'], [string]$policy.s7.repository, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$S7['conclusion'], 'success', [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8D9Count $counts['expected'] 1) -or -not (Test-VLiteS8D9Count $counts['passed'] 1) -or
        $counts['passed'] -ne ([decimal]$counts['expected']) -or -not (Test-VLiteS8D9Count $counts['failed'] 0) -or $counts['failed'] -ne 0 -or
        -not (Test-VLiteS8D9Count $counts['ignored'] 0) -or $counts['ignored'] -ne 0 -or
        -not (Test-VLiteS8D9Count $S7['ci_run_id'] 1) -or -not (Test-VLiteS8D9Count $S7['run_attempt'] 1) -or
        -not (Test-VLiteS8D9Count $S7['job_id'] 1)) { Stop-VLiteS8D9Candidate 's7' }
    if (-not [string]::Equals([string]$S7['implementation_commit'], $commit, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$S7['workflow_commit'], $commit, [StringComparison]::Ordinal)) { Stop-VLiteS8D9Candidate 's7 is not the candidate commit''s' }
    if (-not [string]::Equals([string]$S7['job_name'], [string]$policy.s7.job_name, [StringComparison]::Ordinal) -or
        -not [string]::Equals([string]$S7['required_cases_sha256'], [string]$policy.required_cases_sha256, [StringComparison]::Ordinal)) {
        Stop-VLiteS8D9Candidate 's7 is not the acceptor policy''s job and cases'
    }
    Assert-VLiteS8D9Artifact $S7['retained_result'] 's7'
    # The prerequisites: G's three kinds in G's order, at the candidate commit, with the compiled protocols and
    # evidence that is a W2 reference alone (P4 ruling 1).
    $records = @($Prerequisites)
    $kinds = @($script:VLiteS8D9Prerequisites.Keys)
    if ($null -eq $Prerequisites -or $records.Count -ne $kinds.Count) { Stop-VLiteS8D9Candidate 'prerequisites' }
    for ($index = 0; $index -lt $kinds.Count; $index++) {
        $record = $records[$index]
        if (-not (Test-VLiteS8D9Members $record @('kind', 'implementation_commit', 'protocol', 'evidence')) -or
            -not [string]::Equals([string]$record['kind'], $kinds[$index], [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$record['implementation_commit'], $commit, [StringComparison]::Ordinal) -or
            -not [string]::Equals([string]$record['protocol'], $script:VLiteS8D9Prerequisites[$kinds[$index]], [StringComparison]::Ordinal) -or
            -not (Test-VLiteS8D9Members $record['evidence'] @('artifact'))) { Stop-VLiteS8D9Candidate 'prerequisites' }
        Assert-VLiteS8D9Artifact $record['evidence']['artifact'] 'prerequisites'
    }
    # WP-B1: its seed authorization's reference with the approval's typed digest (G's vlite.wp-b1-approval/1).
    if (-not (Test-VLiteS8D9Members $WpB1 @('artifact', 'semantic_digest')) -or
        -not (Test-VLiteS8D9Members $WpB1['semantic_digest'] @('protocol', 'value')) -or
        -not [string]::Equals([string]$WpB1['semantic_digest']['protocol'], 'vlite.wp-b1-approval/1', [StringComparison]::Ordinal) -or
        -not (Test-VLiteS8D9Text $WpB1['semantic_digest']['value'] '\A[0-9a-f]{64}\z')) { Stop-VLiteS8D9Candidate 'wp_b1' }
    Assert-VLiteS8D9Artifact $WpB1['artifact'] 'wp_b1'
    # C4: the foundation's labelled digests, its binding digest over this exact binding, and W1a's retained bytes.
    if (-not (Test-VLiteS8D9Members $C4 @('foundation', 'foundation_digest', 'binding_digest', 'producer_policy_approval'))) { Stop-VLiteS8D9Candidate 'c4' }
    Assert-VLiteS8D9Artifact $C4['foundation'] 'c4'
    Assert-VLiteS8D9Tagged $C4['foundation_digest'] 'vlite.s8-c4-foundation/1' 'c4'
    Assert-VLiteS8D9Tagged $C4['binding_digest'] 'vlite.s8-c4-binding/1' 'c4'
    $bindingDigest = Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Binding)
    if (-not [string]::Equals([string]$C4['binding_digest']['value'], $bindingDigest, [StringComparison]::Ordinal)) {
        Stop-VLiteS8D9Candidate 'c4 binding digest is not this binding''s'
    }
    Assert-VLiteS8D9Names $C4['producer_policy_approval'] $ProducerPolicyBytes 'c4 producer policy is not W1a''s bytes'
    Assert-VLiteS8D9Names $AcceptorPolicy $AcceptorPolicyBytes 'acceptor policy is not W1b''s bytes'
    # G's validity window: valid_from <= now < expires, and valid_from < expires.
    if ($null -eq $Clock) { $Clock = { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() } }
    try { $now = @(& $Clock) } catch { Stop-VLiteS8D9Candidate 'validity clock' }
    if ($now.Count -ne 1 -or -not (Test-VLiteS8D9Count $now[0] 1)) { Stop-VLiteS8D9Candidate 'validity clock' }
    if (-not (Test-VLiteS8D9Count $ValidFrom 0) -or -not (Test-VLiteS8D9Count $Expires 1) -or $ValidFrom -ge ([decimal]$Expires) -or
        $ValidFrom -gt ([decimal]$now[0]) -or $now[0] -ge ([decimal]$Expires)) { Stop-VLiteS8D9Candidate 'validity window' }
    $candidate = [ordered]@{ schema = $script:VLiteS8D9CandidateSchema; binding = $Binding; writer_profile = 'disposable-v1'
        authority_branch = 'seeded-absent'; archive_target = $ArchiveTarget; archive_target_digest = $Binding.archive_target_digest
        capacity = $Capacity; s7 = $S7; prerequisites = [object[]]$records; wp_b1 = $WpB1; c4 = $C4; acceptor_policy = $AcceptorPolicy
        valid_from_unix_ms = [long]$ValidFrom; expires_unix_ms = [long]$Expires }
    # Every part above is closed and typed, so the canonical form is G's: the candidate is well inside its 1 MiB.
    $bytes = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical $candidate))
    $key = Get-VLiteS8D9AcceptanceKey $Binding
    return [ordered]@{ candidate = (ConvertFrom-VLiteS8Json ([Text.Encoding]::ASCII.GetString($bytes))); bytes = $bytes
        digest = [ordered]@{ algorithm = 'sha256'; domain = $script:VLiteS8D9CandidateSchema; value = (Get-VLiteS8C4Digest $script:VLiteS8D9CandidateSchema $bytes) }
        acceptance_key = $key; idempotency_key = $key.Substring('dd009-d9/acceptances/'.Length, 64) }
}
