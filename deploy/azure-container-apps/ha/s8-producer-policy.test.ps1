#Requires -Version 5.1
param([switch]$Mutants, [string[]]$MutantIds = @(), [switch]$WritePolicy, [switch]$NoCommittedPolicy)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-producer-policy.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Test([string]$Name, [scriptblock]$Body) { & $Body }
function Get-Message([scriptblock]$Action) {
    try { & $Action | Out-Null } catch { return $_.Exception.Message }
    return ''
}
function Refuses([scriptblock]$Action, [string]$Expected) {
    $message = Get-Message $Action
    Assert ($message -ceq $Expected) "Expected '$Expected', got '$message'"
}

$script:Ha = 'deploy/azure-container-apps/ha'
$script:LoadRefusal = ' loads code other than . (Join-Path $PSScriptRoot ''<script>.ps1'')'
$script:Utf8 = [Text.UTF8Encoding]::new($false)
# A deterministic stand-in for git hash-object, so the fixture needs no repository.
$script:FakeBlobs = {
    param([string[]]$Paths)
    $sha1 = [Security.Cryptography.SHA1]::Create()
    try {
        foreach ($path in $Paths) {
            ([BitConverter]::ToString($sha1.ComputeHash([Text.Encoding]::UTF8.GetBytes("fixture-blob|$path")))).Replace('-', '').ToLowerInvariant()
        }
    } finally { $sha1.Dispose() }
}

# A fixture checkout: the entry loads s8-zeta before s8-alpha, so discovery order is not path order; s8-alpha loads
# s8-beta and, conditionally, the entry again; s8-unused and a test helper are never loaded. Its C4 contract has a
# decoy lowercase heading and a paragraph after the residual bullets.
$script:FixtureResiduals = @('bypass readers and their group members', 'a live packet precomputed within the 300 s window',
    'a product object over about 12 KiB, because each verb line is at most 16 KiB. WP-B1 allows 64 KiB per leaf (amendment 3)')
function New-Fixture([hashtable]$Scripts = @{}, $Contract) {
    $root = Join-Path ([IO.Path]::GetTempPath()) ('vlite-producer-policy-' + [guid]::NewGuid().ToString('N'))
    $ha = Join-Path $root 'deploy\azure-container-apps\ha'
    $docs = Join-Path $root 'docs\projects\feature-aca-ha\design-tenant-provisioning'
    $null = [IO.Directory]::CreateDirectory($ha)
    $null = [IO.Directory]::CreateDirectory($docs)
    $files = [ordered]@{
        'qualify-disposable-writer.ps1' = ". (Join-Path `$PSScriptRoot 's8-zeta.ps1')`nfunction Invoke-VLiteS8PhaseTwo { }`n. (Join-Path `$PSScriptRoot 's8-alpha.ps1')`n"
        's8-zeta.ps1' = "using namespace System.Text`n`$script:Repo = [IO.Path]::GetFullPath((Join-Path `$PSScriptRoot '..\..\..'))`n`$script:Entry = 'deploy/azure-container-apps/ha/qualify-disposable-writer.ps1'`nfunction Send-Zeta(`$Send) { & `$Send 'GET' 'see s8-zeta.ps1 for the reason' }`n"
        's8-alpha.ps1' = "if (-not (Test-Path Function:\Invoke-VLiteS8PhaseTwo)) { . (Join-Path `$PSScriptRoot 'qualify-disposable-writer.ps1') }`n. (Join-Path `$PSScriptRoot 's8-beta.ps1')`n"
        's8-beta.ps1' = "function Get-Beta { 'beta' }`n"
        's8-unused.ps1' = "function Get-Unused { }`n"
        's8-fake.test-helper.ps1' = "function Get-Helper { }`n"
    }
    foreach ($name in @($Scripts.Keys)) { $files[$name] = $Scripts[$name] }
    foreach ($name in @($files.Keys)) { [IO.File]::WriteAllText((Join-Path $ha $name), $files[$name], $script:Utf8) }
    if (-not $PSBoundParameters.ContainsKey('Contract')) {
        $Contract = "# C4`n`n## residuals`n`nnot this one`n`n## Residuals`n`n- $($script:FixtureResiduals[0]);`n- $($script:FixtureResiduals[1]);`n" +
            "- $($script:FixtureResiduals[2]).`n`nNo ARM listing proves historical credential absence.`n`n## Executed evidence`n`n- not a residual;`n"
    }
    if ($null -ne $Contract) { [IO.File]::WriteAllText((Join-Path $docs 'dd009-s8-c4-evidence.md'), $Contract, $script:Utf8) }
    return $root
}
function Remove-Fixture([string]$Root) { if ($Root -and (Test-Path -LiteralPath $Root)) { Remove-Item -LiteralPath $Root -Recurse -Force } }
function Get-Paths([string[]]$Names) { @(foreach ($name in $Names) { "$script:Ha/$name" }) }
function Edit-Policy([byte[]]$Bytes, [scriptblock]$Change) {
    $policy = ConvertFrom-VLiteS8Json ([Text.Encoding]::UTF8.GetString($Bytes))
    & $Change $policy
    return ,([Text.Encoding]::UTF8.GetBytes((ConvertTo-VLiteS8C4Canonical $policy)))
}
function Use-Tables([scriptblock]$Change, [scriptblock]$Body) {
    # Changes the harness tables for one check, then restores them exactly. A change assigns a new table; it never
    # edits one in place (Copy-RequestSteps, Copy-RequestWords).
    $saved = @{ Grants = $script:VLiteS8GrantMatrix; Steps = $script:VLiteS8DriverSteps; Roles = $script:VLiteS8IdentityRoles
        Requests = $script:VLiteS8RequestSteps; Types = $script:VLiteS8RequestValueTypes; Schema = $script:VLiteS8RequestSchema
        Domain = $script:VLiteS8RequestBindingDomain; Envelope = $script:VLiteS8RequestMaxBytes; Artifact = $script:VLiteS8RequestArtifactMaxBytes
        Route = $script:VLiteS8RequestRouteMaxBytes; Words = $script:VLiteS8ProducerRequestTypes }
    try { & $Change; & $Body } finally {
        $script:VLiteS8GrantMatrix = $saved.Grants; $script:VLiteS8DriverSteps = $saved.Steps; $script:VLiteS8IdentityRoles = $saved.Roles
        $script:VLiteS8RequestSteps = $saved.Requests; $script:VLiteS8RequestValueTypes = $saved.Types; $script:VLiteS8RequestSchema = $saved.Schema
        $script:VLiteS8RequestBindingDomain = $saved.Domain; $script:VLiteS8RequestMaxBytes = $saved.Envelope
        $script:VLiteS8RequestArtifactMaxBytes = $saved.Artifact; $script:VLiteS8RequestRouteMaxBytes = $saved.Route
        $script:VLiteS8ProducerRequestTypes = $saved.Words
    }
}
function Copy-RequestSteps { ,@(foreach ($entry in $script:VLiteS8RequestSteps) { ConvertFrom-VLiteS8Json (ConvertTo-VLiteS8Canonical $entry) }) }
function Copy-RequestWords {
    $copy = [ordered]@{}
    foreach ($type in @($script:VLiteS8ProducerRequestTypes.Keys)) { $copy[$type] = $script:VLiteS8ProducerRequestTypes[$type] }
    return $copy
}

Test 'the closure is the entry''s literal dot-sources, transitively, in path order' {
    $root = New-Fixture
    try {
        $closure = Get-VLiteS8ProducerClosure $root
        Assert (($closure -join ',') -ceq ((Get-Paths @('qualify-disposable-writer.ps1', 's8-alpha.ps1', 's8-beta.ps1', 's8-zeta.ps1')) -join ',')) "closure: $($closure -join ',')"
        Assert ($closure -is [string[]]) 'the closure is not a string array'
    } finally { Remove-Fixture $root }
}

Test 'grant assignees do not ignore zero-width code points' {
    foreach ($codepoint in 0x200B, 0xFEFF) {
        $grants = Get-VLiteS8ProducerGrants ('run' + [char]$codepoint)
        Assert ($grants.Count -eq 0) 'A zero-width alias inherited run grants'
    }
}

Test 'every other way to load code refuses, naming the script' {
    $beta = "$script:Ha/s8-beta.ps1"
    $cases = @(
        ". `$path",
        ". (Join-Path `$Root 's8-unused.ps1')",
        ". (Join-Path `$PSScriptRoot `$name)",
        ". (Join-Path `$PSScriptRoot 's8-fake.test-helper.ps1')",
        ". (Join-Path `$PSScriptRoot 'S8-Unused.ps1')",
        ". (Join-Path `$PSScriptRoot 's8-unused.ps1' 'x')",
        ". (Join-Path -Path `$PSScriptRoot -ChildPath 's8-unused.ps1')",
        ". `"`$PSScriptRoot/s8-unused.ps1`"",
        '. ./s8-unused.ps1',
        '. (Join-Path $PSScriptRoot ''s8-unused.ps1'') extra',
        '. (& { Join-Path $PSScriptRoot ''s8-unused.ps1'' })',
        '. (& Join-Path $PSScriptRoot ''s8-unused.ps1'')',
        '. (Join-Path $PSScriptRoot ''s8-unused.ps1'' | Resolve-Path)',
        '& "$PSScriptRoot/s8-unused.ps1"',
        'Import-Module ./m.psm1',
        'import-module m',
        'ipmo m',
        '& (Join-Path $PSScriptRoot ''s8-unused.ps1'')',
        '& ./s8-unused.ps1',
        './s8-unused.ps1',
        'pwsh -NoProfile -File ''s8-unused.ps1''',
        'Start-Process pwsh -ArgumentList ''-File'', ''s8-unused.ps1''',
        'Get-Content (Join-Path $PSScriptRoot ''s8-unused.ps1'') -Raw | Invoke-Expression',
        'using module ./m.psm1',
        'using assembly System.Windows.Forms'
    )
    foreach ($case in $cases) {
        $root = New-Fixture @{ 's8-beta.ps1' = "$case`nfunction Get-Beta { 'beta' }`n" }
        try { Refuses { Get-VLiteS8ProducerClosure $root } "s8_producer_policy_refused: closure: $beta$script:LoadRefusal" } finally { Remove-Fixture $root }
    }
    $root = New-Fixture @{ 's8-beta.ps1' = ". (Join-Path `$PSScriptRoot 's8-absent.ps1')`n" }
    try { Refuses { Get-VLiteS8ProducerClosure $root } "s8_producer_policy_refused: closure: $script:Ha/s8-absent.ps1 is missing" } finally { Remove-Fixture $root }
    $root = New-Fixture @{ 's8-beta.ps1' = "function Get-Beta {`n" }
    try { Refuses { Get-VLiteS8ProducerClosure $root } "s8_producer_policy_refused: closure: $beta does not parse" } finally { Remove-Fixture $root }
    $root = New-Fixture @{ 'qualify-disposable-writer.ps1' = $null }
    try {
        Remove-Item -LiteralPath (Join-Path $root 'deploy\azure-container-apps\ha\qualify-disposable-writer.ps1')
        Refuses { Get-VLiteS8ProducerClosure $root } "s8_producer_policy_refused: closure: $script:VLiteS8ProducerEntry is missing"
    } finally { Remove-Fixture $root }
}

Test 'the residuals are the C4 contract''s bullets, in order, without their closing punctuation' {
    $root = New-Fixture
    try {
        $residuals = Get-VLiteS8ProducerResiduals $root
        Assert (($residuals -join '|') -ceq ($script:FixtureResiduals -join '|')) "residuals: $($residuals -join '|')"
        Assert ($residuals -is [string[]]) 'the residuals are not a string array'
    } finally { Remove-Fixture $root }
    foreach ($contract in @(
        "# C4`n`n## Executed evidence`n`n- not a residual;`n",
        "## Residuals`n`n- one;`n`n## Residuals`n`n- two;`n",
        "## Residuals`n`n- one, which wraps`n  onto a second line;`n",
        "## Residuals`n`n- one`ttabbed;`n",
        "## Residuals`n`n- one with an em dash $([char]0x2014) in it;`n",
        "## Residuals`n`n- ;`n",
        "## Residuals`n`n-  one with two spaces;`n",
        "## Residuals`n`nOnly a paragraph.`n",
        "## $([char]0xfeff)Residuals`n`n- one;`n",
        $null)) {
        $root = New-Fixture -Contract $contract
        try { Refuses { Get-VLiteS8ProducerResiduals $root } 's8_producer_policy_refused: residuals' } finally { Remove-Fixture $root }
    }
    $root = New-Fixture -Contract ("## Residuals`r`n`r`n- one;`r`n- two.`r`n")
    try { Assert ((Get-VLiteS8ProducerResiduals $root) -join '|') -ceq 'one|two' 'a CRLF checkout of the contract reads differently' } finally { Remove-Fixture $root }
    $root = New-Fixture -Contract ([string][char]0xfeff + "## Residuals`n`n- one;`n")
    try { Assert ((Get-VLiteS8ProducerResiduals $root) -join '|') -ceq 'one' 'a BOM hides the heading' } finally { Remove-Fixture $root }
    $root = New-Fixture -Contract ''
    try {
        [IO.File]::WriteAllBytes((Join-Path $root 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-c4-evidence.md'),
            [byte[]](0x23, 0x23, 0x20, 0x52, 0x65, 0x73, 0x69, 0x64, 0x75, 0x61, 0x6c, 0x73, 0x0a, 0x2d, 0x20, 0xff, 0x0a))
        Refuses { Get-VLiteS8ProducerResiduals $root } 's8_producer_policy_refused: residuals'
    } finally { Remove-Fixture $root }
}

Test 'the policy derives every section from the checkout' {
    $root = New-Fixture
    try {
        $policy = New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs
        Assert ((Get-VLiteS8SortedKeys $policy) -ceq 'drv,evidence_store,predicate,producer,residuals,schema,trust_boundary') "fields: $(Get-VLiteS8SortedKeys $policy)"
        Assert ($policy.schema -ceq 'vlite.s8-producer-policy/1' -and $policy.predicate -ceq 'no-legitimate-unretained-reader/1') 'schema or predicate'
        # The producer: the entry and its closure, each with the blob ID the seam gives for its path.
        Assert ((Get-VLiteS8SortedKeys $policy.producer) -ceq 'entry,scripts' -and $policy.producer.entry -ceq $script:VLiteS8ProducerEntry) 'producer'
        $paths = Get-Paths @('qualify-disposable-writer.ps1', 's8-alpha.ps1', 's8-beta.ps1', 's8-zeta.ps1')
        $blobs = @(& $script:FakeBlobs $paths)
        Assert ($policy.producer.scripts.Count -eq 4) 'scripts'
        for ($i = 0; $i -lt 4; $i++) {
            $entry = $policy.producer.scripts[$i]
            Assert ((Get-VLiteS8SortedKeys $entry) -ceq 'blob,path' -and $entry.path -ceq $paths[$i] -and $entry.blob -ceq $blobs[$i]) "script $i"
        }
        # drv: the admitted step jobs (decision 35(f)), from the harness's own tables.
        $drv = $policy.drv
        Assert ((Get-VLiteS8SortedKeys $drv) -ceq 'command,directories,job,max_concurrent,overrides,requests,secrets,steps,verbs') "drv fields: $(Get-VLiteS8SortedKeys $drv)"
        Assert ($drv.command -ceq '/usr/local/bin/vlite-server' -and $drv.job -ceq 'vha-s8-<run>-drv-<step>' -and $drv.max_concurrent -is [int] -and $drv.max_concurrent -eq 1) 'drv command, job or concurrency'
        Assert (($drv.verbs -join ',') -ceq 'authority,control-state,tenant-deployment' -and ($drv.directories -join ',') -ceq '/admin,/data') 'drv verbs or directories'
        Assert ($drv.overrides -ceq 'none: every execution runs its job''s admitted template, and the job''s readback must equal its admitted body') 'drv overrides'
        $secrets = @(foreach ($secret in $drv.secrets) { "$($secret.name)=$($secret.file)|$(Get-VLiteS8SortedKeys $secret)" })
        # Decision 41 ruling 1 adds drv's fourth file, its evidence target.
        Assert (($secrets -join ',') -ceq ('archive-policy-g1=/run/vlite/archive-policy.json|file,name,archive-target-g1=/run/vlite/archive-target.json|file,name,' +
            'control-target-g1=/run/vlite/control-target.json|file,name,evidence-target-g1=/run/vlite/evidence-target.json|file,name')) "drv secrets: $($secrets -join ',')"
        Assert ($drv.steps.Count -eq $script:VLiteS8DriverSteps.Count -and $drv.steps.Count -eq 4) 'drv steps'
        for ($i = 0; $i -lt $drv.steps.Count; $i++) {
            $step = $drv.steps[$i]
            $catalog = $script:VLiteS8DriverSteps[$i]
            Assert ((Get-VLiteS8SortedKeys $step) -ceq 'args,step,values' -and $step.step -ceq $catalog.step -and
                ($step.args -join "`n") -ceq ($catalog.args -join "`n")) "step $($catalog.step)"
            Assert ((Get-VLiteS8SortedKeys $step.values) -ceq (Get-VLiteS8SortedKeys $catalog.values)) "step $($catalog.step) values"
            foreach ($name in @($catalog.values.Keys)) {
                Assert ($step.values[$name] -ceq $script:VLiteS8StepValueGrammars[$catalog.values[$name]]) "step $($catalog.step) value $name is not its grammar's pattern"
            }
        }
        # N5 (rulings (a) to (c)): the control step publishes generation 1 after the binding; batch 73: the report step
        # (transfer-report, with the binding's values) after the control step.
        Assert ($drv.steps[0].step -ceq 'seed' -and $drv.steps[0].args[1] -ceq 'seed-publish' -and $drv.steps[1].step -ceq 'binding' -and
            $drv.steps[1].args[1] -ceq 'campaign-binding' -and $drv.steps[2].step -ceq 'control' -and
            ($drv.steps[2].args[0..1] -join ' ') -ceq 'control-state publish' -and $drv.steps[3].step -ceq 'report' -and
            ($drv.steps[3].args[0..1] -join ' ') -ceq 'tenant-deployment transfer-report') 'the steps are not the seed, binding, control and report, in catalog order'
        Assert ($drv.steps[0].values.seed -ceq '\A[0-9a-f]{32}\z' -and $drv.steps[1].values.object -ceq $script:VLiteS8ObjectGrammar -and
            (Get-VLiteS8SortedKeys $drv.steps[2].values) -ceq 'object' -and $drv.steps[2].values.object -ceq $script:VLiteS8ObjectGrammar -and
            (Get-VLiteS8SortedKeys $drv.steps[3].values) -ceq 'object,tenant' -and $drv.steps[3].values.object -ceq $script:VLiteS8ObjectGrammar -and
            $drv.steps[3].values.tenant -ceq $drv.steps[1].values.tenant) 'value patterns'
        # The trust boundary (decision 35(b)): the four participants and each one's grants, by scope then role.
        $boundary = $policy.trust_boundary
        Assert ((Get-VLiteS8SortedKeys $boundary) -ceq 'bypass,participants,unledgered') "boundary fields: $(Get-VLiteS8SortedKeys $boundary)"
        $expected = @(
            'drv|principals.drv|user-assigned-identity|registry:AcrPull,s8-authority:Storage Blob Data Contributor,s8-control:Storage Blob Data Contributor,s8-data:Storage Blob Data Contributor,s8-evidence:Storage Blob Data Reader',
            'gw|principals.gw|user-assigned-identity|registry:AcrPull,s8-control:Storage Blob Data Reader',
            'run|principals.run|run-actor|s8-evidence:Storage Blob Data Contributor',
            'w0|principals.w0|user-assigned-identity|registry:AcrPull,s8-authority:Storage Blob Data Contributor,s8-control:Storage Blob Data Reader,s8-data:Storage Blob Data Contributor')
        $actual = @(foreach ($participant in $boundary.participants) {
            Assert ((Get-VLiteS8SortedKeys $participant) -ceq 'binding,grants,kind,name') 'participant fields'
            "$($participant.name)|$($participant.binding)|$($participant.kind)|" + (@(foreach ($grant in $participant.grants) {
                Assert ((Get-VLiteS8SortedKeys $grant) -ceq 'role,scope') 'grant fields'
                "$($grant.scope):$($grant.role)" }) -join ',')
        })
        Assert (($actual -join "`n") -ceq ($expected -join "`n")) "participants: $($actual -join ' / ')"
        Assert ($boundary.bypass.StartsWith('Every principal whose archive read path is not issued by the run''s ledger', [StringComparison]::Ordinal) -and
            $boundary.unledgered -ceq 'Any archive-applicable assignment at resource-group scope or below that is not in the run''s ledger refuses.') 'boundary rules'
        # The evidence store: written only by the run actor, read by drv, create-only.
        $store = $policy.evidence_store
        Assert ((Get-VLiteS8SortedKeys $store) -ceq 'container,name,placement,publish,read,readers,republish,writers') "store fields: $(Get-VLiteS8SortedKeys $store)"
        Assert ($store.container -ceq 's8-evidence' -and ($store.writers -join ',') -ceq 'run' -and ($store.readers -join ',') -ceq 'drv') 'store access'
        Assert ($store.publish.Contains('If-None-Match: *') -and $store.republish.Contains('different bytes refuse') -and
            $store.name -ceq 'objects/<raw_sha256>, relative to the evidence target''s prefix') 'store rules'
        Assert (($policy.residuals -join '|') -ceq ($script:FixtureResiduals -join '|')) 'residuals'
    } finally { Remove-Fixture $root }
}

Test 'the bytes are C(policy) in the C4 restricted profile: no BOM, no line ending, printable ASCII' {
    $root = New-Fixture
    try {
        $bytes = Get-VLiteS8ProducerPolicyBytes -Root $root -BlobIds $script:FakeBlobs
        Assert ($bytes -is [byte[]] -and $bytes.Length -gt 0 -and $bytes[0] -eq 0x7b -and $bytes[-1] -eq 0x7d) 'not one JSON object'
        Assert (@($bytes | Where-Object { $_ -lt 0x20 -or $_ -gt 0x7e }).Count -eq 0) 'a byte outside printable ASCII (a BOM, a line ending or non-ASCII)'
        $text = [Text.Encoding]::ASCII.GetString($bytes)
        Assert ((ConvertTo-VLiteS8C4Canonical (ConvertFrom-VLiteS8Json $text)) -ceq $text) 'not canonical'
        Assert ($text -ceq (ConvertTo-VLiteS8C4Canonical (New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs))) 'not C(policy)'
        $again = Get-VLiteS8ProducerPolicyBytes -Root $root -BlobIds $script:FakeBlobs
        Assert ([Convert]::ToBase64String($again) -ceq [Convert]::ToBase64String($bytes)) 'not deterministic'
    } finally { Remove-Fixture $root }
}

Test 'the policy refuses tables that break the boundary' {
    $root = New-Fixture
    try {
        Use-Tables { $script:VLiteS8GrantMatrix = @($script:VLiteS8GrantMatrix) + ,@('Storage Blob Data Reader', 's8-data', 'w1') } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } 's8_producer_policy_refused: trust-boundary: w1 holds a grant but is not a protocol participant'
        }
        Use-Tables { $script:VLiteS8GrantMatrix = @($script:VLiteS8GrantMatrix) + ,@('Storage Blob Data Contributor', 's8-evidence', 'w0') } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } 's8_producer_policy_refused: evidence-store: only the run actor writes s8-evidence, and others at most read it'
        }
        Use-Tables { $script:VLiteS8GrantMatrix = @($script:VLiteS8GrantMatrix) + ,@('AcrPull', 's8-evidence', 'gw') } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } 's8_producer_policy_refused: evidence-store: only the run actor writes s8-evidence, and others at most read it'
        }
        Use-Tables { $script:VLiteS8GrantMatrix = @(@($script:VLiteS8GrantMatrix) | Where-Object { $_[2] -cne 'run' }) } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } 's8_producer_policy_refused: evidence-store: only the run actor writes s8-evidence, and others at most read it'
        }
        Use-Tables { $script:VLiteS8GrantMatrix = @($script:VLiteS8GrantMatrix) + ,@("Storage Blob Data Reader$([char]0xe9)", 's8-control', 'drv') } {
            Refuses { Get-VLiteS8ProducerPolicyBytes -Root $root -BlobIds $script:FakeBlobs } 's8_c4_refused: canonical-profile'
        }
        Use-Tables { $script:VLiteS8DriverSteps = @($script:VLiteS8DriverSteps) + @{ step = 'promote'; args = @('failover', 'promote'); values = @{} } } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } "driver step 'promote' must run one of the server's offline verbs (authority, tenant-deployment, control-state) with printable arguments"
        }
        $bad = { param([string[]]$Paths) @(foreach ($path in $Paths) { 'not-a-blob' }) }
        Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $bad } 's8_producer_policy_refused: blob'
        $short = { param([string[]]$Paths) @(& $script:FakeBlobs $Paths | Select-Object -Skip 1) }
        Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $short } 's8_producer_policy_refused: blob'
    } finally { Remove-Fixture $root }
}

# Decision 41 (W6): drv's steps after the checkpoint, each in jobs pre-created one per planned (step, n) and reading its
# values from a request at a fixed locator. W1a states them from s8-driver-steps.ps1's request-step table.
$script:RequestFixed = '--tenant,<tenant>,--target-file,/run/vlite/control-target.json,--object,<object>,--admin-dir,/admin,' +
    '--authority-target-file,/run/vlite/archive-target.json,--evidence-target-file,/run/vlite/evidence-target.json'

Test 'drv states W6''s request steps in table order, each as its pre-created jobs carry it' {
    $drv = Get-VLiteS8ProducerDrv
    Assert ($drv.Contains('requests')) 'drv states no request steps'
    $requests = $drv.requests
    Assert ((Get-VLiteS8SortedKeys $requests) -ceq 'bounds,envelope,job,n,start,steps,types') "requests fields: $(Get-VLiteS8SortedKeys $requests)"
    Assert ($requests.job -ceq 'vha-s8-<run>-drv-<step>-<n>') "request job: $($requests.job)"
    # The addendum's section A: each step's verb, the fixed args with the run's tenant and control object, then its
    # request flag and n; and its closed values by type (section C). The pools are the harness's.
    $expected = @(
        "d9|tenant-deployment,d9-accept,$script:RequestFixed,--request,<n>|--request|c4_packet=artifact,candidate=artifact,expected_candidate_digest=candidate-digest,idempotency_key=hex64",
        "xfer|tenant-deployment,transfer,$script:RequestFixed,--request,<n>|--request|request=artifact",
        "work|tenant-deployment,work,$script:RequestFixed,--request,<n>|--request|operation_id=operation",
        "stage|tenant-deployment,transfer-stage,$script:RequestFixed,--request,<n>|--request|operation_id=operation",
        ("suffix|tenant-deployment,work,$script:RequestFixed,--suffix-request,<n>|--suffix-request|c4_foundation=artifact,c4_live=artifact," +
            'campaign_binding=artifact,operation_id=operation,successor_route=route-artifact,suffix_attempt=attempt,suffix_fence=fence'))
    $actual = @(foreach ($step in $requests.steps) {
        Assert ((Get-VLiteS8SortedKeys $step) -ceq 'args,flag,pool,step,values' -and $step.args -is [string[]]) "request step $($step.step): $(Get-VLiteS8SortedKeys $step)"
        $names = [string[]]@($step.values.Keys)
        [Array]::Sort($names, [StringComparer]::Ordinal)
        "$($step.step)|$($step.args -join ',')|$($step.flag)|" + (@(foreach ($name in $names) { "$name=$($step.values[$name])" }) -join ',')
    })
    Assert (($actual -join "`n") -ceq ($expected -join "`n")) "request steps: $($actual -join ' / ')"
    Assert ($requests.steps.Count -eq @($script:VLiteS8RequestSteps).Count) 'request step count'
    for ($i = 0; $i -lt $requests.steps.Count; $i++) {
        $pool = $requests.steps[$i].pool
        Assert ($pool -is [int] -and $pool -eq $script:VLiteS8RequestSteps[$i].pool -and $pool -ge 1 -and $pool -le 10) "request step $($requests.steps[$i].step) pool: $pool"
    }
    # Every planned (step, n): its job, as the harness names it, carries exactly these args with the run's tenant, control
    # object and n filled in (Get-VLiteS8RequestStepArgs).
    $table = Get-VLiteS8RequestSteps '0123456789ab'
    $tenant = 'fedcba9876543210fedcba9876543210'
    $plan = @{ requestSteps = $table; tenantId = $tenant; documents = @{ 'gateway-config' = @{ json = @{ control_state = @{ object = 'o1' } } } } }
    foreach ($step in $requests.steps) {
        $definition = @($table | Where-Object { $_.step -ceq $step.step })[0]
        Assert (@($definition.jobs).Count -eq $step.pool) "request step $($step.step) jobs"
        for ($n = 0; $n -lt $step.pool; $n++) {
            Assert ($definition.jobs[$n] -ceq "vha-s8-0123456789ab-drv-$($step.step)-$n") "request step $($step.step) job $n is $($definition.jobs[$n])"
            $carried = Get-VLiteS8RequestStepArgs $plan @{ requestStep = $step.step; n = $n; name = $definition.jobs[$n] }
            $filled = @(foreach ($argument in $step.args) {
                switch -CaseSensitive ($argument) { '<tenant>' { $tenant } '<object>' { 'o1' } '<n>' { [string]$n } default { $argument } }
            })
            Assert (($carried -join ' ') -ceq ($filled -join ' ')) "request step $($step.step) job $n carries $($carried -join ' ')"
        }
    }
}

Test 'drv states W6''s envelope, locator, bounds and n, each as the harness writes them' {
    $requests = (Get-VLiteS8ProducerDrv).requests
    Assert ($null -ne $requests) 'drv states no request steps'
    $envelope = $requests.envelope
    Assert ((Get-VLiteS8SortedKeys $envelope) -ceq 'binding_domain,locator,members,schema') "envelope fields: $(Get-VLiteS8SortedKeys $envelope)"
    Assert ($envelope.schema -ceq 'vlite.s8-drv-request/1' -and $envelope.binding_domain -ceq 'vlite.s8-c4-binding/1') "envelope: $($envelope.schema) $($envelope.binding_domain)"
    Assert ($envelope.members -is [string[]] -and ($envelope.members -join ',') -ceq 'binding_digest,n,run_id,schema,step,tenant_id,values') "envelope members: $($envelope.members -join ',')"
    Assert ($envelope.locator -ceq 'requests/v1/<step>/<n>.json, relative to the evidence target''s prefix') "locator: $($envelope.locator)"
    Assert ($requests.n -ceq 'one ASCII digit, from 0 to the step''s pool less one') "n: $($requests.n)"
    $bounds = $requests.bounds
    Assert ((Get-VLiteS8SortedKeys $bounds) -ceq 'artifact,envelope,route-artifact') "bounds: $(Get-VLiteS8SortedKeys $bounds)"
    Assert ($bounds.envelope -is [int] -and $bounds.envelope -eq 16KB -and $bounds.artifact -is [int] -and $bounds.artifact -eq 1MB -and
        $bounds['route-artifact'] -is [int] -and $bounds['route-artifact'] -eq 16KB) "bounds: $($bounds.envelope), $($bounds.artifact), $($bounds['route-artifact'])"
    # Derived, never restated: each follows the harness's tables and functions.
    Use-Tables { $script:VLiteS8RequestSchema = 'vlite.s8-drv-request/9'; $script:VLiteS8RequestBindingDomain = 'vlite.s8-c4-binding/9'
        $script:VLiteS8RequestMaxBytes = 1000; $script:VLiteS8RequestArtifactMaxBytes = 2000; $script:VLiteS8RequestRouteMaxBytes = 3000 } {
        $moved = (Get-VLiteS8ProducerDrv).requests
        Assert ($moved.envelope.schema -ceq 'vlite.s8-drv-request/9' -and $moved.envelope.binding_domain -ceq 'vlite.s8-c4-binding/9') "the envelope is restated: $($moved.envelope.schema) $($moved.envelope.binding_domain)"
        Assert ($moved.bounds.envelope -eq 1000 -and $moved.bounds.artifact -eq 2000 -and $moved.bounds['route-artifact'] -eq 3000) 'a bound is restated'
    }
    & {
        function ConvertTo-VLiteS8DrvRequest {
            ,[Text.Encoding]::ASCII.GetBytes('{"binding_digest":{"algorithm":"sha256","domain":"d/2","value":"00"},"extra":1,"n":0,"run_id":"r","schema":"s/2","step":"step","tenant_id":"t","values":{}}')
        }
        $moved = (Get-VLiteS8ProducerDrv).requests.envelope
        Assert (($moved.members -join ',') -ceq 'binding_digest,extra,n,run_id,schema,step,tenant_id,values' -and $moved.schema -ceq 's/2' -and
            $moved.binding_domain -ceq 'd/2') "the envelope is not ConvertTo-VLiteS8DrvRequest's: $($moved.members -join ',')"
    }
    & {
        function Get-VLiteS8RequestName([string]$Step, [int]$N) { "requests/v2/$Step/$N.json" }
        $moved = (Get-VLiteS8ProducerDrv).requests.envelope.locator
        Assert ($moved -ceq 'requests/v2/<step>/<n>.json, relative to the evidence target''s prefix') "the locator is not Get-VLiteS8RequestName's: $moved"
    }
    & {
        function Get-VLiteS8StepJobName([string]$RunId, [string]$Step) { "x-$RunId-$Step" }
        $moved = Get-VLiteS8ProducerDrv
        Assert ($moved.job -ceq 'x-<run>-<step>' -and $moved.requests.job -ceq 'x-<run>-<step>-<n>') "the request jobs are not Get-VLiteS8StepJobName's: $($moved.requests.job)"
    }
}

Test 'drv states each request value type in words, as the harness admits it, and how a request step starts' {
    $requests = (Get-VLiteS8ProducerDrv).requests
    Assert ($null -ne $requests) 'drv states no request steps'
    $types = $requests.types
    Assert ((Get-VLiteS8SortedKeys $types) -ceq 'artifact,attempt,candidate-digest,fence,hex64,operation,route-artifact') "types: $(Get-VLiteS8SortedKeys $types)"
    $words = [ordered]@{
        artifact = ('an ArtifactRef: exactly {byte_length, media_type, name, raw_sha256, retention_revision}, where raw_sha256 is 64 lowercase ' +
            'hex, name is objects/<raw_sha256>, byte_length is an integer from 1 to bounds.artifact, media_type is application/json and ' +
            'retention_revision is 1 to 128 printable ASCII characters other than space; the object is read as evidence_store.read states')
        attempt = 'a string of 1 to 128 characters, each an ASCII letter or digit, ''.'', ''_'' or ''-'''
        'candidate-digest' = ('the D9 candidate''s TaggedDigest: exactly {algorithm, domain, value}, where algorithm is sha256, domain is ' +
            'vlite.dd009-d9-candidate/1 and value is 64 lowercase hex')
        fence = 'an integer from 1 to 9007199254740991'
        hex64 = 'a string of 64 lowercase hex characters'
        operation = 'a string of 32 lowercase hex characters'
        'route-artifact' = 'an artifact whose byte_length is at most bounds.route-artifact'
    }
    foreach ($type in @($words.Keys)) { Assert ($types[$type] -ceq $words[$type]) "type ${type}: $($types[$type])" }
    Assert ($requests.start -ceq ('each planned (step, n) has its own job, created before the checkpoint with these args and no other value; ' +
        'it starts at most once, with no override and no body. Before that start POST, the run actor publishes the request create-only at ' +
        'its locator with an exact readback, then ledgers its name, raw SHA-256 and ETag, then the start as Dispatched. An Unknown start ' +
        'is never replayed: a retry takes the step''s next n, and a step with no n left stops the run')) "start: $($requests.start)"
    # The words hold at their edges in the harness's own check (Test-VLiteS8RequestValue), so they can't drift from it.
    $ref = { param([long]$Length, [string]$Field, $Value)
        $r = [ordered]@{ byte_length = $Length; media_type = 'application/json'; name = "objects/$('ab' * 32)"; raw_sha256 = ('ab' * 32)
            retention_revision = '"0x8DD0000000000001"' }
        if ($Field) { $r[$Field] = $Value }
        $r
    }
    $digest = { param([string]$Domain) [ordered]@{ algorithm = 'sha256'; domain = $Domain; value = ('cd' * 32) } }
    foreach ($case in @(
        @('artifact', (& $ref 1), $true), @('artifact', (& $ref 1MB), $true), @('artifact', (& $ref 0), $false), @('artifact', (& $ref (1MB + 1)), $false),
        @('artifact', (& $ref 1 'name' "objects/$('cd' * 32)"), $false), @('artifact', (& $ref 1 'media_type' 'text/plain'), $false),
        @('artifact', (& $ref 1 'retention_revision' ('x' * 128)), $true), @('artifact', (& $ref 1 'retention_revision' ('x' * 129)), $false),
        @('artifact', (& $ref 1 'retention_revision' 'a b'), $false), @('artifact', (& $ref 1 'extra' 'x'), $false),
        @('route-artifact', (& $ref 16KB), $true), @('route-artifact', (& $ref (16KB + 1)), $false),
        @('candidate-digest', (& $digest 'vlite.dd009-d9-candidate/1'), $true), @('candidate-digest', (& $digest 'vlite.s8-c4-binding/1'), $false),
        @('hex64', ('0a' * 32), $true), @('hex64', ('0A' * 32), $false), @('hex64', ('0' * 63), $false),
        @('operation', ('0a' * 16), $true), @('operation', ('0a' * 32), $false),
        @('attempt', (('A.z_9-' * 21) + 'Zz'), $true), @('attempt', ('a' * 129), $false), @('attempt', '', $false), @('attempt', 'a/b', $false),
        @('fence', [long]1, $true), @('fence', [long]9007199254740991, $true), @('fence', [long]0, $false), @('fence', [long]9007199254740992, $false),
        @('fence', '1', $false))) {
        Assert ((Test-VLiteS8RequestValue $case[0] $case[1]) -eq $case[2]) "the $($case[0]) words and Test-VLiteS8RequestValue disagree on a sample"
    }
}

Test 'drv refuses a request table the harness would not admit, and a value type it has no words for' {
    $refusal = 's8_producer_policy_refused: drv: '
    # A step whose jobs' names don't fit the Container Apps job grammar refuses as the harness does, as drv's refusal.
    $tooLong = [ordered]@{ step = 'toolong'; verb = @('tenant-deployment', 'work'); flag = '--other-request'; pool = 1; values = [ordered]@{ operation_id = 'operation' } }
    $fit = Get-Message { Get-VLiteS8StepJobName '0123456789ab' 'toolong-0' }
    Assert ($fit.StartsWith('driver step ''toolong-0'' makes the job name ''vha-s8-0123456789ab-drv-toolong-0'' (33 characters)', [StringComparison]::Ordinal)) "fit: $fit"
    $root = New-Fixture
    try {
        Use-Tables { $t = Copy-RequestSteps; $script:VLiteS8RequestSteps = $t + @($tooLong) } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } ($refusal + $fit)
        }
        Use-Tables { $script:VLiteS8RequestValueTypes = @($script:VLiteS8RequestValueTypes) + 'bogus' } {
            Refuses { New-VLiteS8ProducerPolicy -Root $root -BlobIds $script:FakeBlobs } ($refusal + 'request value type bogus has no words')
        }
    } finally { Remove-Fixture $root }
    Use-Tables { $t = Copy-RequestSteps; $t[0].values.x = 'bogus'; $script:VLiteS8RequestSteps = $t } {
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + "request step 'd9' value x names no known type")
    }
    foreach ($codepoint in 0x200B, 0xFEFF) {
        $alias = [string][char]$codepoint + 'hex64'
        Use-Tables { $script:VLiteS8RequestValueTypes = @($script:VLiteS8RequestValueTypes) + $alias } {
            Refuses { Get-VLiteS8ProducerDrv } ($refusal + "request value type $alias has no words")
        }
    }
    Use-Tables { $words = Copy-RequestWords; $words['bogus'] = 'a type the table does not name'; $script:VLiteS8ProducerRequestTypes = $words } {
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'words for request value type bogus, which the table does not name')
    }
    # A type the table drops while its words stay refuses too, so no stale words survive.
    Use-Tables { $t = Copy-RequestSteps; $t[4].values.suffix_attempt = 'operation'; $script:VLiteS8RequestSteps = $t
        $script:VLiteS8RequestValueTypes = @($script:VLiteS8RequestValueTypes | Where-Object { $_ -cne 'attempt' }) } {
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'words for request value type attempt, which the table does not name')
    }
    # An envelope over the harness's own bound refuses as the harness does.
    Use-Tables { $script:VLiteS8RequestMaxBytes = 100 } {
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'the step request is over 100 bytes')
    }
}

Test 'drv refuses request jobs, args or locators that differ from what it states' {
    # Each harness function is replaced for one check, in this scope only.
    $refusal = 's8_producer_policy_refused: drv: '
    Assert ($null -ne (Get-VLiteS8ProducerDrv).requests) 'drv states no request steps'
    & {
        $realArgs = ${function:Get-VLiteS8RequestStepArgs}
        function Get-VLiteS8RequestStepArgs($Plan, $Entry) { $a = [string[]](& $realArgs $Plan $Entry); $a[-2], $a[-1] = $a[-1], $a[-2]; ,$a }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + "request step 'd9' job 0 does not carry the stated args")
    }
    & {
        $realSteps = ${function:Get-VLiteS8RequestSteps}
        function Get-VLiteS8RequestSteps([string]$RunId) { $t = & $realSteps $RunId; $t[4].jobs[2] = "vha-s8-$RunId-drv-suffix-x"; ,$t }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + "request step 'suffix' job 2 is not vha-s8-<run>-drv-<step>-<n>")
    }
    & {
        $realSteps = ${function:Get-VLiteS8RequestSteps}
        function Get-VLiteS8RequestSteps([string]$RunId) { $t = & $realSteps $RunId; $t[3].jobs = @($t[3].jobs[0], $t[3].jobs[1]); ,$t }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + "request step 'stage' has 2 jobs for its pool of 3")
    }
    & {
        $realJob = ${function:Get-VLiteS8StepJobName}
        function Get-VLiteS8StepJobName([string]$RunId, [string]$Step) { if ($Step -ceq 'step-0') { 'vha-s8-x' } else { & $realJob $RunId $Step } }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'the request jobs are not named as Get-VLiteS8StepJobName names them')
    }
    & {
        function Get-VLiteS8RequestName([string]$Step, [int]$N) { "requests/v1/$Step/$N.json/" }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'the request locator is not as Get-VLiteS8RequestName names it')
    }
    & {
        $realNames = ${function:Get-VLiteS8EvidenceFixedNames}
        function Get-VLiteS8EvidenceFixedNames($Steps) { $names = & $realNames $Steps; $null = $names.Remove('requests/v1/stage/2.json'); ,$names }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'the evidence store does not admit requests/v1/stage/2.json')
    }
    & {
        function ConvertTo-VLiteS8DrvRequest { ,[Text.Encoding]::ASCII.GetBytes('{"schema":"s/2"}') }
        Refuses { Get-VLiteS8ProducerDrv } ($refusal + 'the request envelope is not as ConvertTo-VLiteS8DrvRequest builds it')
    }
}

Test 'the run-time check accepts exactly the running producer''s policy, and names what differs' {
    $root = New-Fixture
    try {
        $bytes = Get-VLiteS8ProducerPolicyBytes -Root $root -BlobIds $script:FakeBlobs
        Assert ((Get-Message { Assert-VLiteS8ProducerPolicy $bytes -Root $root -BlobIds $script:FakeBlobs }) -ceq '') 'the running producer''s own policy refused'
        $text = [Text.Encoding]::ASCII.GetString($bytes)
        $notCanonical = 's8_producer_policy_refused: approved: not canonical JSON'
        $pretty = (ConvertFrom-VLiteS8Json $text | ConvertTo-Json -Depth 20)
        foreach ($approved in @(
            [Text.Encoding]::UTF8.GetBytes($pretty),
            ([byte[]](0xef, 0xbb, 0xbf) + $bytes),
            ($bytes + [byte[]](0x0a)),
            ($bytes + [byte[]](0xef, 0xbb, 0xbf)),
            ($bytes + [byte[]](0xe2, 0x80, 0x8b)),
            [byte[]](0x7b, 0xff, 0x7d),
            [Text.Encoding]::UTF8.GetBytes('[' + $text + ']'),
            [Text.Encoding]::UTF8.GetBytes($text.Replace('"schema":', '"schema":"x","schema":')),
            [byte[]]::new(0))) {
            Refuses { Assert-VLiteS8ProducerPolicy $approved -Root $root -BlobIds $script:FakeBlobs } $notCanonical
        }
        $shape = 's8_producer_policy_refused: approved: not vlite.s8-producer-policy/1'
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.schema = 'vlite.s8-producer-policy/2' }) -Root $root -BlobIds $script:FakeBlobs } $shape
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.approver = 'x' }) -Root $root -BlobIds $script:FakeBlobs } $shape
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.Remove('residuals') }) -Root $root -BlobIds $script:FakeBlobs } $shape
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.scripts[1].blob = ('0' * 40) }) -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: not the approved blob: $script:Ha/s8-alpha.ps1"
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.scripts[1].blob = ('0' * 40); $p.producer.scripts[3].blob = ('1' * 40) }) -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: not the approved blob: $script:Ha/s8-alpha.ps1, $script:Ha/s8-zeta.ps1"
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.scripts = @($p.producer.scripts[0], $p.producer.scripts[1], $p.producer.scripts[3]) }) -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: the running producer loads $script:Ha/s8-beta.ps1, which the approved policy does not name"
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.scripts = @($p.producer.scripts) + @{ blob = ('2' * 40); path = "$script:Ha/s8-unused.ps1" } }) -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: the approved policy names $script:Ha/s8-unused.ps1, which the running producer does not load"
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.scripts[1].path = "$script:Ha/S8-ALPHA.ps1" }) -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: the running producer loads $script:Ha/s8-alpha.ps1, which the approved policy does not name"
        Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes { param($p) $p.producer.entry = "$script:Ha/s8-alpha.ps1" }) -Root $root -BlobIds $script:FakeBlobs } `
            's8_producer_policy_refused: producer: the entry differs'
        foreach ($case in @(
            @('drv', { param($p) $p.drv.steps[0].args[1] = 'seed-import' }),
            @('drv', { param($p) $p.drv.max_concurrent = 2 }),
            @('drv', { param($p) $p.drv.requests.steps[4].pool = 9 }),
            @('trust_boundary', { param($p) $p.trust_boundary.participants[2].grants = @() }),
            @('evidence_store', { param($p) $p.evidence_store.readers = @('drv', 'w0') }),
            @('residuals', { param($p) $p.residuals = @($p.residuals[0], $p.residuals[1]) }),
            @('predicate', { param($p) $p.predicate = 'no-reader/1' }))) {
            Refuses { Assert-VLiteS8ProducerPolicy (Edit-Policy $bytes $case[1]) -Root $root -BlobIds $script:FakeBlobs } "s8_producer_policy_refused: $($case[0]) differs from the approved policy"
        }
        # A running producer that differs from the approved one refuses the same way.
        $changed = { param([string[]]$Paths) @(foreach ($blob in @(& $script:FakeBlobs $Paths)) { $blob }) | ForEach-Object { if ($_ -ceq (& $script:FakeBlobs @("$script:Ha/s8-beta.ps1"))) { 'f' * 40 } else { $_ } } }
        Refuses { Assert-VLiteS8ProducerPolicy $bytes -Root $root -BlobIds $changed } "s8_producer_policy_refused: producer: not the approved blob: $script:Ha/s8-beta.ps1"
        [IO.File]::AppendAllText((Join-Path $root 'deploy\azure-container-apps\ha\s8-beta.ps1'), ". (Join-Path `$PSScriptRoot 's8-unused.ps1')`n", $script:Utf8)
        Refuses { Assert-VLiteS8ProducerPolicy $bytes -Root $root -BlobIds $script:FakeBlobs } `
            "s8_producer_policy_refused: producer: the running producer loads $script:Ha/s8-unused.ps1, which the approved policy does not name"
    } finally { Remove-Fixture $root }
}

Test 'the blob seam hashes each script''s clean form in the checkout at Root, in closure order' {
    # A fixture repository with core.autocrlf=true and one CRLF script: its ID must be the LF blob's, as a Windows
    # checkout of a committed LF script gives, and a hash of the raw bytes (hash-object --no-filters) is not.
    $root = New-Fixture
    try {
        $null = Invoke-VLiteS8Git @('-C', $root, 'init', '-q')
        $null = Invoke-VLiteS8Git @('-C', $root, 'config', 'core.autocrlf', 'true')
        [IO.File]::WriteAllText((Join-Path $root 'deploy\azure-container-apps\ha\s8-beta.ps1'), "function Get-Beta {`r`n    'beta'`r`n}`r`n", $script:Utf8)
        $policy = New-VLiteS8ProducerPolicy -Root $root
        Assert ((@($policy.producer.scripts | ForEach-Object { $_.path }) -join ',') -ceq ((Get-Paths @('qualify-disposable-writer.ps1', 's8-alpha.ps1', 's8-beta.ps1', 's8-zeta.ps1')) -join ',')) `
            'the fixture''s closure is not its four scripts'
        $sha1 = [Security.Cryptography.SHA1]::Create()
        try {
            foreach ($entry in $policy.producer.scripts) {
                $raw = [IO.File]::ReadAllBytes((Join-Path $root ($entry.path -replace '/', [IO.Path]::DirectorySeparatorChar)))
                $clean = $script:Utf8.GetBytes($script:Utf8.GetString($raw).Replace("`r`n", "`n"))
                $expected = ([BitConverter]::ToString($sha1.ComputeHash([byte[]]([Text.Encoding]::ASCII.GetBytes("blob $($clean.Length)`0") + $clean)))).Replace('-', '').ToLowerInvariant()
                Assert ($entry.blob -ceq $expected) "the blob seam's ID for $($entry.path) is not its clean form's: $($entry.blob)"
            }
        } finally { $sha1.Dispose() }
    } finally { Remove-Fixture $root }
}

Test 'the real harness: its closure, its policy and decision 36(g)''s residuals' {
    Assert ($script:VLiteS8ProducerPolicyPath -ceq 'src/server/tenant_provisioning/d9_readers/s8-producer-policy.json') 'the policy path is not decision 41''s W1a'
    # Closure paths exact: adding a module to the harness is deliberate, and regenerates the policy. The h-wiring
    # slices (HW1-HW3) add the C4 evidence, the evidence store, the log channel and the checkpoint, and C3 the foundation.
    # R2 adds -Mode Rehearsal, with the go, the private evidence directory, the exporter and the safety probes it loads,
    # and S3's cleanup core, which the rehearsal and -Mode Cleanup call. Batch 73 adds the campaign, which -Mode Plan
    # lists: S2's s8-campaign.ps1, which loads the successor route, and S3's seams; and B-POLICY this module, whose
    # Assert-VLiteS8ProducerPolicy checks an approval. Batch 74 adds -Mode Run's and -Mode Capture's: S3's composition,
    # GitHub replay and Run mode, and the producers and the D9 step they load (W2's S7 provenance, W3's prerequisites,
    # the D9 candidate and request step, and the GitHub capture).
    $closure = Get-VLiteS8ProducerClosure $script:VLiteS8Repo
    $expected = Get-Paths @('qualify-disposable-writer.ps1', 's8-arm-transport.ps1', 's8-build.ps1', 's8-c4-evidence.ps1', 's8-campaign-seams.ps1',
        's8-campaign.ps1', 's8-capacity.ps1', 's8-checkpoint.ps1', 's8-cleanup.ps1', 's8-d9-candidate.ps1', 's8-d9-prerequisites.ps1', 's8-d9-step.ps1',
        's8-disposable-writer-evidence.ps1', 's8-driver-steps.ps1', 's8-evidence-dir.ps1', 's8-evidence-export.ps1', 's8-evidence-store.ps1',
        's8-foundation.ps1', 's8-github-capture.ps1', 's8-github-replay.ps1', 's8-go.ps1', 's8-image-help.ps1', 's8-image.ps1', 's8-log-channel.ps1',
        's8-plan-commands.ps1', 's8-producer-policy.ps1', 's8-rehearsal.ps1', 's8-run-composition.ps1', 's8-run-mode.ps1', 's8-s7-provenance.ps1',
        's8-safety-probes.ps1', 's8-scenarios.ps1', 's8-secrets.ps1', 's8-successor-route.ps1')
    Assert (($closure -join ',') -ceq ($expected -join ',')) "the harness closure changed: $($closure -join ', ')"
    $policy = New-VLiteS8ProducerPolicy -BlobIds $script:FakeBlobs
    Assert ((@($policy.producer.scripts | ForEach-Object { $_.path }) -join ',') -ceq ($expected -join ',')) 'the policy does not name the closure'
    foreach ($residual in @('mutation between and after snapshots, and a live packet precomputed within the 300 s window', 'no continuity controls',
        'no in-product re-evaluation of the classifier', 'storage immutability is not provable without ARM')) {
        Assert ($policy.residuals -ccontains $residual) "decision 36(g)'s residual is missing: $residual"
    }
}

if (-not $NoCommittedPolicy) {
    Test 'the committed policy is the running producer''s, byte for byte' {
        $path = Join-Path $script:VLiteS8Repo ($script:VLiteS8ProducerPolicyPath -replace '/', [IO.Path]::DirectorySeparatorChar)
        $bytes = Get-VLiteS8ProducerPolicyBytes
        if ($WritePolicy) { [IO.File]::WriteAllBytes($path, $bytes) }
        Assert ([IO.File]::Exists($path)) "the producer policy is missing: run s8-producer-policy.test.ps1 -WritePolicy"
        $committed = [IO.File]::ReadAllBytes($path)
        $message = Get-Message { Assert-VLiteS8ProducerPolicy $committed }
        Assert ($message -ceq '') "the committed producer policy is stale ($message): run s8-producer-policy.test.ps1 -WritePolicy, and land it for approval"
        Assert ([Convert]::ToBase64String($committed) -ceq [Convert]::ToBase64String($bytes)) 'the committed producer policy differs from the regenerated bytes'
    }
}

if ($Mutants) {
    $changes = @(
        # The closure (Get-VLiteS8ProducerClosure, Get-VLiteS8ProducerDotSource).
        @('M01', 's8-producer-policy.ps1', 'if ($base -isnot [Management.Automation.Language.VariableExpressionAst] -or -not [string]::Equals($base.VariablePath.UserPath, ''PSScriptRoot'', [StringComparison]::Ordinal) -or', 'if ($false -or'),
        @('M02', 's8-producer-policy.ps1', '$leaf.Value -cnotmatch ''\A[a-z0-9]+(?:-[a-z0-9]+)*\.ps1\z'') { throw $Refusal }', '$false) { throw $Refusal }'),
        @('M03', 's8-producer-policy.ps1', '@($join.CommandElements).Count -ne 3 -or -not [string]::Equals($join.GetCommandName()', '-not [string]::Equals($join.GetCommandName()'),
        @('M04', 's8-producer-policy.ps1', 'if ($elements.Count -ne 1 -or $elements[0]', 'if ($elements[0]'),
        @('M05', 's8-producer-policy.ps1', ' -or @($pipeline.PipelineElements).Count -ne 1) { throw $Refusal }', ') { throw $Refusal }'),
        @('M06', 's8-producer-policy.ps1', '$join.InvocationOperator -ne ([int][Management.Automation.Language.TokenKind]::Unknown) -or', '$false -or'),
        @('M07', 's8-producer-policy.ps1', 'if ($null -ne $name -and ([Array]::IndexOf([string[]]@(''import-module'', ''ipmo''), [string]($name).ToLowerInvariant()) -ge 0)) { throw $refusal }', '$null = $name'),
        @('M08', 's8-producer-policy.ps1', '([Array]::IndexOf([string[]]@(''import-module'', ''ipmo''), [string]($name).ToLowerInvariant()) -ge 0)', '$name -cin @(''Import-Module'', ''ipmo'')'),
        @('M09', 's8-producer-policy.ps1', 'if ($using.UsingStatementKind -ne ([int][Management.Automation.Language.UsingStatementKind]::Namespace)) { throw $refusal }', '$null = $using'),
        @('M10', 's8-producer-policy.ps1', '-ne ([int][Management.Automation.Language.UsingStatementKind]::Namespace)', '-eq ([int][Management.Automation.Language.UsingStatementKind]::Module)'),
        @('M11', 's8-producer-policy.ps1', 'if (@($errors).Count -gt 0) { throw "s8_producer_policy_refused: closure: $path does not parse" }', '$null = $errors'),
        @('M12', 's8-producer-policy.ps1', '$pending.Enqueue("$directory/$($leaf.Value)")', 'if ($path -ceq $script:VLiteS8ProducerEntry) { $pending.Enqueue("$directory/$($leaf.Value)") }'),
        @('M13', 's8-producer-policy.ps1', 'if ($parent -is [Management.Automation.Language.CommandAst]) { throw $refusal }', '$null = $parent'),
        @('M14', 's8-producer-policy.ps1', '$parent -is [Management.Automation.Language.StatementBlockAst]) { $parent = $parent.Parent }', '$parent -is [Management.Automation.Language.StatementBlockAst]) { break }'),
        @('M15', 's8-producer-policy.ps1', '$node -is [Management.Automation.Language.ExpandableStringExpressionAst] }, $true)', '$false }, $true)'),
        @('M16', 's8-producer-policy.ps1', '$null = $admitted.Add($leaf)', '$null = $leaf'),
        @('M17', 's8-producer-policy.ps1', '$closure = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)', '$closure = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)'),
        @('M18', 's8-producer-policy.ps1', 'if (-not [IO.File]::Exists($full)) { throw "s8_producer_policy_refused: closure: $path is missing" }', '$null = $full'),
        # The blob seam's answer (New-VLiteS8ProducerPolicy).
        @('M19', 's8-producer-policy.ps1', '$blobs.Count -ne $paths.Count -or ', ''),
        @('M20', 's8-producer-policy.ps1', ' -or @($blobs | Where-Object { $_ -isnot [string] -or $_ -cnotmatch ''\A[0-9a-f]{40}\z'' }).Count -gt 0', ''),
        # The blob seam itself (Get-VLiteS8ProducerBlobIds): the clean form, in the checkout at Root.
        @('M54', 's8-producer-policy.ps1', '@(''-C'', $Root, ''hash-object'', ''--'')', '@(''-C'', $Root, ''hash-object'', ''--no-filters'', ''--'')'),
        @('M55', 's8-producer-policy.ps1', '@(''-C'', $Root, ''hash-object'', ''--'')', '@(''hash-object'', ''--'')'),
        @('M56', 's8-producer-policy.ps1', '$blobs = @(Get-VLiteS8ProducerBlobIds $Root $paths)', '$blobs = @(Get-VLiteS8ProducerBlobIds $script:VLiteS8Repo $paths)'),
        # The residuals (Get-VLiteS8ProducerResiduals).
        @('M21', 's8-producer-policy.ps1', '$item = $line.Substring(2) -creplace ''[;.]\z'', ''''', '$item = $line.Substring(2)'),
        @('M22', 's8-producer-policy.ps1', 'if ($line.StartsWith('' '', [StringComparison]::Ordinal) -or $line.StartsWith("`t", [StringComparison]::Ordinal)) { throw $refusal }', '$null = $line'),
        @('M23', 's8-producer-policy.ps1', '$item -cmatch ''[^\x20-\x7e]'' -or ', ''),
        @('M24', 's8-producer-policy.ps1', '[string]::Equals($lines[$index], ''## Residuals'', [StringComparison]::Ordinal)', '[string]::Equals($lines[$index], ''## Residuals'', [StringComparison]::OrdinalIgnoreCase)'),
        @('M53', 's8-producer-policy.ps1', '[string]::Equals($lines[$index], ''## Residuals'', [StringComparison]::Ordinal)', '$lines[$index] -ceq ''## Residuals'''),
        @('M25', 's8-producer-policy.ps1', 'if ($starts.Count -ne 1) { throw $refusal }', 'if ($starts.Count -eq 0) { throw $refusal }'),
        @('M26', 's8-producer-policy.ps1', ' -and -not $lines[$index].StartsWith(''## '', [StringComparison]::Ordinal)', ''),
        @('M27', 's8-producer-policy.ps1', 'if ($text.Length -gt 0 -and [string]::Equals($text[0], [char]0xfeff, [StringComparison]::Ordinal)) { $text = $text.Substring(1) }', '$null = $text'),
        @('M52', 's8-producer-policy.ps1', 'if ($items.Count -eq 0) { throw $refusal }', '$null = $items'),
        # The trust boundary and the evidence store.
        @('M28', 's8-producer-policy.ps1', 'if ([string]::Equals($grant[2], $Assignee, [StringComparison]::Ordinal)) {', 'if ($true) {'),
        @('M29', 's8-producer-policy.ps1', '[Array]::Sort($keys, [StringComparer]::Ordinal)', '$null = $keys'),
        @('M30', 's8-producer-policy.ps1', 'throw "s8_producer_policy_refused: trust-boundary: $($grant[2]) holds a grant but is not a protocol participant"', '$null = $grant'),
        @('M31', 's8-producer-policy.ps1', '$null = $participants.Add(''run'')', '$null = ''run'''),
        @('M32', 's8-producer-policy.ps1', 'if ([string]::Equals($name, ''run'', [StringComparison]::Ordinal)) { $kind = ''run-actor'' }', '$null = $name'),
        @('M33', 's8-producer-policy.ps1', 'else { throw $refusal }', 'else { $null = $grant }'),
        @('M34', 's8-producer-policy.ps1', 'if ((-not [string]::Equals((@($writers) -join '',''), ''run'', [StringComparison]::Ordinal))) { throw $refusal }', '$null = $writers'),
        @('M35', 's8-producer-policy.ps1', 'if ([string]::Equals($grant[0], ''Storage Blob Data Contributor'', [StringComparison]::Ordinal)) { $null = $writers.Add', 'if ([string]::Equals($grant[0], ''Storage Blob Data Reader'', [StringComparison]::Ordinal)) { $null = $writers.Add'),
        # drv (Get-VLiteS8ProducerDrv).
        @('M36', 's8-producer-policy.ps1', '$values[$name] = [string]$script:VLiteS8StepValueGrammars[$entry.values[$name]]', '$values[$name] = [string]$entry.values[$name]'),
        @('M37', 's8-producer-policy.ps1', '$admitted = Get-VLiteS8DriverSteps $run', '$admitted = @(foreach ($e in $script:VLiteS8DriverSteps) { [ordered]@{ step = $e.step; args = $e.args; values = $e.values } })'),
        @('M38', 's8-producer-policy.ps1', '.Replace($run, ''<run>'')', '.Replace($run, ''<runid>'')'),
        @('M50', 's8-producer-policy.ps1', '[Array]::Sort($verbs, [StringComparer]::Ordinal)', '$null = $verbs'),
        @('M51', 's8-producer-policy.ps1', 'file = "$script:VLiteS8SecretMount/$($script:VLiteS8SecretFiles[$name])"', 'file = $script:VLiteS8SecretFiles[$name]'),
        # drv's requests, decision 41's W6 (Get-VLiteS8ProducerRequests): the harness's refusals as drv's, each check
        # against the harness function it restates, and each field from the table, not restated.
        @('M57', 's8-producer-policy.ps1', 'throw "${refusal}: $($_.Exception.Message)"', 'throw $_'),
        @('M58', 's8-producer-policy.ps1', 'if ($_.Exception.Message.StartsWith("${refusal}: ", [StringComparison]::Ordinal)) { throw }', '$null = $_'),
        @('M59', 's8-producer-policy.ps1', 'if (-not $jobSample.EndsWith(''-step-0'', [StringComparison]::Ordinal) -or -not $jobSample.Contains($Run)) {', 'if ($false) {'),
        @('M60', 's8-producer-policy.ps1', '.Replace($Run, ''<run>'') + ''<step>-<n>''', '.Replace($Run, ''<run>'') + ''<step><n>'''),
        @('M61', 's8-producer-policy.ps1', 'if (@($definition.jobs).Count -ne $definition.pool) {', 'if ($false) {'),
        @('M62', 's8-producer-policy.ps1', 'if (-not [string]::Equals([string]$definition.jobs[$n], $name, [StringComparison]::Ordinal)) {', 'if ($false) {'),
        @('M63', 's8-producer-policy.ps1', 'if (-not $fixedNames.Contains($request)) {', 'if ($false) {'),
        @('M64', 's8-producer-policy.ps1', 'if (-not [string]::Equals(($carried -join "`n"), ($filled -join "`n"), [StringComparison]::Ordinal)) {', 'if ($false) {'),
        @('M65', 's8-producer-policy.ps1', '@([string]$definition.flag, ''<n>'')', '@(''<n>'', [string]$definition.flag)'),
        @('M66', 's8-producer-policy.ps1', 'elseif ([string]::Equals($argument, ''<n>'', [StringComparison]::Ordinal)) { [string]$n }', 'elseif ($false) { [string]$n }'),
        @('M67', 's8-producer-policy.ps1', '$values.Add([string]$value, [string]$definition.values[$value])', '$values.Add([string]$value, [string]$value)'),
        @('M68', 's8-producer-policy.ps1', 'pool = [int]$definition.pool; values = $values }', 'pool = [int]$definition.pool + 1; values = $values }'),
        @('M69', 's8-producer-policy.ps1', 'if ([Array]::IndexOf($described, $type) -lt 0) { throw "${refusal}: request value type $type has no words" }', '$null = $type'),
        @('M70', 's8-producer-policy.ps1', 'if ([Array]::IndexOf($listed, $type) -lt 0) {', 'if ($false) {'),
        @('M71', 's8-producer-policy.ps1', 'if ([Array]::IndexOf($described, $type) -lt 0) {', 'if ($type -cnotin $described) {'),
        @('M72', 's8-producer-policy.ps1', '$types.Add($type, [string]$script:VLiteS8ProducerRequestTypes[$type])', '$types.Add($type, $type)'),
        @('M73', 's8-producer-policy.ps1', '$members = [string[]]@($envelope.PSBase.Keys)', '$members = [string[]]@(''binding_digest'', ''n'', ''run_id'', ''schema'', ''step'', ''tenant_id'', ''values'')'),
        @('M74', 's8-producer-policy.ps1', 'throw "${refusal}: the request envelope is not as ConvertTo-VLiteS8DrvRequest builds it"', '$null = $envelope'),
        @('M75', 's8-producer-policy.ps1', 'schema = [string]$envelope[''schema'']', 'schema = [string]$script:VLiteS8RequestSchema'),
        @('M76', 's8-producer-policy.ps1', 'binding_domain = [string]$envelope[''binding_digest''][''domain'']', 'binding_domain = ''vlite.s8-c4-binding/1'''),
        @('M77', 's8-producer-policy.ps1', 'if (-not $locatorSample.EndsWith(''/step/0.json'', [StringComparison]::Ordinal)) {', 'if ($false) {'),
        @('M78', 's8-producer-policy.ps1', '+ ''<step>/<n>.json''', '+ ''<step>-<n>.json'''),
        @('M79', 's8-producer-policy.ps1', 'envelope = [int]$script:VLiteS8RequestMaxBytes', 'envelope = 16384'),
        @('M80', 's8-producer-policy.ps1', 'artifact = [int]$script:VLiteS8RequestArtifactMaxBytes', 'artifact = [int]$script:VLiteS8RequestRouteMaxBytes'),
        @('M81', 's8-producer-policy.ps1', '''route-artifact'' = [int]$script:VLiteS8RequestRouteMaxBytes', '''route-artifact'' = [int]$script:VLiteS8RequestMaxBytes'),
        @('M82', 's8-producer-policy.ps1', 'start = $script:VLiteS8ProducerRules.start', 'start = $script:VLiteS8ProducerRules.overrides'),
        @('M83', 's8-producer-policy.ps1', 'n = $script:VLiteS8ProducerRules.n', 'n = $script:VLiteS8ProducerRules.name'),
        @('M84', 's8-producer-policy.ps1', 'requests = Get-VLiteS8ProducerRequests $run', ''),
        @('M85', 's8-producer-policy.ps1', 'locator = "$locator, relative to the evidence target''s prefix" }', 'locator = $locator }'),
        @('M86', 's8-producer-policy.ps1', 'domain = [string]$script:VLiteS8RequestBindingDomain; value = (''0'' * 64)', 'domain = ''vlite.s8-c4-binding/1''; value = (''0'' * 64)'),
        # The bytes and the run-time check (Assert-VLiteS8ProducerPolicy).
        @('M39', 's8-producer-policy.ps1', '(ConvertTo-VLiteS8C4Canonical (New-VLiteS8ProducerPolicy -Root $Root -BlobIds $BlobIds))', '(ConvertTo-VLiteS8Canonical (New-VLiteS8ProducerPolicy -Root $Root -BlobIds $BlobIds))'),
        @('M40', 's8-producer-policy.ps1', '-not [string]::Equals((ConvertTo-VLiteS8C4Canonical $document), $text, [StringComparison]::Ordinal)) { throw ''canonical'' }', '$false) { throw ''canonical'' }'),
        @('M41', 's8-producer-policy.ps1', ' -or (-not [string]::Equals($document.schema, $script:VLiteS8ProducerPolicySchema, [StringComparison]::Ordinal))) {', ') {'),
        @('M42', 's8-producer-policy.ps1', 'if ((-not [string]::Equals((Get-VLiteS8SortedKeys $document), $script:VLiteS8ProducerPolicyFields, [StringComparison]::Ordinal)) -or ', 'if ('),
        @('M43', 's8-producer-policy.ps1', 'if ($changed.Count -gt 0) { throw', 'if ($false) { throw'),
        @('M44', 's8-producer-policy.ps1', 'if ($unnamed.Count -gt 0) {', 'if ($false) {'),
        @('M45', 's8-producer-policy.ps1', 'if ($unloaded.Count -gt 0) {', 'if ($false) {'),
        @('M46', 's8-producer-policy.ps1', ' -or (-not [string]::Equals($producer.entry, $running.producer.entry, [StringComparison]::Ordinal))) {', ') {'),
        @('M47', 's8-producer-policy.ps1', '''evidence_store'', ''residuals'', ''predicate''', '''evidence_store'', ''predicate'''),
        @('M48', 's8-producer-policy.ps1', 'if ([string]::Equals((ConvertTo-VLiteS8C4Canonical $running), $text, [StringComparison]::Ordinal)) { return }', '$null = $running'),
        @('M49', 's8-producer-policy.ps1', '$named = [Collections.Generic.Dictionary[string, object]]::new([StringComparer]::Ordinal)', '$named = @{}')
    )
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-policy-mutants-' + [guid]::NewGuid().ToString('N'))
    $MutantIds = @($MutantIds | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
    $unknownIds = @($MutantIds | Where-Object { $_ -cnotin (@('M00') + @($changes | ForEach-Object { $_[0] })) })
    if ($unknownIds.Count -gt 0) { throw "Unknown mutant IDs: $($unknownIds -join ',')" }
    $null = [IO.Directory]::CreateDirectory($scratch)
    try {
        $shell = (Get-Process -Id $PID).Path
        foreach ($change in ((,@('M00', '', '', '')) + $changes)) {
            if ($MutantIds.Count -gt 0 -and $change[0] -cnotin $MutantIds) { continue }
            $directory = Join-Path (Join-Path $scratch $change[0]) 'deploy\azure-container-apps\ha'
            $docs = Join-Path (Join-Path $scratch $change[0]) 'docs\projects\feature-aca-ha\design-tenant-provisioning'
            $null = [IO.Directory]::CreateDirectory($directory)
            $null = [IO.Directory]::CreateDirectory($docs)
            Copy-Item -Path (Join-Path $PSScriptRoot '*.ps1') -Destination $directory
            Copy-Item -LiteralPath (Join-Path $script:VLiteS8Repo 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-c4-evidence.md') -Destination $docs
            if ($change[0] -ceq 'M00') {
                Add-Content -LiteralPath (Join-Path $directory 's8-producer-policy.ps1') -Value '# Comment-only control.' -Encoding ASCII
            } else {
                $path = Join-Path $directory $change[1]
                $source = [IO.File]::ReadAllText($path)
                $count = [regex]::Matches($source, [regex]::Escape($change[2])).Count
                if ($count -ne 1) { throw "Mutant $($change[0]) target must match exactly once, matched $($count): $($change[2])" }
                [IO.File]::WriteAllText($path, $source.Replace($change[2], $change[3]), [Text.UTF8Encoding]::new($false))
            }
            $process = [Diagnostics.Process]::new()
            $process.StartInfo.FileName = $shell
            $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + (Join-Path $directory 's8-producer-policy.test.ps1') + '" -NoCommittedPolicy'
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
            if ($change[0] -ceq 'M00') {
                Assert ($exitCode -eq 0) "M00 must survive: $output"
                Write-Output 'M00 SURVIVED'
            } else {
                Assert ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing') "$($change[0]) must be behaviorally killed: $output"
                $deciding = @($output -split "`r?`n" | Where-Object { $_ -match 'Expected|refused|differs|missing|closure|residual|not ' } | Select-Object -First 1)
                Write-Output "$($change[0]) KILLED $($deciding -join '')"
            }
        }
    } finally { Remove-Item -LiteralPath $scratch -Recurse -Force }
}

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-producer-policy: $script:Checks checks passed"
