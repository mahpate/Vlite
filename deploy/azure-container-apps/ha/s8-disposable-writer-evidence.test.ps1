$ErrorActionPreference = 'Stop'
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
    $raw = Join-Path $scratch 'raw.txt'
    [IO.File]::WriteAllText($raw, 'safe synthetic observation')
    $hash = (Get-FileHash $raw -Algorithm SHA256).Hash.ToLowerInvariant()
    $entry = @{ relativePath = 'raw.txt'; byteLength = (Get-Item $raw).Length; sha256 = $hash }
    $rawManifest = Join-Path $scratch 'raw-manifest.sha256'
    Write-Json $rawManifest @($entry)
    $rawHash = (Get-FileHash $rawManifest -Algorithm SHA256).Hash.ToLowerInvariant()
    $binding = @{ sourceSha = ('a' * 40); harnessSha = ('b' * 40); profileSha256 = ('c' * 64)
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
        { param($e) $e.observation.s8Binding.rawManifestSha256 = '0' * 64 }
    )) {
        $copy = Copy-Doc $envelope
        & $mutation $copy
        $closure = Close-Evidence $copy
        Refuses { Test-VLiteS8Evidence $scratch $manifestPath $closure $envelopePath $expected $now } 'binding|collector|gate|deployment|image|time|age|future|raw'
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
    Write-Output "s8-disposable-writer-evidence: $script:Checks checks passed"
} finally {
    if (Test-Path -LiteralPath (Join-Path $scratch 'linked')) { [IO.Directory]::Delete((Join-Path $scratch 'linked')) }
    Remove-Item -LiteralPath $scratch -Recurse -Force
}
