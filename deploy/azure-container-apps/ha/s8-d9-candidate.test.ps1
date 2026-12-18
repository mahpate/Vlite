#Requires -Version 5.1
# DD-009 S8 D9 candidate (decision 41 B-D9): the assembler against G's rules, a fixture candidate whose bytes, digest
# and acceptance key the product computed (qualification.rs), the product's own fixture, and the committed W1b,
# offline. -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own process.
# -WriteVectors adds the fixture candidate's exact bytes to the product's vectors, only if they are the bytes the
# product hashed (raw_sha256, byte_length); the product's digests and keys are never written here.
param([string]$Mutation = '', [switch]$Mutants, [switch]$WriteVectors)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-d9-candidate.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 D9 candidate: decision 41's B-D9 assembler.", "DD-009 S8 D9 candidate (comment-only control): decision 41's B-D9 assembler.")
    framedEndian = @("if ([BitConverter]::IsLittleEndian) { [Array]::Reverse(`$length) }", '')
    keyDomain = @("`$ascii.GetBytes('vlite.dd009-d9-acceptance-key/1'), `$ascii.GetBytes('s8-campaign'),", "`$ascii.GetBytes('vlite.dd009-d9-acceptance-key/1'),")
    keyOrder = @("`$ascii.GetBytes([string]`$scope.installation_id), `$ascii.GetBytes([string]`$scope.scope_id),", "`$ascii.GetBytes([string]`$scope.scope_id), `$ascii.GetBytes([string]`$scope.installation_id),")
    keyStem = @("`$key.Substring('dd009-d9/acceptances/'.Length, 64)", "`$key.Substring(0, 64)")
    keyAscii = @("if (`$text -isnot [string] -or `$text -cnotmatch '\A[\x20-\x7e]*\z') { Stop-VLiteS8D9Candidate 'acceptance key field is not a printable-ASCII string' }", '')
    membersKnown = @("if (-not `$known) { return `$false }", '')
    membersOrdinal = @("if ([string]::Equals([string]`$key, `$name, [StringComparison]::Ordinal)) { `$known = `$true }", "if ([string]::Equals([string]`$key, `$name, [StringComparison]::OrdinalIgnoreCase)) { `$known = `$true }")
    policyCount = @("if (`$members.Count -ne `$script:VLiteS8D9PolicyMembers.Count) { Stop-VLiteS8D9Candidate 'acceptor policy members' }", '')
    policyKnown = @("if (-not `$known) { Stop-VLiteS8D9Candidate 'acceptor policy members' }", '')
    policyOrdinal = @("if ([string]::Equals(`$member, `$name, [StringComparison]::Ordinal)) { `$known = `$true }", "if ([string]::Equals(`$member, `$name, [StringComparison]::OrdinalIgnoreCase)) { `$known = `$true }")
    policyJoined = @("if (`$members.Count -ne `$script:VLiteS8D9PolicyMembers.Count) { Stop-VLiteS8D9Candidate 'acceptor policy members' }", "if ((@(`$members | Sort-Object) -join ',') -cne (@(`$script:VLiteS8D9PolicyMembers | Sort-Object) -join ',')) { Stop-VLiteS8D9Candidate 'acceptor policy members' }; `$members = @()")
    artifactMin = @("-not (Test-VLiteS8D9Count `$Ref['byte_length'] 1)", "-not (Test-VLiteS8D9Count `$Ref['byte_length'] 0)")
    artifactMax = @(" -or `$Ref['byte_length'] -gt ([decimal]`$script:VLiteS8D9MaxRecord) -or", ' -or')
    artifactName = @("-not [string]::Equals([string]`$Ref['name'], `"objects/`$(`$Ref['raw_sha256'])`", [StringComparison]::Ordinal) -or", '')
    namesBytes = @("-not [string]::Equals([string]`$Ref['raw_sha256'], (Get-VLiteS8Sha256 `$Bytes), [StringComparison]::Ordinal) -or", '')
    namesMedia = @(" -or`r`n        -not [string]::Equals([string]`$Ref['media_type'], 'application/json', [StringComparison]::Ordinal)) { Stop-VLiteS8D9Candidate `$Rule }", ") { Stop-VLiteS8D9Candidate `$Rule }")
    storeDots = @("if ([string]::Equals(`$part, '.', [StringComparison]::Ordinal) -or [string]::Equals(`$part, '..', [StringComparison]::Ordinal)) { return `$false }", '')
    storeSlash = @("if (-not `$Prefix.EndsWith('/', [StringComparison]::Ordinal) -or `$Prefix.StartsWith('/', [StringComparison]::Ordinal) -or", "if (-not `$Prefix.EndsWith('/', [StringComparison]::Ordinal) -or")
    bindingProfile = @("try { Assert-VLiteS8C4Schema `$Binding 'binding'; Assert-VLiteS8S7Profile `$Binding }", "try { Assert-VLiteS8C4Schema `$Binding 'binding' }")
    bindingGroup = @("Stop-VLiteS8D9Candidate 'binding resource group is not the acceptor policy''s'", "`$null = 0")
    bindingArtifacts = @("`$Binding.principals.w0.incarnation)) { Assert-VLiteS8D9Artifact `$ref 'binding artifact' }", "`$Binding.principals.w0.incarnation)) { }")
    targetDigest = @("Stop-VLiteS8D9Candidate 'archive target is not the binding''s'", "`$null = 0")
    s7Counts = @("`$counts['passed'] -ne ([decimal]`$counts['expected']) -or", '')
    s7Commit = @("-not [string]::Equals([string]`$S7['implementation_commit'], `$commit, [StringComparison]::Ordinal) -or", '')
    s7Workflow = @("-not [string]::Equals([string]`$S7['workflow_commit'], `$commit, [StringComparison]::Ordinal)) { Stop-VLiteS8D9Candidate 's7 is not the candidate commit''s' }", "`$false) { Stop-VLiteS8D9Candidate 's7 is not the candidate commit''s' }")
    s7Job = @("-not [string]::Equals([string]`$S7['job_name'], [string]`$policy.s7.job_name, [StringComparison]::Ordinal) -or", '')
    s7Cases = @("-not [string]::Equals([string]`$S7['required_cases_sha256'], [string]`$policy.required_cases_sha256, [StringComparison]::Ordinal)) {", "`$false) {")
    prerequisiteOrder = @("-not [string]::Equals([string]`$record['kind'], `$kinds[`$index], [StringComparison]::Ordinal) -or", "-not (`$kinds -ccontains [string]`$record['kind']) -or")
    prerequisiteCommit = @("-not [string]::Equals([string]`$record['implementation_commit'], `$commit, [StringComparison]::Ordinal) -or", '')
    prerequisiteEvidence = @("-not (Test-VLiteS8D9Members `$record['evidence'] @('artifact'))) { Stop-VLiteS8D9Candidate 'prerequisites' }", "`$record['evidence'] -isnot [Collections.IDictionary]) { Stop-VLiteS8D9Candidate 'prerequisites' }")
    wpProtocol = @("-not [string]::Equals([string]`$WpB1['semantic_digest']['protocol'], 'vlite.wp-b1-approval/1', [StringComparison]::Ordinal) -or", '')
    c4Binding = @("Stop-VLiteS8D9Candidate 'c4 binding digest is not this binding''s'", "`$null = 0")
    c4Domain = @("Assert-VLiteS8D9Tagged `$C4['foundation_digest'] 'vlite.s8-c4-foundation/1' 'c4'", "Assert-VLiteS8D9Tagged `$C4['foundation_digest'] ([string]`$C4['foundation_digest']['domain']) 'c4'")
    validityNow = @(" -or`r`n        `$ValidFrom -gt ([decimal]`$now[0]) -or `$now[0] -ge ([decimal]`$Expires)) {", " -or`r`n        `$ValidFrom -gt ([decimal]`$now[0])) {")
    validityFrom = @("`$ValidFrom -gt ([decimal]`$now[0]) -or `$now[0] -ge ([decimal]`$Expires)) {", "`$now[0] -ge ([decimal]`$Expires)) {")
}
if ($Mutants) {
    # Each mutant runs the whole suite in a new process of this shell; the comment-only control must survive. A
    # child's stderr is data here: under Stop, Windows PowerShell 5.1 would turn it into a terminating error.
    $ErrorActionPreference = 'Continue'
    $shell = (Get-Process -Id $PID).Path
    $failures = [Collections.Generic.List[string]]::new()
    foreach ($name in @($mutantTable.Keys)) {
        $output = @(& $shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $PSCommandPath -Mutation $name 2>&1 | ForEach-Object { [string]$_ })
        $code = $LASTEXITCODE
        $text = $output -join "`n"
        if ($name -ceq 'control') {
            if ($code -ne 0) { $failures.Add("control did not survive: $($output | Select-Object -Last 3)") }
            Write-Output "control SURVIVED ($($output | Select-Object -Last 1))"
        } elseif ($code -eq 0) { $failures.Add("$name survived"); Write-Output "$name SURVIVED" }
        elseif ($text -match 'ParserError|Unexpected token|Missing closing|Mutant anchor') { $failures.Add("$name did not load: $($output | Select-Object -Last 2)"); Write-Output "$name BROKEN" }
        else { Write-Output "$name KILLED" }
    }
    if ($failures.Count -gt 0) { throw ("s8-d9-candidate mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-d9-candidate mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0) {
        # The checkout's line endings: try the anchor with LF.
        $pair = @($pair[0].Replace("`r`n", "`n"), $pair[1].Replace("`r`n", "`n"))
        $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    }
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
} else { . $modulePath }

$script:Checks = 0
$ascii = [Text.Encoding]::ASCII
$utf8 = [Text.UTF8Encoding]::new($false)
$root = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Same($Actual, $Expected, [string]$Message) {
    Assert ([string]::Equals([string]$Actual, [string]$Expected, [StringComparison]::Ordinal)) "$Message (got '$Actual', wanted '$Expected')"
}
function Get-Refusal([scriptblock]$Action) {
    try { $null = & $Action } catch { return [string]$_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Rule, [string]$Label) {
    $message = Get-Refusal $Action
    Assert ($message.StartsWith("s8_d9_candidate_refused: $Rule", [StringComparison]::Ordinal)) "${Label}: expected '$Rule', got '$message'"
}
function Canonical($Value) { return (ConvertTo-VLiteS8C4Canonical $Value) }
$vectorsPath = Join-Path $root 'src\server\tenant_provisioning\d9_readers\candidate_vectors.json'
$vectors = ConvertFrom-VLiteS8Json ([IO.File]::ReadAllText($vectorsPath))

# --- Fixtures: one S8 binding and every part of its candidate -----------------------------------------------------
$group = $script:VLiteS8Root.ToLowerInvariant()
$directory = '11111111-1111-1111-1111-111111111111'
$commit = 'b' * 40
$w1a = $ascii.GetBytes('{"schema":"vlite.s8-producer-policy/1"}')
function New-Ref([string]$Text, [string]$MediaType = 'application/json') {
    $bytes = $utf8.GetBytes($Text)
    $sha = Get-VLiteS8Sha256 $bytes
    return [ordered]@{ byte_length = [long]$bytes.Length; media_type = $MediaType; name = "objects/$sha"; raw_sha256 = $sha
        retention_revision = '"0x8DD0000000000001"' }
}
function New-Store([string]$Container, [string]$Prefix) {
    return [ordered]@{ account = 'vhas80123456789ab'; container = $Container; endpoint = 'https://vhas80123456789ab.blob.core.windows.net'
        prefix = $Prefix; resolver_id = 'vlite.trusted-store/1' }
}
function New-Workload([string]$Role, [int]$N) {
    return [ordered]@{ client_id = "00000000-0000-0000-0000-00000000001$N"; incarnation = (New-Ref "{`"identity`":`"$Role`"}")
        principal = [ordered]@{ directory_id = $directory; object_id = "00000000-0000-0000-0000-00000000000$N" }
        resource_id = "$group/providers/microsoft.managedidentity/userassignedidentities/vha-s8-0123456789ab-$Role" }
}
$targetText = '{"account":"vhas80123456789ab","auth":"managed_identity","container":"s8-data","prefix":"seed/"}'
function New-Binding {
    return [ordered]@{
        archive = (New-Store 's8-data' 'seed/')
        archive_target_digest = [ordered]@{ protocol = 'vlite.archive-target-sha256/1'; value = (Get-VLiteS8Sha256 $utf8.GetBytes($targetText)) }
        binary_sha256 = 'f' * 64; candidate_commit = $commit; directory_id = $directory; domain = 's8-campaign'; harness_commit = 'c' * 40
        image_digest = 'sha256:' + ('e' * 64); phase1_plan = (New-Ref '{"phase":1}'); phase2_plan = (New-Ref '{"phase":2}')
        platform = [ordered]@{ architecture = 'x86_64'; filesystem = 'ext4'; os = 'linux' }
        principals = [ordered]@{ drv = (New-Workload 'drv' 3); gw = (New-Workload 'gw' 4)
            run = [ordered]@{ directory_id = $directory; object_id = '00000000-0000-0000-0000-000000000006' }; w0 = (New-Workload 'w0' 5) }
        resource_group_id = $group; run_id = '0123456789ab'
        scope = [ordered]@{ authority = (New-Store 's8-authority' 'seed/'); installation_id = 'installation'; lineage = '0123456789abcdef'
            operations = (New-Store 's8-control' 'control/tenant-operations/'); scope_id = 'scope'; tenant_id = '1' * 32 }
        subscription_id = $script:VLiteS8Subscription; tool_sha256 = 'd' * 64
    }
}
function New-Capability([string]$Kind, [string]$Job, [string]$Case) {
    return [ordered]@{ job_name = $Job; kind = $Kind; protocol = "vlite.$Kind/1"; residuals = @("${Kind}: a residual")
        required_cases = @([ordered]@{ case = $Case; target = 'lib' }) }
}
function New-Policy([hashtable]$Changes = @{}) {
    # W1b's shape, C(policy): G's AcceptorPolicy, all 12 of its members (policy.rs); the producers and the assembler
    # read 5 of them.
    $policy = [ordered]@{
        acceptor = [ordered]@{ authentication_kind = 'entra-managed-identity'; verb = 'tenant-deployment d9-accept'; workload = 'drv' }
        capabilities = @((New-Capability 's2-c' 'ha-s2-c' 'capacity::a'), (New-Capability 's3-b2' 'ha-s3-b2' 'backup::b'),
            (New-Capability 'cr-s4-1' 'ha-cr-s4-1' 'reader::c'))
        capacity = [ordered]@{ approved_records = @('5' * 64) }
        controls = [ordered]@{ campaign_ended = 'control/v1/campaign-ended.json'; revoked_prefix = 'control/v1/revoked/' }
        domain = 's8-campaign'; locators = [ordered]@{ image_receipt = 'receipts/v1/image.json'; request_prefix = 'requests/v1/' }
        run_actor = [ordered]@{ directory_id = $directory; object_id_sha256 = '6' * 64 }
        repository = 'mahpate/Vlite'; resource_group_id = $group; schema = 'vlite.s8-acceptor-policy/1'; status = 'approved'
        s7 = [ordered]@{ job_name = 'ha-azurite'; required_cases = @([ordered]@{ case = 'alpha::one'; target = 'ha_target' }, [ordered]@{ case = 'gamma'; target = 'lib' })
            workflow_path = '.github/workflows/ci.yml' }
    }
    foreach ($key in $Changes.Keys) { if ($null -eq $Changes[$key]) { $policy.Remove($key) } else { $policy[$key] = $Changes[$key] } }
    return ,($ascii.GetBytes((Canonical $policy)))
}
$w1b = New-Policy
$s7Digest = Get-VLiteS8S7RequiredCasesSha256 (Get-VLiteS8S7Expectation $w1b 's7').required
function New-BindingDigest($Binding) {
    return [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-binding/1'; value = (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $Binding)) }
}
function New-Parts {
    # Every input of one candidate; a test changes one and the assembler must refuse (or not) for that reason alone.
    $binding = New-Binding
    $w1bRef = New-Ref $ascii.GetString($w1b)
    return @{
        Binding = $binding; ArchiveTarget = (New-Ref $targetText)
        Capacity = [ordered]@{ approved_record = (New-Ref '{"capacity":"record"}'); file = (New-Ref '{"capacity":"file"}'); measurement = (New-Ref '{"capacity":"measurement"}') }
        S7 = [ordered]@{ ci_run_id = [long]123; conclusion = 'success'; counts = [ordered]@{ expected = [long]3; failed = [long]0; ignored = [long]0; passed = [long]3 }
            implementation_commit = $commit; job_id = [long]456; job_name = 'ha-azurite'; repository = 'mahpate/Vlite'; required_cases_sha256 = $s7Digest
            retained_result = (New-Ref '{"w2":"s7"}'); run_attempt = [long]2; workflow_commit = $commit }
        Prerequisites = @(foreach ($kind in @('s2-c', 's3-b2', 'cr-s4-1')) {
            [ordered]@{ evidence = [ordered]@{ artifact = (New-Ref "{`"w2`":`"$kind`"}") }; implementation_commit = $commit; kind = $kind; protocol = "vlite.$kind/1" } })
        WpB1 = [ordered]@{ artifact = (New-Ref '{"schema":"vlite.seed-no-readers-authorization/1"}'); semantic_digest = [ordered]@{ protocol = 'vlite.wp-b1-approval/1'; value = '2' * 64 } }
        C4 = [ordered]@{ binding_digest = (New-BindingDigest $binding); foundation = (New-Ref '{"schema":"vlite.s8-c4-foundation/1"}')
            foundation_digest = [ordered]@{ algorithm = 'sha256'; domain = 'vlite.s8-c4-foundation/1'; value = '3' * 64 }; producer_policy_approval = (New-Ref $ascii.GetString($w1a)) }
        AcceptorPolicy = $w1bRef; AcceptorPolicyBytes = $w1b; ProducerPolicyBytes = $w1a
        ValidFrom = [long]1796400000000; Expires = [long]1796486400000; Clock = { [long]1796400000001 }
    }
}
function Invoke-Candidate([scriptblock]$Edit = { param($p) }) {
    # Not $Change: variable names are case-insensitive, and the tests' loops call theirs $change.
    $parts = New-Parts
    $null = & $Edit $parts
    return (New-VLiteS8D9Candidate @parts)
}
function Refused([scriptblock]$Edit, [string]$Rule, [string]$Label) { Refuses { Invoke-Candidate $Edit } $Rule $Label }
function Rename($Map, [string]$From, [string]$To) {
    # The same member under another name, in a new map (PowerShell's maps match names case-insensitively).
    $copy = [ordered]@{}
    foreach ($key in @($Map.Keys)) { if ([string]::Equals([string]$key, $From, [StringComparison]::Ordinal)) { $copy[$To] = $Map[$key] } else { $copy[$key] = $Map[$key] } }
    return $copy
}

# --- G's own fixture: the framed hash, the candidate digest and the acceptance key match the product's -------------
$product = $vectors.product_fixture
$productBytes = $ascii.GetBytes($product.candidate)
$productCandidate = ConvertFrom-VLiteS8Json $product.candidate
Same (Canonical $productCandidate) $product.candidate 'product fixture: its canonical bytes re-encode exactly'
Same (Get-VLiteS8C4Digest 'vlite.dd009-d9-candidate/1' $productBytes) $product.candidate_digest 'product fixture: G''s candidate digest'
Same (Get-VLiteS8D9AcceptanceKey $productCandidate.binding) $product.acceptance_key 'product fixture: G''s acceptance key'
Same (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $productCandidate.binding)) $product.binding_digest 'product fixture: B''s binding digest'
Same (Get-VLiteS8D9FramedHash @(,[byte[]]@())) (Get-VLiteS8Sha256 ([byte[]]::new(8))) 'framed hash: an empty field is its zero length alone'
Same (Get-VLiteS8D9FramedHash @([byte[]]@(1, 2), [byte[]]@(3))) (Get-VLiteS8Sha256 ([byte[]]@(0, 0, 0, 0, 0, 0, 0, 2, 1, 2, 0, 0, 0, 0, 0, 0, 0, 1, 3))) 'framed hash: u64 big-endian lengths'

# --- The fixture candidate: the product decodes its bytes and computes the same digest and key -----------------------
$result = Invoke-Candidate
$harness = $vectors.harness_fixture
if ($WriteVectors) {
    if (-not [string]::Equals((Get-VLiteS8Sha256 $result.bytes), [string]$harness.raw_sha256, [StringComparison]::Ordinal) -or
        $result.bytes.Length -ne [long]$harness.byte_length) { throw 'the fixture candidate is not the bytes the product computed: not written' }
    $harness['candidate'] = $ascii.GetString($result.bytes)
    [IO.File]::WriteAllText($vectorsPath, (Canonical $vectors) + "`n", $ascii)
    Write-Output "wrote $vectorsPath"
    return
}
Same (Canonical $result.candidate.acceptor_policy) (Canonical (New-Ref $ascii.GetString($w1b))) 'golden: the candidate names the complete W1b'
Same (Get-VLiteS8Sha256 $result.bytes) $harness.raw_sha256 'golden: the candidate''s exact bytes'
Same $result.bytes.Length $harness.byte_length 'golden: the candidate''s length'
Same $ascii.GetString($result.bytes) $harness.candidate 'golden: the candidate''s bytes are the committed ones the product decodes'
Same (Canonical $result.digest) (Canonical ([ordered]@{ algorithm = 'sha256'; domain = 'vlite.dd009-d9-candidate/1'; value = $harness.candidate_digest })) 'golden: G''s candidate digest'
Same $result.acceptance_key $harness.acceptance_key 'golden: G''s acceptance key'
Same (Get-VLiteS8C4Digest 'vlite.s8-c4-binding/1' (Get-VLiteS8C4CanonicalBytes $result.candidate.binding)) $harness.binding_digest 'golden: B''s binding digest, as the product computed it'
Same $result.idempotency_key $harness.acceptance_key.Substring(21, 64) 'golden: the idempotency key is the acceptance key''s stem'
Same $result.idempotency_key (Get-VLiteS8D9AcceptanceKey (New-Binding)).Substring(21, 64) 'golden: the stem, again from the binding alone'
Same (Canonical $result.candidate) $ascii.GetString($result.bytes) 'golden: the candidate returned is its bytes'
$parts = New-Parts
Same "$($result.candidate.schema) $($result.candidate.writer_profile) $($result.candidate.authority_branch)" 'vlite.dd009-d9-candidate/1 disposable-v1 seeded-absent' 'golden: the closed literals'
Same (Canonical $result.candidate.archive_target_digest) (Canonical $parts.Binding.archive_target_digest) 'golden: the archive target digest is the binding''s'
foreach ($name in @('binding', 'archive_target', 'capacity', 's7', 'wp_b1', 'c4', 'acceptor_policy')) {
    $part = @{ binding = 'Binding'; archive_target = 'ArchiveTarget'; capacity = 'Capacity'; s7 = 'S7'; wp_b1 = 'WpB1'; c4 = 'C4'; acceptor_policy = 'AcceptorPolicy' }[$name]
    Same (Canonical $result.candidate[$name]) (Canonical $parts[$part]) "golden: $name is its input, unchanged"
}
Same (Canonical $result.candidate.prerequisites) (Canonical $parts.Prerequisites) 'golden: the prerequisites are their input, in order'
Same "$($result.candidate.valid_from_unix_ms) $($result.candidate.expires_unix_ms)" '1796400000000 1796486400000' 'golden: the validity window'
# The window's edges: valid from now, and until a millisecond after now.
$null = Invoke-Candidate { param($p) $p.Clock = { [long]1796400000000 } }
$null = Invoke-Candidate { param($p) $p.Expires = [long]1796400000002 }
$legacyW1b = New-Policy @{ acceptor = $null; capacity = $null; controls = $null; domain = $null; locators = $null; run_actor = $null }
Refused { param($p) $p.AcceptorPolicyBytes = $legacyW1b; $p.AcceptorPolicy = (New-Ref $ascii.GetString($legacyW1b)) } 'acceptor policy members' 'historical six-member fixture'

# --- G's acceptance key: the binding's campaign and stores, never its candidate, evidence or build ------------------
$key = (Invoke-Candidate).acceptance_key
$same = Invoke-Candidate { param($p) $p.Binding.binary_sha256 = '0' * 64; $p.Binding.tool_sha256 = '1' * 64; $p.Binding.phase1_plan = $p.Binding.phase2_plan
    $p.C4.binding_digest = (New-BindingDigest $p.Binding) }
Same $same.acceptance_key $key 'key: the build and plans are not in it'
Assert ($same.digest.value -cne $result.digest.value) 'key: the candidate digest still changes with them'
foreach ($change in @(
    @({ param($b) $b.scope.tenant_id = '2' * 32 }, 'the tenant'), @({ param($b) $b.run_id = 'ba9876543210' }, 'the run'),
    @({ param($b) $b.scope.lineage = 'fedcba9876543210' }, 'the lineage'), @({ param($b) $b.scope.installation_id = 'other' }, 'the installation'),
    @({ param($b) $b.scope.scope_id = 'other' }, 'the scope'), @({ param($b) $b.scope.authority.prefix = 'other/' }, 'the authority root'),
    @({ param($b) $b.scope.operations.prefix = 'control/other/' }, 'the operations root'))) {
    $changed = Invoke-Candidate { param($p) $null = & $change[0] $p.Binding; $p.C4.binding_digest = (New-BindingDigest $p.Binding) }
    Assert ($changed.acceptance_key -cne $key) "key: $($change[1]) is in it"
}
# The installation and scope are separate fields: moving a character between them changes the key.
$moved = Invoke-Candidate { param($p) $p.Binding.scope.installation_id = 'installations'; $p.Binding.scope.scope_id = 'cope'; $p.C4.binding_digest = (New-BindingDigest $p.Binding) }
Assert ($moved.acceptance_key -cne $key) 'key: each field is framed by its length'
# G frames UTF-8: a field that isn't a printable-ASCII string has no key here, where ASCII would have written '?'.
foreach ($bad in @(@('installation_id', ('install' + [char]0xE9)), @('installation_id', ('install' + [char]0x200B)), @('installation_id', "install`t"),
    @('installation_id', [long]7), @('scope_id', ('scop' + [char]0xE9)), @('tenant_id', ('1' * 31 + [char]0xFC)), @('lineage', ('0123456789abcde' + [char]0xE9)))) {
    $binding = New-Binding
    $binding.scope[$bad[0]] = $bad[1]
    Refuses { Get-VLiteS8D9AcceptanceKey $binding } 'acceptance key field is not a printable-ASCII string' "key: $($bad[0]) not printable ASCII"
}
foreach ($field in @('resource_group_id', 'run_id')) {
    $binding = New-Binding
    $binding[$field] = [string]$binding[$field] + [char]0xE9
    Refuses { Get-VLiteS8D9AcceptanceKey $binding } 'acceptance key field is not a printable-ASCII string' "key: $field not printable ASCII"
}

# --- The acceptor policy (W1b) ------------------------------------------------------------------------------------
Refused { param($p) $p.AcceptorPolicyBytes = [byte[]]::new(0) } 'acceptor policy: s8_s7_refused: policy size' 'no W1b'
Refused { param($p) $p.AcceptorPolicyBytes = [byte[]]($w1b + [byte]10) } 'acceptor policy: s8_s7_refused: policy canonical' 'W1b with a trailing LF'
Refused { param($p) $p.AcceptorPolicyBytes = (New-Policy @{ resource_group_id = $null }) } 'acceptor policy: s8_s7_refused: policy resource group' 'W1b without its RG'
$reversed = New-Policy @{ capabilities = @((New-Capability 's3-b2' 'ha-s3-b2' 'b'), (New-Capability 's2-c' 'ha-s2-c' 'a'), (New-Capability 'cr-s4-1' 'ha-cr-s4-1' 'c')) }
Refused { param($p) $p.AcceptorPolicyBytes = $reversed } 'acceptor policy: s8_prerequisites_refused: policy capability order' 'W1b''s capabilities out of G''s order'
$foreign = New-Policy @{ resource_group_id = '/subscriptions/00000000-0000-0000-0000-0000000000a1/resourcegroups/other' }
Refused { param($p) $p.AcceptorPolicyBytes = $foreign; $p.AcceptorPolicy = (New-Ref $ascii.GetString($foreign)) } 'binding resource group is not the acceptor policy''s' 'W1b for another RG'
Refused { param($p) $p.AcceptorPolicy = (New-Ref ($ascii.GetString($w1b) + ' ')) } 'acceptor policy is not W1b''s bytes' 'the acceptor policy naming other bytes'
Refused { param($p) $p.AcceptorPolicy.media_type = 'text/plain' } 'acceptor policy is not W1b''s bytes' 'the acceptor policy as text'
Refused { param($p) $p.AcceptorPolicy.byte_length = [long]($w1b.Length + 1) } 'acceptor policy is not W1b''s bytes' 'the acceptor policy''s length'

# --- The binding: C4's closed shape and G's check_binding -----------------------------------------------------------
foreach ($change in @(
    @({ param($b) $b.Remove('tool_sha256') }, 'a member missing'), @({ param($b) $b.extra = 'x' }, 'an extra member'),
    @({ param($b) $b.domain = 'other' }, 'another domain'), @({ param($b) $b.resource_group_id = '/subscriptions/00000000-0000-0000-0000-0000000000a1/resourcegroups/other' }, 'another RG'),
    @({ param($b) $b.subscription_id = '00000000-0000-0000-0000-0000000000a1' }, 'another subscription'), @({ param($b) $b.run_id = '0123456789AB' }, 'an uppercase run'),
    @({ param($b) $b.scope.tenant_id = '1' * 31 }, 'a short tenant'), @({ param($b) $b.scope.lineage = '0123456789abcdeg' }, 'a lineage that is not hex'),
    @({ param($b) $b.scope.installation_id = '' }, 'an empty installation'), @({ param($b) $b.principals.gw.principal.directory_id = '22222222-2222-2222-2222-222222222222' }, 'a principal in another directory'),
    @({ param($b) $b.principals.drv.resource_id = '/subscriptions/00000000-0000-0000-0000-0000000000a1/resourcegroups/other/providers/microsoft.managedidentity/userassignedidentities/drv' }, 'an identity in another RG'),
    @({ param($b) $b.principals.w0.client_id = 'not-a-guid' }, 'a client ID that is not a GUID'), @({ param($b) $b.archive.endpoint = 'https://other.blob.core.windows.net' }, 'another endpoint'),
    @({ param($b) $b.image_digest = 'e' * 64 }, 'an image digest without sha256:'), @({ param($b) $b.platform.os = 'windows' }, 'another OS'),
    @({ param($b) $b.archive_target_digest.protocol = 'vlite.archive-target-sha256/2' }, 'another target digest protocol'),
    @({ param($b) $b.scope.installation_id = 'i' * 4097 }, 'a string past 4096 characters'), @({ param($b) $b.scope.scope_id = "sc$([char]0xE9)pe" }, 'a non-ASCII character'))) {
    Refused { param($p) $null = & $change[0] $p.Binding } 'binding' "binding: $($change[1])"
}
foreach ($store in @('authority', 'operations', 'archive')) {
    foreach ($prefix in @('seed', '/seed/', 'a/../', './', 'a\b/', '..')) {
        Refused { param($p) if ($store -ceq 'archive') { $p.Binding.archive.prefix = $prefix } else { $p.Binding.scope[$store].prefix = $prefix } } 'binding store prefix' "binding: the $store prefix '$prefix'"
    }
}
$null = Invoke-Candidate { param($p) $p.Binding.scope.operations.prefix = 'a.b/..c/'; $p.C4.binding_digest = (New-BindingDigest $p.Binding) }
foreach ($change in @(
    @({ param($b) $b.phase1_plan.byte_length = [long]0 }, 'an empty plan'), @({ param($b) $b.phase2_plan.byte_length = [long]1048577 }, 'a plan past 1 MiB'),
    @({ param($b) $b.principals.gw.incarnation.byte_length = [long]1048577 }, 'an incarnation past 1 MiB'))) {
    Refused { param($p) $null = & $change[0] $p.Binding } 'binding artifact' "binding: $($change[1])"
}

# --- The archive target and capacity ------------------------------------------------------------------------------
Refused { param($p) $p.ArchiveTarget = (New-Ref '{"account":"other"}') } 'archive target is not the binding''s' 'another target'
Refused { param($p) $p.ArchiveTarget.name = 'objects/' + ('0' * 64) } 'archive target' 'a target not at its content address'
Refused { param($p) $p.ArchiveTarget = $null } 'archive target' 'no target'
Refused { param($p) $p.Capacity.Remove('measurement') } 'capacity' 'capacity without its measurement'
Refused { param($p) $p.Capacity.extra = (New-Ref '{}') } 'capacity' 'capacity with another reference'
Refused { param($p) $p.Capacity.file.byte_length = [long]0 } 'capacity' 'an empty capacity file'
Refused { param($p) $p.Capacity.approved_record.retention_revision = '' } 'capacity' 'a record without its revision'
Refused { param($p) $p.Capacity.measurement.raw_sha256 = 'A' * 64; $p.Capacity.measurement.name = 'objects/' + ('A' * 64) } 'capacity' 'an uppercase digest'

# --- S7 -----------------------------------------------------------------------------------------------------------
foreach ($change in @(
    @({ param($s) $s.repository = 'mahpate/vlite' }, 'another repository'), @({ param($s) $s.conclusion = 'failure' }, 'a failed job'),
    @({ param($s) $s.counts.expected = [long]0; $s.counts.passed = [long]0 }, 'no case'), @({ param($s) $s.counts.passed = [long]2 }, 'a case not passed'),
    @({ param($s) $s.counts.failed = [long]1 }, 'a failed case'), @({ param($s) $s.counts.ignored = [long]1 }, 'an ignored case'),
    @({ param($s) $s.ci_run_id = [long]0 }, 'run 0'), @({ param($s) $s.run_attempt = [long]0 }, 'attempt 0'), @({ param($s) $s.job_id = 'x' }, 'a job ID that is text'),
    @({ param($s) $s.ci_run_id = 9007199254740992 }, 'a run past 2^53-1'), @({ param($s) $s.extra = 'x' }, 'an extra member'),
    @({ param($s) $s.Remove('retained_result') }, 'no retained result'), @({ param($s) $s.retained_result.byte_length = [long]0 }, 'an empty result'))) {
    Refused { param($p) $null = & $change[0] $p.S7 } 's7' "s7: $($change[1])"
}
Refused { param($p) $p.S7 = (Rename $p.S7 'job_name' 'Job_name') } 's7' 's7: a member under another case'
Refused { param($p) $p.S7.implementation_commit = 'a' * 40 } 's7 is not the candidate commit''s' 's7: another implementation'
Refused { param($p) $p.S7.workflow_commit = 'a' * 40 } 's7 is not the candidate commit''s' 's7: another workflow commit'
Refused { param($p) $p.S7.job_name = 'ha-azurite-2' } 's7 is not the acceptor policy''s job and cases' 's7: another job'
Refused { param($p) $p.S7.required_cases_sha256 = '0' * 64 } 's7 is not the acceptor policy''s job and cases' 's7: other cases'

# --- The prerequisites --------------------------------------------------------------------------------------------
foreach ($change in @(
    @({ param($p) $p.Prerequisites = @($p.Prerequisites[0], $p.Prerequisites[1]) }, 'two'), @({ param($p) $p.Prerequisites = @($p.Prerequisites + $p.Prerequisites[2]) }, 'four'),
    @({ param($p) $p.Prerequisites = $null }, 'none'), @({ param($p) $p.Prerequisites = @($p.Prerequisites[1], $p.Prerequisites[0], $p.Prerequisites[2]) }, 's3-b2 first'),
    @({ param($p) $p.Prerequisites = @($p.Prerequisites[0], $p.Prerequisites[2], $p.Prerequisites[1]) }, 'cr-s4-1 before s3-b2'),
    @({ param($p) $p.Prerequisites[1].implementation_commit = 'a' * 40 }, 'another implementation'),
    @({ param($p) $p.Prerequisites[2].protocol = 'vlite.cr-s4-1/2' }, 'another protocol'),
    @({ param($p) $p.Prerequisites[0].evidence.semantic_digest = [ordered]@{ protocol = 'vlite.s2-c/1'; value = 'a' * 64 } }, 'a semantic_digest'),
    @({ param($p) $p.Prerequisites[0].extra = 'x' }, 'an extra member'), @({ param($p) $p.Prerequisites[2].evidence.artifact.byte_length = [long]0 }, 'an empty W2'),
    @({ param($p) $p.Prerequisites[0].kind = 's3-b2' }, 'another kind in s2-c''s place, with s2-c''s protocol'),
    @({ param($p) $p.Prerequisites[1] = 'record' }, 'a record that is not an object'))) {
    Refused $change[0] 'prerequisites' "prerequisites: $($change[1])"
}

# --- WP-B1 and C4 ---------------------------------------------------------------------------------------------------
foreach ($change in @(
    @({ param($w) $w.semantic_digest.protocol = 'vlite.wp-b1-approval/2' }, 'another protocol'), @({ param($w) $w.semantic_digest.value = 'A' * 64 }, 'an uppercase digest'),
    @({ param($w) $w.Remove('semantic_digest') }, 'no approval digest'), @({ param($w) $w.extra = 'x' }, 'an extra member'),
    @({ param($w) $w.semantic_digest.extra = 'x' }, 'an extra digest member'), @({ param($w) $w.artifact.name = 'objects/x' }, 'an invalid authorization'))) {
    Refused { param($p) $null = & $change[0] $p.WpB1 } 'wp_b1' "wp_b1: $($change[1])"
}
foreach ($change in @(
    @({ param($c) $c.Remove('foundation') }, 'no foundation'), @({ param($c) $c.foundation.byte_length = [long]0 }, 'an empty foundation'),
    @({ param($c) $c.foundation_digest.domain = 'vlite.s8-c4-live/1' }, 'a foundation digest of another domain'),
    @({ param($c) $c.binding_digest.algorithm = 'sha512' }, 'a binding digest of another algorithm'),
    @({ param($c) $c.binding_digest.domain = 'vlite.s8-c4-foundation/1' }, 'a binding digest of another domain'), @({ param($c) $c.extra = 'x' }, 'an extra member'))) {
    Refused { param($p) $null = & $change[0] $p.C4 } 'c4' "c4: $($change[1])"
}
Refused { param($p) $p.C4.binding_digest.value = '4' * 64 } 'c4 binding digest is not this binding''s' 'c4: another binding''s digest'
Refused { param($p) $p.Binding.harness_commit = 'a' * 40 } 'c4 binding digest is not this binding''s' 'c4: the binding changed after its foundation'
Refused { param($p) $p.C4.producer_policy_approval = (New-Ref '{"schema":"vlite.s8-producer-policy/2"}') } 'c4 producer policy is not W1a''s bytes' 'c4: another producer policy'
Refused { param($p) $p.C4.producer_policy_approval = (New-Ref $ascii.GetString($w1a) 'text/plain') } 'c4 producer policy is not W1a''s bytes' 'c4: W1a as text'
Refused { param($p) $p.ProducerPolicyBytes = [byte[]]::new(0) } 'c4 producer policy is not W1a''s bytes' 'c4: no W1a'

# --- The validity window ------------------------------------------------------------------------------------------
foreach ($change in @(
    @({ param($p) $p.Clock = { [long]1796399999999 } }, 'before it starts'), @({ param($p) $p.Clock = { [long]1796486400000 } }, 'when it expires'),
    @({ param($p) $p.Expires = [long]1796400000000 }, 'empty'), @({ param($p) $p.ValidFrom = [long]-1 }, 'from a negative time'),
    @({ param($p) $p.ValidFrom = 1796400000000.5 }, 'from a fraction'), @({ param($p) $p.Expires = '1796486400000' }, 'until text'),
    @({ param($p) $p.Expires = 9007199254740992 }, 'past 2^53-1'))) {
    Refused $change[0] 'validity window' "validity: $($change[1])"
}
foreach ($clock in @({ throw 'no clock' }, { 1; 2 }, { 0 }, { '1796400000001' })) { Refused { param($p) $p.Clock = $clock } 'validity clock' "validity: clock $clock" }

# --- The committed W1b as the acceptor policy: G's closed AcceptorPolicy ----------------------------------------------
# G decodes W1b as AcceptorPolicy (deny_unknown_fields), so the assembler takes exactly its 12 members, each under its
# exact name. The list is policy.rs's, read here so that the suite moves with the product.
$policyMembers = @('schema', 'status', 'domain', 'repository', 'resource_group_id', 'run_actor', 'acceptor', 'capacity', 's7', 'capabilities',
    'controls', 'locators')
$policyRust = [IO.File]::ReadAllText((Join-Path $root 'src\server\tenant_provisioning\d9_readers\policy.rs'))
$policyStruct = [regex]::Match($policyRust, '#\[serde\(deny_unknown_fields\)\]\s*pub\(in crate::server\) struct AcceptorPolicy \{(?<body>[^}]*)\}')
Assert $policyStruct.Success 'W1b: policy.rs declares AcceptorPolicy with deny_unknown_fields'
Same (@([regex]::Matches($policyStruct.Groups['body'].Value, '(?m)^\s*pub (\w+):') | ForEach-Object { $_.Groups[1].Value }) -join ',') ($policyMembers -join ',') 'W1b: AcceptorPolicy''s members, in policy.rs''s order'
function Sorted([string[]]$Names) {
    $copy = [string[]]$Names.Clone()
    [Array]::Sort($copy, [StringComparer]::Ordinal)
    return ($copy -join ',')
}
$committed = [IO.File]::ReadAllBytes((Join-Path $root 'src\server\tenant_provisioning\d9_readers\s8-acceptor-policy.json'))
$committedText = $ascii.GetString($committed)
$committedS7 = Get-VLiteS8S7Expectation $committed 's7'
$committedCases = Get-VLiteS8S7RequiredCasesSha256 $committedS7.required
Same (Canonical (ConvertFrom-VLiteS8Json $committedText)) $committedText 'W1b: the committed policy re-encodes exactly'
Same (Sorted @((ConvertFrom-VLiteS8Json $committedText).PSBase.Keys)) (Sorted $policyMembers) 'W1b: the committed policy has exactly AcceptorPolicy''s members'
function Invoke-Policy([byte[]]$Bytes) {
    # These bytes as W1b, with the committed W1b's S7 job and required cases.
    return (Invoke-Candidate { param($p) $p.AcceptorPolicyBytes = $Bytes; $p.AcceptorPolicy = (New-Ref $ascii.GetString($Bytes))
        $p.S7.job_name = $committedS7.job_name; $p.S7.required_cases_sha256 = $committedCases })
}
function Edit-Committed([scriptblock]$Revise) {
    # The committed W1b's record, revised (the block returns the record to encode), then re-encoded canonically.
    $record = & $Revise (ConvertFrom-VLiteS8Json $committedText)
    return ,([byte[]]$ascii.GetBytes((Canonical $record)))
}
$real = Invoke-Policy $committed
Same $real.candidate.acceptor_policy.raw_sha256 (Get-VLiteS8Sha256 $committed) 'W1b: the committed policy is the acceptor policy'
Same $real.idempotency_key $result.idempotency_key 'W1b: the policy is not in the key'
# Its status is G's: a draft still assembles, and D9 refuses it (policy status).
$draft = Edit-Committed { param($r) $r['status'] = 'draft'; $r }
Same $ascii.GetString($draft) $committedText.Replace('"status":"approved"', '"status":"draft"') 'W1b: the draft is the committed policy with status draft'
Same (Invoke-Policy $draft).candidate.acceptor_policy.raw_sha256 (Get-VLiteS8Sha256 $draft) 'W1b: a draft assembles'
# A member missing: the producers refuse the 5 they read first, and the closed shape the other 7.
foreach ($name in $policyMembers) {
    $bytes = Edit-Committed { param($r) $r.Remove($name); $r }
    $rule = if ($name -cin @('schema', 'repository', 'resource_group_id', 's7', 'capabilities')) { 'acceptor policy: ' } else { 'acceptor policy members' }
    Refuses { Invoke-Policy $bytes } $rule "W1b without $name"
}
Refuses { Invoke-Policy (Edit-Committed { param($r) $r['notes'] = 'x'; $r }) } 'acceptor policy members' 'W1b with a 13th member'
# 12 members, one of them not AcceptorPolicy's: another name, another case (the decoder's maps match names
# case-insensitively), and Count, a name a PowerShell map's own property answers to.
foreach ($case in @(@('status', 'state'), @('status', 'Status'), @('domain', 'Domain'), @('locators', 'locator'), @('run_actor', 'run-actor'),
    @('status', 'Count'))) {
    $bytes = Edit-Committed { param($r) Rename $r $case[0] $case[1] }
    Refuses { Invoke-Policy $bytes } 'acceptor policy members' "W1b with $($case[1]) in $($case[0])'s place"
}
# PSBase never reaches the members: the decoder reserves the name, so the producers' read refuses it.
Refuses { Invoke-Policy (Edit-Committed { param($r) Rename $r 'status' 'PSBase' }) } 'acceptor policy: s8_s7_refused: policy JSON' 'W1b with PSBase in status''s place'
# A member named Keys shadows a map's .Keys: listing every member, itself included, it passes the producers' canonical
# check, which enumerates .Keys; the map's own keys (PSBase) still have it.
$shadow = $ascii.GetString((Edit-Committed { param($r) $r.Remove('status'); $names = [string[]]@(@($r.PSBase.Keys) + 'Keys')
    [Array]::Sort($names, [StringComparer]::Ordinal); $r['Keyz'] = $names; $r }))
$shadow = [byte[]]$ascii.GetBytes($shadow.Replace('"Keyz":', '"Keys":'))
Same (Get-Refusal { Get-VLiteS8S7Expectation $shadow 's7' }) '' 'W1b: a Keys member listing every member passes the producers'' read'
Refuses { Invoke-Policy $shadow } 'acceptor policy members' 'W1b with Keys in status''s place'
# Two members joined into one name: 11 members whose names, sorted and joined with ',', are AcceptorPolicy's.
$joined = Edit-Committed { param($r) $r.Remove('domain'); Rename $r 'controls' 'controls,domain' }
Same (Sorted @((ConvertFrom-VLiteS8Json $ascii.GetString($joined)).PSBase.Keys)) (Sorted $policyMembers) 'W1b: controls,domain joins as AcceptorPolicy''s names do'
Refuses { Invoke-Policy $joined } 'acceptor policy members' 'W1b with controls and domain as one member'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-d9-candidate tests passed ($script:Checks checks)"
