#Requires -Version 5.1
param([switch]$Mutants, [string[]]$MutantIds = @(), [switch]$WritePolicy)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-acceptor-policy.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Get-Message([scriptblock]$Action) {
    try { & $Action | Out-Null } catch { return $_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Expected) {
    $message = Get-Message $Action
    Assert ([string]::Equals($message, $Expected, [StringComparison]::Ordinal)) "Expected '$Expected', got '$message'"
}
function Same([string]$Actual, [string]$Expected, [string]$Message) {
    Assert ([string]::Equals($Actual, $Expected, [StringComparison]::Ordinal)) "${Message}: '$Actual'"
}

# A mutant copy reads the real checkout's sources through VLITE_S8_ACCEPTOR_REPO.
$script:RealRoot = if ($env:VLITE_S8_ACCEPTOR_REPO) { $env:VLITE_S8_ACCEPTOR_REPO } else { $script:VLiteS8Repo }
$script:Utf8 = [Text.UTF8Encoding]::new($false)
$script:RealCapabilities = $script:VLiteS8AcceptorCapabilities
# The fixture's capabilities: s2-c from source modules is not needed; s2-c here is named, so an approved fixture policy
# has no placeholder.
$script:FixtureCapabilities = @(
    [ordered]@{ kind = 's2-c'; protocol = 'vlite.s2-c/1'; job_name = 'ha-s2-c'; source = 'named'; cases = @(,@('cli_target', 'cli_case')); residuals = @() }
    [ordered]@{ kind = 's3-b2'; protocol = 'vlite.s3-b2/1'; job_name = 'ha-s3-b2'; source = 'modules'
        parent = 'src/server/backup_policy.rs'; module = 'server::backup_policy'
        mounts = @(@('b2_tests', 'backup_policy_b2_tests.rs'), @('reclaim_tests', 'backup_policy_reclaim_tests.rs')); residuals = @('a residual') }
    [ordered]@{ kind = 'cr-s4-1'; protocol = 'vlite.cr-s4-1/1'; job_name = 'ha-cr-s4-1'; source = 'named'
        cases = @(@('lib', 'server::tenant_provisioning::worker::readers::tests::named_two'), @('lib', 'server::reader_apply::tests::named_one'))
        residuals = @('first', 'second') }
)
$script:FixtureFiles = [ordered]@{
    '.github/workflows/ci.yml' = "name: CI`non:`n  push:`n  workflow_dispatch:`njobs:`n  ha-azurite:`n    runs-on: ubuntu-24.04`n    env:`n" +
        "      HA_AZURITE_TARGETS: other_azurite ha_disposable_writer_azurite ha_disposable_writer_admission authority_bootstrap_azurite`n" +
        "      # The named lib tests.`n      HA_AZURITE_LIB_TESTS: >-`n        server::beta::tests::azurite_two`n        server::alpha::tests::azurite_one`n" +
        "      # Containers.`n      HA_AZURITE_LIB_CONTAINERS: X`n  ha-s2-c:`n    runs-on: x`n  ha-s3-b2:`n    runs-on: x`n  ha-cr-s4-1:`n    runs-on: x`n"
    'tests/ha_disposable_writer_azurite.rs' = "use std::x;`n`nconst EXPECTED_TESTS: [&str; 4] = [`n    `"a_case`",`n    `"a1_case`",`n    `"ab_case`",`n    `"registered_tests_match_the_static_expectation`",`n];`n`nfn registered() { EXPECTED_TESTS }`n"
    'tests/ha_disposable_writer_admission.rs' = "const EXPECTED_TESTS: [&str; 1] = [`n    `"adm_one`",`n];`n"
    'tests/authority_bootstrap_azurite.rs' = "fn helper() {}`n`n#[test]`n#[ignore = `"needs Azurite`"]`nfn boot_two() {`n}`n`n#[test]`n#[ignore = `"needs Azurite`"]`nfn boot_one() {`n}`n"
    'src/server/backup_policy.rs' = "pub fn x() {}`n`n#[cfg(test)]`n#[path = `"backup_policy_b2_tests.rs`"]`nmod b2_tests;`n`n#[cfg(test)]`n#[path = `"backup_policy_reclaim_tests.rs`"]`nmod reclaim_tests;`n"
    'src/server/backup_policy_b2_tests.rs' = "use super::*;`n`n#[cfg(target_os = `"linux`")]`nfn spy() {}`n`n#[test]`nfn b2_zeta() {}`n`n#[test]`nfn b2_alpha() {}`n"
    'src/server/backup_policy_reclaim_tests.rs' = "#[test]`nfn reclaim_only() {}`n"
    'src/server/reader_apply.rs' = "pub fn y() {}`n`n#[cfg(test)]`nmod tests {`n    #[test]`n    fn named_one() {}`n}`n"
    'src/server/tenant_provisioning/worker/readers.rs' = "#[cfg(test)]`nmod tests {`n    #[test]`n    #[cfg(unix)]`n    fn gated_elsewhere() {}`n`n    #[test]`n    fn named_two() {}`n}`n"
    'src/server/tenant_provisioning_extra.rs' = "#[test] fn inline_elsewhere() {}`n"
    'tests/cli_target.rs' = "#[test]`nfn cli_case() {}`n"
}
function New-Fixture([hashtable]$Changes = @{}, [switch]$Crlf) {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-acceptor-policy-' + [guid]::NewGuid().ToString('N'))
    $files = [ordered]@{}
    foreach ($name in @($script:FixtureFiles.Keys)) { $files[$name] = $script:FixtureFiles[$name] }
    foreach ($name in @($Changes.Keys)) { $files[$name] = $Changes[$name] }
    foreach ($name in @($files.Keys)) {
        if ($null -eq $files[$name]) { continue }
        $path = Join-Path $root ($name.Replace('/', [IO.Path]::DirectorySeparatorChar))
        $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $path))
        $text = $files[$name]
        if ($Crlf) { $text = $text.Replace("`n", "`r`n") }
        if ($text -is [byte[]]) { [IO.File]::WriteAllBytes($path, $text) } else { [IO.File]::WriteAllText($path, $text, $script:Utf8) }
    }
    return $root
}
function Remove-Fixture([string]$Root) { if ($Root -and (Test-Path -LiteralPath $Root)) { Remove-Item -LiteralPath $Root -Recurse -Force } }
function Use-FixtureCapabilities([scriptblock]$Body) {
    $script:VLiteS8AcceptorCapabilities = $script:FixtureCapabilities
    try { & $Body } finally { $script:VLiteS8AcceptorCapabilities = $script:RealCapabilities }
}
function Get-Cases($Cases) { (@($Cases | ForEach-Object { "$($_.target)|$($_.case)" }) -join ',') }
function Get-CaseSha256($Cases) { Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes((ConvertTo-VLiteS8C4Canonical $Cases))) }
$script:FixtureActor = ConvertTo-VLiteS8AcceptorRunActor '11111111-1111-4111-8111-111111111111' '22222222-2222-4222-8222-222222222222'
$script:FixtureRecord = 'c' * 64

# --- The fixture: what each source contributes, in P1's order. ---
foreach ($codepoint in 0x200B, 0xFEFF) {
    Refuses { New-VLiteS8AcceptorPolicy -Status ('draft' + [char]$codepoint) } 's8_acceptor_policy_refused: status'
}
Use-FixtureCapabilities {
    $root = New-Fixture
    try {
        $policy = New-VLiteS8AcceptorPolicy -Root $root
        # Ordinal: a1_case, a_case, ab_case ('1' < '_' < 'b'); culture order puts a_case first.
        Same (Get-Cases $policy.s7.required_cases) ('authority_bootstrap_azurite|boot_one,authority_bootstrap_azurite|boot_two,ha_disposable_writer_admission|adm_one,' +
            'ha_disposable_writer_azurite|a1_case,ha_disposable_writer_azurite|a_case,ha_disposable_writer_azurite|ab_case,ha_disposable_writer_azurite|registered_tests_match_the_static_expectation,' +
            'lib|server::alpha::tests::azurite_one,lib|server::beta::tests::azurite_two') 'the S7 cases are not the four sources, sorted ordinally'
        Same (Get-Cases $policy.capabilities[1].required_cases) 'lib|server::backup_policy::b2_tests::b2_alpha,lib|server::backup_policy::b2_tests::b2_zeta,lib|server::backup_policy::reclaim_tests::reclaim_only' `
            's3-b2 is not every test of the mounted modules'
        Same (Get-Cases $policy.capabilities[2].required_cases) 'lib|server::reader_apply::tests::named_one,lib|server::tenant_provisioning::worker::readers::tests::named_two' 'the named cases are not sorted'
        Same (@($policy.capabilities | ForEach-Object { "$($_.kind)/$($_.job_name)/$($_.protocol)" }) -join ',') 's2-c/ha-s2-c/vlite.s2-c/1,s3-b2/ha-s3-b2/vlite.s3-b2/1,cr-s4-1/ha-cr-s4-1/vlite.cr-s4-1/1' 'the capabilities'
        Same $policy.resource_group_id '/subscriptions/82506e98-9fdb-41f5-ab67-031005041a26/resourcegroups/vlite-ha-test-20261126' 'the resource group is not P1''s lowercase form'
        Same "$($policy.run_actor.directory_id)/$($policy.run_actor.object_id_sha256)/$($policy.capacity.approved_records -join ',')/$($policy.status)" `
            "$script:VLiteS8AcceptorZeroGuid/$script:VLiteS8AcceptorZeroHash/$script:VLiteS8AcceptorZeroHash/draft" 'a draft does not carry the placeholders'
        $bytes = Get-VLiteS8AcceptorPolicyBytes -Root $root
        Assert (@($bytes | Where-Object { $_ -lt 0x20 -or $_ -gt 0x7e }).Count -eq 0 -and $bytes[0] -eq 0x7b -and $bytes[-1] -eq 0x7d) 'the bytes are not one line of printable ASCII'
        $text = [Text.Encoding]::ASCII.GetString($bytes)
        Assert ($text.Contains('"acceptor":{"authentication_kind":"entra-managed-identity","verb":"tenant-deployment d9-accept","workload":"drv"},"capabilities":[')) 'the keys are not sorted'
        Assert ($text.Contains('"controls":{"campaign_ended":"control/v1/campaign-ended.json","revoked_prefix":"control/v1/revoked/"}')) 'the controls'
        Assert ($text.Contains('"locators":{"image_receipt":"receipts/v1/image.json","request_prefix":"requests/v1/"}')) 'the locators'
        Assert ($text.EndsWith('"schema":"vlite.s8-acceptor-policy/1","status":"draft"}', [StringComparison]::Ordinal)) 'the tail'
        # A CRLF checkout derives the same bytes.
        $crlf = New-Fixture -Crlf
        try { Same ([Convert]::ToBase64String((Get-VLiteS8AcceptorPolicyBytes -Root $crlf))) ([Convert]::ToBase64String($bytes)) 'a CRLF checkout derives other bytes' } finally { Remove-Fixture $crlf }
        # The size bound, at the boundary.
        $max = $script:VLiteS8AcceptorPolicyMaxBytes
        try {
            $script:VLiteS8AcceptorPolicyMaxBytes = $bytes.Length
            Assert ((Get-VLiteS8AcceptorPolicyBytes -Root $root).Length -eq $bytes.Length) 'a policy at the bound refuses'
            $script:VLiteS8AcceptorPolicyMaxBytes = $bytes.Length - 1
            Refuses { Get-VLiteS8AcceptorPolicyBytes -Root $root } "s8_acceptor_policy_refused: the policy exceeds $($bytes.Length - 1) bytes"
        } finally { $script:VLiteS8AcceptorPolicyMaxBytes = $max }
        # The committed file: exact bytes pass; anything else refuses.
        Assert-VLiteS8AcceptorPolicyFile $bytes $root
        $fileRefusal = 's8_acceptor_policy_refused: the committed policy is not C(policy) for this checkout'
        foreach ($bad in @(
            ([byte[]]($bytes + [byte]0x0a)),
            ([byte[]](@([byte]0xef, [byte]0xbb, [byte]0xbf) + $bytes)),
            ([Text.Encoding]::ASCII.GetBytes($text.Replace('"domain":"s8-campaign"', '"domain": "s8-campaign"'))),
            ([Text.Encoding]::ASCII.GetBytes($text.Replace('azurite_one', 'azurite_three'))),
            ([Text.Encoding]::ASCII.GetBytes('not json')))) {
            Refuses { Assert-VLiteS8AcceptorPolicyFile $bad $root } $fileRefusal
        }
        Refuses { Assert-VLiteS8AcceptorPolicyFile ([Text.Encoding]::ASCII.GetBytes($text.Replace('"status":"draft"', '"status":"approved"'))) $root } `
            's8_acceptor_policy_refused: approval: the run actor is a placeholder'
    } finally { Remove-Fixture $root }
}

# --- Each source refuses what it can't vouch for. ---
$registry = 'tests/ha_disposable_writer_azurite.rs'
$boot = 'tests/authority_bootstrap_azurite.rs'
$cases = @(
    @(@{ $registry = "const EXPECTED_TESTS: [&str; 4] = [`n    `"a_case`",`n    `"ab_case`",`n    `"registered_tests_match_the_static_expectation`",`n];`n" },
        "s8_acceptor_policy_refused: s7: $registry has no single exact EXPECTED_TESTS registry"),
    @(@{ $registry = "const EXPECTED_TESTS: [&str; 1] = [`n    `"a_case`",`n];`nconst EXPECTED_TESTS: [&str; 1] = [`n    `"ab_case`",`n];`n" },
        "s8_acceptor_policy_refused: s7: $registry has no single exact EXPECTED_TESTS registry"),
    @(@{ $registry = "const EXPECTED_TESTS: [&str; 1] = [`n    `"a_case`",`n];`nstatic EXPECTED_TESTS: u8 = 0;`n" },
        "s8_acceptor_policy_refused: s7: $registry has no single exact EXPECTED_TESTS registry"),
    @(@{ $registry = "const EXPECTED_TESTS: [&str; 2] = [`n    `"a_case`",`n    `"Upper_case`",`n];`n" },
        "s8_acceptor_policy_refused: s7: $registry has no single exact EXPECTED_TESTS registry"),
    @(@{ $registry = "const EXPECTED_TESTS: [&str; 0] = [`n];`n" }, "s8_acceptor_policy_refused: s7: $registry has no single exact EXPECTED_TESTS registry"),
    @(@{ $boot = "#[test]`n#[cfg(unix)]`nfn boot_one() {}`n" }, "s8_acceptor_policy_refused: source: $boot gates the test boot_one with cfg"),
    @(@{ $boot = "#[test]`nfn boot_one() {}`n`nmod inner {`n    #[test]`n    fn boot_inner() {}`n}`n" },
        "s8_acceptor_policy_refused: source: $boot has a #[test] that is not a top-level plain function's"),
    @(@{ $boot = "#[test]`n/// documented`nfn boot_one() {}`n" }, "s8_acceptor_policy_refused: source: $boot has a #[test] that is not a top-level plain function's"),
    @(@{ $boot = "#[test] fn boot_one() {}`n" }, "s8_acceptor_policy_refused: source: $boot has a #[test] that is not a top-level plain function's"),
    @(@{ $boot = $null }, "s8_acceptor_policy_refused: source: $boot is missing"),
    @(@{ $boot = [byte[]]@(0x23, 0x5b, 0xff, 0x5d) }, "s8_acceptor_policy_refused: source: $boot is not UTF-8"),
    @(@{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace(' authority_bootstrap_azurite', '') },
        's8_acceptor_policy_refused: s7: authority_bootstrap_azurite is not an HA_AZURITE_TARGETS target'),
    @(@{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace('HA_AZURITE_LIB_TESTS', 'HA_AZURITE_LIB_TEST') },
        's8_acceptor_policy_refused: s7: .github/workflows/ci.yml has no single HA_AZURITE_TARGETS and HA_AZURITE_LIB_TESTS'),
    @(@{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace('server::beta::tests::azurite_two', 'server::Beta::tests::azurite_two') },
        's8_acceptor_policy_refused: s7: .github/workflows/ci.yml names a lib test outside the path grammar'),
    @(@{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace('server::beta::tests::azurite_two', 'server::alpha::tests::azurite_one') },
        's8_acceptor_policy_refused: s7 has a duplicate case'),
    @(@{ 'src/server/backup_policy.rs' = $script:FixtureFiles['src/server/backup_policy.rs'].Replace("#[cfg(test)]`n#[path = `"backup_policy_reclaim_tests.rs`"]", "#[path = `"backup_policy_reclaim_tests.rs`"]") },
        's8_acceptor_policy_refused: s3-b2: src/server/backup_policy.rs does not mount backup_policy_reclaim_tests.rs once as reclaim_tests'),
    @(@{ 'src/server/backup_policy.rs' = $script:FixtureFiles['src/server/backup_policy.rs'] + "#[cfg(test)]`n#[path = `"backup_policy_b2_tests.rs`"]`nmod b2_tests;`n" },
        's8_acceptor_policy_refused: s3-b2: src/server/backup_policy.rs does not mount backup_policy_b2_tests.rs once as b2_tests'),
    @(@{ 'src/server/backup_policy_reclaim_tests.rs' = "fn not_a_test() {}`n" }, 's8_acceptor_policy_refused: s3-b2: backup_policy_reclaim_tests.rs has no test'),
    @(@{ 'src/server/reader_apply.rs' = "mod tests {`n    #[test]`n    fn named_other() {}`n}`n" },
        's8_acceptor_policy_refused: cr-s4-1: no #[test] fn named_one in src/server/reader_apply'),
    @(@{ 'src/server/reader_apply.rs' = "mod tests {`n    #[test]`n    #[cfg(unix)]`n    fn named_one() {}`n}`n" },
        's8_acceptor_policy_refused: cr-s4-1: no #[test] fn named_one in src/server/reader_apply'),
    @(@{ 'tests/cli_target.rs' = "fn cli_case() {}`n" }, 's8_acceptor_policy_refused: s2-c: no #[test] fn cli_case in tests/cli_target.rs'))
Use-FixtureCapabilities {
    foreach ($case in $cases) {
        $root = New-Fixture $case[0]
        try { Refuses { New-VLiteS8AcceptorPolicy -Root $root } $case[1] } finally { Remove-Fixture $root }
    }
    $root = New-Fixture
    try {
        # A named lib case must be a server module's test.
        $script:FixtureCapabilities[2].cases = @(,@('lib', 'reader_apply::tests::named_one'))
        Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: cr-s4-1: reader_apply::tests::named_one is not a server module''s test'
        $script:FixtureCapabilities[2].cases = @(@('lib', 'server::reader_apply::tests::named_one'), @('lib', 'server::reader_apply::tests::named_one'))
        Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: cr-s4-1 has a duplicate case'
    } finally {
        $script:FixtureCapabilities[2].cases = @(@('lib', 'server::tenant_provisioning::worker::readers::tests::named_two'), @('lib', 'server::reader_apply::tests::named_one'))
        Remove-Fixture $root
    }
}

# --- A gated named case: only an exact line of its capability's allowlist admits it, and only in a module tree. ---
Use-FixtureCapabilities {
    $named = 'lib|server::reader_apply::tests::named_one,lib|server::tenant_provisioning::worker::readers::tests::named_two'
    try {
        $script:FixtureCapabilities[2].cfgs = @('#[cfg(unix)]', '#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]')
        foreach ($allowed in @(
            "mod tests {`n    #[test]`n    #[cfg(unix)]`n    fn named_one() {}`n}`n",
            "mod tests {`n    #[cfg(any(target_os = `"linux`", feature = `"ha-fault-barriers`"))]`n    #[test]`n    fn named_one() {}`n}`n")) {
            $root = New-Fixture @{ 'src/server/reader_apply.rs' = $allowed }
            try { Same (Get-Cases (New-VLiteS8AcceptorPolicy -Root $root).capabilities[2].required_cases) $named 'an allowed gate does not admit its case' } finally { Remove-Fixture $root }
        }
        # Another gate, an allowed gate beside another, cfg_attr, or a line that isn't exactly the allowed one.
        foreach ($gated in @(
            "mod tests {`n    #[test]`n    #[cfg(windows)]`n    fn named_one() {}`n}`n",
            "mod tests {`n    #[cfg(unix)]`n    #[cfg(feature = `"x`")]`n    #[test]`n    fn named_one() {}`n}`n",
            "mod tests {`n    #[test]`n    #[cfg_attr(unix, ignore)]`n    fn named_one() {}`n}`n",
            "mod tests {`n    #[test]`n    #[cfg(unix )]`n    fn named_one() {}`n}`n")) {
            $root = New-Fixture @{ 'src/server/reader_apply.rs' = $gated }
            try { Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: cr-s4-1: no #[test] fn named_one in src/server/reader_apply' } finally { Remove-Fixture $root }
        }
        # Called directly, a module tree skips a gated case unless -Cfgs lists its gate: omitted and an explicit null
        # admit no gate (an explicit null once threw from [Array]::IndexOf instead).
        $root = New-Fixture @{ 'src/server/reader_apply.rs' = "mod tests {`n    #[test]`n    #[cfg(unix)]`n    fn gated() {}`n`n    #[test]`n    fn plain() {}`n}`n" }
        try {
            Same ((Get-VLiteS8AcceptorTestFunctions $root 'src/server/reader_apply.rs' -Nested) -join ',') 'plain' 'omitted -Cfgs admitted a gate'
            Same ((Get-VLiteS8AcceptorTestFunctions $root 'src/server/reader_apply.rs' -Nested -Cfgs $null) -join ',') 'plain' 'an explicit null -Cfgs admitted a gate or threw'
            Same ((Get-VLiteS8AcceptorTestFunctions $root 'src/server/reader_apply.rs' -Nested -Cfgs @('#[cfg(unix)]')) -join ',') 'gated,plain' 'an allowed gate does not admit its case'
        } finally { Remove-Fixture $root }
        # A target's file is scanned strictly: an allowed gate there still refuses.
        $script:FixtureCapabilities[0].cfgs = @('#[cfg(unix)]')
        $root = New-Fixture @{ 'tests/cli_target.rs' = "#[test]`n#[cfg(unix)]`nfn cli_case() {}`n" }
        try { Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: source: tests/cli_target.rs gates the test cli_case with cfg' } finally { Remove-Fixture $root }
        # The allowlist holds single cfg lines, on a named capability only.
        $root = New-Fixture
        try {
            $script:FixtureCapabilities[2].cfgs = @('#[cfg(unix)] #[cfg(windows)]')
            Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: cr-s4-1: cfg grammar: #[cfg(unix)] #[cfg(windows)]'
            $script:FixtureCapabilities[2].Remove('cfgs')
            $script:FixtureCapabilities[1].cfgs = @('#[cfg(unix)]')
            Refuses { New-VLiteS8AcceptorPolicy -Root $root } 's8_acceptor_policy_refused: s3-b2: cfgs are for named cases only'
        } finally { Remove-Fixture $root }
    } finally { foreach ($capability in $script:FixtureCapabilities) { $capability.Remove('cfgs') } }
}

# --- Approval: real inputs only, and every job in ci.yml. ---
Use-FixtureCapabilities {
    $root = New-Fixture
    try {
        Same ((ConvertTo-VLiteS8AcceptorRunActor '11111111-1111-4111-8111-111111111111' '22222222-2222-4222-8222-22222222222A').object_id_sha256) `
            (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes('22222222-2222-4222-8222-22222222222a'))) 'the object ID is not hashed in lowercase'
        Same $script:FixtureActor.directory_id '11111111-1111-4111-8111-111111111111' 'the directory ID'
        Refuses { ConvertTo-VLiteS8AcceptorRunActor '11111111-1111-4111-8111-111111111111' 'not-a-guid' } 's8_acceptor_policy_refused: run_actor: a directory or object ID is not a GUID'
        $approved = New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor $script:FixtureActor -CapacityRecords @(('d' * 64), $script:FixtureRecord)
        Same ($approved.capacity.approved_records -join ',') "$script:FixtureRecord,$('d' * 64)" 'the records are not sorted'
        Same $approved.run_actor.object_id_sha256 (Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes('22222222-2222-4222-8222-222222222222'))) 'the object hash'
        $approvedBytes = Get-VLiteS8AcceptorPolicyBytes -Root $root -Status approved -RunActor $script:FixtureActor -CapacityRecords @($script:FixtureRecord)
        Assert-VLiteS8AcceptorPolicyFile $approvedBytes $root
        # -WritePolicy's bytes keep the committed file's own status and approval inputs: a regeneration never turns the
        # approved policy back into a draft, and a draft stays the draft.
        Same ([Convert]::ToBase64String((Get-VLiteS8AcceptorPolicyRewrite $approvedBytes $root))) ([Convert]::ToBase64String($approvedBytes)) 'a regeneration reverted the approved policy'
        $draftBytes = Get-VLiteS8AcceptorPolicyBytes -Root $root
        Same ([Convert]::ToBase64String((Get-VLiteS8AcceptorPolicyRewrite $draftBytes $root))) ([Convert]::ToBase64String($draftBytes)) 'a regeneration changed the draft'
        Same ([Convert]::ToBase64String((Get-VLiteS8AcceptorPolicyRewrite $null $root))) ([Convert]::ToBase64String($draftBytes)) 'a first regeneration is not the draft'
        # The derived sections still follow the checkout: a new required case is regenerated into the approved policy.
        $moreCases = New-Fixture @{ 'tests/authority_bootstrap_azurite.rs' = $script:FixtureFiles['tests/authority_bootstrap_azurite.rs'] + "`n#[test]`n#[ignore = `"needs Azurite`"]`nfn boot_three() {`n}`n" }
        try {
            $rewritten = Get-VLiteS8AcceptorPolicyRewrite $approvedBytes $moreCases
            Assert (-not [string]::Equals([Convert]::ToBase64String($rewritten), [Convert]::ToBase64String($approvedBytes), [StringComparison]::Ordinal)) 'a regeneration kept stale derived sections'
            Assert-VLiteS8AcceptorPolicyFile $rewritten $moreCases
            $document = ConvertFrom-VLiteS8Json ([Text.Encoding]::ASCII.GetString($rewritten))
            Same "$($document.status)/$($document.run_actor.object_id_sha256)/$($document.capacity.approved_records -join ',')" `
                "approved/$($script:FixtureActor.object_id_sha256)/$script:FixtureRecord" 'a regeneration dropped the approval inputs'
        } finally { Remove-Fixture $moreCases }
        foreach ($unreadable in @('{"status":', '{}', '[]', ([string][char]0xFEFF + '{}'))) {
            Refuses { Get-VLiteS8AcceptorPolicyRewrite ([Text.Encoding]::UTF8.GetBytes($unreadable)) $root } 's8_acceptor_policy_refused: the committed policy is unreadable; restore it from git before regenerating'
        }
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -CapacityRecords @($script:FixtureRecord) } 's8_acceptor_policy_refused: approval: the run actor is a placeholder'
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor (ConvertTo-VLiteS8AcceptorRunActor '11111111-1111-4111-8111-111111111111' $script:VLiteS8AcceptorZeroGuid) -CapacityRecords @($script:FixtureRecord) } `
            's8_acceptor_policy_refused: approval: the run actor is a placeholder'
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor $script:FixtureActor } 's8_acceptor_policy_refused: approval: a capacity record is a placeholder'
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor $script:FixtureActor -CapacityRecords @($script:FixtureRecord, $script:FixtureRecord) } 's8_acceptor_policy_refused: capacity'
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor $script:FixtureActor -CapacityRecords @('C' * 64) } 's8_acceptor_policy_refused: capacity'
        Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status final } 's8_acceptor_policy_refused: status'
        $missingJob = New-Fixture @{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace("  ha-cr-s4-1:`n", "  ha-cr-s4:`n") }
        try {
            $null = New-VLiteS8AcceptorPolicy -Root $missingJob
            Refuses { New-VLiteS8AcceptorPolicy -Root $missingJob -Status approved -RunActor $script:FixtureActor -CapacityRecords @($script:FixtureRecord) } `
                's8_acceptor_policy_refused: approval: cr-s4-1''s job ha-cr-s4-1 is not in .github/workflows/ci.yml'
        } finally { Remove-Fixture $missingJob }
        $onJob = New-Fixture @{ '.github/workflows/ci.yml' = $script:FixtureFiles['.github/workflows/ci.yml'].Replace("  ha-s2-c:`n    runs-on: x`n", '').Replace("  push:`n", "  push:`n  ha-s2-c:`n") }
        try {
            Refuses { New-VLiteS8AcceptorPolicy -Root $onJob -Status approved -RunActor $script:FixtureActor -CapacityRecords @($script:FixtureRecord) } `
                's8_acceptor_policy_refused: approval: s2-c''s job ha-s2-c is not in .github/workflows/ci.yml'
        } finally { Remove-Fixture $onJob }
    } finally { Remove-Fixture $root }
}
$root = New-Fixture
try {
    # A pending capability is the placeholder, so approval refuses it.
    $pending = [ordered]@{ kind = 's2-c'; protocol = 'vlite.s2-c/1'; job_name = 'ha-s2-c'; source = 'pending'; residuals = @() }
    $script:VLiteS8AcceptorCapabilities = @($pending, $script:FixtureCapabilities[1], $script:FixtureCapabilities[2])
    Same (Get-Cases (New-VLiteS8AcceptorPolicy -Root $root).capabilities[0].required_cases) "lib|$script:VLiteS8AcceptorPlaceholderCase" 'a pending capability is not the placeholder'
    Refuses { New-VLiteS8AcceptorPolicy -Root $root -Status approved -RunActor $script:FixtureActor -CapacityRecords @($script:FixtureRecord) } `
        's8_acceptor_policy_refused: approval: s2-c still has the placeholder case'
} finally { $script:VLiteS8AcceptorCapabilities = $script:RealCapabilities; Remove-Fixture $root }

# --- The real checkout: the owners' lists, decision 41's constants, and the committed bytes. ---
$real = New-VLiteS8AcceptorPolicy -Root $script:RealRoot
# S7a's list (decision 41 section 1.7), and its canonical bytes' SHA-256: 117 at HA batch 52, and 121 since E7 item 9
# added its four D2 lib tests to HA_AZURITE_LIB_TESTS (the coordinator's ruling: that commit regenerates this draft).
Assert (@($real.s7.required_cases).Count -eq 121) "S7 has $(@($real.s7.required_cases).Count) required cases, not S7a's 121"
Same (Get-CaseSha256 $real.s7.required_cases) 'd54c85a308179466a2b638e0134db26c55647cd53b459bd2ff16793db33d3035' 'the S7 cases are not S7a''s list'
Same "$($real.s7.workflow_path)/$($real.s7.job_name)" '.github/workflows/ci.yml/ha-azurite' 'the S7 job'
Same (@($real.capabilities | ForEach-Object { "$($_.kind)/$($_.job_name)/$($_.protocol)/$(@($_.required_cases).Count)/$(@($_.residuals).Count)" }) -join ',') `
    's2-c/ha-s2-c/vlite.s2-c/1/134/5,s3-b2/ha-s3-b2/vlite.s3-b2/1/32/2,cr-s4-1/ha-cr-s4-1/vlite.cr-s4-1/1/21/5' 'the capabilities are not the owners'''
Same (Get-CaseSha256 $real.capabilities[1].required_cases) '2a7d5d057dbb625c0bd45dd74ab0fe616919e9627a64363212805fbd4ebe8b7e' 'the s3-b2 cases are not S3''s 32'
Same (Get-CaseSha256 $real.capabilities[2].required_cases) '138afb875070455c50cdabcf4f6d4907cda1d48e30d8d930f7cd6ee5a31105ca' 'the cr-s4-1 cases are not S5''s 21'
# S2's 134 (dd009-s2-d9-readers.md, appendix, and J18-J20 of dd009-s2-c2-split.md since HA batch 59): lib 133 and
# server_writer_authority_cli 1.
Same (Get-CaseSha256 $real.capabilities[0].required_cases) 'a4ba1c59b1478f9b5961c60b5e50d3f9355381fffc8647b4bf3d8f3ca42d46f7' 'the s2-c cases are not S2''s 134'
$path = Join-Path $script:RealRoot ($script:VLiteS8AcceptorPolicyPath.Replace('/', [IO.Path]::DirectorySeparatorChar))
if ($WritePolicy) {
    $committed = $null
    if ([IO.File]::Exists($path)) { $committed = [IO.File]::ReadAllBytes($path) }
    [IO.File]::WriteAllBytes($path, (Get-VLiteS8AcceptorPolicyRewrite $committed $script:RealRoot))
}
Assert ([IO.File]::Exists($path)) 'the acceptor policy is missing: run s8-acceptor-policy.test.ps1 -WritePolicy'
$message = Get-Message { Assert-VLiteS8AcceptorPolicyFile ([IO.File]::ReadAllBytes($path)) $script:RealRoot }
Assert ([string]::Equals($message, '', [StringComparison]::Ordinal)) "the committed acceptor policy is stale ($message): run s8-acceptor-policy.test.ps1 -WritePolicy, and land it for approval"

if ($Mutants) {
    $changes = @(
        @('W01', ' -or $names.Count -ne [int]$found[0].Groups[1].Value) { throw $refusal }', ') { throw $refusal }'),
        @('W02', 'if ($found.Count -ne 1 -or [regex]::Matches($text, ''(?m)^\s*(?:pub(?:\([^)]*\))? )?(?:const|static) EXPECTED_TESTS\b'').Count -ne 1) { throw $refusal }', 'if ($found.Count -lt 1) { throw $refusal }'),
        @('W03', 'if (-not $Nested) { throw "s8_acceptor_policy_refused: source: $Path gates the test $($function.Groups[''name''].Value) with cfg" }', 'if (-not $Nested) { continue }'),
        @('W04', 'if (-not $Nested -and [regex]::Matches($text, ''(?m)^[ \t]*#\[test\]'').Count -ne $names.Count) {', 'if ($false) {'),
        @('W05', 'if (([Array]::IndexOf([string[]]$workflow.targets, [string]$source[0]) -lt 0)) {', 'if ($false) {'),
        @('W06', 'if ($case -cnotmatch ''\A[a-z0-9_]+(?:::[a-z0-9_]+)+\z'') { throw "$refusal names a lib test outside the path grammar" }', '$null = $case'),
        @('W07', '[Array]::Sort($keys, [StringComparer]::Ordinal)', '[Array]::Sort($keys, [StringComparer]::InvariantCulture)'),
        @('W08', 'if ([string]::Equals($keys[$index - 1], $keys[$index], [StringComparison]::Ordinal)) { throw "s8_acceptor_policy_refused: $Label has a duplicate case" }', '$null = $index'),
        @('W09', 'if ($parent.Split([string[]]@($declaration), [StringSplitOptions]::None).Count -ne 2) {', 'if ($parent.Split([string[]]@($declaration), [StringSplitOptions]::None).Count -lt 2) {'),
        @('W10', 'if ($names.Count -eq 0) { throw "s8_acceptor_policy_refused: $($Capability.kind): $($mount[1]) has no test" }', '$null = $names'),
        @('W11', 'if (-not $sources[$scope].Contains($leaf)) {', 'if ($false) {'),
        @('W12', 'if ($segments.Count -lt 3 -or -not [string]::Equals($segments[0], ''server'', [StringComparison]::Ordinal)) {', 'if ($segments.Count -lt 2) {'),
        @('W13', '(Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($ObjectId.ToLowerInvariant())))', '(Get-VLiteS8Sha256 ([Text.Encoding]::ASCII.GetBytes($ObjectId)))'),
        @('W14', 'throw "${refusal}: approval: the run actor is a placeholder"', '$null = $refusal'),
        @('W15', 'throw "${refusal}: approval: $($list[0]) still has the placeholder case"', '$null = $list'),
        @('W16', 'foreach ($list in $lists) { if (([Array]::IndexOf([string[]]$jobs, [string]$list[1]) -lt 0)) {', 'foreach ($list in $lists) { if ($false) {'),
        @('W17', '[Array]::Sort($records, [StringComparer]::Ordinal)', '$null = $records'),
        @('W18', ' -or ($index -gt 0 -and [string]::CompareOrdinal($records[$index - 1], $records[$index]) -ge 0)', ''),
        @('W19', 'if ($bytes.Length -gt $script:VLiteS8AcceptorPolicyMaxBytes) {', 'if ($false) {'),
        @('W20', 'if (-not [string]::Equals([Convert]::ToBase64String($expected), [Convert]::ToBase64String($Committed), [StringComparison]::Ordinal)) { throw $refusal }', '$null = $expected'),
        @('W21', '/resourcegroups/$($script:VLiteS8Group.ToLowerInvariant())', '/resourceGroups/$($script:VLiteS8Group)'),
        @('W22', 'return $text.Replace("`r`n", "`n")', 'return $text'),
        @('W23', 'foreach ($source in $script:VLiteS8AcceptorS7Functions) { foreach ($name in (Get-VLiteS8AcceptorTestFunctions $Root $source[1])) { $pairs.Add(@($source[0], $name)) } }', ''),
        @('W24', 'foreach ($case in $workflow.lib) { $pairs.Add(@(''lib'', $case)) }', ''),
        @('W25', 'if (([Array]::IndexOf([string[]]$records, [string]$script:VLiteS8AcceptorZeroHash) -ge 0)) { throw "${refusal}: approval: a capacity record is a placeholder" }', '$null = $records'),
        @('W26', '$jobs = @(foreach ($job in [regex]::Matches($text.Substring($jobsAt[0].Index + $jobsAt[0].Length)', '$jobs = @(foreach ($job in [regex]::Matches($text'),
        # A gated named case: admit any gate, any allowlist line, an allowlist off a named capability, an allowed gate in a
        # target's file, an indented gate line, or cfg_attr.
        @('W27', 'if (@($gates | Where-Object { ([Array]::IndexOf([string[]]@($Cfgs), [string]$_) -lt 0) }).Count -gt 0) { continue }', '$null = $gates'),
        @('W28', 'if ($cfg -cnotmatch ''\A#\[cfg\([a-z0-9_ ="(),-]+\)\]\z'') { throw "s8_acceptor_policy_refused: $($Capability.kind): cfg grammar: $cfg" }', '$null = $cfg'),
        @('W29', 'if ($capability.Contains(''cfgs'') -and -not [string]::Equals($capability.source, ''named'', [StringComparison]::Ordinal)) {', 'if ($false) {'),
        @('W30', '[Collections.Generic.HashSet[string]]::new([string[]](Get-VLiteS8AcceptorTestFunctions $Root $scope), [StringComparer]::Ordinal)',
            '[Collections.Generic.HashSet[string]]::new([string[]](Get-VLiteS8AcceptorTestFunctions $Root $scope -Nested -Cfgs $cfgs), [StringComparer]::Ordinal)'),
        @('W31', 'if ($line.Contains(''#[cfg'')) { $line.Trim() }', 'if ($line.Contains(''#[cfg'')) { $line }'),
        @('W32', 'if ($line.Contains(''#[cfg'')) { $line.Trim() }', 'if ($line.Contains(''#[cfg('')) { $line.Trim() }'),
        # -WritePolicy's rewrite: today's draft-only regeneration, and an unreadable committed file admitted as an object.
        @('W33', '$bytes = Get-VLiteS8AcceptorPolicyBytes -Root $Root -Status ([string]$policy.status) -RunActor $policy.run_actor -CapacityRecords ([string[]]@($policy.capacity.approved_records))', '$bytes = Get-VLiteS8AcceptorPolicyBytes -Root $Root'),
        @('W34', 'if ($policy -isnot [Collections.IDictionary] -or $policy.run_actor -isnot [Collections.IDictionary] -or $policy.capacity -isnot [Collections.IDictionary]) { throw $refusal }', 'if ($policy -isnot [Collections.IDictionary]) { throw $refusal }')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-acceptor-mutants-' + [guid]::NewGuid().ToString('N'))
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('W00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    $null = [IO.Directory]::CreateDirectory($scratch)
    $env:VLITE_S8_ACCEPTOR_REPO = $script:RealRoot
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('W00', '', '')) + $changes)) {
            if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $null = [IO.Directory]::CreateDirectory($directory)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            $path = Join-Path $directory 's8-acceptor-policy.ps1'
            if ([string]::Equals($change[0], 'W00', [StringComparison]::Ordinal)) {
                Add-Content -LiteralPath $path -Value '# Comment-only control.' -Encoding ASCII
            } else {
                $source = [IO.File]::ReadAllText($path)
                $count = [regex]::Matches($source, [regex]::Escape($change[1])).Count
                if ($count -ne 1) { throw "Mutant $($change[0]) target must match exactly once, matched $($count): $($change[1])" }
                [IO.File]::WriteAllText($path, $source.Replace($change[1], $change[2]), [Text.UTF8Encoding]::new($false))
            }
            $process = [Diagnostics.Process]::new()
            $process.StartInfo.FileName = $shell
            $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-acceptor-policy.test.ps1') + '"'
            $process.StartInfo.UseShellExecute = $false
            $process.StartInfo.RedirectStandardOutput = $true
            $process.StartInfo.RedirectStandardError = $true
            $null = $process.Start()
            $stdout = $process.StandardOutput.ReadToEndAsync()
            $stderr = $process.StandardError.ReadToEndAsync()
            $process.WaitForExit()
            $output = $stdout.Result + $stderr.Result
            $exitCode = $process.ExitCode
            $process.Dispose()
            if ([string]::Equals($change[0], 'W00', [StringComparison]::Ordinal)) {
                Assert ($exitCode -eq 0) "W00 must survive: $output"
                Write-Output 'W00 SURVIVED'
            } else {
                Assert ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) must be behaviorally killed: $output"
                $deciding = @($output -split "`r?`n" | Where-Object { $_ -match 'Expected|refused|not |stale' } | Select-Object -First 1)
                Write-Output "$($change[0]) KILLED $($deciding -join '')"
            }
        }
    } finally {
        Remove-Item Env:\VLITE_S8_ACCEPTOR_REPO -ErrorAction Ignore
        Remove-Item -LiteralPath $scratch -Recurse -Force
    }
}

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-acceptor-policy: $script:Checks checks passed"
