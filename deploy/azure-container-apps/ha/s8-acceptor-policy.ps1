#Requires -Version 5.1
<#
DD-009 S8 acceptor policy, vlite.s8-acceptor-policy/1: decision 41's W1b, D9's acceptor policy (dd009-d9-v1.md,
section 2). The CI child drafts its content (decision 41 ruling 4); the owners name the required cases: S7a (S7),
S2 (s2-c), S3 (s3-b2) and S5 (cr-s4-1). dd009-s8-acceptor-policy.md describes it.

vlite-server compiles the file in (include_bytes!) and parses it (P1, d9_readers/policy.rs). D9 requires the
candidate's retained acceptor_policy to equal the compiled bytes exactly, and only an "approved" policy authorizes.
Approval means the coordinator lands "approved" bytes on HA, so D9 never approves its own producer.

The document is derived from the checkout wherever its facts live there, so it can't drift from what it describes:
- s7.required_cases (decision 41 section 1.7, S7a's list): the EXPECTED_TESTS registries of the two S7 targets, the
  #[test] functions of the bootstrap target, which has no registry, and ci.yml's HA_AZURITE_LIB_TESTS, each
  qualified by its cargo target (lib for the library's unit tests);
- s3-b2's required cases (S3): every #[test] function of the two test modules that backup_policy.rs mounts;
- cr-s4-1's (S5): S5's named list, each one checked against a #[test] function in source;
- s2-c's (S2): pending until S2's tests land, so a draft carries the parser's placeholder case.
The approval inputs are not in the checkout: the run actor, of which only the object ID's SHA-256 is recorded
(decision 41, option (b)), and the approved capacity records' SHA-256s. A draft carries all-zero placeholders, and
an approved policy refuses them.
Its bytes are C(policy) in the restricted profile: printable ASCII, no BOM and no line ending, at most 64 KiB.
#>
# Loaded alone, this imports the harness and the C4 canonicalizer (s8-c4-evidence.ps1 loads the harness itself).
if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1') }
if (-not (Test-Path Function:\ConvertTo-VLiteS8C4Canonical)) { . (Join-Path $PSScriptRoot 's8-c4-evidence.ps1') }

$script:VLiteS8AcceptorPolicySchema = 'vlite.s8-acceptor-policy/1'
$script:VLiteS8AcceptorPolicyPath = 'src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json'
$script:VLiteS8AcceptorPolicyMaxBytes = 65536
$script:VLiteS8AcceptorWorkflow = '.github/workflows/ci.yml'
$script:VLiteS8AcceptorS7Job = 'ha-azurite'
# P1's draft placeholders: an approved policy refuses each of them.
$script:VLiteS8AcceptorPlaceholderCase = 'synthetic_placeholder'
$script:VLiteS8AcceptorZeroGuid = '00000000-0000-0000-0000-000000000000'
$script:VLiteS8AcceptorZeroHash = '0' * 64
# S7's sources: the targets with an EXPECTED_TESTS registry, and the bootstrap target, whose #[test] functions are its
# whole list. S7a: 97 + 15 + 2, plus ci.yml's named lib tests.
$script:VLiteS8AcceptorS7Registries = @(
    @('ha_disposable_writer_azurite', 'tests/ha_disposable_writer_azurite.rs'),
    @('ha_disposable_writer_admission', 'tests/ha_disposable_writer_admission.rs'))
$script:VLiteS8AcceptorS7Functions = @(,@('authority_bootstrap_azurite', 'tests/authority_bootstrap_azurite.rs'))
# The capabilities, in decision 41's order. A case list comes from source ('modules') or from the owner ('named').
$script:VLiteS8AcceptorCapabilities = @(
    [ordered]@{ kind = 's2-c'; protocol = 'vlite.s2-c/1'; job_name = 'ha-s2-c'; source = 'pending'; residuals = @() }
    [ordered]@{ kind = 's3-b2'; protocol = 'vlite.s3-b2/1'; job_name = 'ha-s3-b2'; source = 'modules'
        parent = 'src/server/backup_policy.rs'; module = 'server::backup_policy'
        mounts = @(@('b2_tests', 'backup_policy_b2_tests.rs'), @('reclaim_tests', 'backup_policy_reclaim_tests.rs'))
        residuals = @(
            'RS7-B06-spool: the spool charge is proven in-process only, and the offline spool reader is deferred until after S8',
            'D6: the S6 portions of B04-B09 are not process-proven') }
    [ordered]@{ kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1'; job_name = 'ha-cr-s4-1'; source = 'named'
        cases = @(
            @('lib', 'server::reader_apply::closure::authority_tests::absent_closes_resolves_and_restarts_without_holds_or_k2b'),
            @('lib', 'server::reader_apply::closure::authority_tests::absent_rejects_current_and_replacement_even_when_authorizer_accepts'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_inputs_fail_closed_without_startup_and_pass_each_error_through'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_plan_is_byte_stable_across_successor_appends_finish_resume_and_supersede'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_plan_uses_checkpoint_a_and_fresh_roster_target_and_live_route'),
            @('lib', 'server::reader_apply::closure::production::tests::absent_refuses_holds_and_ambiguous_checkpoint_settles_without_them'),
            @('lib', 'server::reader_apply::closure::production::tests::no_readers_seam_rechecks_name_sha256_and_etag_on_every_proof'),
            @('lib', 'server::reader_apply::closure::production::tests::reader_enrollment_never_uses_absent_inputs_closures_or_ledger_holds'),
            @('lib', 'server::reader_apply::enrollment::tests::enrollment_verify_refuses_forged_replayed_stale_or_missing_linkage'),
            @('lib', 'server::reader_apply::tests::strict_enroll_authenticates_both_objects_before_pins_or_slots'),
            @('lib', 'server::reader_apply::tests::strict_marked_authority_refuses_a_legacy_config_before_listing_pins_or_slots'),
            @('lib', 'server::reader_apply::tests::strict_reader_binding_generation_must_match_its_service'),
            @('lib', 'server::reader_apply::tests::strict_reenrollment_accepts_only_a_later_baseline_of_the_same_claim'),
            @('lib', 'server::tenant_provisioning::seed::no_readers_authorization::tests::k4_composition::k4_real_wp_b1_accepts_production_begin_finish_and_rejects_k3_inventory'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_authority_moving_before_the_claim_is_stale_and_claims_nothing'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_enrollment_binding_is_recorded_fence_held_after_the_claim'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_evidence_binding_dispatches_like_the_worker'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_managed_change_never_reaches_ordinary_resolve_the_adapter_or_a_claim'),
            @('lib', 'server::tenant_provisioning::worker::readers::tests::dd009_profile_disagreement_or_bad_authority_refuses_without_fallback'),
            @('server_reader_apply_cli', 'legacy_reader_with_memory_bindings_is_unchanged'),
            @('server_reader_apply_cli', 'strict_reader_refuses_memory_bindings_before_any_effect'))
        residuals = @(
            'ReaderEnrollment is Unavailable in production: S8 v1''s tenant has no readers (approved-empty ABSENT, decision 40a); the strict-reader path is evidenced by these tests only.',
            'K3''s production adapters (port/journal adapter, durable resume driver, parent lifecycle composition, serving/route readback adapter, cross-process closed-work registry, handle-relative slot/root resolver) are not installed; live S7/process qualification of them is outstanding.',
            'K4/K5/K6 hold and release mutants survive under approved-empty ABSENT as dormant Handoff-path faults; with K3-F2, K3-F3 and RK1 they are deferred to the Handoff (K5) round.',
            'K2-M9 (enrollment accepting an unmarked authority) was not executed.',
            'Production reader evidence is Evidence::none(); a production provider must independently authenticate and open read-capable Sets.') }
)

function Read-VLiteS8AcceptorSource([string]$Root, [string]$Path) {
    # Strict UTF-8 with LF lines: a CRLF checkout of an LF file reads the same.
    $full = Join-Path $Root $Path.Replace('/', [IO.Path]::DirectorySeparatorChar)
    if (-not [IO.File]::Exists($full)) { throw "s8_acceptor_policy_refused: source: $Path is missing" }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($full)) } catch { throw "s8_acceptor_policy_refused: source: $Path is not UTF-8" }
    if ($text.Length -gt 0 -and $text[0] -eq [char]0xfeff) { $text = $text.Substring(1) }
    return $text.Replace("`r`n", "`n")
}

function Get-VLiteS8AcceptorRegistry([string]$Root, [string]$Path) {
    # const EXPECTED_TESTS: [&str; N] = [ one "name", per line ]; declared once, with N its exact entry count.
    $refusal = "s8_acceptor_policy_refused: s7: $Path has no single exact EXPECTED_TESTS registry"
    $text = Read-VLiteS8AcceptorSource $Root $Path
    $found = [regex]::Matches($text, '(?m)^const EXPECTED_TESTS: \[&str; ([0-9]+)\] = \[\n((?:    "[a-z0-9_]+",\n)*)\];$')
    if ($found.Count -ne 1 -or [regex]::Matches($text, '(?m)^\s*(?:pub(?:\([^)]*\))? )?(?:const|static) EXPECTED_TESTS\b').Count -ne 1) { throw $refusal }
    $names = @(foreach ($entry in [regex]::Matches($found[0].Groups[2].Value, '"([a-z0-9_]+)"')) { $entry.Groups[1].Value })
    if ($names.Count -eq 0 -or $names.Count -ne [int]$found[0].Groups[1].Value) { throw $refusal }
    return ,([string[]]$names)
}

function Get-VLiteS8AcceptorTestFunctions([string]$Root, [string]$Path, [switch]$Nested) {
    # Strict (a target's file or a mounted test module): every #[test] opens the attribute stack of a top-level plain
    # fn without cfg, or it refuses, because such a case would be missed or would not run everywhere. -Nested (a
    # module tree searched for named cases): the plain, ungated #[test] functions at any depth; others are skipped.
    $text = Read-VLiteS8AcceptorSource $Root $Path
    $indent = if ($Nested) { '[ \t]*' } else { '' }
    $names = [Collections.Generic.List[string]]::new()
    foreach ($function in [regex]::Matches($text, "(?m)^(?<attrs>(?:$indent#\[[^\n]*\]\n)*)$indent(?:pub(?:\([^)]*\))? )?fn (?<name>[a-z0-9_]+)\(\)")) {
        $attributes = $function.Groups['attrs'].Value
        if (-not [regex]::IsMatch($attributes, "(?m)^$indent#\[test\]$")) { continue }
        if ([regex]::IsMatch($attributes, '#\[cfg')) {
            if ($Nested) { continue }
            throw "s8_acceptor_policy_refused: source: $Path gates the test $($function.Groups['name'].Value) with cfg"
        }
        $names.Add($function.Groups['name'].Value)
    }
    if (-not $Nested -and [regex]::Matches($text, '(?m)^[ \t]*#\[test\]').Count -ne $names.Count) {
        throw "s8_acceptor_policy_refused: source: $Path has a #[test] that is not a top-level plain function's"
    }
    return ,([string[]]$names.ToArray())
}

function Get-VLiteS8AcceptorWorkflow([string]$Root) {
    # ci.yml's HA Azurite targets and named lib tests, and its job names.
    $text = Read-VLiteS8AcceptorSource $Root $script:VLiteS8AcceptorWorkflow
    $refusal = "s8_acceptor_policy_refused: s7: $script:VLiteS8AcceptorWorkflow"
    $targets = [regex]::Matches($text, '(?m)^      HA_AZURITE_TARGETS: ([a-z0-9_ ]+)$')
    $lib = [regex]::Matches($text, '(?m)^      HA_AZURITE_LIB_TESTS: >-\n((?:        [^\n]+\n)+)')
    if ($targets.Count -ne 1 -or $lib.Count -ne 1) { throw "$refusal has no single HA_AZURITE_TARGETS and HA_AZURITE_LIB_TESTS" }
    $libTests = @($lib[0].Groups[1].Value.Split("`n") | Where-Object { $_.Length -gt 0 } | ForEach-Object { $_.Substring(8) })
    foreach ($case in $libTests) {
        if ($case -cnotmatch '\A[a-z0-9_]+(?:::[a-z0-9_]+)+\z') { throw "$refusal names a lib test outside the path grammar" }
    }
    $jobsAt = [regex]::Matches($text, '(?m)^jobs:\n')
    if ($jobsAt.Count -ne 1) { throw "$refusal has no single jobs section" }
    $jobs = @(foreach ($job in [regex]::Matches($text.Substring($jobsAt[0].Index + $jobsAt[0].Length), '(?m)^  ([a-z0-9][a-z0-9_-]*):$')) { $job.Groups[1].Value })
    return @{ targets = [string[]]@($targets[0].Groups[1].Value.Split(' ', [StringSplitOptions]::RemoveEmptyEntries)); lib = [string[]]$libTests; jobs = [string[]]$jobs }
}

function ConvertTo-VLiteS8AcceptorCases([object[]]$Pairs, [string]$Label) {
    # [{case, target}] sorted ordinally by target, then case, as P1's parser requires; a duplicate refuses.
    $keys = [string[]]@(foreach ($pair in $Pairs) {
        if ($pair[0] -cnotmatch '\A[a-z0-9_]+\z' -or $pair[1] -cnotmatch '\A[a-z0-9_]+(?:::[a-z0-9_]+)*\z') { throw "s8_acceptor_policy_refused: $Label case grammar" }
        "$($pair[0])`n$($pair[1])"
    })
    [Array]::Sort($keys, [StringComparer]::Ordinal)
    for ($index = 1; $index -lt $keys.Count; $index++) {
        if ([string]::Equals($keys[$index - 1], $keys[$index], [StringComparison]::Ordinal)) { throw "s8_acceptor_policy_refused: $Label has a duplicate case" }
    }
    return ,([object[]]@(foreach ($key in $keys) { $parts = $key.Split("`n"); [ordered]@{ case = $parts[1]; target = $parts[0] } }))
}

function Get-VLiteS8AcceptorS7Cases([string]$Root) {
    $workflow = Get-VLiteS8AcceptorWorkflow $Root
    $pairs = [Collections.Generic.List[object]]::new()
    foreach ($source in @($script:VLiteS8AcceptorS7Registries) + @($script:VLiteS8AcceptorS7Functions)) {
        if ($workflow.targets -cnotcontains $source[0]) { throw "s8_acceptor_policy_refused: s7: $($source[0]) is not an HA_AZURITE_TARGETS target" }
    }
    foreach ($source in $script:VLiteS8AcceptorS7Registries) { foreach ($name in (Get-VLiteS8AcceptorRegistry $Root $source[1])) { $pairs.Add(@($source[0], $name)) } }
    foreach ($source in $script:VLiteS8AcceptorS7Functions) { foreach ($name in (Get-VLiteS8AcceptorTestFunctions $Root $source[1])) { $pairs.Add(@($source[0], $name)) } }
    foreach ($case in $workflow.lib) { $pairs.Add(@('lib', $case)) }
    return ,(ConvertTo-VLiteS8AcceptorCases $pairs.ToArray() 's7')
}

function Get-VLiteS8AcceptorModuleCases([string]$Root, $Capability) {
    # Every #[test] function of each test module the parent mounts as #[cfg(test)] #[path = "<file>"] mod <name>;.
    $parent = Read-VLiteS8AcceptorSource $Root $Capability.parent
    $directory = $Capability.parent.Substring(0, $Capability.parent.LastIndexOf('/'))
    $pairs = [Collections.Generic.List[object]]::new()
    foreach ($mount in $Capability.mounts) {
        $declaration = "#[cfg(test)]`n#[path = `"$($mount[1])`"]`nmod $($mount[0]);`n"
        if ($parent.Split([string[]]@($declaration), [StringSplitOptions]::None).Count -ne 2) {
            throw "s8_acceptor_policy_refused: $($Capability.kind): $($Capability.parent) does not mount $($mount[1]) once as $($mount[0])"
        }
        $names = Get-VLiteS8AcceptorTestFunctions $Root "$directory/$($mount[1])"
        if ($names.Count -eq 0) { throw "s8_acceptor_policy_refused: $($Capability.kind): $($mount[1]) has no test" }
        foreach ($name in $names) { $pairs.Add(@('lib', "$($Capability.module)::$($mount[0])::$name")) }
    }
    return ,(ConvertTo-VLiteS8AcceptorCases $pairs.ToArray() $Capability.kind)
}

function Assert-VLiteS8AcceptorNamedCases([string]$Root, $Capability) {
    # Each named case is a #[test] function in source: a lib case in its top-level module's files, any other target's
    # at the top level of tests/<target>.rs. The CI job's exact count proves the full paths.
    $sources = @{}
    foreach ($case in $Capability.cases) {
        $leaf = $case[1].Substring($case[1].LastIndexOf(':') + 1)
        if ([string]::Equals($case[0], 'lib', [StringComparison]::Ordinal)) {
            $segments = $case[1].Split([string[]]@('::'), [StringSplitOptions]::None)
            if ($segments.Count -lt 3 -or -not [string]::Equals($segments[0], 'server', [StringComparison]::Ordinal)) {
                throw "s8_acceptor_policy_refused: $($Capability.kind): $($case[1]) is not a server module's test"
            }
            $scope = "src/server/$($segments[1])"
            if (-not $sources.ContainsKey($scope)) {
                $base = Join-Path $Root ($scope.Replace('/', [IO.Path]::DirectorySeparatorChar))
                $files = @(@(Get-Item -LiteralPath "$base.rs" -ErrorAction Ignore) + @(Get-ChildItem -LiteralPath (Split-Path $base) -Filter "$($segments[1])_*.rs" -File -ErrorAction Ignore) +
                    @(if ([IO.Directory]::Exists($base)) { Get-ChildItem -LiteralPath $base -Filter '*.rs' -File -Recurse }))
                $names = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                foreach ($file in $files) {
                    $relative = $file.FullName.Substring($Root.TrimEnd('\', '/').Length + 1).Replace([IO.Path]::DirectorySeparatorChar, '/')
                    foreach ($name in (Get-VLiteS8AcceptorTestFunctions $Root $relative -Nested)) { $null = $names.Add($name) }
                }
                $sources[$scope] = $names
            }
        } else {
            $scope = "tests/$($case[0]).rs"
            if (-not $sources.ContainsKey($scope)) {
                $sources[$scope] = [Collections.Generic.HashSet[string]]::new([string[]](Get-VLiteS8AcceptorTestFunctions $Root $scope), [StringComparer]::Ordinal)
            }
        }
        if (-not $sources[$scope].Contains($leaf)) { throw "s8_acceptor_policy_refused: $($Capability.kind): no #[test] fn $leaf in $scope" }
    }
}

function Get-VLiteS8AcceptorCapabilities([string]$Root) {
    return ,([object[]]@(foreach ($capability in $script:VLiteS8AcceptorCapabilities) {
        if ([string]::Equals($capability.source, 'modules', [StringComparison]::Ordinal)) {
            $cases = Get-VLiteS8AcceptorModuleCases $Root $capability
        } elseif ([string]::Equals($capability.source, 'named', [StringComparison]::Ordinal)) {
            Assert-VLiteS8AcceptorNamedCases $Root $capability
            $cases = ConvertTo-VLiteS8AcceptorCases $capability.cases $capability.kind
        } else {
            $cases = ConvertTo-VLiteS8AcceptorCases @(,@('lib', $script:VLiteS8AcceptorPlaceholderCase)) $capability.kind
        }
        [ordered]@{ job_name = $capability.job_name; kind = $capability.kind; protocol = $capability.protocol
            required_cases = $cases; residuals = [string[]]@($capability.residuals) }
    }))
}

function ConvertTo-VLiteS8AcceptorRunActor([string]$DirectoryId, [string]$ObjectId) {
    # Decision 41 option (b): the object ID's SHA-256 only, over the lowercase GUID's ASCII, never the ID itself.
    $guid = '\A[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\z'
    if ($DirectoryId -cnotmatch $guid -or $ObjectId -cnotmatch $guid) { throw 's8_acceptor_policy_refused: run_actor: a directory or object ID is not a GUID' }
    return [ordered]@{ directory_id = $DirectoryId.ToLowerInvariant()
        object_id_sha256 = (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($ObjectId.ToLowerInvariant()))) }
}

function Get-VLiteS8AcceptorResourceGroupId {
    # P1's form: /subscriptions/<lowercase GUID>/resourcegroups/<lowercase name>.
    return "/subscriptions/$($script:VLiteS8Subscription.ToLowerInvariant())/resourcegroups/$($script:VLiteS8Group.ToLowerInvariant())"
}

function New-VLiteS8AcceptorPolicy {
    # A draft carries P1's placeholders unless given approval inputs; an approved policy requires real ones.
    param([string]$Root = $script:VLiteS8Repo, [string]$Status = 'draft', $RunActor = $null, [string[]]$CapacityRecords = @())
    if ($Status -cnotin @('draft', 'approved')) { throw 's8_acceptor_policy_refused: status' }
    if ($null -eq $RunActor) { $RunActor = [ordered]@{ directory_id = $script:VLiteS8AcceptorZeroGuid; object_id_sha256 = $script:VLiteS8AcceptorZeroHash } }
    if ($CapacityRecords.Count -eq 0) { $CapacityRecords = @($script:VLiteS8AcceptorZeroHash) }
    $records = [string[]]@($CapacityRecords)
    [Array]::Sort($records, [StringComparer]::Ordinal)
    $policy = [ordered]@{
        acceptor = [ordered]@{ authentication_kind = 'entra-managed-identity'; verb = 'tenant-deployment d9-accept'; workload = 'drv' }
        capabilities = Get-VLiteS8AcceptorCapabilities $Root
        capacity = [ordered]@{ approved_records = $records }
        controls = [ordered]@{ campaign_ended = 'control/v1/campaign-ended.json'; revoked_prefix = 'control/v1/revoked/' }
        domain = 's8-campaign'
        locators = [ordered]@{ image_receipt = 'receipts/v1/image.json'; request_prefix = 'requests/v1/' }
        repository = 'mahpate/Vlite'
        resource_group_id = Get-VLiteS8AcceptorResourceGroupId
        run_actor = [ordered]@{ directory_id = [string]$RunActor.directory_id; object_id_sha256 = [string]$RunActor.object_id_sha256 }
        s7 = [ordered]@{ job_name = $script:VLiteS8AcceptorS7Job; required_cases = Get-VLiteS8AcceptorS7Cases $Root; workflow_path = $script:VLiteS8AcceptorWorkflow }
        schema = $script:VLiteS8AcceptorPolicySchema
        status = $Status
    }
    Assert-VLiteS8AcceptorPolicy $policy $Root
    return $policy
}

function Assert-VLiteS8AcceptorPolicy($Policy, [string]$Root = $script:VLiteS8Repo) {
    # P1's parser rules, so a generated policy always parses, and approval's: no placeholder, every job in ci.yml.
    $refusal = 's8_acceptor_policy_refused'
    if ($Policy.run_actor.directory_id -cnotmatch '\A[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\z' -or
        $Policy.run_actor.object_id_sha256 -cnotmatch '\A[0-9a-f]{64}\z') { throw "${refusal}: run_actor" }
    $records = [string[]]@($Policy.capacity.approved_records)
    if ($records.Count -eq 0) { throw "${refusal}: capacity" }
    for ($index = 0; $index -lt $records.Count; $index++) {
        if ($records[$index] -cnotmatch '\A[0-9a-f]{64}\z' -or ($index -gt 0 -and [string]::CompareOrdinal($records[$index - 1], $records[$index]) -ge 0)) { throw "${refusal}: capacity" }
    }
    $lists = @(,@('s7', $Policy.s7.job_name, $Policy.s7.required_cases)) + @(foreach ($capability in $Policy.capabilities) { ,@($capability.kind, $capability.job_name, $capability.required_cases) })
    if (@($Policy.capabilities).Count -ne 3 -or (@($Policy.capabilities | ForEach-Object { $_.kind }) -join ',') -cne 's2-c,s3-b2,cr-s4-1') { throw "${refusal}: capabilities" }
    foreach ($list in $lists) {
        $cases = @($list[2])
        if ([string]::IsNullOrEmpty($list[1]) -or $cases.Count -eq 0) { throw "${refusal}: $($list[0]) needs a job and cases" }
        for ($index = 1; $index -lt $cases.Count; $index++) {
            $order = [string]::CompareOrdinal($cases[$index - 1].target, $cases[$index].target)
            if ($order -eq 0) { $order = [string]::CompareOrdinal($cases[$index - 1].case, $cases[$index].case) }
            if ($order -ge 0) { throw "${refusal}: $($list[0]) cases are not strictly ascending" }
        }
    }
    foreach ($capability in $Policy.capabilities) {
        if (@($capability.residuals | Where-Object { [string]::IsNullOrEmpty($_) }).Count -gt 0) { throw "${refusal}: $($capability.kind) residual" }
    }
    if ([string]::Equals($Policy.status, 'approved', [StringComparison]::Ordinal)) {
        if ([string]::Equals($Policy.run_actor.directory_id, $script:VLiteS8AcceptorZeroGuid, [StringComparison]::Ordinal) -or
            [string]::Equals($Policy.run_actor.object_id_sha256, $script:VLiteS8AcceptorZeroHash, [StringComparison]::Ordinal) -or
            [string]::Equals($Policy.run_actor.object_id_sha256, (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($script:VLiteS8AcceptorZeroGuid))), [StringComparison]::Ordinal)) {
            throw "${refusal}: approval: the run actor is a placeholder"
        }
        if ($records -ccontains $script:VLiteS8AcceptorZeroHash) { throw "${refusal}: approval: a capacity record is a placeholder" }
        foreach ($list in $lists) {
            if (@($list[2] | Where-Object { [string]::Equals($_.case, $script:VLiteS8AcceptorPlaceholderCase, [StringComparison]::Ordinal) }).Count -gt 0) {
                throw "${refusal}: approval: $($list[0]) still has the placeholder case"
            }
        }
        $jobs = (Get-VLiteS8AcceptorWorkflow $Root).jobs
        foreach ($list in $lists) { if ($jobs -cnotcontains $list[1]) { throw "${refusal}: approval: $($list[0])'s job $($list[1]) is not in $script:VLiteS8AcceptorWorkflow" } }
    }
}

function Get-VLiteS8AcceptorPolicyBytes {
    param([string]$Root = $script:VLiteS8Repo, [string]$Status = 'draft', $RunActor = $null, [string[]]$CapacityRecords = @())
    # C(policy) in the C4 restricted profile, which refuses anything but printable ASCII, so there is no line ending.
    $bytes = [Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical (New-VLiteS8AcceptorPolicy -Root $Root -Status $Status -RunActor $RunActor -CapacityRecords $CapacityRecords)))
    if ($bytes.Length -gt $script:VLiteS8AcceptorPolicyMaxBytes) { throw "s8_acceptor_policy_refused: the policy exceeds $script:VLiteS8AcceptorPolicyMaxBytes bytes" }
    return ,$bytes
}

function Assert-VLiteS8AcceptorPolicyFile([byte[]]$Committed, [string]$Root = $script:VLiteS8Repo) {
    # The committed bytes must be exactly what this checkout derives, with the committed file's own status and
    # approval inputs, so every derived section is held to the checkout.
    $refusal = 's8_acceptor_policy_refused: the committed policy is not C(policy) for this checkout'
    try {
        $text = [Text.UTF8Encoding]::new($false, $true).GetString($Committed)
        $document = ConvertFrom-VLiteS8Json $text
    } catch { throw $refusal }
    if ($document -isnot [Collections.IDictionary] -or $document.run_actor -isnot [Collections.IDictionary] -or $document.capacity -isnot [Collections.IDictionary]) { throw $refusal }
    $expected = Get-VLiteS8AcceptorPolicyBytes -Root $Root -Status ([string]$document.status) -RunActor $document.run_actor -CapacityRecords ([string[]]@($document.capacity.approved_records))
    if (-not [string]::Equals([Convert]::ToBase64String($expected), [Convert]::ToBase64String($Committed), [StringComparison]::Ordinal)) { throw $refusal }
}
