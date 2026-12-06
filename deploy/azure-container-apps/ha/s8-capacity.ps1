#Requires -Version 5.1
# The W1b listing check reads the acceptor policy with the harness's JSON reader, which refuses repeated and
# case-alias keys; the harness itself loads it first.
if (-not (Test-Path Function:\ConvertFrom-VLiteS8Json)) { . (Join-Path $PSScriptRoot 's8-disposable-writer-evidence.ps1') }
# L1-F2: its git reads only the checkout it is given, scrubbed as the harness's own git is (s8-go.ps1).
if (-not (Test-Path Function:\Clear-VLiteS8GitEnvironment)) { . (Join-Path $PSScriptRoot 's8-go.ps1') }

function Get-VLiteS8CapacityConstants {
    [pscustomobject]@{
        CAPACITY_SCHEMA = 'vlite.writer-image-capacity/1'
        MEASUREMENT_SCHEMA = 'vlite.writer-image-measurement/1'
        RECORD_SCHEMA = 'vlite.s8-capacity-record/1'
        MAX_CAPACITY_FILE_BYTES = [uint64]16384
        MAX_LEDGER_BYTES = [uint64]1048576
        RESTORE_SPACE_MARGIN = [uint64]67108864
        ENTRIES_PER_SEGMENT = [uint64]4096
        SEGMENT_MAX_BYTES = [uint64]1048576
        MAX_LINE_BYTES = [uint64]65536
        SUMMARY_MAX_BYTES = [uint64]16777216
        # W1b, decision 41's acceptor policy, which vlite-server compiles in (trusted_invocation.rs) and parses with
        # this bound (d9_readers/policy.rs).
        ACCEPTOR_POLICY_PATH = 'src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json'
        ACCEPTOR_POLICY_MAX_BYTES = 65536
        S7_FIXTURE_PROFILE_ID = 's7-harness-fixture-v1'
        # S6's writer_profile fixture in the image-quarantine tests, refused as a measurement profile as well
        # (owner review). The product's own measurement profiles come from Get-VLiteS8ProductTestProfileIds.
        WRITER_PROFILE_FIXTURE_IDS = @('measured-profile')
        InputFields = @('schema', 'writer_profile', 'measurement_profile_id', 'measurement_sha256',
            'platform', 'budget_bytes', 'overhead_bytes', 'free_reserve_bytes', 'restore_envelope')
        PlatformFields = @('os', 'architecture', 'filesystem', 'binary_sha256')
        RestoreEnvelopeFields = @('max_database_bytes', 'max_bundle_bytes', 'max_replay_segment_bytes',
            'max_restored_bytes', 'additional_peak_bytes', 'additional_peak_inodes')
        ManifestFields = @('schema', 'platform', 'volume')
        ManifestVolumeFields = @('measured', 'total_bytes', 'available_bytes', 'total_inodes', 'available_inodes')
    }
}

function Get-VLiteS8CapacitySha256([byte[]]$Bytes) {
    if ($null -eq $Bytes) { throw 's8_capacity_refused: hash bytes' }
    $algorithm = [Security.Cryptography.SHA256]::Create()
    try { return ([BitConverter]::ToString($algorithm.ComputeHash($Bytes))).Replace('-', '').ToLowerInvariant() }
    finally { $algorithm.Dispose() }
}

function ConvertTo-VLiteS8CapacityU64($Value) {
    if ($Value -is [string]) {
        if ($Value -cnotmatch '\A(?:0|[1-9][0-9]*)\z') { throw 's8_capacity_refused: u64 token' }
        $text = $Value
    } elseif ($Value -is [byte] -or $Value -is [uint16] -or $Value -is [uint32] -or
        $Value -is [uint64] -or $Value -is [sbyte] -or $Value -is [int16] -or
        $Value -is [int32] -or $Value -is [int64] -or $Value -is [decimal]) {
        $text = $Value.ToString([Globalization.CultureInfo]::InvariantCulture)
        if ($text -cnotmatch '\A(?:0|[1-9][0-9]*)\z') { throw 's8_capacity_refused: u64 token' }
    } else { throw 's8_capacity_refused: u64 token' }
    $number = [uint64]0
    if (-not [uint64]::TryParse($text, [Globalization.NumberStyles]::None,
        [Globalization.CultureInfo]::InvariantCulture, [ref]$number)) {
        throw 's8_capacity_refused: u64 range'
    }
    return $number
}

function Add-VLiteS8CapacityU64($Left, $Right) {
    $a = [decimal](ConvertTo-VLiteS8CapacityU64 $Left)
    $b = [decimal](ConvertTo-VLiteS8CapacityU64 $Right)
    $sum = $a + $b
    if ($sum -gt [decimal][uint64]::MaxValue) { throw 's8_capacity_refused: u64 addition overflow' }
    return [uint64]$sum
}

function Multiply-VLiteS8CapacityU64($Left, $Right) {
    $a = ConvertTo-VLiteS8CapacityU64 $Left
    $b = ConvertTo-VLiteS8CapacityU64 $Right
    # Decimal multiplication itself can overflow before the u64 range check.
    try { $product = [decimal]$a * [decimal]$b }
    catch { throw 's8_capacity_refused: u64 multiplication overflow' }
    if ($product -gt [decimal][uint64]::MaxValue) { throw 's8_capacity_refused: u64 multiplication overflow' }
    return [uint64]$product
}

function Skip-VLiteS8CapacityJsonSpace($State) {
    while ($State.Position -lt $State.Text.Length -and
        " `t`r`n".IndexOf([char]$State.Text[$State.Position]) -ge 0) { $State.Position++ }
}

function Read-VLiteS8CapacityJsonString($State) {
    if ($State.Position -ge $State.Text.Length -or (-not [string]::Equals($State.Text[$State.Position], '"', [StringComparison]::Ordinal))) {
        throw 's8_capacity_refused: JSON string'
    }
    $State.Position++
    $builder = [Text.StringBuilder]::new()
    while ($State.Position -lt $State.Text.Length) {
        $character = $State.Text[$State.Position++]
        if ([string]::Equals($character, '"', [StringComparison]::Ordinal)) {
            $value = $builder.ToString()
            try { $null = [Text.UTF8Encoding]::new($false, $true).GetBytes($value) }
            catch { throw 's8_capacity_refused: JSON Unicode' }
            return $value
        }
        if ([int]$character -lt 32) { throw 's8_capacity_refused: JSON string control' }
        if ([string]::Equals($character, '\', [StringComparison]::Ordinal)) {
            if ($State.Position -ge $State.Text.Length) { throw 's8_capacity_refused: JSON escape' }
            $escape = $State.Text[$State.Position++]
            if ([string]::Equals($escape, '"', [StringComparison]::Ordinal)) { $character = '"' }
            elseif ([string]::Equals($escape, '\', [StringComparison]::Ordinal)) { $character = '\' }
            elseif ([string]::Equals($escape, '/', [StringComparison]::Ordinal)) { $character = '/' }
            elseif ([string]::Equals($escape, 'b', [StringComparison]::Ordinal)) { $character = [char]8 }
            elseif ([string]::Equals($escape, 'f', [StringComparison]::Ordinal)) { $character = [char]12 }
            elseif ([string]::Equals($escape, 'n', [StringComparison]::Ordinal)) { $character = [char]10 }
            elseif ([string]::Equals($escape, 'r', [StringComparison]::Ordinal)) { $character = [char]13 }
            elseif ([string]::Equals($escape, 't', [StringComparison]::Ordinal)) { $character = [char]9 }
            elseif ([string]::Equals($escape, 'u', [StringComparison]::Ordinal)) {
                if ($State.Position + 4 -gt $State.Text.Length) { throw 's8_capacity_refused: JSON escape' }
                $hex = $State.Text.Substring($State.Position, 4)
                if ($hex -cnotmatch '\A[0-9a-fA-F]{4}\z') { throw 's8_capacity_refused: JSON escape' }
                $character = [char][Convert]::ToInt32($hex, 16)
                $State.Position += 4
            }
            else { throw 's8_capacity_refused: JSON escape' }
        }
        $null = $builder.Append($character)
    }
    throw 's8_capacity_refused: JSON unterminated string'
}

function Read-VLiteS8CapacityJsonValue($State, [int]$Depth) {
    Skip-VLiteS8CapacityJsonSpace $State
    if ($Depth -gt 8 -or $State.Position -ge $State.Text.Length) { throw 's8_capacity_refused: JSON value' }
    $character = $State.Text[$State.Position]
    if ([string]::Equals($character, '"', [StringComparison]::Ordinal)) { return (Read-VLiteS8CapacityJsonString $State) }
    if ([string]::Equals($character, '{', [StringComparison]::Ordinal)) {
        $State.Position++
        # Not [ordered]@{}: on Windows PowerShell 5.1 its keys compare by culture, so a U+FEFF-prefixed key
        # and the same key without it collapsed into one member.
        $map = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::OrdinalIgnoreCase)
        $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::OrdinalIgnoreCase)
        Skip-VLiteS8CapacityJsonSpace $State
        if ($State.Position -lt $State.Text.Length -and [string]::Equals($State.Text[$State.Position], '}', [StringComparison]::Ordinal)) {
            $State.Position++
            return [pscustomobject]$map
        }
        while ($true) {
            Skip-VLiteS8CapacityJsonSpace $State
            $key = Read-VLiteS8CapacityJsonString $State
            if (-not $seen.Add($key)) { throw 's8_capacity_refused: duplicate JSON key' }
            Skip-VLiteS8CapacityJsonSpace $State
            if ($State.Position -ge $State.Text.Length -or (-not [string]::Equals($State.Text[$State.Position++], ':', [StringComparison]::Ordinal))) {
                throw 's8_capacity_refused: JSON colon'
            }
            $map[$key] = Read-VLiteS8CapacityJsonValue $State ($Depth + 1)
            Skip-VLiteS8CapacityJsonSpace $State
            if ($State.Position -ge $State.Text.Length) { throw 's8_capacity_refused: JSON object' }
            $separator = $State.Text[$State.Position++]
            if ([string]::Equals($separator, '}', [StringComparison]::Ordinal)) { return [pscustomobject]$map }
            if ((-not [string]::Equals($separator, ',', [StringComparison]::Ordinal))) { throw 's8_capacity_refused: JSON separator' }
        }
    }
    $start = $State.Position
    while ($State.Position -lt $State.Text.Length -and
        " `t`r`n,}".IndexOf([char]$State.Text[$State.Position]) -lt 0) { $State.Position++ }
    if ($State.Position -eq ([decimal]$start)) { throw 's8_capacity_refused: JSON value' }
    return (ConvertTo-VLiteS8CapacityU64 $State.Text.Substring($start, $State.Position - $start))
}

function ConvertFrom-VLiteS8CapacityJson([string]$Text) {
    $state = @{ Text = $Text; Position = 0 }
    $value = Read-VLiteS8CapacityJsonValue $state 0
    Skip-VLiteS8CapacityJsonSpace $state
    if ($state.Position -ne $Text.Length) { throw 's8_capacity_refused: JSON trailing content' }
    return $value
}

function Get-VLiteS8CapacityField($Value, [string]$Name) {
    if ($Value -is [Collections.IDictionary]) { return $Value[$Name] }
    if ($null -eq $Value) { return $null }
    $property = $Value.PSObject.Properties[$Name]
    if ($null -eq $property) { return $null }
    return $property.Value
}

function Assert-VLiteS8CapacityFields($Value, [string[]]$Fields) {
    if ($Value -is [Collections.IDictionary]) { $names = @($Value.Keys) }
    elseif ($Value -is [Management.Automation.PSCustomObject]) {
        $names = @(foreach ($property in $Value.PSObject.Properties) { $property.Name })
    }
    else { throw 's8_capacity_refused: object fields' }
    if ($names.Count -ne $Fields.Count) { throw 's8_capacity_refused: object fields' }
    foreach ($name in $names) {
        if (([Array]::IndexOf([string[]]$Fields, [string]$name) -lt 0)) { throw 's8_capacity_refused: unknown field' }
    }
}

function Assert-VLiteS8CapacityHash($Hash) {
    if ($Hash -isnot [string] -or $Hash -cnotmatch '\A[0-9a-f]{64}\z') {
        throw 's8_capacity_refused: SHA256 syntax'
    }
}

function Get-VLiteS8BinaryHashTask([string]$Registry, [string]$Repository, [string]$Digest) {
    if ($Registry -cnotmatch '\A[a-zA-Z0-9]{5,50}\z') { throw 's8_capacity_refused: registry grammar' }
    $component = '[a-z0-9]+(?:(?:[._]|__|-+)[a-z0-9]+)*'
    if ($Repository.Length -gt 255 -or $Repository -cnotmatch "\A$component(?:/$component)*\z") {
        throw 's8_capacity_refused: repository grammar'
    }
    if ($Digest -cnotmatch '\Asha256:[0-9a-f]{64}\z') { throw 's8_capacity_refused: digest grammar' }
    $image = "$Registry.azurecr.io/$Repository@$Digest"
    # Split the marker so an echoed task cannot be mistaken for its output.
    $script = 'set -eu; h=$(sha256sum /usr/local/bin/vlite-server); h=${h%% *}; printf "%s%s=%s\n" VLITE_S8_ BINARY_SHA256 "$h"'
    $command = "$image -c '$script'"
    return ("version: v1.1.0`nsteps:`n  - cmd: >-`n      " + $command + "`n    entryPoint: sh`n")
}

function Read-VLiteS8BinaryHash([string]$Status, [string]$Log) {
    if ((-not [string]::Equals($Status, 'Succeeded', [StringComparison]::Ordinal))) { throw 's8_capacity_refused: binary hash run status' }
    $markers = @($Log -csplit '\r\n|\n|\r' | Where-Object { $_.Contains('VLITE_S8_BINARY_SHA256=') })
    if ($markers.Count -ne 1 -or $markers[0] -cnotmatch '\AVLITE_S8_BINARY_SHA256=([0-9a-f]{64})\z') {
        throw 's8_capacity_refused: binary hash marker'
    }
    return $Matches[1]
}

function Get-VLiteS8CapacityPlatform([string]$Platform) {
    if ((-not [string]::Equals($Platform, 'linux/amd64', [StringComparison]::Ordinal))) { throw 's8_capacity_refused: platform table' }
    return [pscustomobject][ordered]@{ os = 'linux'; architecture = 'x86_64' }
}

function Assert-VLiteS8CapacityPlatformTable($Platform) {
    if ((-not [string]::Equals((Get-VLiteS8CapacityField $Platform 'os'), 'linux', [StringComparison]::Ordinal)) -or
        (-not [string]::Equals((Get-VLiteS8CapacityField $Platform 'architecture'), 'x86_64', [StringComparison]::Ordinal))) {
        throw 's8_capacity_refused: platform table'
    }
}

function Assert-VLiteS8CapacityMeasurement($Measurement, $Platform, [switch]$WithHash) {
    $constants = Get-VLiteS8CapacityConstants
    $fields = @($constants.ManifestFields)
    if ($WithHash) { $fields += 'measurement_sha256' }
    Assert-VLiteS8CapacityFields $Measurement $fields
    if ((-not [string]::Equals($Measurement.schema, $constants.MEASUREMENT_SCHEMA, [StringComparison]::Ordinal))) { throw 's8_capacity_refused: measurement schema' }
    Assert-VLiteS8CapacityPlatformTable $Platform
    Assert-VLiteS8CapacityFields $Measurement.platform $constants.PlatformFields
    if ((-not [string]::Equals($Measurement.platform.os, $Platform.os, [StringComparison]::Ordinal)) -or
        (-not [string]::Equals($Measurement.platform.architecture, $Platform.architecture, [StringComparison]::Ordinal))) {
        throw 's8_capacity_refused: measurement platform binding'
    }
    Assert-VLiteS8CapacityHash $Measurement.platform.binary_sha256
    if ($Measurement.platform.filesystem -isnot [string] -or
        $Measurement.platform.filesystem -cnotmatch '\A(?:ext4|xfs|tmpfs|overlay|btrfs|0x[0-9a-f]+)\z') {
        throw 's8_capacity_refused: filesystem spelling'
    }
    Assert-VLiteS8CapacityFields $Measurement.volume $constants.ManifestVolumeFields
    if (([Array]::IndexOf([string[]]@('root', 'parent'), [string]$Measurement.volume.measured) -lt 0)) { throw 's8_capacity_refused: measured directory' }
    foreach ($field in @('total_bytes', 'available_bytes', 'total_inodes', 'available_inodes')) {
        $number = Get-VLiteS8CapacityField $Measurement.volume $field
        if ($number -is [string]) { throw 's8_capacity_refused: volume numeric token' }
        $null = ConvertTo-VLiteS8CapacityU64 $number
    }
    if ($Measurement.volume.total_bytes -eq 0 -or $Measurement.volume.total_inodes -eq 0 -or
        $Measurement.volume.available_bytes -gt ([decimal]$Measurement.volume.total_bytes) -or
        $Measurement.volume.available_inodes -gt ([decimal]$Measurement.volume.total_inodes)) {
        throw 's8_capacity_refused: volume counts'
    }
    if ($WithHash) { Assert-VLiteS8CapacityHash $Measurement.measurement_sha256 }
}

function Read-VLiteS8Measurement([string]$Log, [string]$BinarySha256, $Platform) {
    Assert-VLiteS8CapacityHash $BinarySha256
    $lines = @($Log -csplit '\r\n|\n|\r' | Where-Object { $_.Length -gt 0 })
    if ($lines.Count -ne 1) { throw 's8_capacity_refused: measurement line count' }
    $measurement = ConvertFrom-VLiteS8CapacityJson $lines[0]
    Assert-VLiteS8CapacityMeasurement $measurement $Platform
    if ((-not [string]::Equals($measurement.platform.binary_sha256, $BinarySha256, [StringComparison]::Ordinal))) {
        throw 's8_capacity_refused: measurement binary binding'
    }
    try { $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($lines[0]) }
    catch { throw 's8_capacity_refused: measurement UTF8' }
    $measurement | Add-Member -NotePropertyName measurement_sha256 -NotePropertyValue (Get-VLiteS8CapacitySha256 $bytes)
    if (-not (Get-Variable -Name VLiteS8MeasurementProvenance -Scope Script -ErrorAction SilentlyContinue)) {
        $script:VLiteS8MeasurementProvenance = [Runtime.CompilerServices.ConditionalWeakTable[object, object]]::new()
    }
    $script:VLiteS8MeasurementProvenance.Add($measurement, (ConvertTo-Json -InputObject $measurement -Depth 8 -Compress))
    return $measurement
}

# Each checkout's product test profiles, read once per process by Get-VLiteS8ProductTestProfileIds.
$script:VLiteS8ProductTestProfileCache = @{}

function Get-VLiteS8ProductTestProfileIds([string]$CheckoutRoot) {
    # The measurement profiles the product's own tests use (owner review; 24(d) admits no test value): every
    # string literal that a Rust source under src or tests gives a measurement_profile_id, as a JSON member, a
    # struct field or an assignment, plus WRITER_PROFILE_FIXTURE_IDS. They are read from the checkout this
    # module sits in, the candidate's own sources, so a lane's new test profile refuses with no list to keep.
    # A checkout without src, tests or any such literal refuses: the read never fails open. CheckoutRoot exists
    # for the suite.
    if (-not $CheckoutRoot) { $CheckoutRoot = Split-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) -Parent }
    $root = [IO.Path]::GetFullPath($CheckoutRoot)
    if ($script:VLiteS8ProductTestProfileCache.ContainsKey($root)) { return $script:VLiteS8ProductTestProfileCache[$root] }
    $ids = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($directory in @('src', 'tests')) {
        $base = Join-Path $root $directory
        if (-not (Test-Path -LiteralPath $base -PathType Container)) { throw 's8_capacity_refused: product test profiles' }
        foreach ($file in @(Get-ChildItem -LiteralPath $base -Recurse -File | Where-Object { [string]::Equals($_.Extension, '.rs', [StringComparison]::Ordinal) })) {
            foreach ($match in [regex]::Matches([IO.File]::ReadAllText($file.FullName), 'measurement_profile_id"?\s*[:=]\s*"([^"\\]*)"')) {
                $null = $ids.Add($match.Groups[1].Value)
            }
        }
    }
    if ($ids.Count -eq 0) { throw 's8_capacity_refused: product test profiles' }
    foreach ($id in (Get-VLiteS8CapacityConstants).WRITER_PROFILE_FIXTURE_IDS) { $null = $ids.Add($id) }
    $list = [string[]]@($ids)
    $script:VLiteS8ProductTestProfileCache[$root] = $list
    return $list
}

function Assert-VLiteS8CapacityRecordFields($Record, [switch]$AllowFixture) {
    $constants = Get-VLiteS8CapacityConstants
    Assert-VLiteS8CapacityFields $Record @('schema', 'measurement_profile_id', 'budget_bytes',
        'overhead_bytes', 'free_reserve_bytes', 'largest_spool_bytes', 'restore_envelope')
    if ((-not [string]::Equals($Record.schema, $constants.RECORD_SCHEMA, [StringComparison]::Ordinal))) { throw 's8_capacity_refused: record schema' }
    if ($Record.measurement_profile_id -isnot [string] -or
        $Record.measurement_profile_id -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z') {
        throw 's8_capacity_refused: measurement_profile_id syntax'
    }
    if (-not $AllowFixture -and ($Record.measurement_profile_id).ToLowerInvariant() -cmatch '\A(?:s7-harness-fixture|s8-fixture)') {
        throw 's8_capacity_refused: measurement_profile_id fixture'
    }
    if (@(Get-VLiteS8ProductTestProfileIds | Where-Object { [string]::Equals($_.ToLowerInvariant(), $Record.measurement_profile_id.ToLowerInvariant(), [StringComparison]::Ordinal) }).Count -gt 0) {
        throw 's8_capacity_refused: measurement_profile_id product test'
    }
    foreach ($field in @('budget_bytes', 'overhead_bytes', 'free_reserve_bytes', 'largest_spool_bytes')) {
        $number = Get-VLiteS8CapacityField $Record $field
        if ($number -is [string]) { throw 's8_capacity_refused: record numeric token' }
        $null = ConvertTo-VLiteS8CapacityU64 $number
    }
    Assert-VLiteS8CapacityFields $Record.restore_envelope $constants.RestoreEnvelopeFields
    foreach ($field in $constants.RestoreEnvelopeFields) {
        $number = Get-VLiteS8CapacityField $Record.restore_envelope $field
        if ($number -is [string]) { throw 's8_capacity_refused: restore_envelope numeric token' }
        $null = ConvertTo-VLiteS8CapacityU64 $number
    }
    $envelope = $Record.restore_envelope
    if ($Record.budget_bytes -eq 0) { throw 's8_capacity_refused: budget_bytes zero' }
    if ($envelope.additional_peak_inodes -eq 0) { throw 's8_capacity_refused: additional_peak_inodes zero' }
    if ($envelope.max_restored_bytes -lt ([decimal]$envelope.max_database_bytes)) {
        throw 's8_capacity_refused: max_restored_bytes floor'
    }
    if ($Record.overhead_bytes -lt ([decimal](Multiply-VLiteS8CapacityU64 2 $constants.MAX_LEDGER_BYTES))) {
        throw 's8_capacity_refused: overhead_bytes floor'
    }
    $need = Add-VLiteS8CapacityU64 $envelope.max_database_bytes $envelope.max_replay_segment_bytes
    $need = Multiply-VLiteS8CapacityU64 2 $need
    $need = Add-VLiteS8CapacityU64 $need $envelope.max_bundle_bytes
    $need = Add-VLiteS8CapacityU64 $need $constants.RESTORE_SPACE_MARGIN
    if ($envelope.additional_peak_bytes -lt ([decimal]$need)) { throw 's8_capacity_refused: additional_peak_bytes floor' }
}

function Get-VLiteS8CapacityRecordJson($Record) {
    $envelope = [ordered]@{}
    foreach ($field in (Get-VLiteS8CapacityConstants).RestoreEnvelopeFields) {
        $envelope[$field] = ConvertTo-VLiteS8CapacityU64 (Get-VLiteS8CapacityField $Record.restore_envelope $field)
    }
    $document = [ordered]@{
        schema = $Record.schema
        measurement_profile_id = $Record.measurement_profile_id
        budget_bytes = ConvertTo-VLiteS8CapacityU64 $Record.budget_bytes
        overhead_bytes = ConvertTo-VLiteS8CapacityU64 $Record.overhead_bytes
        free_reserve_bytes = ConvertTo-VLiteS8CapacityU64 $Record.free_reserve_bytes
        largest_spool_bytes = ConvertTo-VLiteS8CapacityU64 $Record.largest_spool_bytes
        restore_envelope = $envelope
    }
    return (ConvertTo-Json -InputObject $document -Depth 8 -Compress)
}

function Read-VLiteS8CapacityRecord([byte[]]$Bytes, [string]$ApprovedSha256) {
    Assert-VLiteS8CapacityHash $ApprovedSha256
    if ((-not [string]::Equals((Get-VLiteS8CapacitySha256 $Bytes), $ApprovedSha256, [StringComparison]::Ordinal))) { throw 's8_capacity_refused: record approved hash' }
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($Bytes) }
    catch { throw 's8_capacity_refused: record UTF8' }
    $record = ConvertFrom-VLiteS8CapacityJson $text
    Assert-VLiteS8CapacityRecordFields $record
    if (-not (Get-Variable -Name VLiteS8CapacityProvenance -Scope Script -ErrorAction SilentlyContinue)) {
        $script:VLiteS8CapacityProvenance = [Runtime.CompilerServices.ConditionalWeakTable[object, object]]::new()
    }
    $script:VLiteS8CapacityProvenance.Add($record, (Get-VLiteS8CapacityRecordJson $record))
    return $record
}

function Get-VLiteS8JournalLinesPerSegment($EntriesPerSegment, $SegmentMaxBytes, $MaxLineBytes) {
    # k, the maximal lines one segment holds: min(ENTRIES_PER_SEGMENT, floor(SEGMENT_MAX_BYTES /
    # MAX_LINE_BYTES)) from the pinned constants (16 today). The arguments exist for the suite.
    $constants = Get-VLiteS8CapacityConstants
    if ($null -eq $EntriesPerSegment) { $EntriesPerSegment = $constants.ENTRIES_PER_SEGMENT }
    if ($null -eq $SegmentMaxBytes) { $SegmentMaxBytes = $constants.SEGMENT_MAX_BYTES }
    if ($null -eq $MaxLineBytes) { $MaxLineBytes = $constants.MAX_LINE_BYTES }
    $entries = ConvertTo-VLiteS8CapacityU64 $EntriesPerSegment
    $segment = ConvertTo-VLiteS8CapacityU64 $SegmentMaxBytes
    $line = ConvertTo-VLiteS8CapacityU64 $MaxLineBytes
    if ($line -eq 0) { throw 's8_capacity_refused: journal segment' }
    $byBytes = [uint64][decimal]::Floor([decimal]$segment / [decimal]$line)
    $k = $entries
    if ($byBytes -lt ([decimal]$k)) { $k = $byBytes }
    if ($k -eq 0) { throw 's8_capacity_refused: journal segment' }
    return [uint64]$k
}

function Get-VLiteS8JournalBytes([string]$Snapshots, [string]$Checkpoints, [string]$FailedAppends) {
    $constants = Get-VLiteS8CapacityConstants
    $n = Add-VLiteS8CapacityU64 (Multiply-VLiteS8CapacityU64 5 $Snapshots) (Multiply-VLiteS8CapacityU64 2 $Checkpoints)
    # ceil(N/k)-1 = floor((N-1)/k), without an overflowing N+k-1.
    $k = Get-VLiteS8JournalLinesPerSegment
    $rotations = [uint64]0
    if ($n -gt 0) { $rotations = [uint64][decimal]::Floor(([decimal]$n - 1) / [decimal]$k) }
    $rotations = Add-VLiteS8CapacityU64 $rotations $FailedAppends
    $lines = Add-VLiteS8CapacityU64 $n $FailedAppends
    return (Add-VLiteS8CapacityU64 (Multiply-VLiteS8CapacityU64 $lines $constants.MAX_LINE_BYTES) `
        (Multiply-VLiteS8CapacityU64 $rotations $constants.SUMMARY_MAX_BYTES))
}

function Measure-VLiteS8CapacityBudget($Record, [object[]]$Rows) {
    Assert-VLiteS8CapacityRecordFields $Record -AllowFixture
    $requirements = @()
    $binding = $null
    foreach ($row in $Rows) {
        $apps = Get-VLiteS8CapacityField $row 'apps'
        # Decision 35(h): w1 is deferred, so a row that uses it can't be budgeted; w0 is the one writer.
        if (([Array]::IndexOf([string[]]@($apps), [string]'w1') -ge 0)) { throw 's8_capacity_refused: writer row w1 deferred' }
        if (([Array]::IndexOf([string[]]@($apps), [string]'w0') -lt 0)) { continue }
        $spools = Add-VLiteS8CapacityU64 (Get-VLiteS8CapacityField $row 'retainedSpools') 1
        $spools = Multiply-VLiteS8CapacityU64 $spools $Record.largest_spool_bytes
        $counts = @{}
        foreach ($field in @('snapshots', 'checkpoints', 'failedAppends')) {
            $counts[$field] = ConvertTo-VLiteS8CapacityU64 (Get-VLiteS8CapacityField $row $field)
        }
        $journal = Get-VLiteS8JournalBytes $counts.snapshots $counts.checkpoints $counts.failedAppends
        $required = Add-VLiteS8CapacityU64 $Record.restore_envelope.max_restored_bytes $Record.restore_envelope.additional_peak_bytes
        $required = Add-VLiteS8CapacityU64 $required $spools
        $required = Add-VLiteS8CapacityU64 $required $Record.overhead_bytes
        $required = Add-VLiteS8CapacityU64 $required $journal
        if ($Record.budget_bytes -lt ([decimal]$required)) { throw 's8_capacity_refused: writer row budget' }
        $result = [pscustomobject][ordered]@{ id = (Get-VLiteS8CapacityField $row 'id'); required_bytes = $required }
        $requirements += $result
        if ($null -eq $binding -or $required -gt ([decimal]$binding.required_bytes)) { $binding = $result }
    }
    return [pscustomobject]@{ Rows = $requirements; BindingRow = $binding }
}

function Assert-VLiteS8CapacityVolume($Record, $Measurement, [string]$Cpu) {
    Assert-VLiteS8CapacityRecordFields $Record -AllowFixture
    Assert-VLiteS8CapacityMeasurement $Measurement (Get-VLiteS8CapacityPlatform 'linux/amd64') -WithHash
    if ($Cpu -cnotmatch '\A(?:0|[1-9][0-9]*)(?:\.[0-9]{1,2})?\z') { throw 's8_capacity_refused: CPU syntax' }
    $value = [decimal]0
    if (-not [decimal]::TryParse($Cpu, [Globalization.NumberStyles]::AllowDecimalPoint,
        [Globalization.CultureInfo]::InvariantCulture, [ref]$value) -or $value -le 0 -or $value -gt 4) {
        throw 's8_capacity_refused: CPU range'
    }
    if ($value -le 0.25d) { $allotment = [uint64]1073741824 }
    elseif ($value -le 0.5d) { $allotment = [uint64]2147483648 }
    elseif ($value -le 1) { $allotment = [uint64]4294967296 }
    else { $allotment = [uint64]8589934592 }
    $wanted = Add-VLiteS8CapacityU64 $Record.budget_bytes $Record.free_reserve_bytes
    if ($wanted -gt ([decimal]$allotment) -or $wanted -gt ([decimal]$Measurement.volume.available_bytes)) {
        throw 's8_capacity_refused: budget volume fit'
    }
    # The probe's statvfs on ACA's EmptyDir is the node's disk (S2's live measurement), not this allotment, so the
    # restore peak is bounded by both here, whether or not the writer rows' budget was measured first.
    $peak = Add-VLiteS8CapacityU64 $Record.restore_envelope.additional_peak_bytes $Record.free_reserve_bytes
    if ($peak -gt ([decimal]$allotment) -or $peak -gt ([decimal]$Measurement.volume.available_bytes)) {
        throw 's8_capacity_refused: restore volume fit'
    }
    if ($Record.restore_envelope.additional_peak_inodes -gt ([decimal]$Measurement.volume.available_inodes)) {
        throw 's8_capacity_refused: restore inode fit'
    }
}

function ConvertTo-VLiteS8CapacityFile($Record, $Measurement, $Platform, [switch]$AllowFixture) {
    Assert-VLiteS8CapacityRecordFields $Record -AllowFixture:$AllowFixture
    if (-not $AllowFixture) {
        $original = $null
        $provenance = Get-Variable -Name VLiteS8CapacityProvenance -Scope Script -ErrorAction SilentlyContinue
        if ($null -eq $provenance -or -not $provenance.Value.TryGetValue($Record, [ref]$original) -or
            (-not [string]::Equals($original, (Get-VLiteS8CapacityRecordJson $Record), [StringComparison]::Ordinal))) {
            throw 's8_capacity_refused: record validation provenance'
        }
    }
    Assert-VLiteS8CapacityMeasurement $Measurement $Platform -WithHash
    if (-not $AllowFixture) {
        $original = $null
        $provenance = Get-Variable -Name VLiteS8MeasurementProvenance -Scope Script -ErrorAction SilentlyContinue
        if ($null -eq $provenance -or -not $provenance.Value.TryGetValue($Measurement, [ref]$original) -or
            (-not [string]::Equals($original, (ConvertTo-Json -InputObject $Measurement -Depth 8 -Compress), [StringComparison]::Ordinal))) {
            throw 's8_capacity_refused: measurement validation provenance'
        }
    }
    $constants = Get-VLiteS8CapacityConstants
    $platformFields = [ordered]@{}
    foreach ($field in $constants.PlatformFields) {
        $platformFields[$field] = Get-VLiteS8CapacityField $Measurement.platform $field
    }
    $envelope = [ordered]@{}
    foreach ($field in $constants.RestoreEnvelopeFields) {
        $envelope[$field] = ConvertTo-VLiteS8CapacityU64 (Get-VLiteS8CapacityField $Record.restore_envelope $field)
    }
    $document = [ordered]@{
        schema = $constants.CAPACITY_SCHEMA
        writer_profile = 'disposable-v1'
        measurement_profile_id = $Record.measurement_profile_id
        measurement_sha256 = $Measurement.measurement_sha256
        platform = $platformFields
        budget_bytes = ConvertTo-VLiteS8CapacityU64 $Record.budget_bytes
        overhead_bytes = ConvertTo-VLiteS8CapacityU64 $Record.overhead_bytes
        free_reserve_bytes = ConvertTo-VLiteS8CapacityU64 $Record.free_reserve_bytes
        restore_envelope = $envelope
    }
    $json = (ConvertTo-Json -InputObject $document -Depth 8 -Compress) + "`n"
    $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($json)
    if ($bytes.Length -gt $constants.MAX_CAPACITY_FILE_BYTES) { throw 's8_capacity_refused: capacity file size' }
    return [pscustomobject]@{ Bytes = [byte[]]$bytes; Sha256 = (Get-VLiteS8CapacitySha256 $bytes) }
}

function Assert-VLiteS8ImageRoot([string]$Root) {
    if ($Root -cnotmatch '\A/data/[A-Za-z0-9._-]+\z' -or [string]::Equals($Root, '/data/.', [StringComparison]::Ordinal) -or [string]::Equals($Root, '/data/..', [StringComparison]::Ordinal)) {
        throw 's8_capacity_refused: image root direct child'
    }
}

function Read-VLiteS8CapacityGit([string]$Repository, [string[]]$Arguments) {
    # One git command's exact stdout bytes, or $null if it fails. Its stderr is never surfaced. The callers pass
    # only a validated SHA and the pinned path.
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = 'git'
    $info.WorkingDirectory = $Repository
    $info.Arguments = (($Arguments | ForEach-Object { '"' + $_ + '"' }) -join ' ')
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    # L1-F2: no inherited GIT_* variable (in any case) reaches git, so none can lend it another repository, object
    # store or configuration.
    Clear-VLiteS8GitEnvironment $info
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $buffer = [IO.MemoryStream]::new()
    try {
        $null = $process.Start()
        $errors = $process.StandardError.ReadToEndAsync()
        $process.StandardOutput.BaseStream.CopyTo($buffer)
        $process.WaitForExit()
        $null = $errors.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { return $null }
        return ,$buffer.ToArray()
    } catch { return $null }
    finally { $buffer.Dispose(); $process.Dispose() }
}

function Assert-VLiteS8CapacityListed([string]$CandidateSha, [string]$CapacitySha256, [string]$Repository) {
    # The W1b listing (coordinator ruling, 2026-12-05): Run starts only with a capacity record that the acceptor
    # policy at candidateSha approves.
    # - W1b is read from git at that commit, never from the working tree. git cat-file blob is the byte-exact form
    #   of git show <sha>:<path>.
    # - W1b must be approved by G's own criterion: d9_readers/authorize.rs refuses "acceptor policy is a draft"
    #   unless its status is PolicyStatus::Approved, which policy.rs spells "approved".
    # - Its capacity.approved_records must list the record's SHA-256 exactly once, compared ordinally.
    # Offline and read-only: git only, before any Azure call. Errors never echo input. Repository exists for the
    # suite; it defaults to the checkout this module sits in.
    $constants = Get-VLiteS8CapacityConstants
    if ($CandidateSha -cnotmatch '\A[0-9a-f]{40}\z') { throw 's8_capacity_refused: listing: candidateSha' }
    Assert-VLiteS8CapacityHash $CapacitySha256
    if (-not $Repository) { $Repository = Split-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) -Parent }
    $absent = 's8_capacity_refused: listing: W1b is not a document at candidateSha'
    if ($null -eq (Read-VLiteS8CapacityGit $Repository @('cat-file', '-e', "$CandidateSha^{commit}"))) { throw $absent }
    $bytes = Read-VLiteS8CapacityGit $Repository @('cat-file', 'blob', "${CandidateSha}:$($constants.ACCEPTOR_POLICY_PATH)")
    if ($null -eq $bytes) { throw $absent }
    if ($bytes.Length -gt $constants.ACCEPTOR_POLICY_MAX_BYTES) {
        throw "s8_capacity_refused: listing: W1b exceeds $($constants.ACCEPTOR_POLICY_MAX_BYTES) bytes"
    }
    $malformed = 's8_capacity_refused: listing: W1b is malformed'
    try { $text = [Text.UTF8Encoding]::new($false, $true).GetString($bytes) } catch { throw $malformed }
    # The shared reader unwraps a top-level array, so only an object is read at all.
    if ($text -cnotmatch '\A[ \t\r\n]*\{') { throw $malformed }
    try { $policy = ConvertFrom-VLiteS8Json $text } catch { throw $malformed }
    if ($policy -isnot [Collections.Hashtable]) { throw $malformed }
    # The reader's maps ignore case and refuse case aliases, so the one spelling present must be serde's own.
    $status = $null
    if ([Array]::IndexOf([string[]]@($policy.Keys), 'status') -ge 0) { $status = $policy['status'] }
    if ($status -isnot [string] -or -not [string]::Equals($status, 'approved', [StringComparison]::Ordinal)) {
        throw 's8_capacity_refused: listing: W1b at candidateSha is not approved'
    }
    $records = $null
    if ([Array]::IndexOf([string[]]@($policy.Keys), 'capacity') -ge 0) {
        $capacity = $policy['capacity']
        if ($capacity -is [Collections.Hashtable] -and [Array]::IndexOf([string[]]@($capacity.Keys), 'approved_records') -ge 0) {
            $records = $capacity['approved_records']
        }
    }
    $listed = 0
    if ($records -is [array]) {
        foreach ($record in $records) {
            if ($record -is [string] -and [string]::Equals($record, $CapacitySha256, [StringComparison]::Ordinal)) { $listed++ }
        }
    }
    if ($listed -ne 1) { throw 's8_capacity_refused: listing: W1b at candidateSha does not list the capacity record once' }
}
