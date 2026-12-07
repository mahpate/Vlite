$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
. (Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1')
$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Pattern) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -match $Pattern) "Expected $Pattern, got '$message'"
}
function Copy-Doc($Value) { ConvertFrom-VLiteS8Json ($Value | ConvertTo-Json -Depth 50) }
$scratch = Join-Path $env:TEMP ("vlite-s8-evidence-" + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $scratch
function Write-Json([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, (ConvertTo-Json -InputObject $Value -Depth 50), [Text.UTF8Encoding]::new($false))
}
try {
    Refuses { ConvertFrom-VLiteS8Json '{"schema":"one","schema":"two"}' } 'duplicate'
    Refuses { ConvertFrom-VLiteS8Json '{"sha":"one","\u0073ha":"two"}' } 'duplicate'
    # Keys compare ordinally on both shells: an ignorable prefix is another key, never the named one.
    foreach ($codepoint in 0x200B, 0xFEFF) {
        $escape = '\u{0:x4}' -f $codepoint
        $keyed = ConvertFrom-VLiteS8Json ('{"' + $escape + 'writer_profile":"disposable-v1"}')
        Assert (-not $keyed.Contains('writer_profile') -and $null -eq $keyed['writer_profile']) "a $escape-prefixed key read as writer_profile"
        $both = ConvertFrom-VLiteS8Json ('{"' + $escape + 'schema":"one","schema":"two"}')
        Assert (@($both.Keys).Count -eq 2 -and [string]::Equals($both['schema'], 'two', [StringComparison]::Ordinal)) "a $escape-prefixed key merged with schema"
    }
    $raw = Join-Path $scratch 'raw.txt'
    [IO.File]::WriteAllText($raw, 'safe synthetic observation')
    $hash = (Get-FileHash $raw -Algorithm SHA256).Hash.ToLowerInvariant()
    $entry = @{ relativePath = 'raw.txt'; byteLength = (Get-Item $raw).Length; sha256 = $hash }
    $rawManifest = Join-Path $scratch 'raw-manifest.sha256'
    Write-Json $rawManifest @($entry)
    $rawHash = (Get-FileHash $rawManifest -Algorithm SHA256).Hash.ToLowerInvariant()
    $binding = @{ sourceSha = ('a' * 40); harnessSha = ('b' * 40); writerProfile = 'disposable-v1'
        planSha256 = ('d' * 64); runId = '123456abcdef'; tenantId = 'synthetic'
        incarnationId = 'incarnation'; rawManifestSha256 = $rawHash
        replicaId = 'replica-1'; attemptId = 'attempt-1'; E = 8; head = 'head-1' }
    $expected = @{ gate = 'runtime_capability'; deploymentId = 'deployment'
        imageDigest = "example.invalid/vlite@sha256:$('e' * 64)"
        collector = @{ name = 'reviewed'; version = '1'; sha256 = ('f' * 64) }
        s8Binding = (Copy-Doc $binding) }
    $now = [DateTimeOffset]::Parse('2026-12-01T12:00:00Z')
    $envelope = @{ schema = 'vlite.ha-qualification-evidence/1'; gate = $expected.gate
        deploymentId = $expected.deploymentId; imageDigest = $expected.imageDigest
        collector = (Copy-Doc $expected.collector); collectedAt = $now.ToString('o')
        observation = @{ s8Binding = (Copy-Doc $binding); rawEvidence = @($entry) } }
    $envelopePath = Join-Path $scratch 'runtime_capability.json'
    $manifestPath = Join-Path $scratch 'manifest.sha256'
    function Close-Evidence($Document, $Entries = @($entry)) {
        Write-Json $envelopePath $Document
        $all = @($Entries) + @(
            @{ relativePath = 'raw-manifest.sha256'; byteLength = (Get-Item $rawManifest).Length; sha256 = $rawHash },
            @{ relativePath = 'runtime_capability.json'; byteLength = (Get-Item $envelopePath).Length
                sha256 = (Get-FileHash $envelopePath -Algorithm SHA256).Hash.ToLowerInvariant() }
        )
        $names = [string[]]@($all | ForEach-Object { $_.relativePath })
        [Array]::Sort($names, [StringComparer]::Ordinal)
        $sorted = @(foreach ($name in $names) { $all | Where-Object { $_.relativePath -ceq $name } })
        Write-Json $manifestPath $sorted
        return (Get-FileHash $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    $closure = Close-Evidence $envelope
    $receipt = Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now
    Assert ($receipt.sha256 -ceq (Get-FileHash $envelopePath -Algorithm SHA256).Hash.ToLowerInvariant()) 'No computed envelope hash'
    foreach ($mutation in @(
        { param($e) $e.schema += [char]0x200B },
        { param($e) $e.schema += [char]0xFEFF },
        { param($e) $e.observation.s8Binding.attemptId = 'other' },
        { param($e) $e.observation.s8Binding.replicaId = 'other' },
        { param($e) $e.observation.s8Binding.E = 9 },
        { param($e) $e.observation.s8Binding.E = '8' },
        { param($e) $e.observation.s8Binding = $null },
        { param($e) $e.observation.s8Binding.head = 'other' },
        { param($e) $e.collector.sha256 = '0' * 64 },
        { param($e) $e.gate = 'disposable_writer' },
        { param($e) $e.deploymentId = 'other' },
        { param($e) $e.imageDigest = "repo@sha256:$('0' * 64)" },
        { param($e) $e.collectedAt = $now.AddSeconds(-3601).ToString('o') },
        { param($e) $e.collectedAt = $now.AddSeconds(301).ToString('o') },
        { param($e) $e.collectedAt = '2026-12-01T12:00:00' },
        { param($e) $e.observation.rawEvidence[0].sha256 = '0' * 64 },
        { param($e) $e.observation.s8Binding.rawManifestSha256 = '0' * 64 },
        # Decision 20(h): the binding names the authority-marker profile, not a profile file digest.
        { param($e) $e.observation.s8Binding.writerProfile = 'legacy' },
        { param($e) $e.observation.s8Binding.Remove('writerProfile'); $e.observation.s8Binding.profileSha256 = 'c' * 64 },
        { param($e) $e.observation.s8Binding.extra = 'x' }
    )) {
        $copy = Copy-Doc $envelope
        & $mutation $copy
        $closure = Close-Evidence $copy
        Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'schema|binding|collector|gate|deployment|image|time|age|future|raw'
    }
    foreach ($seconds in -3600, 300) {
        $copy = Copy-Doc $envelope
        $copy.collectedAt = $now.AddSeconds($seconds).ToString('o')
        $closure = Close-Evidence $copy
        Assert ([bool](Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now)) 'Boundary time refused'
    }
    $closure = Close-Evidence $envelope
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath ('0' * 64) $envelopePath $expected $now } 'manifest'
    $extra = Join-Path $scratch 'extra.txt'
    [IO.File]::WriteAllText($extra, 'raw input outside raw closure')
    $extraEntry = @{ relativePath = 'extra.txt'; byteLength = (Get-Item $extra).Length
        sha256 = (Get-FileHash $extra -Algorithm SHA256).Hash.ToLowerInvariant() }
    $closure = Close-Evidence $envelope @($entry, $extraEntry)
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'raw.*manifest|raw.*closure'
    Remove-Item -LiteralPath $extra
    $closure = Close-Evidence $envelope
    [IO.File]::WriteAllText($raw, 'tampered')
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'hash|length'
    Remove-Item -LiteralPath $raw
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'missing|exist'
    [IO.File]::WriteAllText($raw, 'safe synthetic observation')
    foreach ($path in '../raw.txt', '..\raw.txt', 'C:\raw.txt', '/raw.txt', 'raw.txt:stream') {
        $badEntry = Copy-Doc $entry; $badEntry.relativePath = $path
        $closure = Close-Evidence $envelope @($badEntry)
        Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'path|manifest'
    }
    $alias = Copy-Doc $entry; $alias.relativePath = 'RAW.txt'
    $closure = Close-Evidence $envelope @($entry, $alias)
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'duplicate|alias|order'
    $link = Join-Path $scratch 'linked'
    $target = Join-Path $scratch 'target'
    $null = New-Item -ItemType Directory $target
    $null = New-Item -ItemType Junction -Path $link -Target $target
    [IO.File]::WriteAllText((Join-Path $target 'raw.txt'), 'safe synthetic observation')
    $linkEntry = Copy-Doc $entry; $linkEntry.relativePath = 'linked/raw.txt'
    $closure = Close-Evidence $envelope @($linkEntry)
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'link|reparse'
    # Remove the junction itself, not the target tree (Windows PowerShell 5.1).
    [IO.Directory]::Delete($link)
    # Later checks need a clean evidence tree.
    Remove-Item -LiteralPath $target -Recurse -Force
    # Ruling 6 phase 1 review. Close-Raw closes the raw manifest over $Entries, binds a copy of $Document and
    # $rawExpected to it, then closes the evidence over the same raw files.
    function Close-Raw($Entries, $Document = $envelope) {
        $names = [string[]]@($Entries | ForEach-Object { $_.relativePath })
        [Array]::Sort($names, [StringComparer]::Ordinal)
        Write-Json $rawManifest @(foreach ($name in $names) { $Entries | Where-Object { $_.relativePath -ceq $name } })
        $script:rawHash = (Get-FileHash $rawManifest -Algorithm SHA256).Hash.ToLowerInvariant()
        $script:rawExpected = Copy-Doc $expected
        $script:rawExpected.s8Binding.rawManifestSha256 = $script:rawHash
        $bound = Copy-Doc $Document
        $bound.observation.s8Binding.rawManifestSha256 = $script:rawHash
        return (Close-Evidence $bound $Entries)
    }
    $baseRawHash = $rawHash
    # The hash-cycle refusal ignores case, as its -match did, and now in the gate name too: Windows paths
    # ignore case, so Summary.json is summary.json.
    foreach ($cyclePath in 'Summary.json', 'Envelopes/notes.txt', 'trials/Runtime_Capability.json') {
        $cycleFile = Join-Path $scratch $cyclePath.Replace('/', [IO.Path]::DirectorySeparatorChar)
        $null = New-Item -ItemType Directory -Force (Split-Path $cycleFile)
        [IO.File]::WriteAllText($cycleFile, '{}')
        $cycleEntry = @{ relativePath = $cyclePath; byteLength = (Get-Item $cycleFile).Length
            sha256 = (Get-FileHash $cycleFile -Algorithm SHA256).Hash.ToLowerInvariant() }
        $closure = Close-Raw @($entry, $cycleEntry)
        Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $rawExpected $now } 'hash cycle'
        Remove-Item -LiteralPath (Join-Path $scratch $cyclePath.Split('/')[0]) -Recurse -Force
    }
    # A raw evidence reference's byteLength must be an integer: [decimal]$null and [decimal]'0' are both 0.
    $empty = Join-Path $scratch 'empty.txt'
    [IO.File]::WriteAllBytes($empty, [byte[]]@())
    $emptyEntry = @{ relativePath = 'empty.txt'; byteLength = 0; sha256 = (Get-FileHash $empty -Algorithm SHA256).Hash.ToLowerInvariant() }
    $emptyEnvelope = Copy-Doc $envelope
    $emptyEnvelope.observation.rawEvidence = @($entry, $emptyEntry)
    $closure = Close-Raw @($entry, $emptyEntry) $emptyEnvelope
    Assert ([bool](Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $rawExpected $now)) 'A 0-byte raw evidence reference refused'
    foreach ($length in @($null, '0')) {
        $reference = Copy-Doc $emptyEntry; $reference.Remove('byteLength')
        if ($null -ne $length) { $reference.byteLength = $length }
        $emptyEnvelope.observation.rawEvidence = @($entry, $reference)
        $closure = Close-Raw @($entry, $emptyEntry) $emptyEnvelope
        Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $rawExpected $now } 'raw evidence reference mismatch'
    }
    Remove-Item -LiteralPath $empty
    Write-Json $rawManifest @($entry)
    $rawHash = $baseRawHash
    $closure = Close-Evidence $envelope
    Assert ([bool](Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now)) 'Evidence not restored after the review cases'
    $samples = @(
        @{ Uc = 0; Rc = 8; Bc = 8; Ub = 0; Rb = 100; Bb = 100 },
        @{ Uc = 8; Rc = 0; Bc = 8; Ub = 100; Rb = 0; Bb = 100 }
    )
    Assert (Test-VLiteS8Budget $samples) 'Hard-cap equality refused'
    foreach ($field in 'Uc', 'Rc', 'Ub', 'Rb') {
        $copy = @(Copy-Doc $samples)
        $copy[0][$field]++
        Refuses { Test-VLiteS8Budget $copy } 'budget|cap|overshoot'
    }
    foreach ($field in 'Rc', 'Rb') {
        $copy = @(Copy-Doc $samples); $copy[0].Remove($field)
        Refuses { Test-VLiteS8Budget $copy } 'in-flight|reservation'
    }
    Refuses { Test-VLiteS8Budget @(@{ Uc = 0; Rc = 0; Bc = 8; Ub = 0; Rb = 0; Bb = 100 }) } 'in-flight'
    Refuses { Test-VLiteS8Budget @() } 'sample'
    $copy = @(Copy-Doc $samples); $copy[0].Uc = -1
    Refuses { Test-VLiteS8Budget $copy } 'nonnegative|integer'
    $copy = @(Copy-Doc $samples); $copy[1].Bc = 9
    Refuses { Test-VLiteS8Budget $copy } 'budget|limit'
    # G1 and decision 20(g): a zero budget is valid. archive_admission.rs refuses a write when
    # U >= B, so a zero trial never holds an unarchived or reserved frame and refuses every write.
    $zero = @(@{ Uc = 0; Rc = 0; Bc = 0; Ub = 0; Rb = 0; Bb = 0 }, @{ Uc = 0; Rc = 0; Bc = 0; Ub = 0; Rb = 0; Bb = 0 })
    $refused = @(@{ outcome = 'refused'; code = 'writer_unarchived_budget_exceeded' }, @{ outcome = 'refused'; code = 'writer_unarchived_budget_exceeded' })
    Assert (Test-VLiteS8Budget $zero $refused) 'Zero-budget trial refused'
    $commitOnly = @(@{ Uc = 0; Rc = 0; Bc = 0; Ub = 0; Rb = 0; Bb = 100 })
    Assert (Test-VLiteS8Budget $commitOnly $refused) 'Zero commit budget with a byte budget refused'
    $byteOnly = @(@{ Uc = 0; Rc = 0; Bc = 8; Ub = 0; Rb = 0; Bb = 0 })
    Assert (Test-VLiteS8Budget $byteOnly $refused) 'Zero byte budget with a commit budget refused'
    foreach ($field in 'Uc', 'Rc', 'Ub', 'Rb') {
        $copy = @(Copy-Doc $zero); $copy[1][$field] = 1
        Refuses { Test-VLiteS8Budget $copy $refused } 'zero budget|overshoot'
    }
    # Within the byte cap, so only the zero rule can refuse these.
    foreach ($field in 'Ub', 'Rb') {
        $copy = @(Copy-Doc $commitOnly); $copy[0][$field] = 1
        Refuses { Test-VLiteS8Budget $copy $refused } 'zero budget'
    }
    Refuses { Test-VLiteS8Budget $zero } 'zero budget.*refused write'
    Refuses { Test-VLiteS8Budget $zero @() } 'zero budget.*refused write'
    Refuses { Test-VLiteS8Budget $zero @(@{ outcome = 'admitted'; code = '' }) } 'zero budget.*writer_unarchived_budget_exceeded'
    Refuses { Test-VLiteS8Budget $zero @(@{ outcome = 'refused'; code = 'writer_unarchived_unknown' }) } 'writer_unarchived_budget_exceeded'
    Refuses { Test-VLiteS8Budget $zero @(@{ outcome = 'refused'; code = 'writer_archive_not_ready' }) } 'writer_unarchived_budget_exceeded'
    Refuses { Test-VLiteS8Budget $zero @($refused[0], 'refused') } 'write outcome'
    $copy = @(Copy-Doc $zero); $copy[0].Bc = -1
    Refuses { Test-VLiteS8Budget $copy $refused } 'nonnegative|integer'
    $copy = @(Copy-Doc $zero); $copy[1].Bb = 5
    Refuses { Test-VLiteS8Budget $copy $refused } 'changed'
    Refuses { Test-VLiteS8Budget $samples @(@{ outcome = 'maybe' }) } 'write outcome'
    Refuses { Test-VLiteS8Budget $samples @(@{ outcome = 'refused' }) } 'write outcome'
    Refuses { Test-VLiteS8Budget $samples @([pscustomobject]@{ outcome = 'admitted' }) } 'write outcome'
    Assert (Test-VLiteS8Budget $samples @(@{ outcome = 'admitted' }, $refused[0])) 'Positive-budget write outcomes refused'

    # Decision 20(h): a legacy profile never qualifies, even when the expected binding agrees.
    $legacyExpected = Copy-Doc $expected; $legacyExpected.s8Binding.writerProfile = 'legacy'
    $legacyEnvelope = Copy-Doc $envelope; $legacyEnvelope.observation.s8Binding.writerProfile = 'legacy'
    $closure = Close-Evidence $legacyEnvelope
    Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $legacyExpected $now } 'disposable-v1'
    $closure = Close-Evidence $envelope

    # Decision 20(h): the profile is read from `vlite-server authority show`, never from a file.
    $identity = @{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1'; lineage = '0123456789abcdef' }
    $head = [ordered]@{ epoch = 2; set_id = '20261202T100000Z-fedcba9876543210'; manifest_sha256 = ('a' * 64)
        index_sha256 = $null; sequence = 7; chain_sha256 = ('b' * 64) }
    $base = [ordered]@{ epoch = 1; set_id = '20261202T090000Z-0123456789abcdef'; manifest_sha256 = ('c' * 64)
        index_sha256 = ('d' * 64); sequence = 5; chain_sha256 = ('e' * 64) }
    $show = [ordered]@{ schema = 'vlite.writer-authority/1'; installation_id = 'a1b2c3d4e5f60718'; scope_id = 'scope-1'
        lineage = '0123456789abcdef'; epoch = 2; revision = ('f' * 32); etag = '"0x8DC0123456789AB"'; phase = 'serving'
        writer_present = $true; base = $base; head = $head; writer_profile = 'disposable-v1' }
    $showText = ConvertTo-Json -InputObject $show -Depth 10
    $observed = Test-VLiteS8AuthorityShow $showText $identity
    Assert ($observed.writerProfile -ceq 'disposable-v1' -and $observed.epoch -eq 2 -and $observed.phase -ceq 'serving' -and
        $observed.head.sequence -eq 7 -and $observed.base.epoch -eq 1) 'Authority show summary lost the marker, epoch, base or head'
    # DD-009 S7 bootstrap: `show` prints the ETag it observed, the third part of one expectation.
    Assert ($observed.etag -ceq '"0x8DC0123456789AB"') 'Authority show summary lost the ETag'
    $recovering = Copy-Doc $show
    $recovering.phase = 'recovering'; $recovering.head = $null; $recovering.writer_present = $false
    Assert ((Test-VLiteS8AuthorityShow (ConvertTo-Json -InputObject $recovering -Depth 10) $identity).phase -ceq 'recovering') 'Recovering authority refused'
    $first = Copy-Doc $show
    $first.epoch = 1; $first.base = $null; $first.head.epoch = 1
    Assert ((Test-VLiteS8AuthorityShow (ConvertTo-Json -InputObject $first -Depth 10) $identity).epoch -eq 1) 'First-epoch authority without a base refused'
    foreach ($case in @(
        @({ param($s) $s.Remove('writer_profile') }, 'writer_profile.*CR-S5-S2b'),
        @({ param($s) $s.writer_profile = 'legacy' }, 'disposable-v1'),
        @({ param($s) $s.lineage = 'fedcba9876543210' }, 'lineage'),
        @({ param($s) $s.scope_id = 'scope-2' }, 'scope_id'),
        @({ param($s) $s.installation_id = 'a1b2c3d4e5f60719' }, 'installation_id'),
        @({ param($s) $s.schema = 'vlite.writer-authority/2' }, 'schema'),
        @({ param($s) $s.profile_path = '/run/vlite/profile.json' }, 'unknown authority field'),
        @({ param($s) $s.Remove('revision') }, 'missing revision'),
        @({ param($s) $s.Remove('etag') }, 'missing etag'),
        @({ param($s) $s.etag = '' }, 'etag'),
        @({ param($s) $s.etag = "a`nb" }, 'etag'),
        @({ param($s) $s.etag = 1 }, 'etag'),
        @({ param($s) $s.epoch = 0 }, 'epoch'),
        @({ param($s) $s.epoch = '2' }, 'epoch'),
        @({ param($s) $s.revision = 'f' * 31 }, 'revision'),
        @({ param($s) $s.revision = 'F' * 32 }, 'revision'),
        @({ param($s) $s.writer_present = 'true' }, 'writer_present'),
        @({ param($s) $s.phase = 'draining' }, 'phase'),
        @({ param($s) $s.phase = 'Serving' }, 'phase'),
        @({ param($s) $s.head = $null }, 'serving'),
        @({ param($s) $s.head.epoch = 1 }, 'head'),
        @({ param($s) $s.head.set_id = 'set-2' }, 'head'),
        @({ param($s) $s.head.chain_sha256 = 'b' * 63 }, 'head'),
        @({ param($s) $s.head.index_sha256 = 'x' }, 'head'),
        @({ param($s) $s.head.sequence = -1 }, 'head'),
        @({ param($s) $s.head.Remove('chain_sha256') }, 'head'),
        @({ param($s) $s.head.Remove('index_sha256') }, 'head missing index_sha256'),
        @({ param($s) $s.writer_present = $false }, 'serving'),
        @({ param($s) $s.phase = 'recovering' }, 'recovering'),
        @({ param($s) $s.base.epoch = 2 }, 'base'),
        @({ param($s) $s.base.epoch = 0 }, 'base'),
        @({ param($s) $s.base.manifest_sha256 = 'x' }, 'base'),
        @({ param($s) $s.base.extra = 1 }, 'base'),
        @({ param($s) $s.epoch = 1; $s.head.epoch = 1; $s.base.epoch = 0 }, 'base'),
        @({ param($s) $s.head.extra = 1 }, 'head')
    )) {
        $copy = Copy-Doc $show
        & $case[0] $copy | Out-Null
        Refuses { Test-VLiteS8AuthorityShow (ConvertTo-Json -InputObject $copy -Depth 10) $identity } $case[1]
    }
    $compact = ConvertTo-Json -InputObject $show -Depth 10 -Compress
    $duplicate = $compact.Replace('"scope_id":"scope-1"', '"scope_id":"scope-1","scope_id":"scope-1"')
    Assert ($duplicate -cne $compact) 'Duplicate-key fixture did not apply'
    Refuses { Test-VLiteS8AuthorityShow $duplicate $identity } 'duplicate'
    Refuses { Test-VLiteS8AuthorityShow '{"error":"authority_missing: no authority record"}' $identity } 'unknown authority field|missing'
    Refuses { Test-VLiteS8AuthorityShow "[$compact]" $identity } 'one JSON object'
    Refuses { Test-VLiteS8AuthorityShow $showText @{ installationId = 'a1b2c3d4e5f60718'; scopeId = 'scope-1' } } 'run identity'
    # A malformed run identity is refused even when the evidence repeats it. S7a finding 1 (HA batch 45): an
    # installation ID is 16 lowercase hex (backup_policy::valid_installation), so the old grammar's IDs refuse too.
    foreach ($pair in @(@('installation_id', 'installationId', 'bad/id'), @('installation_id', 'installationId', 'installation-1'),
        @('installation_id', 'installationId', 'A1B2C3D4E5F60718'), @('installation_id', 'installationId', 'a1b2c3d4e5f6071'),
        @('installation_id', 'installationId', 'a1b2c3d4e5f607180'), @('scope_id', 'scopeId', 'bad/id'), @('lineage', 'lineage', 'not-hex'))) {
        $copy = Copy-Doc $show; $copy[$pair[0]] = $pair[2]
        $badIdentity = Copy-Doc $identity; $badIdentity[$pair[1]] = $pair[2]
        Refuses { Test-VLiteS8AuthorityShow (ConvertTo-Json -InputObject $copy -Depth 10) $badIdentity } 'run identity'
    }

    # Decision 20(c): witnesses are S2's structured log events, read from console logs or Log
    # Analytics. The server prints each event as compact JSON with sorted keys (serde_json
    # without preserve_order), so the fixture does too.
    function Get-Sorted($Value) {
        if ($Value -isnot [Collections.IDictionary]) { return $Value }
        $keys = [string[]]@($Value.Keys)
        [Array]::Sort($keys, [StringComparer]::Ordinal)
        $sorted = [ordered]@{}
        foreach ($key in $keys) { $sorted[$key] = Get-Sorted $Value[$key] }
        return $sorted
    }
    $nonce = '9' * 32
    $attempt = @{ installation_id = 'a1b2c3d4e5f60718'; scope_id = 'scope-1'; lineage = '0123456789abcdef'
        epoch = 2; nonce = $nonce; revision = ('f' * 32); etag = '"0x8DC0123456789AB"'
        base = @{ set_id = '20261202T090000Z-0123456789abcdef'; epoch = 1; sequence = 5; manifest_sha256 = ('c' * 64) } }
    function New-Event([string]$Name, $Extra) {
        $event = @{ event = $Name }
        foreach ($key in $attempt.Keys) { $event[$key] = $attempt[$key] }
        foreach ($key in $Extra.Keys) { $event[$key] = $Extra[$key] }
        return (ConvertTo-Json -InputObject (Get-Sorted $event) -Depth 10 -Compress)
    }
    $receiptLine = New-Event 'writer_image_receipt' @{ writer_id_prefix = '1a2b3c4d'; claim_epoch = 2; claim_revision = ('e' * 32); claimed_unix_ms = 1764670000000 }
    $quarantineLine = New-Event 'writer_image_quarantined' @{ reason = 'writer_image_base_mismatch'; stage = 'restored'; quarantined_unix_ms = 1764670001000 }
    Assert ($receiptLine.StartsWith('{"base":{"epoch":1,')) 'Fixture is not in server key order'
    $lines = @('2026-12-02T10:00:00.0000000Z starting', '{"event":"authority_command","outcome":"ok","verb":"show"}',
        $receiptLine, "2026-12-02T10:00:02.0000000Z $quarantineLine  ")
    $events = @(ConvertFrom-VLiteS8WitnessLog $lines 'vha-s8-123456abcdef-w0--abc-5d9f' $identity)
    Assert ($events.Count -eq 2) 'Witness events not both read from the console log'
    Assert ($events[0].event -ceq 'writer_image_receipt' -and $events[0].interpreted -eq $true -and
        $events[0].replicaId -ceq 'vha-s8-123456abcdef-w0--abc-5d9f' -and
        $events[0].attemptId -ceq "e-00000000000000000002/a-$nonce" -and $events[0].E -eq 2 -and
        $events[0].writerIdPrefix -ceq '1a2b3c4d' -and $events[0].claimRevision -ceq ('e' * 32) -and
        $events[0].authorityRevision -ceq ('f' * 32) -and $events[0].base.sequence -eq 5) 'Receipt witness binding lost'
    Assert ($events[1].event -ceq 'writer_image_quarantined' -and $events[1].stage -ceq 'restored' -and
        $events[1].reason -ceq 'writer_image_base_mismatch' -and $events[1].quarantinedUnixMs -eq 1764670001000) 'Quarantine witness lost its reason or stage'
    $wrapped = @(ConvertTo-Json -InputObject @{ TimeStamp = '2026-12-02T10:00:01Z'; Log = $receiptLine } -Compress)
    $unwrapped = @(ConvertFrom-VLiteS8WitnessLog $wrapped 'replica-a' $identity)
    Assert ($unwrapped.Count -eq 1 -and $unwrapped[0].writerIdPrefix -ceq '1a2b3c4d') 'JSON-format console line not unwrapped'
    # Log Analytics rows: ConvertFrom-VLiteS8WitnessConsoleRows (s8-log-channel.ps1, coordinator ruling 1 of
    # 2026-12-04) reads the resource-specific ContainerAppConsoleLogs table, and its suite covers it.
    foreach ($case in @(
        @({ param($e) $e.writer_id = ('1a2b3c4d' * 4) }, 'never writer_id'),
        @({ param($e) $e.account_key = 'x' }, 'key or secret field: account_key'),
        @({ param($e) $e.target = @{ account = 'vhas8x'; sas_token = 'x' } }, 'key or secret field: target\.sas_token'),
        @({ param($e) $e.target = @{ account = 'vhas8x' } }, 'unknown witness field: target'),
        @({ param($e) $e.writer_id_prefix = '1a2b3c4d5' }, 'writer_id_prefix'),
        @({ param($e) $e.writer_id_prefix = '1A2B3C4D' }, 'writer_id_prefix'),
        @({ param($e) $e.claim_epoch = 3 }, 'claim_epoch'),
        @({ param($e) $e.claim_revision = 'e' * 31 }, 'claim_revision'),
        @({ param($e) $e.lineage = 'fedcba9876543210' }, 'lineage'),
        @({ param($e) $e.scope_id = 'scope-2' }, 'scope_id'),
        @({ param($e) $e.installation_id = 'a1b2c3d4e5f60719' }, 'installation_id'),
        @({ param($e) $e.nonce = '0' * 32 }, 'nonce'),
        @({ param($e) $e.nonce = 'abc' }, 'nonce'),
        @({ param($e) $e.revision = 'f' * 31 }, 'revision'),
        @({ param($e) $e.etag = '' }, 'etag'),
        @({ param($e) $e.etag = "a`nb" }, 'etag'),
        @({ param($e) $e.epoch = 0 }, 'witness epoch'),
        @({ param($e) $e.epoch = '2' }, 'witness epoch'),
        @({ param($e) $e.base = 'x' }, 'base must be an object'),
        @({ param($e) $e.base.epoch = 2 }, 'base'),
        @({ param($e) $e.base.epoch = 0 }, 'base'),
        @({ param($e) $e.base.set_id = 'set-1' }, 'base'),
        @({ param($e) $e.base.sequence = -1 }, 'base'),
        @({ param($e) $e.base.manifest_sha256 = 'x' }, 'base'),
        @({ param($e) $e.base.extra = 1 }, 'base'),
        @({ param($e) $e.claimed_unix_ms = 0 }, 'claimed_unix_ms'),
        @({ param($e) $e.Remove('nonce') }, 'missing nonce'),
        @({ param($e) $e.extra = 'x' }, 'unknown witness field')
    )) {
        $event = ConvertFrom-VLiteS8Json $receiptLine
        & $case[0] $event | Out-Null
        $line = ConvertTo-Json -InputObject $event -Depth 10 -Compress
        Refuses { ConvertFrom-VLiteS8WitnessLog @($line) 'replica-a' $identity } $case[1]
    }
    foreach ($case in @(
        @({ param($e) $e.stage = 'started' }, 'stage'),
        @({ param($e) $e.stage = 'quarantined' }, 'stage'),
        @({ param($e) $e.reason = 'Base mismatch!' }, 'reason'),
        @({ param($e) $e.reason = 'a' * 65 }, 'reason'),
        @({ param($e) $e.quarantined_unix_ms = 0 }, 'quarantined_unix_ms'),
        @({ param($e) $e.writer_id_prefix = '1a2b3c4d' }, 'unknown witness field')
    )) {
        $event = ConvertFrom-VLiteS8Json $quarantineLine
        & $case[0] $event | Out-Null
        Refuses { ConvertFrom-VLiteS8WitnessLog @((ConvertTo-Json -InputObject $event -Depth 10 -Compress)) 'replica-a' $identity } $case[1]
    }
    foreach ($stage in 'intent', 'claimed') {
        $event = ConvertFrom-VLiteS8Json $quarantineLine
        $event.stage = $stage
        Assert (@(ConvertFrom-VLiteS8WitnessLog @((ConvertTo-Json -InputObject $event -Depth 10 -Compress)) 'replica-a' $identity)[0].stage -ceq $stage) "Quarantine at stage $stage refused"
    }
    Refuses { ConvertFrom-VLiteS8WitnessLog @('{"event":"writer_image_receipt","installation_id":') 'replica-a' $identity } 'malformed'
    Refuses { ConvertFrom-VLiteS8WitnessLog @('2026-12-02T10:00:01Z "event":"writer_image_receipt"') 'replica-a' $identity } 'malformed'
    $duplicateLine = $receiptLine.Replace('"epoch":2,', '"epoch":2,"epoch":2,')
    Assert ($duplicateLine -cne $receiptLine) 'Duplicate-key witness fixture did not apply'
    Refuses { ConvertFrom-VLiteS8WitnessLog @($duplicateLine) 'replica-a' $identity } 'duplicate'
    Refuses { ConvertFrom-VLiteS8WitnessLog @($receiptLine) '' $identity } 'replica'
    Refuses { ConvertFrom-VLiteS8WitnessLog @($receiptLine) 'replica-a' @{ installationId = ''; scopeId = 'scope-1'; lineage = '0123456789abcdef' } } 'run identity'
    $badEvent = ConvertFrom-VLiteS8Json $receiptLine; $badEvent.installation_id = 'bad/id'
    $badIdentity = Copy-Doc $identity; $badIdentity.installationId = 'bad/id'
    Refuses { ConvertFrom-VLiteS8WitnessLog @((ConvertTo-Json -InputObject $badEvent -Depth 10 -Compress)) 'replica-a' $badIdentity } 'run identity'
    $oldEvent = ConvertFrom-VLiteS8Json $receiptLine; $oldEvent.installation_id = 'installation-1'
    $oldIdentity = Copy-Doc $identity; $oldIdentity.installationId = 'installation-1'
    Refuses { ConvertFrom-VLiteS8WitnessLog @((ConvertTo-Json -InputObject $oldEvent -Depth 10 -Compress)) 'replica-a' $oldIdentity } 'run identity'
    Refuses { ConvertFrom-VLiteS8WitnessLog @(, @($receiptLine)) 'replica-a' $identity } 'strings'
    $unknown = @(ConvertFrom-VLiteS8WitnessLog @('{"event":"writer_image_restore_started","nonce":"x"}') 'replica-a' $identity)
    Assert ($unknown.Count -eq 1 -and $unknown[0].event -ceq 'writer_image_restore_started' -and $unknown[0].interpreted -eq $false) 'Unknown writer_image event dropped silently or interpreted'
    Refuses { ConvertFrom-VLiteS8WitnessLog @('{"event":"writer_image_restore_started","shared_key":"x"}') 'replica-a' $identity } 'key or secret field: shared_key'
    Assert (@(ConvertFrom-VLiteS8WitnessLog @('{"event":"writer_authority_claimed","epoch":2}') 'replica-a' $identity).Count -eq 0) 'Non-witness event treated as a witness'
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-disposable-writer-evidence: $script:Checks checks passed"
} finally {
    if (Test-Path -LiteralPath (Join-Path $scratch 'linked')) { [IO.Directory]::Delete((Join-Path $scratch 'linked')) }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
