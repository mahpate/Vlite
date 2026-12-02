#Requires -Version 5.1
# Offline companion only: validates integrity/bindings, never grants qualification.
# Both *.sha256 manifests are JSON arrays of {relativePath, byteLength, sha256},
# sorted using StringComparer.Ordinal. The final digest is supplied out of band.

function ConvertFrom-VLiteS8Json([string]$Json) {
    # ConvertFrom-Json otherwise silently accepts repeated keys on some editions.
    # Decode keys before comparing so escaped and case-alias spellings also refuse.
    $tokens = [regex]::Matches($Json, '"(?:[^"\\]|\\.)*"|[{}\[\]:,]|[^\s{}\[\]:,]+')
    $objects = [Collections.Generic.Stack[object]]::new()
    for ($i = 0; $i -lt $tokens.Count; $i++) {
        $token = $tokens[$i].Value
        if ($token -ceq '{') {
            $objects.Push([Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase))
        } elseif ($token -ceq '[') { $objects.Push('array') }
        elseif ($token -ceq '}' -or $token -ceq ']') {
            if ($objects.Count -eq 0) { throw 'malformed JSON nesting' }
            $null = $objects.Pop()
        } elseif ($token.StartsWith('"') -and $i + 1 -lt $tokens.Count -and $tokens[$i + 1].Value -ceq ':') {
            if ($objects.Count -eq 0 -or $objects.Peek() -isnot [Collections.Generic.HashSet[string]]) {
                throw 'malformed JSON object key'
            }
            $key = ConvertFrom-Json -InputObject "[$token]" -ErrorAction Stop
            if (-not $objects.Peek().Add([string]$key)) { throw "duplicate/case-alias JSON key: $key" }
        }
    }
    function Convert-S8Value($Value) {
        if ($null -eq $Value) { return $null }
        if ($Value -is [Management.Automation.PSCustomObject]) {
            $map = @{}
            foreach ($property in $Value.PSObject.Properties) { $map[$property.Name] = Convert-S8Value $property.Value }
            return $map
        }
        if ($Value -is [array]) {
            $items = @(foreach ($item in $Value) { Convert-S8Value $item })
            return ,$items
        }
        return $Value
    }
    $options = @{ InputObject = $Json; ErrorAction = 'Stop' }
    if ((Get-Command ConvertFrom-Json).Parameters.ContainsKey('DateKind')) { $options.DateKind = 'String' }
    $parsed = ConvertFrom-Json @options
    $result = Convert-S8Value $parsed
    if ($result -is [array]) { foreach ($item in $result) { $item } } else { $result }
}

function Get-VLiteS8Sha256([byte[]]$Bytes) {
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($algorithm.ComputeHash($Bytes))).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function Read-VLiteS8Json([string]$Path) {
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    $text = $utf8.GetString([IO.File]::ReadAllBytes($Path))
    if ($text.Length -and $text[0] -eq [char]0xfeff) { $text = $text.Substring(1) }
    ConvertFrom-VLiteS8Json $text
}

function Assert-VLiteS8NoLink([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    $cursor = $full
    while ($cursor) {
        $item = Get-Item -LiteralPath $cursor -Force -ErrorAction Stop
        if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw "link/reparse path refused: $cursor" }
        $parent = [IO.Directory]::GetParent($cursor)
        if ($null -eq $parent) { break }
        $cursor = $parent.FullName
    }
    return $full
}

function Resolve-VLiteS8EvidencePath([string]$Root, [string]$RelativePath) {
    if ([string]::IsNullOrWhiteSpace($RelativePath) -or [IO.Path]::IsPathRooted($RelativePath) -or
        $RelativePath -match '[:\\\x00-\x1f]' -or $RelativePath -match '(^|/)\.\.?(/|$)' -or
        $RelativePath -match '(^/|//|/$)') {
        throw "unsafe evidence path: $RelativePath"
    }
    $rootPath = (Assert-VLiteS8NoLink $Root).TrimEnd('\', '/')
    $path = [IO.Path]::GetFullPath((Join-Path $rootPath $RelativePath.Replace('/', [IO.Path]::DirectorySeparatorChar)))
    if (-not $path.StartsWith($rootPath + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
        throw "path escapes evidence root: $RelativePath"
    }
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) { throw "missing evidence file: $RelativePath" }
    return (Assert-VLiteS8NoLink $path)
}

function Assert-VLiteS8Hash([string]$Hash, [string]$Label) {
    if ($Hash -cnotmatch '\A[0-9a-f]{64}\z') { throw "$Label must be lowercase SHA-256" }
}

function Test-VLiteS8ImageReference($Value) {
    if ($Value -isnot [string]) { return $false }
    $component = '[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*'
    $registry = '[a-z0-9]+(?:[.-][a-z0-9]+)*(?::[0-9]{1,5})?'
    if ($Value -cnotmatch ("\A(?:$registry/)?$component(?:/$component)*@sha256:[0-9a-f]{64}\z")) { return $false }
    $first = $Value.Split('/')[0]
    if ($first -match ':([0-9]+)$' -and ([int]$Matches[1] -lt 1 -or [int]$Matches[1] -gt 65535)) { return $false }
    return $true
}

function Read-VLiteS8HashManifest([string]$Root, [string]$Path) {
    $null = Assert-VLiteS8NoLink $Path
    $text = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($Path)).TrimStart([char]0xfeff)
    if ($text.TrimStart() -notmatch '^\[') { throw 'hash manifest must be a JSON array' }
    $entries = @(ConvertFrom-VLiteS8Json $text)
    if ($entries.Count -eq 0) { throw 'empty hash manifest' }
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    $previous = $null
    foreach ($entry in $entries) {
        if ($entry -isnot [Collections.IDictionary] -or $entry.relativePath -isnot [string] -or
            -not $seen.Add($entry.relativePath)) { throw 'duplicate/case-alias or malformed manifest path' }
        if ($null -ne $previous -and [StringComparer]::Ordinal.Compare($previous, $entry.relativePath) -ge 0) {
            throw 'hash manifest paths not in ordinal order'
        }
        $previous = $entry.relativePath
        Assert-VLiteS8Hash $entry.sha256 'manifest hash'
        $path = Resolve-VLiteS8EvidencePath $Root $entry.relativePath
        if ($entry.byteLength -isnot [long] -and $entry.byteLength -isnot [int]) { throw 'manifest byteLength must be an integer' }
        if ($entry.byteLength -lt 0 -or (Get-Item -LiteralPath $path).Length -ne $entry.byteLength) {
            throw "evidence length mismatch: $($entry.relativePath)"
        }
        if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($path))) -cne $entry.sha256) {
            throw "evidence hash mismatch: $($entry.relativePath)"
        }
    }
    return ,$entries
}

function Test-VLiteS8Evidence {
    param([string]$Root, [string]$ManifestPath, [string]$ManifestSha256, [string]$EnvelopePath,
        [Collections.IDictionary]$Expected, [DateTimeOffset]$Now = [DateTimeOffset]::UtcNow)
    Assert-VLiteS8Hash $ManifestSha256 'closure manifest hash'
    $rootPath = (Assert-VLiteS8NoLink $Root).TrimEnd('\', '/')
    $manifestFull = Resolve-VLiteS8EvidencePath $rootPath 'manifest.sha256'
    if ([IO.Path]::GetFullPath($ManifestPath) -cne $manifestFull) { throw 'final manifest must be root manifest.sha256' }
    if ((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($manifestFull))) -cne $ManifestSha256) {
        throw 'closure manifest digest mismatch'
    }
    $final = Read-VLiteS8HashManifest $rootPath $manifestFull
    $index = @{}
    foreach ($entry in $final) {
        if ($entry.relativePath -ceq 'manifest.sha256') { throw 'final manifest cannot contain itself' }
        $index[$entry.relativePath] = $entry
    }
    # Enumerate without following directory links, including hidden files.
    $directories = [Collections.Generic.Stack[string]]::new()
    $directories.Push($rootPath)
    while ($directories.Count) {
        foreach ($item in Get-ChildItem -LiteralPath $directories.Pop() -Force -ErrorAction Stop) {
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) { throw 'link/reparse in evidence tree' }
            if ($item.PSIsContainer) { $directories.Push($item.FullName); continue }
            $relative = $item.FullName.Substring($rootPath.Length + 1).Replace('\', '/')
            if ($relative -cne 'manifest.sha256' -and -not $index.ContainsKey($relative)) {
                throw "file missing from final manifest: $relative"
            }
        }
    }
    $rawPath = Resolve-VLiteS8EvidencePath $rootPath 'raw-manifest.sha256'
    if (-not $index.ContainsKey('raw-manifest.sha256')) { throw 'raw manifest not closed by final manifest' }
    $raw = Read-VLiteS8HashManifest $rootPath $rawPath
    $rawIndex = @{}
    $gates = @('runtime_capability', 'route_inventory', 'effective_grants', 'quota_storage',
        'writer_only_routing', 'recovery_authority', 'secret_materialization')
    foreach ($entry in $raw) {
        if ($entry.relativePath -match '(^|/)(manifest\.sha256|raw-manifest\.sha256|summary\.json)$' -or
            $entry.relativePath -match '(^|/)envelopes/' -or
            [IO.Path]::GetFileNameWithoutExtension($entry.relativePath) -cin $gates) {
            throw 'raw manifest contains a closure/envelope (hash cycle)'
        }
        if (-not $index.ContainsKey($entry.relativePath) -or
            $index[$entry.relativePath].sha256 -cne $entry.sha256 -or
            $index[$entry.relativePath].byteLength -ne $entry.byteLength) { throw 'raw/final manifest mismatch' }
        $rawIndex[$entry.relativePath] = $entry
    }
    foreach ($entry in $final) {
        $leaf = [IO.Path]::GetFileName($entry.relativePath)
        if ($entry.relativePath -ceq 'raw-manifest.sha256' -or $leaf -ceq 'summary.json' -or
            ($leaf -cmatch '\.json\z' -and [IO.Path]::GetFileNameWithoutExtension($leaf) -cin $gates)) { continue }
        if (-not $rawIndex.ContainsKey($entry.relativePath)) { throw "raw file outside raw manifest closure: $($entry.relativePath)" }
    }
    $envelopeFull = Assert-VLiteS8NoLink $EnvelopePath
    $envelopeEntry = @($final | Where-Object {
        (Resolve-VLiteS8EvidencePath $rootPath $_.relativePath) -ceq $envelopeFull
    })
    if ($envelopeEntry.Count -ne 1) { throw 'envelope missing from manifest' }
    $envelope = Read-VLiteS8Json $envelopeFull
    if ($envelope -isnot [Collections.IDictionary] -or $envelope.schema -cne 'vlite.ha-qualification-evidence/1') {
        throw 'unknown evidence schema'
    }
    foreach ($field in 'gate', 'deploymentId', 'imageDigest') {
        if ($Expected[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($Expected[$field]) -or
            $envelope[$field] -cne $Expected[$field]) { throw "evidence $field binding mismatch" }
    }
    if ($envelope.gate -cnotin $gates -or
        [IO.Path]::GetFileName($envelopeFull) -cne "$($envelope.gate).json") { throw 'unrecognized gate/filename' }
    if (-not (Test-VLiteS8ImageReference $envelope.imageDigest)) { throw 'malformed image binding' }
    if ($Expected.collector -isnot [Collections.IDictionary] -or $envelope.collector -isnot [Collections.IDictionary]) {
        throw 'collector binding missing'
    }
    foreach ($field in 'name', 'version', 'sha256') {
        if ($Expected.collector[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($Expected.collector[$field]) -or
            $envelope.collector[$field] -cne $Expected.collector[$field]) { throw "collector $field mismatch" }
    }
    Assert-VLiteS8Hash $envelope.collector.sha256 'collector hash'
    $collected = [DateTimeOffset]::MinValue
    if ($envelope.collectedAt -isnot [string] -or
        $envelope.collectedAt -cnotmatch 'T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})\z' -or
        -not [DateTimeOffset]::TryParse($envelope.collectedAt, [Globalization.CultureInfo]::InvariantCulture,
            [Globalization.DateTimeStyles]::None, [ref]$collected)) { throw 'offset-bearing collection time required' }
    if (($Now - $collected).TotalSeconds -gt 3600) { throw 'evidence age exceeds one hour' }
    if (($collected - $Now).TotalSeconds -gt 300) { throw 'evidence time exceeds future skew' }
    $binding = $envelope.observation.s8Binding
    if ($Expected.s8Binding -isnot [Collections.IDictionary] -or $binding -isnot [Collections.IDictionary]) {
        throw 's8 binding object required'
    }
    if (($binding.E -isnot [int] -and $binding.E -isnot [long]) -or $binding.E -lt 0 -or
        ($Expected.s8Binding.E -isnot [int] -and $Expected.s8Binding.E -isnot [long])) { throw 's8 binding E must be an integer epoch' }
    foreach ($field in 'sourceSha', 'harnessSha', 'profileSha256', 'planSha256', 'runId', 'tenantId',
        'incarnationId', 'rawManifestSha256', 'replicaId', 'attemptId', 'E', 'head') {
        if ($null -eq $Expected.s8Binding[$field] -or [string]::IsNullOrWhiteSpace([string]$Expected.s8Binding[$field]) -or
            $null -eq $binding[$field] -or [string]$binding[$field] -cne [string]$Expected.s8Binding[$field]) {
            throw "s8 binding mismatch: $field"
        }
    }
    foreach ($field in 'sourceSha', 'harnessSha') {
        if ($binding[$field] -cnotmatch '\A[0-9a-f]{40}\z') { throw "malformed binding $field" }
    }
    foreach ($field in 'profileSha256', 'planSha256', 'rawManifestSha256') { Assert-VLiteS8Hash $binding[$field] "binding $field" }
    if ($binding.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'malformed binding runId' }
    if ($binding.rawManifestSha256 -cne (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($rawPath)))) {
        throw 'raw manifest binding mismatch'
    }
    if ($envelope.observation.rawEvidence -isnot [array] -or $envelope.observation.rawEvidence.Count -eq 0) {
        throw 'raw evidence references required'
    }
    $seenRaw = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $envelope.observation.rawEvidence) {
        if ($entry -isnot [Collections.IDictionary] -or -not $entry.relativePath -or
            -not $seenRaw.Add($entry.relativePath) -or -not $rawIndex.ContainsKey($entry.relativePath) -or
            $rawIndex[$entry.relativePath].sha256 -cne $entry.sha256 -or
            $rawIndex[$entry.relativePath].byteLength -ne $entry.byteLength) { throw 'raw evidence reference mismatch' }
    }
    return @{ sha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($envelopeFull)))
        manifestSha256 = $ManifestSha256; qualification = 'INCOMPLETE'; integrity = 'Verified' }
}

function Test-VLiteS8Budget([object[]]$Samples) {
    if ($null -eq $Samples -or $Samples.Count -eq 0) { throw 'budget samples required' }
    $inFlight = $false
    $limits = $null
    foreach ($sample in $Samples) {
        if ($sample -isnot [Collections.IDictionary] -or -not $sample.Contains('Rc') -or -not $sample.Contains('Rb')) {
            throw 'in-flight reservation accounting required'
        }
        foreach ($field in 'Uc', 'Rc', 'Bc', 'Ub', 'Rb', 'Bb') {
            $value = $sample[$field]
            if (($value -isnot [int] -and $value -isnot [long] -and $value -isnot [decimal]) -or
                $value -lt 0 -or [decimal]::Truncate([decimal]$value) -ne [decimal]$value) {
                throw "budget $field must be a nonnegative integer"
            }
        }
        if ($sample.Bc -le 0 -or $sample.Bb -le 0) { throw 'explicit positive budget limits required' }
        if ($null -eq $limits) { $limits = @($sample.Bc, $sample.Bb) }
        if ($sample.Bc -ne $limits[0] -or $sample.Bb -ne $limits[1]) { throw 'budget limit changed during trial' }
        if ([decimal]$sample.Uc + [decimal]$sample.Rc -gt [decimal]$sample.Bc -or
            [decimal]$sample.Ub + [decimal]$sample.Rb -gt [decimal]$sample.Bb) { throw 'budget hard-cap overshoot' }
        if ($sample.Rc -gt 0 -and $sample.Rb -gt 0) { $inFlight = $true }
    }
    if (-not $inFlight) { throw 'no in-flight accounting exercised in sample series' }
    return $true
}
