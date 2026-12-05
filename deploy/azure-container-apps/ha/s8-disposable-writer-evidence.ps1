#Requires -Version 5.1
# Offline companion only: validates integrity/bindings, never grants qualification.
# Both *.sha256 manifests are JSON arrays of {relativePath, byteLength, sha256},
# sorted using StringComparer.Ordinal. The final digest is supplied out of band.
# It also reads the decision-20 live sources: `vlite-server authority show` output for the
# writer profile marker (h), S2's writer_image_* log events as attempt witnesses (c), and
# budget samples with write outcomes, where a zero budget is valid (G1, g).

function ConvertFrom-VLiteS8Json([string]$Json) {
    # ConvertFrom-Json otherwise silently accepts repeated keys on some editions.
    # Decode keys before comparing so escaped and case-alias spellings also refuse.
    $tokens = [regex]::Matches($Json, '"(?:[^"\\]|\\.)*"|[{}\[\]:,]|[^\s{}\[\]:,]+')
    $objects = [Collections.Generic.Stack[object]]::new()
    for ($i = 0; $i -lt $tokens.Count; $i++) {
        $token = $tokens[$i].Value
        if ([string]::Equals($token, '{', [StringComparison]::Ordinal)) {
            $objects.Push([Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase))
        } elseif ([string]::Equals($token, '[', [StringComparison]::Ordinal)) { $objects.Push('array') }
        elseif ([string]::Equals($token, '}', [StringComparison]::Ordinal) -or [string]::Equals($token, ']', [StringComparison]::Ordinal)) {
            if ($objects.Count -eq 0) { throw 'malformed JSON nesting' }
            $null = $objects.Pop()
        } elseif ($token.StartsWith('"', [StringComparison]::Ordinal) -and $i + 1 -lt $tokens.Count -and [string]::Equals($tokens[$i + 1].Value, ':', [StringComparison]::Ordinal)) {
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
            # An explicit comparer: Windows PowerShell 5.1's @{} compares keys by culture, so a key with a leading
            # U+FEFF read as the key without it there; pwsh 7's literal is already OrdinalIgnoreCase.
            $map = [Collections.Hashtable]::new([StringComparer]::OrdinalIgnoreCase)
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
    if ($text.Length -and [string]::Equals($text[0], [char]0xfeff, [StringComparison]::Ordinal)) { $text = $text.Substring(1) }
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
        $RelativePath -cmatch '[:\\\x00-\x1f]' -or $RelativePath -cmatch '(^|/)\.\.?(/|$)' -or
        $RelativePath -cmatch '(^/|//|/$)') {
        throw "unsafe evidence path: $RelativePath"
    }
    $rootPath = (Assert-VLiteS8NoLink $Root).TrimEnd('\', '/')
    $path = [IO.Path]::GetFullPath((Join-Path $rootPath $RelativePath.Replace('/', [IO.Path]::DirectorySeparatorChar)))
    if (-not $path.ToLowerInvariant().StartsWith($rootPath.ToLowerInvariant() + [IO.Path]::DirectorySeparatorChar, [StringComparison]::Ordinal)) {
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
    if ($first -cmatch ':([0-9]+)$' -and ([int]$Matches[1] -lt 1 -or [int]$Matches[1] -gt 65535)) { return $false }
    return $true
}

function Read-VLiteS8HashManifest([string]$Root, [string]$Path) {
    $null = Assert-VLiteS8NoLink $Path
    $text = [Text.UTF8Encoding]::new($false, $true).GetString([IO.File]::ReadAllBytes($Path)).TrimStart([char]0xfeff)
    if ($text.TrimStart() -cnotmatch '^\[') { throw 'hash manifest must be a JSON array' }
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
        if ((-not [string]::Equals((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($path))), $entry.sha256, [StringComparison]::Ordinal))) {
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
    if ((-not [string]::Equals([IO.Path]::GetFullPath($ManifestPath), $manifestFull, [StringComparison]::Ordinal))) { throw 'final manifest must be root manifest.sha256' }
    if ((-not [string]::Equals((Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($manifestFull))), $ManifestSha256, [StringComparison]::Ordinal))) {
        throw 'closure manifest digest mismatch'
    }
    $final = Read-VLiteS8HashManifest $rootPath $manifestFull
    $index = @{}
    foreach ($entry in $final) {
        if ([string]::Equals($entry.relativePath, 'manifest.sha256', [StringComparison]::Ordinal)) { throw 'final manifest cannot contain itself' }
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
            if ((-not [string]::Equals($relative, 'manifest.sha256', [StringComparison]::Ordinal)) -and -not $index.ContainsKey($relative)) {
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
        if ($entry.relativePath.ToLowerInvariant() -cmatch '(^|/)(manifest\.sha256|raw-manifest\.sha256|summary\.json)$' -or
            $entry.relativePath.ToLowerInvariant() -cmatch '(^|/)envelopes/' -or
            ([Array]::IndexOf([string[]]$gates, [string][IO.Path]::GetFileNameWithoutExtension($entry.relativePath).ToLowerInvariant()) -ge 0)) {
            throw 'raw manifest contains a closure/envelope (hash cycle)'
        }
        if (-not $index.ContainsKey($entry.relativePath) -or
            (-not [string]::Equals($index[$entry.relativePath].sha256, $entry.sha256, [StringComparison]::Ordinal)) -or
            $index[$entry.relativePath].byteLength -ne ([decimal]$entry.byteLength)) { throw 'raw/final manifest mismatch' }
        $rawIndex[$entry.relativePath] = $entry
    }
    foreach ($entry in $final) {
        $leaf = [IO.Path]::GetFileName($entry.relativePath)
        if ([string]::Equals($entry.relativePath, 'raw-manifest.sha256', [StringComparison]::Ordinal) -or [string]::Equals($leaf, 'summary.json', [StringComparison]::Ordinal) -or
            ($leaf -cmatch '\.json\z' -and ([Array]::IndexOf([string[]]$gates, [string][IO.Path]::GetFileNameWithoutExtension($leaf)) -ge 0))) { continue }
        if (-not $rawIndex.ContainsKey($entry.relativePath)) { throw "raw file outside raw manifest closure: $($entry.relativePath)" }
    }
    $envelopeFull = Assert-VLiteS8NoLink $EnvelopePath
    $envelopeEntry = @($final | Where-Object {
        [string]::Equals((Resolve-VLiteS8EvidencePath $rootPath $_.relativePath), $envelopeFull, [StringComparison]::Ordinal)
    })
    if ($envelopeEntry.Count -ne 1) { throw 'envelope missing from manifest' }
    $envelope = Read-VLiteS8Json $envelopeFull
    if ($envelope -isnot [Collections.IDictionary] -or (-not [string]::Equals($envelope.schema, 'vlite.ha-qualification-evidence/1', [StringComparison]::Ordinal))) {
        throw 'unknown evidence schema'
    }
    foreach ($field in 'gate', 'deploymentId', 'imageDigest') {
        if ($Expected[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($Expected[$field]) -or
            (-not [string]::Equals($envelope[$field], $Expected[$field], [StringComparison]::Ordinal))) { throw "evidence $field binding mismatch" }
    }
    if (([Array]::IndexOf([string[]]$gates, [string]$envelope.gate) -lt 0) -or
        (-not [string]::Equals([IO.Path]::GetFileName($envelopeFull), "$($envelope.gate).json", [StringComparison]::Ordinal))) { throw 'unrecognized gate/filename' }
    if (-not (Test-VLiteS8ImageReference $envelope.imageDigest)) { throw 'malformed image binding' }
    if ($Expected.collector -isnot [Collections.IDictionary] -or $envelope.collector -isnot [Collections.IDictionary]) {
        throw 'collector binding missing'
    }
    foreach ($field in 'name', 'version', 'sha256') {
        if ($Expected.collector[$field] -isnot [string] -or [string]::IsNullOrWhiteSpace($Expected.collector[$field]) -or
            (-not [string]::Equals($envelope.collector[$field], $Expected.collector[$field], [StringComparison]::Ordinal))) { throw "collector $field mismatch" }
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
    # Decision 20(h): the profile is the authority marker read from `authority show`, so the
    # binding names it; a digest of a profile file is no longer an input.
    $bindingFields = @('sourceSha', 'harnessSha', 'writerProfile', 'planSha256', 'runId', 'tenantId',
        'incarnationId', 'rawManifestSha256', 'replicaId', 'attemptId', 'E', 'head')
    foreach ($key in @($binding.Keys)) {
        if (([Array]::IndexOf([string[]]$bindingFields, [string][string]$key) -lt 0)) { throw "unknown s8 binding field: $key" }
    }
    foreach ($field in $bindingFields) {
        if ($null -eq $Expected.s8Binding[$field] -or [string]::IsNullOrWhiteSpace([string]$Expected.s8Binding[$field]) -or
            $null -eq $binding[$field] -or (-not [string]::Equals([string]$binding[$field], [string]$Expected.s8Binding[$field], [StringComparison]::Ordinal))) {
            throw "s8 binding mismatch: $field"
        }
    }
    if ((-not [string]::Equals($binding.writerProfile, 'disposable-v1', [StringComparison]::Ordinal))) { throw 's8 binding writerProfile must be disposable-v1 (decision 20h)' }
    foreach ($field in 'sourceSha', 'harnessSha') {
        if ($binding[$field] -cnotmatch '\A[0-9a-f]{40}\z') { throw "malformed binding $field" }
    }
    foreach ($field in 'planSha256', 'rawManifestSha256') { Assert-VLiteS8Hash $binding[$field] "binding $field" }
    if ($binding.runId -cnotmatch '\A[0-9a-f]{12}\z') { throw 'malformed binding runId' }
    if ((-not [string]::Equals($binding.rawManifestSha256, (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($rawPath))), [StringComparison]::Ordinal))) {
        throw 'raw manifest binding mismatch'
    }
    if ($envelope.observation.rawEvidence -isnot [array] -or $envelope.observation.rawEvidence.Count -eq 0) {
        throw 'raw evidence references required'
    }
    $seenRaw = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
    foreach ($entry in $envelope.observation.rawEvidence) {
        if ($entry -isnot [Collections.IDictionary] -or -not $entry.relativePath -or
            -not $seenRaw.Add($entry.relativePath) -or -not $rawIndex.ContainsKey($entry.relativePath) -or
            (-not [string]::Equals($rawIndex[$entry.relativePath].sha256, $entry.sha256, [StringComparison]::Ordinal)) -or
            ($entry.byteLength -isnot [long] -and $entry.byteLength -isnot [int]) -or
            $rawIndex[$entry.relativePath].byteLength -ne ([decimal]$entry.byteLength)) { throw 'raw evidence reference mismatch' }
    }
    return @{ sha256 = (Get-VLiteS8Sha256 ([IO.File]::ReadAllBytes($envelopeFull)))
        manifestSha256 = $ManifestSha256; qualification = 'INCOMPLETE'; integrity = 'Verified' }
}

# Decision 20(c): the live witness path is S2's structured log events, writer_image_receipt
# (info) and writer_image_quarantined (warn). S2 has not frozen its AttemptView projection,
# so these lists are the collector's proposal: witness.rs AttemptRecord without its storage
# target, then each event's own fields, with only the 8-character writer_id prefix. Any
# other field is refused, so a change in S2 fails closed until the lists are updated.
$script:VLiteS8WitnessAttemptFields = @('installation_id', 'scope_id', 'lineage', 'epoch', 'nonce', 'revision', 'etag', 'base')
$script:VLiteS8WitnessEventFields = @{
    writer_image_receipt = @('writer_id_prefix', 'claim_epoch', 'claim_revision', 'claimed_unix_ms')
    writer_image_quarantined = @('reason', 'stage', 'quarantined_unix_ms')
}
# Decision 20(h): `vlite-server authority show` output, writer_authority.rs summary plus the
# CR-S5-S2b writer_profile marker and the observed ETag (DD-009 S7 bootstrap).
$script:VLiteS8AuthorityShowFields = @('schema', 'installation_id', 'scope_id', 'lineage', 'epoch', 'revision',
    'etag', 'phase', 'writer_present', 'base', 'head', 'writer_profile')
$script:VLiteS8HeadFields = @('epoch', 'set_id', 'manifest_sha256', 'index_sha256', 'sequence', 'chain_sha256')
$script:VLiteS8BudgetRefusal = 'writer_unarchived_budget_exceeded'

function Test-VLiteS8Budget([object[]]$Samples, [object[]]$Writes) {
    # Writes are the trial's write outcomes: @{ outcome = 'admitted' } or
    # @{ outcome = 'refused'; code = '<error code>' }.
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
        if ($null -eq $limits) { $limits = @($sample.Bc, $sample.Bb) }
        if ($sample.Bc -ne ([decimal]$limits[0]) -or $sample.Bb -ne ([decimal]$limits[1])) { throw 'budget limit changed during trial' }
        if ([decimal]$sample.Uc + [decimal]$sample.Rc -gt [decimal]$sample.Bc -or
            [decimal]$sample.Ub + [decimal]$sample.Rb -gt [decimal]$sample.Bb) { throw 'budget hard-cap overshoot' }
        if ($sample.Rc -gt 0 -and $sample.Rb -gt 0) { $inFlight = $true }
    }
    $outcomes = @(if ($null -ne $Writes) { $Writes })
    foreach ($write in $outcomes) {
        if ($write -isnot [Collections.IDictionary] -or ([Array]::IndexOf([string[]]@('admitted', 'refused'), [string]$write.outcome) -lt 0) -or
            ([string]::Equals($write.outcome, 'refused', [StringComparison]::Ordinal) -and ($write.code -isnot [string] -or $write.code -cnotmatch '\A[a-z][a-z0-9_]{0,63}\z'))) {
            throw 'each write outcome must be admitted, or refused with an error code'
        }
    }
    if ($limits[0] -eq 0 -or $limits[1] -eq 0) {
        # G1, decision 20(g): an explicit zero is valid. Admission refuses a write once U >= B
        # (archive_admission.rs), so a zero budget never holds an unarchived or reserved frame
        # and refuses every write with the budget code.
        foreach ($sample in $Samples) {
            if ($sample.Uc -ne 0 -or $sample.Rc -ne 0 -or $sample.Ub -ne 0 -or $sample.Rb -ne 0) {
                throw 'zero budget overshoot: a zero budget holds no unarchived or reserved frame'
            }
        }
        if ($outcomes.Count -eq 0) { throw 'zero budget trial needs at least one refused write' }
        foreach ($write in $outcomes) {
            if ((-not [string]::Equals($write.outcome, 'refused', [StringComparison]::Ordinal)) -or (-not [string]::Equals($write.code, $script:VLiteS8BudgetRefusal, [StringComparison]::Ordinal))) {
                throw "zero budget write must be refused with $script:VLiteS8BudgetRefusal, got $($write.outcome) $($write.code)"
            }
        }
        return $true
    }
    if (-not $inFlight) { throw 'no in-flight accounting exercised in sample series' }
    return $true
}

function Test-VLiteS8Natural($Value, [long]$Minimum) {
    return (($Value -is [int] -or $Value -is [long]) -and $Value -ge ([decimal]$Minimum))
}

function Test-VLiteS8Hex($Value, [int]$Length) {
    return ($Value -is [string] -and $Value -cmatch "\A[0-9a-f]{$Length}\z")
}

function Test-VLiteS8SetId($Value) {
    # cloud_backup.rs valid_set_id: yyyymmddThhmmssZ-<16 lowercase hex>.
    return ($Value -is [string] -and $Value -cmatch '\A[0-9]{8}T[0-9]{6}Z-[0-9a-f]{16}\z')
}

function Assert-VLiteS8RunIdentity($Identity) {
    # S7a finding 1 (HA batch 45): an installation ID is 16 lowercase hex (backup_policy::valid_installation).
    $id = '\A[A-Za-z0-9._-]{1,128}\z'
    if ($Identity -isnot [Collections.IDictionary] -or
        -not (Test-VLiteS8Hex $Identity.installationId 16) -or
        $Identity.scopeId -isnot [string] -or $Identity.scopeId -cnotmatch $id -or
        -not (Test-VLiteS8Hex $Identity.lineage 16)) {
        throw 'run identity (installationId, scopeId, lineage) required'
    }
}

function Find-VLiteS8SecretField($Value, [string]$Path) {
    if ($Value -is [Collections.IDictionary]) {
        foreach ($key in @($Value.Keys)) {
            if (([string]$key).ToLowerInvariant() -cmatch 'key|secret|token|password|passwd|credential|signature|sas|connection_?string') { return "$Path$key" }
            $found = Find-VLiteS8SecretField $Value[$key] "$Path$key."
            if ($found) { return $found }
        }
    } elseif ($Value -is [array]) {
        foreach ($item in $Value) {
            $found = Find-VLiteS8SecretField $item $Path
            if ($found) { return $found }
        }
    }
    return $null
}

function Test-VLiteS8HeadRef($Head, [string]$Label) {
    # authority.rs HeadRef as `authority show` prints it; index_sha256 may be null.
    if ($Head -isnot [Collections.IDictionary]) { throw "authority $Label must be an object" }
    foreach ($key in @($Head.Keys)) {
        if (([Array]::IndexOf([string[]]$script:VLiteS8HeadFields, [string][string]$key) -lt 0)) { throw "unknown authority $Label field: $key" }
    }
    foreach ($field in $script:VLiteS8HeadFields) {
        if (-not $Head.Contains($field)) { throw "authority $Label missing $field" }
    }
    if (-not (Test-VLiteS8Natural $Head.epoch 1) -or -not (Test-VLiteS8Natural $Head.sequence 0) -or
        -not (Test-VLiteS8SetId $Head.set_id) -or -not (Test-VLiteS8Hex $Head.manifest_sha256 64) -or
        ($null -ne $Head.index_sha256 -and -not (Test-VLiteS8Hex $Head.index_sha256 64)) -or
        -not (Test-VLiteS8Hex $Head.chain_sha256 64)) {
        throw "malformed authority $Label"
    }
}

function Test-VLiteS8AuthorityShow([string]$Text, $Identity) {
    # Decision 20(h): the profile is the authority marker. Without writer_profile (CR-S5-S2b)
    # the image cannot prove its profile, so the reading is refused.
    Assert-VLiteS8RunIdentity $Identity
    if (-not $Text.TrimStart().StartsWith('{', [StringComparison]::Ordinal)) { throw 'authority show must print one JSON object' }
    $parsed = @(ConvertFrom-VLiteS8Json $Text)
    if ($parsed.Count -ne 1 -or $parsed[0] -isnot [Collections.IDictionary]) { throw 'authority show must print one JSON object' }
    $show = $parsed[0]
    foreach ($key in @($show.Keys)) {
        if (([Array]::IndexOf([string[]]$script:VLiteS8AuthorityShowFields, [string][string]$key) -lt 0)) { throw "unknown authority field: $key" }
    }
    if (-not $show.Contains('writer_profile')) { throw 'authority show has no writer_profile: the image predates CR-S5-S2b' }
    foreach ($field in $script:VLiteS8AuthorityShowFields) {
        if (-not $show.Contains($field)) { throw "authority show missing $field" }
    }
    if ((-not [string]::Equals($show.schema, 'vlite.writer-authority/1', [StringComparison]::Ordinal))) { throw 'unknown authority schema' }
    if ((-not [string]::Equals($show.writer_profile, 'disposable-v1', [StringComparison]::Ordinal))) { throw 'authority writer_profile must be disposable-v1' }
    foreach ($pair in @(@('installation_id', 'installationId'), @('scope_id', 'scopeId'), @('lineage', 'lineage'))) {
        if ($show[$pair[0]] -isnot [string] -or (-not [string]::Equals($show[$pair[0]], $Identity[$pair[1]], [StringComparison]::Ordinal))) {
            throw "authority $($pair[0]) does not match the run identity"
        }
    }
    if (-not (Test-VLiteS8Natural $show.epoch 1)) { throw 'authority epoch must be a positive integer' }
    if (-not (Test-VLiteS8Hex $show.revision 32)) { throw 'malformed authority revision' }
    if ($show.etag -isnot [string] -or $show.etag.Length -lt 1 -or $show.etag.Length -gt 256 -or $show.etag -cmatch '\p{Cc}') {
        throw 'authority etag must be 1-256 characters without control characters'
    }
    if ($show.writer_present -isnot [bool]) { throw 'authority writer_present must be a boolean' }
    if ($null -ne $show.base) {
        Test-VLiteS8HeadRef $show.base 'base'
        if ($show.base.epoch -ge ([decimal]$show.epoch)) { throw 'authority base must come from an earlier epoch' }
    }
    # authority.rs Record::validate: recovering has no head; serving has a writer and a head at E.
    if ([string]::Equals($show.phase, 'recovering', [StringComparison]::Ordinal)) {
        if ($null -ne $show.head) { throw 'a recovering authority has no head' }
    } elseif ([string]::Equals($show.phase, 'serving', [StringComparison]::Ordinal)) {
        if ($show.writer_present -ne $true -or $null -eq $show.head) { throw 'a serving authority needs a writer and a head' }
        Test-VLiteS8HeadRef $show.head 'head'
        if ($show.head.epoch -ne ([decimal]$show.epoch)) { throw 'authority head epoch must equal the authority epoch' }
    } else {
        throw "unknown authority phase: $($show.phase)"
    }
    return [ordered]@{ writerProfile = $show.writer_profile; epoch = $show.epoch; revision = $show.revision
        etag = $show.etag; phase = $show.phase; writerPresent = $show.writer_present; base = $show.base; head = $show.head }
}

function ConvertFrom-VLiteS8WitnessEvent([string]$Json, [string]$ReplicaId, [string]$AcaRevision, $Identity) {
    try { $parsed = @(ConvertFrom-VLiteS8Json $Json) } catch { throw "malformed writer_image witness event: $($_.Exception.Message)" }
    if ($parsed.Count -ne 1 -or $parsed[0] -isnot [Collections.IDictionary] -or $parsed[0].event -isnot [string] -or
        -not $parsed[0].event.StartsWith('writer_image_', [StringComparison]::Ordinal)) {
        throw 'malformed writer_image witness event'
    }
    $event = $parsed[0]
    $secret = Find-VLiteS8SecretField $event ''
    if ($secret) { throw "witness event carries a key or secret field: $secret" }
    if ($event.Contains('writer_id')) { throw 'a witness event carries only the 8-character writer_id_prefix, never writer_id' }
    $name = $event.event
    if (([Array]::IndexOf([string[]]@($script:VLiteS8WitnessEventFields.Keys), [string]$name) -lt 0)) {
        # Shown to the reviewer but never counted: decision 20(c) names two witness events.
        return [ordered]@{ event = $name; interpreted = $false; replicaId = $ReplicaId; acaRevision = $AcaRevision }
    }
    $allowed = @('event') + $script:VLiteS8WitnessAttemptFields + $script:VLiteS8WitnessEventFields[$name]
    foreach ($key in @($event.Keys)) {
        if (([Array]::IndexOf([string[]]$allowed, [string][string]$key) -lt 0)) { throw "unknown witness field: $key" }
    }
    foreach ($field in $allowed) {
        if (-not $event.Contains($field)) { throw "witness event missing $field" }
    }
    foreach ($pair in @(@('installation_id', 'installationId'), @('scope_id', 'scopeId'), @('lineage', 'lineage'))) {
        if ($event[$pair[0]] -isnot [string] -or (-not [string]::Equals($event[$pair[0]], $Identity[$pair[1]], [StringComparison]::Ordinal))) {
            throw "witness $($pair[0]) does not match the run identity"
        }
    }
    # witness.rs AttemptRecord::validate, Receipt::check and Quarantine::check.
    if (-not (Test-VLiteS8Natural $event.epoch 1)) { throw 'witness epoch must be a positive integer' }
    if (-not (Test-VLiteS8Hex $event.nonce 32) -or $event.nonce -cmatch '\A0+\z') { throw 'witness nonce must be 32 lowercase hex and not all zero' }
    if (-not (Test-VLiteS8Hex $event.revision 32)) { throw 'witness revision must be 32 lowercase hex' }
    if ($event.etag -isnot [string] -or $event.etag.Length -lt 1 -or $event.etag.Length -gt 256 -or $event.etag -cmatch '\p{Cc}') {
        throw 'witness etag must be 1-256 characters without control characters'
    }
    $base = $event.base
    if ($base -isnot [Collections.IDictionary]) { throw 'witness base must be an object' }
    foreach ($key in @($base.Keys)) {
        if (([Array]::IndexOf([string[]]@('set_id', 'epoch', 'sequence', 'manifest_sha256'), [string][string]$key) -lt 0)) { throw "unknown witness base field: $key" }
    }
    if (-not (Test-VLiteS8SetId $base.set_id) -or -not (Test-VLiteS8Natural $base.epoch 1) -or $base.epoch -ge ([decimal]$event.epoch) -or
        -not (Test-VLiteS8Natural $base.sequence 0) -or -not (Test-VLiteS8Hex $base.manifest_sha256 64)) {
        throw 'witness base must be a valid set from an earlier epoch'
    }
    # attemptId follows S2's image root layout: e-<E:020>/a-<nonce>.
    $result = [ordered]@{ event = $name; interpreted = $true; replicaId = $ReplicaId; acaRevision = $AcaRevision
        installationId = $event.installation_id; scopeId = $event.scope_id; lineage = $event.lineage
        E = $event.epoch; nonce = $event.nonce; attemptId = ('e-{0:D20}/a-{1}' -f [long]$event.epoch, $event.nonce)
        authorityRevision = $event.revision; etag = $event.etag; base = $base }
    if ([string]::Equals($name, 'writer_image_receipt', [StringComparison]::Ordinal)) {
        if (-not (Test-VLiteS8Hex $event.writer_id_prefix 8)) { throw 'writer_id_prefix must be exactly 8 lowercase hex' }
        if (-not (Test-VLiteS8Natural $event.claim_epoch 1) -or $event.claim_epoch -ne ([decimal]$event.epoch)) {
            throw 'receipt claim_epoch must equal the attempt epoch'
        }
        if (-not (Test-VLiteS8Hex $event.claim_revision 32)) { throw 'receipt claim_revision must be 32 lowercase hex' }
        if (-not (Test-VLiteS8Natural $event.claimed_unix_ms 1)) { throw 'receipt claimed_unix_ms must be a positive integer' }
        $result['writerIdPrefix'] = $event.writer_id_prefix
        $result['claimEpoch'] = $event.claim_epoch
        $result['claimRevision'] = $event.claim_revision
        $result['claimedUnixMs'] = $event.claimed_unix_ms
    } else {
        if ($event.reason -isnot [string] -or $event.reason -cnotmatch '\A[a-z0-9_]{1,64}\z') {
            throw 'quarantine reason must be a 1-64 character lowercase code'
        }
        if (([Array]::IndexOf([string[]]@('intent', 'restored', 'claimed'), [string]$event.stage) -lt 0)) { throw 'quarantine stage must be intent, restored or claimed' }
        if (-not (Test-VLiteS8Natural $event.quarantined_unix_ms 1)) { throw 'quarantined_unix_ms must be a positive integer' }
        $result['reason'] = $event.reason
        $result['stage'] = $event.stage
        $result['quarantinedUnixMs'] = $event.quarantined_unix_ms
    }
    return $result
}

function ConvertFrom-VLiteS8WitnessLog([object[]]$Lines, [string]$ReplicaId, $Identity, [string]$AcaRevision = '') {
    # Console lines from `az containerapp logs show` (text, or --format json objects whose Log
    # holds the line), or the Log values of ContainerAppConsoleLogs rows, which
    # ConvertFrom-VLiteS8WitnessConsoleRows (s8-log-channel.ps1) reads. The server prints each event
    # as one compact JSON object with sorted keys, so an event is found by its exact compact name pair.
    if ([string]::IsNullOrWhiteSpace($ReplicaId)) { throw 'witness lines need the replica (container group) that printed them' }
    Assert-VLiteS8RunIdentity $Identity
    foreach ($line in @($Lines)) {
        if ($line -isnot [string]) { throw 'witness log lines must be strings' }
        $text = $line
        $trimmed = $text.Trim()
        if ($trimmed.StartsWith('{', [StringComparison]::Ordinal) -and $trimmed.Contains('"Log"')) {
            $wrapper = $null
            try { $wrapper = @(ConvertFrom-VLiteS8Json $trimmed) } catch { $wrapper = $null }
            if ($null -ne $wrapper -and $wrapper.Count -eq 1 -and $wrapper[0] -is [Collections.IDictionary] -and
                -not $wrapper[0].Contains('event') -and $wrapper[0].Log -is [string]) { $text = $wrapper[0].Log }
        }
        if ($text.IndexOf('"event":"writer_image_', [StringComparison]::Ordinal) -lt 0) { continue }
        $start = $text.IndexOf('{', [StringComparison]::Ordinal)
        if ($start -lt 0) { throw 'malformed writer_image witness event: no JSON object' }
        ConvertFrom-VLiteS8WitnessEvent $text.Substring($start).Trim() $ReplicaId $AcaRevision $Identity
    }
}
