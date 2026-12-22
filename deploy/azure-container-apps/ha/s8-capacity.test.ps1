#Requires -Version 5.1
param([string]$CheckoutRoot = (Split-Path (Split-Path (Split-Path $PSScriptRoot -Parent) -Parent) -Parent))

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
Set-StrictMode -Version Latest
. (Join-Path $CheckoutRoot 'deploy\azure-container-apps\ha\s8-capacity.ps1')
$script:Checks = 0
$script:Failures = 0
$script:Utf8 = [Text.UTF8Encoding]::new($false, $true)
$script:Binary = 'a' * 64
$script:Max = [decimal]::Parse('18446744073709551615', [Globalization.CultureInfo]::InvariantCulture)
$script:Sentinel = 'DO_NOT_ECHO_capacity_input_9472'

function Check([string]$Name, [scriptblock]$Action) {
    $Name = $Name.Replace("`r", '\r').Replace("`n", '\n')
    $script:Checks++
    try {
        & $Action | Out-Null
        Write-Host "PASS $Name"
    } catch {
        $script:Failures++
        Write-Host "FAIL $Name : $($_.Exception.Message)"
    }
}
function Assert($Value, [string]$Message = 'assertion failed') {
    if (-not $Value) { throw $Message }
}
function Equal($Actual, $Expected) {
    Assert ([string]$Actual -ceq [string]$Expected) "Expected '$Expected', got '$Actual'"
}
function Refuses([scriptblock]$Action) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ($message -cmatch '^s8_capacity_refused: \S') "Expected a capacity rule refusal, got '$message'"
    Assert (-not $message.Contains($script:Sentinel)) 'Refusal leaked input'
}
function RefusesWith([scriptblock]$Action, [string]$Expected) {
    $message = ''
    try { & $Action | Out-Null } catch { $message = $_.Exception.Message }
    Assert ([string]::Equals($message, $Expected, [StringComparison]::Ordinal)) "Expected '$Expected', got '$message'"
}
function Hash([byte[]]$Bytes) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { ([BitConverter]::ToString($sha.ComputeHash($Bytes))).Replace('-', '').ToLowerInvariant() }
    finally { $sha.Dispose() }
}
function Json($Document) {
    function Convert-TestJsonValue($Value) {
        # PS7 emits decimal integers with ".0"; fixtures need integer JSON tokens on both shells.
        if ($Value -is [decimal] -and $Value -ge 0 -and $Value -le $script:Max -and
            [decimal]::Truncate($Value) -eq $Value) { return [uint64]$Value }
        if ($Value -is [Collections.IDictionary]) {
            $map = [ordered]@{}
            foreach ($key in $Value.Keys) { $map[$key] = Convert-TestJsonValue $Value[$key] }
            return $map
        }
        if ($Value -is [array]) { return ,@(foreach ($item in $Value) { Convert-TestJsonValue $item }) }
        return $Value
    }
    ConvertTo-Json -InputObject (Convert-TestJsonValue $Document) -Depth 20 -Compress
}
function Read-RecordText([string]$Text) {
    $bytes = $script:Utf8.GetBytes($Text)
    Read-VLiteS8CapacityRecord -Bytes $bytes -ApprovedSha256 (Hash $bytes)
}
function Record-Document {
    [ordered]@{
        schema = 'vlite.s8-capacity-record/1'
        measurement_profile_id = 'approved-production-20261203'
        budget_bytes = [decimal]1073741824
        overhead_bytes = [decimal]2097152
        free_reserve_bytes = [decimal]1024
        largest_spool_bytes = [decimal]17
        restore_envelope = [ordered]@{
            max_database_bytes = [decimal]11
            max_bundle_bytes = [decimal]13
            max_replay_segment_bytes = [decimal]7
            max_restored_bytes = [decimal]23
            additional_peak_bytes = [decimal]67108913
            additional_peak_inodes = [decimal]19
        }
    }
}
function Read-Record($Document = (Record-Document)) { Read-RecordText (Json $Document) }
foreach ($codepoint in 0x200B, 0xFEFF) {
    Check "ordinal platform $codepoint" {
        Refuses { Get-VLiteS8CapacityPlatform ('linux/amd64' + [char]$codepoint) }
    }
    Check "ordinal record schema $codepoint" {
        $document = Record-Document
        $document.schema += [char]$codepoint
        Refuses { Read-Record $document }
    }
    Check "ordinal binary run status $codepoint" {
        Refuses { Read-VLiteS8BinaryHash ('Succeeded' + [char]$codepoint) "VLITE_S8_BINARY_SHA256=$script:Binary" }
    }
    Check "ordinal JSON keys $codepoint" {
        $parsed = ConvertFrom-VLiteS8CapacityJson ('{"' + [char]$codepoint + 'schema":"one","schema":"two"}')
        Equal (@($parsed.PSObject.Properties).Count) 2
        Equal $parsed.schema 'two'
    }
}
function Measurement-Document {
    [ordered]@{
        schema = 'vlite.writer-image-measurement/1'
        platform = [ordered]@{ os = 'linux'; architecture = 'x86_64'; filesystem = 'ext4'; binary_sha256 = $script:Binary }
        volume = [ordered]@{
            measured = 'parent'
            total_bytes = [decimal]17179869184
            available_bytes = [decimal]8589934592
            total_inodes = [decimal]10000
            available_inodes = [decimal]1000
        }
    }
}
function Read-MeasurementText([string]$Text) {
    Read-VLiteS8Measurement -Log $Text -BinarySha256 $script:Binary -Platform (Get-VLiteS8CapacityPlatform -Platform 'linux/amd64')
}
function Read-Measurement($Document = (Measurement-Document)) { Read-MeasurementText (Json $Document) }
function Writer-Row {
    @{ id = 'writer-row'; apps = @('gw', 'w0'); retainedSpools = '2'; snapshots = '1'; checkpoints = '2'; failedAppends = '1' }
}
function Binding-Id($Binding) {
    if ($Binding -is [string]) { return $Binding }
    $Binding.id
}
function Set-Field($Document, [string]$Path, $Value) {
    $parts = $Path.Split('.')
    $target = $Document
    if ($parts.Length -gt 1) { $target = $Document.($parts[0]) }
    $name = $parts[-1]
    if ($target -is [Collections.IDictionary]) { $target[$name] = $Value }
    else { $target.$name = $Value }
}
function Remove-Field($Document, [string]$Path) {
    $parts = $Path.Split('.')
    if ($parts.Length -eq 1) { $Document.Remove($Path) }
    else { $Document[$parts[0]].Remove($parts[1]) }
}
function Source([string]$Path) { [IO.File]::ReadAllText((Join-Path $CheckoutRoot $Path)) }
function Rust-Fields([string]$Text, [string]$Struct) {
    $match = [regex]::Match($Text, ('(?s)\bstruct\s+' + [regex]::Escape($Struct) + '\s*\{([^}]+)\}'))
    Assert $match.Success "Missing Rust struct $Struct"
    @([regex]::Matches($match.Groups[1].Value, '(?m)^\s*(?:pub\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:') | ForEach-Object { $_.Groups[1].Value })
}
function Rust-Constant([string]$Text, [string]$Name) {
    $match = [regex]::Match($Text, ('\bconst\s+' + [regex]::Escape($Name) + '\s*:[^=]+=\s*([^;]+);'))
    Assert $match.Success "Missing Rust constant $Name"
    $expression = $match.Groups[1].Value.Trim()
    if ($expression -match '^"([^"]+)"$') { return $Matches[1] }
    Assert ($expression -match '^\d[\d_]*(?:\s*(?:\*|<<)\s*\d[\d_]*)*$') "Unsupported Rust expression for $Name"
    $tokens = [regex]::Split($expression.Replace('_', ''), '\s*(\*|<<)\s*')
    $value = [decimal]::Parse($tokens[0], [Globalization.CultureInfo]::InvariantCulture)
    for ($i = 1; $i -lt $tokens.Count; $i += 2) {
        $rhs = [decimal]::Parse($tokens[$i + 1], [Globalization.CultureInfo]::InvariantCulture)
        if ($tokens[$i] -eq '*') { $value *= $rhs }
        else { for ($bit = 0; $bit -lt $rhs; $bit++) { $value *= 2 } }
    }
    $value
}

$capacitySource = Source 'src\server\writer_authority\image\capacity.rs'
$probeSource = Source 'src\server\writer_authority\image\probe.rs'
$journalSource = Source 'src\server\writer_authority\image\journal.rs'
$backupSource = Source 'src\server\cloud_backup.rs'
$workSource = Source 'src\server\cloud_backup\work.rs'
$fixtureSource = Source 'tests\support\ha_disposable_writer\capacity.rs'

Check 'dot-sourcing module emits nothing' {
    Equal @(. (Join-Path $CheckoutRoot 'deploy\azure-container-apps\ha\s8-capacity.ps1')).Count 0
}
foreach ($spec in @(
    @('MAX_LEDGER_BYTES', $capacitySource),
    @('MAX_CAPACITY_FILE_BYTES', $capacitySource),
    @('CAPACITY_SCHEMA', $capacitySource),
    @('RESTORE_SPACE_MARGIN', $backupSource),
    @('ENTRIES_PER_SEGMENT', $journalSource),
    @('SEGMENT_MAX_BYTES', $journalSource),
    @('MAX_LINE_BYTES', $journalSource),
    @('SUMMARY_MAX_BYTES', $journalSource)
)) {
    Check "drift constant $($spec[0]) (K30)" {
        $constants = Get-VLiteS8CapacityConstants
        Equal $constants.($spec[0]) (Rust-Constant $spec[1] $spec[0])
    }
}
Check 'drift measurement schema from probe json!' {
    $match = [regex]::Match($probeSource, '"schema"\s*:\s*"([^"]+)"')
    Assert $match.Success 'Missing probe schema'
    Equal (Get-VLiteS8CapacityConstants).MEASUREMENT_SCHEMA $match.Groups[1].Value
}
Check 'record schema is versioned independently of backup record' {
    Equal (Get-VLiteS8CapacityConstants).RECORD_SCHEMA 'vlite.s8-capacity-record/1'
}
Check 'drift S7 fixture profile declaration' {
    Equal (Get-VLiteS8CapacityConstants).S7_FIXTURE_PROFILE_ID (Rust-Constant $fixtureSource 'PROFILE_ID')
}
# Owner review: the refused product test profiles are read from this checkout's own Rust sources (24(d)
# admits no test value), so a lane's new test profile needs no edit here. The suite re-derives them with its
# own traversal and checks the read on scratch checkouts whose contents it knows.
$script:ProfileScratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-capacity-profiles-' + [Guid]::NewGuid().ToString('N'))
function Get-SuiteProductProfiles([string]$Root) {
    $ids = [Collections.Generic.SortedSet[string]]::new([StringComparer]::Ordinal)
    foreach ($directory in 'src', 'tests') {
        foreach ($path in [IO.Directory]::GetFiles((Join-Path $Root $directory), '*', [IO.SearchOption]::AllDirectories)) {
            if (-not $path.EndsWith('.rs', [StringComparison]::Ordinal)) { continue }
            foreach ($match in [regex]::Matches([IO.File]::ReadAllText($path), 'measurement_profile_id"?\s*[:=]\s*"([^"\\]*)"')) {
                $null = $ids.Add($match.Groups[1].Value)
            }
        }
    }
    $null = $ids.Add('measured-profile')
    return [string[]]@($ids)
}
function Get-Refusal([scriptblock]$Action) {
    try { $null = & $Action } catch { return $_.Exception.Message }
    return ''
}
function New-ProfileCheckout([string]$Name, [hashtable]$Files) {
    $root = Join-Path $script:ProfileScratch $Name
    foreach ($relative in $Files.Keys) {
        $path = Join-Path $root $relative
        $null = New-Item -ItemType Directory -Force -Path (Split-Path $path -Parent)
        [IO.File]::WriteAllText($path, $Files[$relative])
    }
    return $root
}
Check 'product test profiles are this checkout''s own, re-derived independently' {
    $module = @(Get-VLiteS8ProductTestProfileIds)
    Equal ($module -join ',') ((Get-SuiteProductProfiles $CheckoutRoot) -join ',')
    Assert ($module.Count -ge 2) 'The checkout yields no product test profile'
    Assert ($module -ccontains 'measured-profile') 'measured-profile is not refused'
}
Check 'product test profiles: every literal form, both trees, recursively, and nothing else' {
    $forms = @('let x = json!({', '    "measurement_profile_id": "json-1",', '});',
        'Profile { measurement_profile_id: "field-1".into() };', 'm.measurement_profile_id = "assign-1".into();',
        'Profile {', '    measurement_profile_id:', '        "wrapped-1".into(),', '};',
        'assert_eq!(m.measurement_profile_id, "compared-1");') -join "`n"
    $root = New-ProfileCheckout 'forms' @{ 'src\a.rs' = $forms; 'tests\deep\er\b.rs' = '"measurement_profile_id": "tests-1",'
        'src\notes.txt' = '"measurement_profile_id": "text-1",'; 'src\c.rsx' = '"measurement_profile_id": "rsx-1",' }
    Equal ((Get-VLiteS8ProductTestProfileIds -CheckoutRoot $root) -join ',') 'assign-1,field-1,json-1,measured-profile,tests-1,wrapped-1'
}
Check 'product test profiles: a checkout without src, tests or any literal refuses' {
    $refusal = 's8_capacity_refused: product test profiles'
    Equal (Get-Refusal { Get-VLiteS8ProductTestProfileIds -CheckoutRoot (New-ProfileCheckout 'none' @{ 'src\a.rs' = 'fn main() {}'; 'tests\b.rs' = 'fn t() {}' }) }) $refusal
    Equal (Get-Refusal { Get-VLiteS8ProductTestProfileIds -CheckoutRoot (New-ProfileCheckout 'no-tests' @{ 'src\a.rs' = '"measurement_profile_id": "x-1",' }) }) $refusal
    Equal (Get-Refusal { Get-VLiteS8ProductTestProfileIds -CheckoutRoot (New-ProfileCheckout 'no-src' @{ 'tests\a.rs' = '"measurement_profile_id": "x-1",' }) }) $refusal
}
Check 'product test profiles: each checkout reads its own' {
    $one = New-ProfileCheckout 'one' @{ 'src\a.rs' = '"measurement_profile_id": "one-1",'; 'tests\b.rs' = '' }
    $two = New-ProfileCheckout 'two' @{ 'src\a.rs' = '"measurement_profile_id": "two-1",'; 'tests\b.rs' = '' }
    Equal ((Get-VLiteS8ProductTestProfileIds -CheckoutRoot $one) -join ',') 'measured-profile,one-1'
    Equal ((Get-VLiteS8ProductTestProfileIds -CheckoutRoot $two) -join ',') 'measured-profile,two-1'
}
# Owner review: k, the maximal lines one journal segment holds, derives from the pinned constants,
# min(ENTRIES_PER_SEGMENT, floor(SEGMENT_MAX_BYTES / MAX_LINE_BYTES)); it is 16 today.
Check 'journal k derives from the pinned constants and is 16 today' {
    Equal (Get-VLiteS8JournalLinesPerSegment) '16'
    $byBytes = [decimal]::Floor((Rust-Constant $journalSource 'SEGMENT_MAX_BYTES') / (Rust-Constant $journalSource 'MAX_LINE_BYTES'))
    Equal (Get-VLiteS8JournalLinesPerSegment) ([Math]::Min([decimal](Rust-Constant $journalSource 'ENTRIES_PER_SEGMENT'), [decimal]$byBytes))
}
foreach ($case in @(@('4096', '1048576', '131072', '8'), @('8', '1048576', '65536', '8'), @('4096', '1048576', '1048576', '1'),
    @('4096', '1048575', '65536', '15'), @('17', '1048576', '65536', '16'))) {
    Check "journal k [entries=$($case[0]) segment=$($case[1]) line=$($case[2])] is $($case[3])" {
        Equal (Get-VLiteS8JournalLinesPerSegment -EntriesPerSegment $case[0] -SegmentMaxBytes $case[1] -MaxLineBytes $case[2]) $case[3]
    }
}
foreach ($case in @(@('4096', '1048576', '1048577'), @('0', '1048576', '65536'), @('4096', '1048576', '0'))) {
    Check "journal k refuses a segment that holds no line [entries=$($case[0]) segment=$($case[1]) line=$($case[2])]" {
        Refuses { Get-VLiteS8JournalLinesPerSegment -EntriesPerSegment $case[0] -SegmentMaxBytes $case[1] -MaxLineBytes $case[2] }
    }
}
foreach ($pair in @(@('Input', 'InputFields'), @('Platform', 'PlatformFields'), @('RestoreEnvelope', 'RestoreEnvelopeFields'))) {
    Check "drift Rust $($pair[0]) declaration order" {
        Equal ((Get-VLiteS8CapacityConstants).($pair[1]) -join ',') ((Rust-Fields $capacitySource $pair[0]) -join ',')
    }
}
Check 'drift probe json! top-level and volume keys' {
    Assert ($probeSource.Contains('Ok(manifest(measured, &platform, volume))')) 'Probe no longer uses the shared manifest'
    $manifest = [regex]::Match($probeSource, '(?s)fn manifest\([^)]*\) -> Value \{\s*json!\(\{(.*?)\}\)\s*\}')
    Assert $manifest.Success 'Missing probe json! object'
    $volume = [regex]::Match($manifest.Groups[1].Value, '(?s)"volume"\s*:\s*\{(.*?)\}')
    Assert $volume.Success 'Missing probe volume'
    $top = $manifest.Groups[1].Value.Remove($volume.Index, $volume.Length).Insert($volume.Index, '"volume": null')
    $topKeys = @([regex]::Matches($top, '"([^"]+)"\s*:') | ForEach-Object { $_.Groups[1].Value })
    $volumeKeys = @([regex]::Matches($volume.Groups[1].Value, '"([^"]+)"\s*:') | ForEach-Object { $_.Groups[1].Value })
    $constants = Get-VLiteS8CapacityConstants
    Equal ($constants.ManifestFields -join ',') ($topKeys -join ',')
    Equal ($constants.ManifestVolumeFields -join ',') ($volumeKeys -join ',')
}
Check 'journal premise: at least sixteen maximal lines and no header/trailer charge' {
    $line = Rust-Constant $journalSource 'MAX_LINE_BYTES'
    $segment = Rust-Constant $journalSource 'SEGMENT_MAX_BYTES'
    Assert (($segment / $line) -ge 16) 'Journal segment holds fewer than sixteen maximal lines'
    Assert ((Rust-Constant $journalSource 'ENTRIES_PER_SEGMENT') -ge 16) 'Entry cap below sixteen'
    Assert ($journalSource -match 'live\.bytes \+ bytes\.len\(\) as u64 > SEGMENT_MAX_BYTES') 'Rotation accounting changed'
    Assert ($journalSource -match 'new_file\(&self\.dir\.join\(name\("journal", number, "log"\)\), b""\)') 'Nonempty segment header'
    Assert ($journalSource -match 'live\.bytes \+= bytes\.len\(\) as u64') 'Line byte accounting changed'
    Assert ($journalSource -match '(?s)live\.due = true;\s*live\.file\.write_all\(&bytes\).*?live\.due = false') 'Failed append no longer forces rotation'
}
Check 'work port premise: snapshot five calls, checkpoint uploads two' {
    $trait = [regex]::Match($workSource, '(?s)trait AttemptWork[^{]*\{(.*?)\n\}')
    Assert $trait.Success 'Missing work port'
    $calls = @([regex]::Matches($trait.Groups[1].Value, '\bfn\s+([a-z_]+)\s*\(') | ForEach-Object { $_.Groups[1].Value })
    Equal ($calls -join ',') 'attempt,reserve_spool,settle_spool,register_uploads,settle_uploads,reclaim_spool'
    Assert ($workSource -match '(?s)fn register\(.*?work\s*\.register_uploads\(&batch\(\)\)') 'Upload registration changed'
    Assert ($workSource -match 'work\.settle_uploads\(&ticket, &settlement\)') 'Upload settlement changed'
}

Check 'binary task pinned image, shell and runtime marker assembly' {
    $text = Get-VLiteS8BinaryHashTask -Registry 'vhas8racr' -Repository 'team/vlite-s8' -Digest ('sha256:' + $script:Binary)
    Assert ($text -cmatch [regex]::Escape("vhas8racr.azurecr.io/team/vlite-s8@sha256:$script:Binary")) 'Task image is not digest pinned'
    Assert ($text -match '[''"]?entryPoint[''"]?\s*:\s*[''"]?sh\b') 'Task does not run sh'
    Equal ([regex]::Matches($text, '(?m)(?:^\s*-\s*cmd\s*:|"cmd"\s*:)').Count) 1
    Assert ($text.Contains('sha256sum') -and $text.Contains('/usr/local/bin/vlite-server')) 'Task hashes another binary'
    Assert (-not $text.Contains('VLITE_S8_BINARY_SHA256=')) 'Task contains its own marker'
}
foreach ($bad in @('', 'a;echo', 'bad.azurecr.io', 'a/b', ('a' * 51), '-bad')) {
    Check "task registry grammar [$bad]" { Refuses { Get-VLiteS8BinaryHashTask $bad 'vlite-s8' ('sha256:' + $script:Binary) } }
}
foreach ($bad in @('', 'UPPER', '../image', 'team//image', 'image:tag', 'image;echo', '/image')) {
    Check "task repository grammar [$bad]" { Refuses { Get-VLiteS8BinaryHashTask 'vhas8racr' $bad ('sha256:' + $script:Binary) } }
}
foreach ($bad in @($script:Binary, ('sha256:' + ('A' * 64)), ('sha256:' + ('a' * 63)), ('sha512:' + $script:Binary))) {
    Check "task digest grammar [$bad]" { Refuses { Get-VLiteS8BinaryHashTask 'vhas8racr' 'vlite-s8' $bad } }
}
Check 'one successful marker amid ordinary task output' {
    Equal (Read-VLiteS8BinaryHash -Status 'Succeeded' -Log "task start`r`nVLITE_S8_BINARY_SHA256=$script:Binary`r`ntask done") $script:Binary
}
foreach ($log in @('', 'task only', "VLITE_S8_BINARY_SHA256=$script:Binary`nVLITE_S8_BINARY_SHA256=$script:Binary",
    ('VLITE_S8_BINARY_SHA256=' + ('A' * 64)), ('VLITE_S8_BINARY_SHA256=' + ('a' * 63)),
    ('VLITE_S8_BINARY_SHA256=' + ('a' * 65)), ('VLITE_S8_BINARY_SHA256=' + ('g' * 64)),
    "VLITE_S8_BINARY_SHA256=$script:Binary extra", 'VLITE_S8_BINARY_SHA256=',
    "prefix VLITE_S8_BINARY_SHA256=$script:Binary", "VLITE_S8_BINARY_SHA256=$script:Binary`nVLITE_S8_BINARY_SHA256=bad")) {
    Check "marker refusal $([array]::IndexOf(@('', 'task only'), $log)) [$log] (K18,K19)" {
        Refuses { Read-VLiteS8BinaryHash -Status 'Succeeded' -Log $log }
    }
}
foreach ($status in @('', 'Failed', 'Running', 'Queued', 'Canceled', 'TimedOut', 'succeeded', $script:Sentinel)) {
    Check "marker status [$status] (K20)" { Refuses { Read-VLiteS8BinaryHash -Status $status -Log "VLITE_S8_BINARY_SHA256=$script:Binary" } }
}
Check 'platform linux/amd64 maps Rust architecture (K21)' {
    $platform = Get-VLiteS8CapacityPlatform 'linux/amd64'
    Equal $platform.os 'linux'
    Equal $platform.architecture 'x86_64'
}
foreach ($platform in @('', 'linux/arm64', 'linux/x86_64', 'windows/amd64', 'LINUX/AMD64', 'linux/amd64/v2')) {
    Check "platform refuses [$platform] (K21)" { Refuses { Get-VLiteS8CapacityPlatform $platform } }
}

Check 'measurement exact line SHA excludes log terminators and blank lines' {
    $line = Json (Measurement-Document)
    $measurement = Read-MeasurementText "`r`n$line`r`n`r`n"
    Equal $measurement.measurement_sha256 (Hash $script:Utf8.GetBytes($line))
    Equal $measurement.platform.binary_sha256 $script:Binary
    Equal $measurement.volume.measured 'parent'
}
Check 'measurement SHA preserves whitespace belonging to the manifest line' {
    $line = '  ' + (Json (Measurement-Document)) + ' '
    Equal (Read-MeasurementText $line).measurement_sha256 (Hash $script:Utf8.GetBytes($line))
}
foreach ($measured in @('root', 'parent')) {
    Check "measurement admits [$measured]" {
        $doc = Measurement-Document; $doc.volume.measured = $measured
        Equal (Read-Measurement $doc).volume.measured $measured
    }
}
$filesystemMatch = [regex]::Match($capacitySource, '(?s)fn native_filesystem\(root:.*?Ok\(match magic \{(.*?)\}\)')
Check 'filesystem spelling source extraction' {
    Assert $filesystemMatch.Success 'Cannot find Linux filesystem table'
    Assert ($filesystemMatch.Groups[1].Value -match 'format!\("0x\{magic:x\}"\)') 'Unknown filesystem format changed'
    $names = @([regex]::Matches($filesystemMatch.Groups[1].Value, '=>\s*"([^"]+)"\.into\(\)') | ForEach-Object { $_.Groups[1].Value })
    Equal ($names -join ',') 'ext4,xfs,tmpfs,overlay,btrfs'
}
$filesystems = @([regex]::Matches($filesystemMatch.Groups[1].Value, '=>\s*"([^"]+)"\.into\(\)') | ForEach-Object { $_.Groups[1].Value })
foreach ($filesystem in @($filesystems) + @('0x1234abcd')) {
    Check "measurement product filesystem [$filesystem]" {
        $doc = Measurement-Document; $doc.platform.filesystem = $filesystem
        Equal (Read-Measurement $doc).platform.filesystem $filesystem
    }
}
foreach ($filesystem in @('', 'EXT4', '0xABC', '0x', 'ntfs', '0X123', $script:Sentinel)) {
    Check "measurement refuses filesystem [$filesystem]" {
        $doc = Measurement-Document; $doc.platform.filesystem = $filesystem
        Refuses { Read-Measurement $doc }
    }
}
foreach ($pair in @(@('platform.binary_sha256', ('b' * 64)), @('platform.os', 'windows'),
    @('platform.architecture', 'amd64'), @('platform.binary_sha256', ('A' * 64)),
    @('schema', 'wrong'), @('volume.measured', 'ancestor'))) {
    Check "measurement Q1/schema/enum [$($pair[0])=$($pair[1])] (K22)" {
        $doc = Measurement-Document; Set-Field $doc $pair[0] $pair[1]
        Refuses { Read-Measurement $doc }
    }
}
foreach ($text in @('', "`r`n", '{}', '[]', 'null', '{', '{"schema":}', '{"schema":"x",}',
    ((Json (Measurement-Document)) + "`n" + (Json (Measurement-Document))), ('noise' + "`n" + (Json (Measurement-Document))))) {
    Check "measurement malformed or multi-line [$text]" { Refuses { Read-MeasurementText $text } }
}
$measurementFields = @('schema', 'platform', 'volume', 'platform.os', 'platform.architecture', 'platform.filesystem',
    'platform.binary_sha256', 'volume.measured', 'volume.total_bytes', 'volume.available_bytes', 'volume.total_inodes', 'volume.available_inodes')
foreach ($field in $measurementFields) {
    Check "measurement missing [$field]" {
        $doc = Measurement-Document; Remove-Field $doc $field
        Refuses { Read-Measurement $doc }
    }
    Check "measurement null [$field]" {
        $doc = Measurement-Document; Set-Field $doc $field $null
        Refuses { Read-Measurement $doc }
    }
    Check "measurement duplicate [$field]" {
        $text = Json (Measurement-Document); $key = $field.Split('.')[-1]
        $text = $text.Replace(('"' + $key + '":'), ('"' + $key + '":null,"' + $key + '":'))
        Refuses { Read-MeasurementText $text }
    }
}
foreach ($scope in @('', 'platform', 'volume')) {
    Check "measurement unknown key [$scope] (K23)" {
        $doc = Measurement-Document
        if ($scope) { $doc[$scope]['unrecognized'] = $script:Sentinel } else { $doc['unrecognized'] = $script:Sentinel }
        Refuses { Read-Measurement $doc }
    }
}
foreach ($field in @('schema', 'platform', 'volume', 'platform.os', 'platform.architecture',
    'platform.filesystem', 'platform.binary_sha256', 'volume.measured')) {
    foreach ($value in @(@(), 1, $true)) {
        Check "measurement nonstring/nonobject [$field=$(Json $value)]" {
            $doc = Measurement-Document; Set-Field $doc $field $value
            Refuses { Read-Measurement $doc }
        }
    }
}
Check 'measurement escaped duplicate key' {
    $text = (Json (Measurement-Document)).Replace('"schema":', '"\u0073chema":"x","schema":')
    Refuses { Read-MeasurementText $text }
}

$recordFields = @('schema', 'measurement_profile_id', 'budget_bytes', 'overhead_bytes', 'free_reserve_bytes',
    'largest_spool_bytes', 'restore_envelope', 'restore_envelope.max_database_bytes', 'restore_envelope.max_bundle_bytes',
    'restore_envelope.max_replay_segment_bytes', 'restore_envelope.max_restored_bytes',
    'restore_envelope.additional_peak_bytes', 'restore_envelope.additional_peak_inodes')
Check 'approved record preserves schema field names and values' {
    $record = Read-Record
    Equal $record.schema 'vlite.s8-capacity-record/1'
    Equal $record.budget_bytes '1073741824'
    Equal $record.restore_envelope.max_restored_bytes '23'
}
Check 'record approval hashes original bytes, not reserialized JSON' {
    $text = " `n" + (Json (Record-Document)) + "`n"
    Equal (Read-RecordText $text).budget_bytes '1073741824'
    $bytes = $script:Utf8.GetBytes($text)
    $otherHash = Hash $script:Utf8.GetBytes($text.Trim())
    Refuses { Read-VLiteS8CapacityRecord -Bytes $bytes -ApprovedSha256 $otherHash }
}
Check 'record approval mismatch (K24)' {
    $bytes = $script:Utf8.GetBytes((Json (Record-Document)))
    Refuses { Read-VLiteS8CapacityRecord -Bytes $bytes -ApprovedSha256 ('0' * 64) }
}
foreach ($approved in @('', ('A' * 64), ('a' * 63), $script:Sentinel)) {
    Check "record approval grammar [$approved]" {
        $bytes = $script:Utf8.GetBytes((Json (Record-Document)))
        Refuses { Read-VLiteS8CapacityRecord $bytes $approved }
    }
}
foreach ($field in $recordFields) {
    Check "record missing [$field]" {
        $doc = Record-Document; Remove-Field $doc $field
        Refuses { Read-Record $doc }
    }
    Check "record null [$field]" {
        $doc = Record-Document; Set-Field $doc $field $null
        Refuses { Read-Record $doc }
    }
    Check "record duplicate [$field]" {
        $key = $field.Split('.')[-1]; $text = Json (Record-Document)
        $text = $text.Replace(('"' + $key + '":'), ('"' + $key + '":null,"' + $key + '":'))
        Refuses { Read-RecordText $text }
    }
}
foreach ($scope in @('', 'restore_envelope')) {
    Check "record unknown key [$scope]" {
        $doc = Record-Document
        if ($scope) { $doc[$scope]['unrecognized'] = $script:Sentinel } else { $doc['unrecognized'] = $script:Sentinel }
        Refuses { Read-Record $doc }
    }
}
foreach ($field in @('schema', 'measurement_profile_id', 'restore_envelope')) {
    foreach ($value in @(@(), 1, $true)) {
        Check "record nonstring/nonobject [$field=$(Json $value)]" {
            $doc = Record-Document; Set-Field $doc $field $value
            Refuses { Read-Record $doc }
        }
    }
}
foreach ($kind in @('record', 'measurement')) {
    Check "$kind case-alias duplicate refuses" {
        if ($kind -eq 'record') { $doc = Record-Document } else { $doc = Measurement-Document }
        $text = (Json $doc).Replace('"schema":', '"SCHEMA":"x","schema":')
        if ($kind -eq 'record') { Refuses { Read-RecordText $text } } else { Refuses { Read-MeasurementText $text } }
    }
    Check "$kind case-renamed key refuses" {
        if ($kind -eq 'record') { $doc = Record-Document } else { $doc = Measurement-Document }
        $text = (Json $doc).Replace('"schema":', '"SCHEMA":')
        if ($kind -eq 'record') { Refuses { Read-RecordText $text } } else { Refuses { Read-MeasurementText $text } }
    }
    foreach ($syntax in @('bom', 'comment', 'single-quote')) {
        Check "$kind strict JSON refuses [$syntax]" {
            if ($kind -eq 'record') { $doc = Record-Document } else { $doc = Measurement-Document }
            $text = Json $doc
            switch ($syntax) {
                'bom' { $text = [string][char]0xfeff + $text }
                'comment' { $text += ' /* not JSON */' }
                'single-quote' { $text = $text.Replace('"schema"', "'schema'") }
            }
            if ($kind -eq 'record') { Refuses { Read-RecordText $text } } else { Refuses { Read-MeasurementText $text } }
        }
    }
}
foreach ($profile in @('', ('a' * 129), 'a/b', 'a b', "a`nb", ($script:Sentinel + '/'), 's7-harness-fixture',
    'S7-HARNESS-FIXTURE-v1', 's7-harness-fixture-custom', 's8-fixture', 'S8-FiXtUrE-production')) {
    Check "record profile grammar/prefix [$profile] (K25)" {
        $doc = Record-Document; $doc.measurement_profile_id = $profile
        Refuses { Read-Record $doc }
    }
}
foreach ($profile in @('a', ('a' * 128), 'Production_1.2-3', 'xs8-fixture-approved', 's7-harness-fix-approved')) {
    Check "record legitimate profile [$profile]" {
        $doc = Record-Document; $doc.measurement_profile_id = $profile
        Equal (Read-Record $doc).measurement_profile_id $profile
    }
}
# Owner review: no product test profile of this checkout names an approved measurement, in any case, and
# not even on the offline fixture path; one character more makes a legitimate ID again.
Check 'record refuses every product test profile of this checkout, in any case and on both paths' {
    foreach ($profile in @(Get-SuiteProductProfiles $CheckoutRoot)) {
        Assert ($profile -is [string]) 'A product test profile is not one string'
        # The grammar and the fixture prefixes refuse such an ID first, on the approved path.
        if ($profile -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z' -or $profile -match '\A(?:s7-harness-fixture|s8-fixture)') { continue }
        foreach ($variant in @($profile, $profile.ToUpperInvariant(), $profile.ToLowerInvariant())) {
            $doc = Record-Document; $doc.measurement_profile_id = $variant
            Equal (Get-Refusal { Read-Record $doc }) 's8_capacity_refused: measurement_profile_id product test'
            Equal (Get-Refusal { Measure-VLiteS8CapacityBudget -Record $doc -Rows @() }) 's8_capacity_refused: measurement_profile_id product test'
        }
    }
}
Check 'record admits one character more than a product test profile' {
    $profiles = @(Get-SuiteProductProfiles $CheckoutRoot)
    foreach ($profile in $profiles) {
        Assert ($profile -is [string]) 'A product test profile is not one string'
        $near = $profile + 'x'
        if ($near -cnotmatch '\A[A-Za-z0-9._-]{1,128}\z' -or $near -match '\A(?:s7-harness-fixture|s8-fixture)' -or
            $profiles -icontains $near) { continue }
        $doc = Record-Document; $doc.measurement_profile_id = $near
        Equal (Read-Record $doc).measurement_profile_id $near
    }
}
foreach ($profile in @('measured-profile', 'MEASURED-PROFILE')) {
    Check "record refuses S6's writer_profile fixture [$profile]" {
        $doc = Record-Document; $doc.measurement_profile_id = $profile
        Equal (Get-Refusal { Read-Record $doc }) 's8_capacity_refused: measurement_profile_id product test'
        Equal (Get-Refusal { Measure-VLiteS8CapacityBudget -Record $doc -Rows @() }) 's8_capacity_refused: measurement_profile_id product test'
    }
}
foreach ($text in @('', '{', '[]', 'null', '{"schema":}', '{"schema":"x",}',
    ((Json (Record-Document)) + '{}'), ((Json (Record-Document)).Replace('"schema":', '"\u0073chema":"x","schema":')))) {
    Check "record malformed JSON [$text]" { Refuses { Read-RecordText $text } }
}
Check 'record invalid UTF-8 bytes refuse without input leak' {
    $bytes = [byte[]]@(123, 34, 120, 34, 58, 34, 255, 34, 125)
    Refuses { Read-VLiteS8CapacityRecord $bytes (Hash $bytes) }
}
foreach ($path in @('budget_bytes', 'overhead_bytes', 'free_reserve_bytes', 'largest_spool_bytes',
    'restore_envelope.max_database_bytes', 'restore_envelope.max_bundle_bytes', 'restore_envelope.max_replay_segment_bytes',
    'restore_envelope.max_restored_bytes', 'restore_envelope.additional_peak_bytes', 'restore_envelope.additional_peak_inodes',
    'volume.total_bytes', 'volume.available_bytes', 'volume.total_inodes', 'volume.available_inodes')) {
    foreach ($lexeme in @('-1', '+1', '01', '-0', '1.0', '1e0', '1E+1', '"1"', 'true', '[]', '{}', '18446744073709551616')) {
        Check "exact u64 token [$path=$lexeme]" {
            $isVolume = $path.StartsWith('volume.')
            if ($isVolume) { $doc = Measurement-Document } else { $doc = Record-Document }
            $key = $path.Split('.')[-1]
            $text = [regex]::Replace((Json $doc), ('"' + $key + '":\d+'), ('"' + $key + '":' + $lexeme))
            if ($isVolume) { Refuses { Read-MeasurementText $text } } else { Refuses { Read-RecordText $text } }
        }
    }
}
foreach ($value in @('9007199254740993', '18446744073709551615')) {
    Check "record exact large u64 [$value]" {
        $doc = Record-Document; $doc.free_reserve_bytes = [decimal]::Parse($value)
        Equal (Read-Record $doc).free_reserve_bytes $value
    }
    Check "measurement exact large u64 [$value]" {
        $doc = Measurement-Document; $doc.volume.total_bytes = [decimal]::Parse($value)
        Equal (Read-Measurement $doc).volume.total_bytes $value
    }
}
foreach ($pair in @(@('schema', 'wrong'), @('budget_bytes', 0), @('restore_envelope.additional_peak_inodes', 0),
    @('restore_envelope.max_restored_bytes', 10), @('overhead_bytes', 2097151),
    @('overhead_bytes', 1048576), @('restore_envelope.additional_peak_bytes', 67108912),
    @('restore_envelope.additional_peak_bytes', 49), @('restore_envelope.additional_peak_bytes', 67108895))) {
    Check "record bound [$($pair[0])=$($pair[1])] (K10,K11,K12)" {
        $doc = Record-Document; Set-Field $doc $pair[0] $pair[1]
        Refuses { Read-Record $doc }
    }
}
Check 'record overhead and envelope exact floors admitted' {
    $record = Read-Record
    Equal $record.overhead_bytes '2097152'
    Equal $record.restore_envelope.additional_peak_bytes '67108913'
}
foreach ($field in @('max_database_bytes', 'max_bundle_bytes', 'max_replay_segment_bytes')) {
    Check "record envelope intermediate overflow [$field]" {
        $doc = Record-Document; $doc.restore_envelope[$field] = $script:Max
        $doc.restore_envelope.max_restored_bytes = $script:Max
        $doc.restore_envelope.additional_peak_bytes = $script:Max
        Refuses { Read-Record $doc }
    }
}
Check 'record envelope multiplication overflow before margin' {
    $doc = Record-Document
    $doc.restore_envelope.max_database_bytes = [decimal]9223372036854775808
    $doc.restore_envelope.max_replay_segment_bytes = [decimal]0
    $doc.restore_envelope.max_bundle_bytes = [decimal]0
    $doc.restore_envelope.max_restored_bytes = $script:Max
    $doc.restore_envelope.additional_peak_bytes = $script:Max
    Refuses { Read-Record $doc }
}
Check 'record envelope margin addition overflow' {
    $doc = Record-Document
    $doc.restore_envelope.max_bundle_bytes = $script:Max - 36
    $doc.restore_envelope.additional_peak_bytes = $script:Max
    Refuses { Read-Record $doc }
}

foreach ($case in @(
    @('N0 (K3)', '0', '0', '0', '0'),
    @('N2 checkpoint (K5)', '0', '1', '0', '131072'),
    @('N5 snapshot (K4)', '1', '0', '0', '327680'),
    @('N16 (K2)', '2', '3', '0', '1048576'),
    @('N17', '3', '1', '0', '17891328'),
    @('failed only (K1)', '0', '0', '1', '16842752'),
    @('N16 plus two failed (K1)', '2', '3', '2', '34734080'),
    @('N17 plus failed', '3', '1', '1', '34734080')
)) {
    Check "journal $($case[0])" {
        Equal (Get-VLiteS8JournalBytes -Snapshots $case[1] -Checkpoints $case[2] -FailedAppends $case[3]) $case[4]
    }
}
foreach ($field in @('Snapshots', 'Checkpoints', 'FailedAppends')) {
    foreach ($value in @('', '-1', '+1', '01', '1.0', '1e2', '18446744073709551616', '18446744073709551615')) {
        Check "journal invalid/overflow [$field=$value]" {
            $arguments = @{ Snapshots = '0'; Checkpoints = '0'; FailedAppends = '0' }; $arguments[$field] = $value
            Refuses { Get-VLiteS8JournalBytes @arguments }
        }
    }
}

Check 'budget all terms equality and exact requirement (K6,K7,K9)' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]86638715
    # U0=23, E=67108913, (S+1)L=51, H=2097152, J=17432576.
    $result = Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @((Writer-Row))
    Equal @($result.Rows).Count 1
    Equal $result.Rows[0].required_bytes '86638715'
    Equal (Binding-Id $result.BindingRow) 'writer-row'
}
Check 'budget all terms one byte short (K6,K9)' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]86638714
    Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @((Writer-Row)) }
}
foreach ($term in @('U0', 'E', 'S', 'L', 'H', 'snapshots', 'checkpoints', 'failedAppends')) {
    Check "budget independent term [$term] equality and one byte short" {
        $doc = Record-Document; $row = Writer-Row
        switch ($term) {
            'U0' { $doc.restore_envelope.max_restored_bytes += 1 }
            'E' { $doc.restore_envelope.additional_peak_bytes += 1 }
            'S' { $row.retainedSpools = '3' }
            'L' { $doc.largest_spool_bytes += 1 }
            'H' { $doc.overhead_bytes += 1 }
            'snapshots' { $row.snapshots = '2' }
            'checkpoints' { $row.checkpoints = '3' }
            'failedAppends' { $row.failedAppends = '2' }
        }
        $n = 5 * [decimal]$row.snapshots + 2 * [decimal]$row.checkpoints
        $rotations = [decimal]::Ceiling($n / 16) - 1
        if ($rotations -lt 0) { $rotations = [decimal]0 }
        $j = ($n + [decimal]$row.failedAppends) * 65536 + ($rotations + [decimal]$row.failedAppends) * 16777216
        $need = $doc.restore_envelope.max_restored_bytes + $doc.restore_envelope.additional_peak_bytes +
            ([decimal]$row.retainedSpools + 1) * $doc.largest_spool_bytes + $doc.overhead_bytes + $j
        $doc.budget_bytes = $need
        $result = Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @($row)
        Equal $result.Rows[0].required_bytes $need
        $doc.budget_bytes = $need - 1
        Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @($row) }
    }
}
Check 'budget exact above 2^53 equality and adjacent refusal (K8)' {
    $doc = Record-Document; $row = Writer-Row
    $doc.restore_envelope.max_restored_bytes = [decimal]9007199254740993
    $doc.budget_bytes = [decimal]9007199341379685
    $result = Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @($row)
    Equal $result.Rows[0].required_bytes '9007199341379685'
    $doc.budget_bytes -= 1
    Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @($row) }
}
foreach ($term in @('U0', 'E', 'S', 'L', 'H', 'J')) {
    Check "budget overflow [$term]" {
        $doc = Record-Document; $row = Writer-Row; $doc.budget_bytes = $script:Max
        switch ($term) {
            'U0' { $doc.restore_envelope.max_restored_bytes = $script:Max }
            'E' { $doc.restore_envelope.additional_peak_bytes = $script:Max }
            'S' { $row.retainedSpools = '18446744073709551615' }
            'L' { $doc.largest_spool_bytes = $script:Max }
            'H' { $doc.overhead_bytes = $script:Max }
            'J' { $row.failedAppends = '1099511627776' }
        }
        $record = Read-Record $doc
        Refuses { Measure-VLiteS8CapacityBudget -Record $record -Rows @($row) }
    }
}
foreach ($field in @('retainedSpools', 'snapshots', 'checkpoints', 'failedAppends')) {
    Check "writer row missing [$field]" {
        $row = Writer-Row; $row.Remove($field)
        Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($row) }
    }
    foreach ($value in @($null, '-1', '1.0', '1e0', '18446744073709551616')) {
        Check "writer row invalid [$field=$value]" {
            $row = Writer-Row; $row[$field] = $value
            Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($row) }
        }
    }
}
Check 'nonwriter rows ignored even without counts; no binding row' {
    $result = Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @(
        @{ id = 'driver'; apps = @('gw', 'drv') }, @{ id = 'lookalike'; apps = @('w01', 'not-w1') })
    Equal @($result.Rows).Count 0
    Assert ($null -eq $result.BindingRow) 'Nonwriter row bound the file'
}
# Ruling 6 phase 1 review: a row without apps, or with a null apps, is skipped as before, not an error.
foreach ($other in @(@{ id = 'no-apps' }, @{ id = 'null-apps'; apps = $null })) {
    Check "a row without apps is skipped and a w0 row still budgets [$($other.id)]" {
        $result = Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($other, (Writer-Row))
        Equal @($result.Rows).Count 1
        Equal $result.Rows[0].id 'writer-row'
        Equal (Binding-Id $result.BindingRow) 'writer-row'
    }
}
Check 'empty rows yield empty requirements and null binding' {
    $result = Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @()
    Equal @($result.Rows).Count 0
    Assert ($null -eq $result.BindingRow) 'Empty scenarios have a binding row'
}
Check 'largest writer requirement binds, not input order' {
    $low = Writer-Row; $low.id = 'low'; $low.apps = @('w0')
    $high = Writer-Row; $high.id = 'high'; $high.apps = @('w0'); $high.snapshots = '20'
    $middle = Writer-Row; $middle.id = 'middle'; $middle.retainedSpools = '3'
    $result = Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($low, $high, @{ apps = @('drv') }, $middle)
    Equal @($result.Rows).Count 3
    Equal (Binding-Id $result.BindingRow) 'high'
    Equal $result.Rows[0].id 'low'
    Equal $result.Rows[2].id 'middle'
}
# Decision 35(h): w1 is deferred, so w0 is the one writer whose rows are budgeted, and a row that
# uses w1 refuses rather than being budgeted or skipped.
foreach ($apps in @(@('w1'), @('w0', 'w1'), @('gw', 'w1'))) {
    Check "a writer row using the deferred w1 refuses [$($apps -join ',')]" {
        $row = Writer-Row; $row.apps = $apps
        Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($row) }
    }
}

foreach ($tier in @(@('0.01', '1073741824'), @('0.25', '1073741824'), @('0.26', '2147483648'),
    @('0.5', '2147483648'), @('0.50', '2147483648'), @('0.51', '4294967296'),
    @('1', '4294967296'), @('1.00', '4294967296'), @('1.01', '8589934592'), @('4', '8589934592'))) {
    Check "volume CPU [$($tier[0])] allotment equality and plus one (K13,K15)" {
        $doc = Record-Document; $doc.budget_bytes = [decimal]::Parse($tier[1]) - $doc.free_reserve_bytes
        $record = Read-Record $doc; $measurement = Read-Measurement
        Equal @(Assert-VLiteS8CapacityVolume -Record $record -Measurement $measurement -Cpu $tier[0]).Count 0
        $doc.budget_bytes += 1
        Refuses { Assert-VLiteS8CapacityVolume -Record (Read-Record $doc) -Measurement $measurement -Cpu $tier[0] }
    }
}
foreach ($cpu in @('', '0', '0.00', '-0.25', '+0.25', '.25', '1.', '0.251', '1e0', '4.01', '5', 'NaN', ' 0.5', '0,5', $script:Sentinel)) {
    Check "CPU grammar [$cpu]" {
        Refuses { Assert-VLiteS8CapacityVolume -Record (Read-Record) -Measurement (Read-Measurement) -Cpu $cpu }
    }
}
Check 'volume C plus reserve available equality and one byte short (K14)' {
    $doc = Record-Document; $observed = Measurement-Document
    $observed.volume.available_bytes = $doc.budget_bytes + $doc.free_reserve_bytes
    Equal @(Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4').Count 0
    $observed.volume.available_bytes -= 1
    Refuses { Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4' }
}
Check 'volume E plus reserve independent equality and one byte short (K16)' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]1; $observed = Measurement-Document
    $observed.volume.available_bytes = $doc.restore_envelope.additional_peak_bytes + $doc.free_reserve_bytes
    Equal @(Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4').Count 0
    $observed.volume.available_bytes -= 1
    Refuses { Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4' }
}
# S2's live measurement of ACA's EmptyDir at /data: statvfs there is the node disk (about 20 GB, shared with
# the overlay's upper layer), not the CPU tier's allotment, so the restore peak is bounded by the allotment
# itself, not only through the writer rows' budget.
foreach ($tier in @(@('0.25', '1073741824'), @('0.5', '2147483648'), @('1', '4294967296'), @('4', '8589934592'))) {
    Check "volume E plus reserve bounded by the CPU [$($tier[0])] allotment while the node has room" {
        $doc = Record-Document; $doc.budget_bytes = [decimal]1
        $observed = Measurement-Document
        $observed.volume.total_bytes = [decimal]21474836480; $observed.volume.available_bytes = [decimal]21474836480
        $doc.restore_envelope.additional_peak_bytes = [decimal]::Parse($tier[1]) - $doc.free_reserve_bytes
        Equal @(Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) $tier[0]).Count 0
        $doc.restore_envelope.additional_peak_bytes += 1
        RefusesWith { Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) $tier[0] } 's8_capacity_refused: restore volume fit'
    }
}
# Phase 2 admits a capacity file only after both checks pass for one record and measurement: neither implies the
# other. A writer row over its budget refuses although the record fits the volume, and a volume without room refuses
# although every writer row fits its budget.
Check 'a writer row one byte over its budget refuses while the volume fits' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]86638714
    $record = Read-Record $doc; $measurement = Read-Measurement
    Equal @(Assert-VLiteS8CapacityVolume -Record $record -Measurement $measurement -Cpu '0.5').Count 0
    RefusesWith { Measure-VLiteS8CapacityBudget -Record $record -Rows @((Writer-Row)) } 's8_capacity_refused: writer row budget'
}
Check 'a volume one byte short refuses while every writer row fits its budget' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]86638715
    $observed = Measurement-Document; $observed.volume.available_bytes = $doc.budget_bytes + $doc.free_reserve_bytes - 1
    $record = Read-Record $doc
    Equal (Binding-Id (Measure-VLiteS8CapacityBudget -Record $record -Rows @((Writer-Row))).BindingRow) 'writer-row'
    RefusesWith { Assert-VLiteS8CapacityVolume -Record $record -Measurement (Read-Measurement $observed) -Cpu '0.5' } 's8_capacity_refused: budget volume fit'
}
Check 'volume inodes independent equality and one inode short (K17)' {
    $doc = Record-Document; $observed = Measurement-Document
    $observed.volume.available_inodes = $doc.restore_envelope.additional_peak_inodes
    Equal @(Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4').Count 0
    $observed.volume.available_inodes -= 1
    Refuses { Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement $observed) '4' }
}
foreach ($term in @('C', 'E')) {
    Check "volume checked sum overflow [$term+reserve]" {
        $doc = Record-Document
        if ($term -eq 'C') { $doc.budget_bytes = $script:Max } else { $doc.restore_envelope.additional_peak_bytes = $script:Max }
        Refuses { Assert-VLiteS8CapacityVolume (Read-Record $doc) (Read-Measurement) '4' }
    }
}

Check 'golden independently composed UTF8 bytes, SHA, order, size and newline (K26,K27)' {
    $doc = Record-Document; $doc.measurement_profile_id = 's8-fixture-golden'
    $measurement = Read-Measurement
    $output = ConvertTo-VLiteS8CapacityFile -Record $doc -Measurement $measurement -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') -AllowFixture
    $manifestHash = Hash $script:Utf8.GetBytes((Json (Measurement-Document)))
    # Independently calculated with Python json.dumps(separators=(',', ':')) and hashlib.
    Equal $manifestHash '479c51c3bd408ecf3b0c860012f0283e2b1feb4a4b9bf3c52ff78686bc657e82'
    $expected = '{"schema":"vlite.writer-image-capacity/1","writer_profile":"disposable-v1","measurement_profile_id":"s8-fixture-golden","measurement_sha256":"' +
        $manifestHash + '","platform":{"os":"linux","architecture":"x86_64","filesystem":"ext4","binary_sha256":"' +
        $script:Binary + '"},"budget_bytes":1073741824,"overhead_bytes":2097152,"free_reserve_bytes":1024,"restore_envelope":{"max_database_bytes":11,"max_bundle_bytes":13,"max_replay_segment_bytes":7,"max_restored_bytes":23,"additional_peak_bytes":67108913,"additional_peak_inodes":19}}' + "`n"
    $expectedBytes = $script:Utf8.GetBytes($expected)
    Assert ($output.Bytes -is [byte[]]) 'Encoder did not return byte[]'
    Equal ([Convert]::ToBase64String($output.Bytes)) ([Convert]::ToBase64String($expectedBytes))
    Equal $output.Sha256 (Hash $expectedBytes)
    Equal $output.Sha256 '1dc90096c2e99459b46215de1352da6c342f296a23fbf1cabc4b3ca0e776d674'
    Equal $output.Bytes.Length 620
    Assert ($output.Bytes.Length -le (Rust-Constant $capacitySource 'MAX_CAPACITY_FILE_BYTES')) 'Output exceeds Rust size limit'
    Assert ($output.Bytes[0] -eq 123) 'Output BOM or prefix'
    Equal $output.Bytes[-1] 10
    Assert ($output.Bytes[-2] -ne 10) 'More than one terminal LF'
}
Check 'live encoder uses measured filesystem/binary, not platform argument' {
    $observed = Measurement-Document; $observed.platform.filesystem = 'xfs'
    $measurement = Read-Measurement $observed
    $platform = Get-VLiteS8CapacityPlatform 'linux/amd64'
    $output = ConvertTo-VLiteS8CapacityFile -Record (Read-Record) -Measurement $measurement -Platform $platform
    $text = $script:Utf8.GetString($output.Bytes)
    Assert ($text.Contains('"filesystem":"xfs"')) 'Encoder did not copy measured filesystem'
    Assert ($text.Contains('"binary_sha256":"' + $script:Binary + '"')) 'Encoder lost measured binary'
    Equal $output.Sha256 (Hash $output.Bytes)
}
foreach ($excess in @(0, 1)) {
    Check "live encoder output size at Rust limit plus [$excess]" {
        $doc = Record-Document
        $limit = [int](Rust-Constant $capacitySource 'MAX_CAPACITY_FILE_BYTES')
        # All other output fields have fixed ASCII widths; the measurement hash is always 64 bytes.
        $withoutFilesystem = 620 + $doc.measurement_profile_id.Length - 's8-fixture-golden'.Length - 'ext4'.Length
        $observed = Measurement-Document
        $observed.platform.filesystem = '0x' + ('a' * ($limit + $excess - $withoutFilesystem - 2))
        $measurement = Read-Measurement $observed
        $record = Read-Record $doc
        $platform = Get-VLiteS8CapacityPlatform 'linux/amd64'
        if ($excess -eq 0) {
            $output = ConvertTo-VLiteS8CapacityFile -Record $record -Measurement $measurement -Platform $platform
            Equal $output.Bytes.Length $limit
            Equal $output.Sha256 (Hash $output.Bytes)
        } else {
            Refuses { ConvertTo-VLiteS8CapacityFile -Record $record -Measurement $measurement -Platform $platform }
        }
    }
}
Check 'live encoder rejects unvalidated record even when otherwise valid' {
    Refuses { ConvertTo-VLiteS8CapacityFile -Record (Record-Document) -Measurement (Read-Measurement) -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
}
Check 'live encoder rejects fixture record without explicit golden escape hatch (K25)' {
    $doc = Record-Document; $doc.measurement_profile_id = 's8-fixture-golden'
    Refuses { ConvertTo-VLiteS8CapacityFile -Record $doc -Measurement (Read-Measurement) -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
}
Check 'live encoder rejects unvalidated measurement' {
    $measurement = Measurement-Document; $measurement['measurement_sha256'] = 'b' * 64
    Refuses { ConvertTo-VLiteS8CapacityFile -Record (Read-Record) -Measurement $measurement -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
}
foreach ($field in @('schema', 'platform.os', 'platform.architecture', 'platform.filesystem',
    'platform.binary_sha256', 'volume.measured', 'volume.available_bytes', 'volume.available_inodes', 'measurement_sha256')) {
    Check "live encoder rejects measurement modified after validation [$field]" {
        $measurement = Read-Measurement
        if ($field -in @('volume.available_bytes', 'volume.available_inodes')) { Set-Field $measurement $field ([decimal]123) }
        else { Set-Field $measurement $field $script:Sentinel }
        Refuses { ConvertTo-VLiteS8CapacityFile -Record (Read-Record) -Measurement $measurement -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
    }
}
foreach ($pair in @(@('platform.filesystem', 'xfs'), @('platform.binary_sha256', ('b' * 64)),
    @('volume.measured', 'root'), @('volume.total_bytes', [uint64]17179869185),
    @('volume.total_inodes', [uint64]10001), @('measurement_sha256', ('b' * 64)))) {
    Check "live encoder rejects valid-looking measurement change [$($pair[0])]" {
        $measurement = Read-Measurement
        Set-Field $measurement $pair[0] $pair[1]
        Refuses { ConvertTo-VLiteS8CapacityFile -Record (Read-Record) -Measurement $measurement -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
    }
}
Check 'live encoder rejects copied measurement despite identical content' {
    $measurement = ConvertFrom-Json (Json (Read-Measurement))
    Refuses { ConvertTo-VLiteS8CapacityFile -Record (Read-Record) -Measurement $measurement -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
}
foreach ($field in @('measurement_profile_id', 'budget_bytes', 'overhead_bytes', 'free_reserve_bytes', 'largest_spool_bytes',
    'restore_envelope.max_database_bytes', 'restore_envelope.max_bundle_bytes', 'restore_envelope.max_replay_segment_bytes',
    'restore_envelope.max_restored_bytes', 'restore_envelope.additional_peak_bytes', 'restore_envelope.additional_peak_inodes')) {
    Check "live encoder rejects record modified after approval [$field]" {
        $record = Read-Record
        if ($field -eq 'measurement_profile_id') { Set-Field $record $field 'different-approval' }
        else { Set-Field $record $field ([decimal]123456789) }
        Refuses { ConvertTo-VLiteS8CapacityFile -Record $record -Measurement (Read-Measurement) -Platform (Get-VLiteS8CapacityPlatform 'linux/amd64') }
    }
}
foreach ($root in @('/data/writer-images', '/data/a', '/data/A_1.2-3', '/data/.hidden', '/data/...')) {
    Check "root admits [$root]" { Equal @(Assert-VLiteS8ImageRoot -Root $root).Count 0 }
}
foreach ($root in @('', '/data', '/data/', '/data/.', '/data/..', '/data/a/b', '/data/a/', '/data//a',
    '/data/../a', '/other/a', 'data/a', '/DATA/a', '/data/a b', '/data/a\b', "/data/a`n", '/data/a?b', '/data/a%2fb')) {
    Check "root refuses [$root] (K28,K29)" { Refuses { Assert-VLiteS8ImageRoot -Root $root } }
}
# The W1b listing (coordinator ruling, 2026-12-05): Run starts only with a capacity record that the acceptor policy
# (W1b) at candidateSha approves. Each case commits W1b variants to a scratch repository and names a commit.
$script:ListedPath = 'src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json'
# The checkout's own committed W1b, draft or approved: the cases rewrite its status and records, whatever they are, so
# they hold before and after the approval lands.
$script:ListedCommitted = [IO.File]::ReadAllText((Join-Path $CheckoutRoot ($script:ListedPath -replace '/', '\')))
$script:ListedRecord = Hash ($script:Utf8.GetBytes('the approved capacity record'))
function Set-ListedField([string]$Text, [string]$Pattern, [string]$Replacement) {
    # Replaces the one match, so no case reads the committed bytes unchanged by accident (a rewrite of the committed
    # status that matched nothing once left an approved W1b where a case meant a draft).
    $found = [regex]::Matches($Text, $Pattern).Count
    if ($found -ne 1) { throw "listing fixture: $Pattern matched $found times" }
    return [regex]::Replace($Text, $Pattern, $Replacement)
}
# The checkout's W1b as the draft: status draft and P1's placeholder record.
$script:ListedDraft = Set-ListedField (Set-ListedField $script:ListedCommitted '"status":"(?:draft|approved)"' '"status":"draft"') `
    '"approved_records":\[[^\]]*\]' ('"approved_records":["' + ('0' * 64) + '"]')
$script:ListedRefusals = @{
    Sha = 's8_capacity_refused: listing: candidateSha'
    Absent = 's8_capacity_refused: listing: W1b is not a document at candidateSha'
    Size = 's8_capacity_refused: listing: W1b exceeds 65536 bytes'
    Malformed = 's8_capacity_refused: listing: W1b is malformed'
    Draft = 's8_capacity_refused: listing: W1b at candidateSha is not approved'
    Unlisted = 's8_capacity_refused: listing: W1b at candidateSha does not list the capacity record once'
}
function Listed-Policy([string]$Status = 'approved', [string[]]$Records = @($script:ListedRecord)) {
    # The checkout's own W1b with its status and its capacity records replaced, so every case reads the real shape.
    $text = Set-ListedField $script:ListedCommitted '"status":"(?:draft|approved)"' ('"status":"' + $Status + '"')
    $list = @($Records | ForEach-Object { '"' + $_ + '"' }) -join ','
    return (Set-ListedField $text '"approved_records":\[[^\]]*\]' ('"approved_records":[' + $list + ']'))
}
function Get-ListedCommittedRecords {
    # The records the committed W1b lists.
    $list = [regex]::Match($script:ListedCommitted, '"approved_records":\[([^\]]*)\]').Groups[1].Value
    return [string[]]@($list.Split(',') | ForEach-Object { $_.Trim('"') } | Where-Object { $_ })
}
function Invoke-ListedGit([string]$Root, [string[]]$Arguments) {
    # Native stderr must not stop the suite on Windows PowerShell 5.1.
    $ErrorActionPreference = 'Continue'
    $output = @(& git -C $Root -c core.autocrlf=false -c commit.gpgsign=false -c user.name=s8 -c user.email=s8@example.invalid @Arguments 2>&1 | ForEach-Object { [string]$_ })
    if ($LASTEXITCODE -ne 0) { throw "git $($Arguments[0]) failed: $($output -join ' ')" }
    return ($output -join "`n").Trim()
}
function New-ListedRepository([string]$Name) {
    $root = Join-Path $script:ProfileScratch "listed-$Name"
    $null = New-Item -ItemType Directory -Force -Path $root
    $null = Invoke-ListedGit $root @('init', '-q')
    return $root
}
function Set-ListedTree([string]$Root, $Text) {
    # W1b's working-tree file: these exact ASCII bytes (or these bytes, for a byte array), or none for $null.
    $path = Join-Path $Root ($script:ListedPath -replace '/', '\')
    if ($null -eq $Text) { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }; return }
    $null = New-Item -ItemType Directory -Force -Path (Split-Path $path -Parent)
    if ($Text -is [byte[]]) { [IO.File]::WriteAllBytes($path, $Text); return }
    [IO.File]::WriteAllBytes($path, [Text.Encoding]::ASCII.GetBytes($Text))
}
function Commit-Listed([string]$Root, $Text) {
    # Commits W1b as these bytes (or without it, for $null) and returns the commit's full SHA.
    Set-ListedTree $Root $Text
    $null = Invoke-ListedGit $Root @('add', '-A')
    $null = Invoke-ListedGit $Root @('commit', '-q', '--allow-empty', '-m', 'listed')
    return (Invoke-ListedGit $Root @('rev-parse', 'HEAD'))
}
function Test-Listed([string]$Root, [string]$Sha, [string]$Record = $script:ListedRecord) {
    Assert-VLiteS8CapacityListed -CandidateSha $Sha -CapacitySha256 $Record -Repository $Root
}
Check 'listing: an approved W1b at candidateSha that lists the record once admits it' {
    $root = New-ListedRepository 'admit'
    Equal @(Test-Listed $root (Commit-Listed $root (Listed-Policy))).Count 0
    # Other approved records beside it, in the product's strictly ascending order, change nothing.
    $records = [string[]]@((('0' * 63) + '1'), $script:ListedRecord, ('f' * 64))
    Equal @($records | Where-Object { $_ -cmatch '\A[0-9a-f]{64}\z' }).Count 3
    [Array]::Sort($records, [StringComparer]::Ordinal)
    Equal @(Test-Listed $root (Commit-Listed $root (Listed-Policy -Records $records))).Count 0
}
Check 'listing: the draft refuses, by G''s criterion (status is not exactly "approved")' {
    $root = New-ListedRepository 'draft'
    RefusesWith { Test-Listed $root (Commit-Listed $root (Listed-Policy -Status 'draft')) } $script:ListedRefusals.Draft
    # The draft with its placeholder record.
    RefusesWith { Test-Listed $root (Commit-Listed $root $script:ListedDraft) ('0' * 64) } $script:ListedRefusals.Draft
    # The checkout's own committed W1b, by its status: a draft refuses; an approved one admits exactly what it lists.
    $committed = Commit-Listed $root $script:ListedCommitted
    if ($script:ListedCommitted.Contains('"status":"draft"')) {
        RefusesWith { Test-Listed $root $committed ('0' * 64) } $script:ListedRefusals.Draft
    } else {
        Equal $script:ListedCommitted.Contains('"status":"approved"') $true
        foreach ($record in (Get-ListedCommittedRecords)) { Equal @(Test-Listed $root $committed $record).Count 0 }
        RefusesWith { Test-Listed $root $committed $script:ListedRecord } $script:ListedRefusals.Unlisted
    }
    # serde's rename_all = "lowercase": no other spelling of the value, and no other spelling of the key.
    RefusesWith { Test-Listed $root (Commit-Listed $root (Listed-Policy -Status 'Approved')) } $script:ListedRefusals.Draft
    RefusesWith { Test-Listed $root (Commit-Listed $root (Listed-Policy -Status 'approved ')) } $script:ListedRefusals.Draft
    $renamed = (Listed-Policy).Replace('"status":"approved"', '"Status":"approved"')
    RefusesWith { Test-Listed $root (Commit-Listed $root $renamed) } $script:ListedRefusals.Draft
    $dropped = (Listed-Policy).Replace(',"status":"approved"', '')
    RefusesWith { Test-Listed $root (Commit-Listed $root $dropped) } $script:ListedRefusals.Draft
}
Check 'listing: a record W1b doesn''t list exactly once, compared ordinally, refuses' {
    $root = New-ListedRepository 'unlisted'
    foreach ($records in @(@('0' * 64), @($script:ListedRecord, $script:ListedRecord), @($script:ListedRecord.ToUpperInvariant()),
            @($script:ListedRecord.Substring(0, 63)), @($script:ListedRecord + '0'), @())) {
        RefusesWith { Test-Listed $root (Commit-Listed $root (Listed-Policy -Records $records)) } $script:ListedRefusals.Unlisted
    }
    $bare = [regex]::Replace((Listed-Policy), '"approved_records":\[[^\]]*\]', ('"approved_records":"' + $script:ListedRecord + '"'))
    RefusesWith { Test-Listed $root (Commit-Listed $root $bare) } $script:ListedRefusals.Unlisted
    $nested = [regex]::Replace((Listed-Policy), '"approved_records":\[[^\]]*\]', ('"approved_records":[["' + $script:ListedRecord + '"]]'))
    RefusesWith { Test-Listed $root (Commit-Listed $root $nested) } $script:ListedRefusals.Unlisted
    $renamed = (Listed-Policy).Replace('"approved_records":', '"Approved_Records":')
    RefusesWith { Test-Listed $root (Commit-Listed $root $renamed) } $script:ListedRefusals.Unlisted
    $outside = [regex]::Replace((Listed-Policy -Records @('0' * 64)), '"capacity":\{', ('"capacity":{"other":["' + $script:ListedRecord + '"],'))
    RefusesWith { Test-Listed $root (Commit-Listed $root $outside) } $script:ListedRefusals.Unlisted
    $flat = [regex]::Replace((Listed-Policy), '"capacity":\{"approved_records":\[[^\]]*\]\}', ('"capacity":"' + $script:ListedRecord + '"'))
    RefusesWith { Test-Listed $root (Commit-Listed $root $flat) } $script:ListedRefusals.Unlisted
    $capital = (Listed-Policy).Replace('"capacity":', '"Capacity":')
    RefusesWith { Test-Listed $root (Commit-Listed $root $capital) } $script:ListedRefusals.Unlisted
}
Check 'listing: W1b is read at candidateSha, never from the working tree' {
    $root = New-ListedRepository 'tree'
    $draft = Commit-Listed $root (Listed-Policy -Status 'draft')
    Set-ListedTree $root (Listed-Policy)
    RefusesWith { Test-Listed $root $draft } $script:ListedRefusals.Draft
    $approved = Commit-Listed $root (Listed-Policy)
    Set-ListedTree $root (Listed-Policy -Status 'draft')
    Equal @(Test-Listed $root $approved).Count 0
    Set-ListedTree $root $null
    Equal @(Test-Listed $root $approved).Count 0
    # An earlier commit keeps its own W1b.
    RefusesWith { Test-Listed $root $draft } $script:ListedRefusals.Draft
    $unlisted = Commit-Listed $root (Listed-Policy -Records @('0' * 64))
    Set-ListedTree $root (Listed-Policy)
    RefusesWith { Test-Listed $root $unlisted } $script:ListedRefusals.Unlisted
}
Check 'listing: a commit without W1b, an unknown commit or a malformed candidateSha refuses' {
    $root = New-ListedRepository 'absent'
    $empty = Commit-Listed $root $null
    Set-ListedTree $root (Listed-Policy)
    RefusesWith { Test-Listed $root $empty } $script:ListedRefusals.Absent
    RefusesWith { Test-Listed $root ('0' * 40) } $script:ListedRefusals.Absent
    # candidateSha names a commit: a tree that holds W1b is not one.
    $approved = Commit-Listed $root (Listed-Policy)
    RefusesWith { Test-Listed $root (Invoke-ListedGit $root @('rev-parse', "$approved^{tree}")) } $script:ListedRefusals.Absent
    Equal @(Test-Listed $root $approved).Count 0
    foreach ($sha in @('HEAD', $empty.ToUpperInvariant(), $empty.Substring(0, 12), "$empty ", ('g' * 40), '')) {
        RefusesWith { Test-Listed $root $sha } $script:ListedRefusals.Sha
    }
}
# L1-F2 (coordinator, batch 72): the listing's git reads the checkout it is given, whatever GIT_* variable the harness
# inherited (Clear-VLiteS8GitEnvironment, s8-go.ps1). The foreign repository's commit has an approved W1b that lists
# the record, and the checkout does not have that commit. A variable that would lend git the foreign repository or its
# objects must leave the run refused, as it is without one. Every case is recorded before the one assertion.
Check 'L1-F2: the listing reads the checkout it is given, whatever GIT_* variable is inherited' {
    $own = New-ListedRepository 'l1-own'
    $null = Commit-Listed $own (Listed-Policy -Status 'draft')
    $foreign = New-ListedRepository 'l1-foreign'
    $sha = Commit-Listed $foreign (Listed-Policy)
    Equal @(Test-Listed $foreign $sha).Count 0
    $foreignGit = Join-Path $foreign '.git'
    $foreignObjects = Join-Path $foreignGit 'objects'
    $cases = [ordered]@{
        'GIT_DIR' = @{ GIT_DIR = $foreignGit }
        'GIT_DIR with GIT_WORK_TREE' = @{ GIT_DIR = $foreignGit; GIT_WORK_TREE = $foreign }
        'GIT_OBJECT_DIRECTORY' = @{ GIT_OBJECT_DIRECTORY = $foreignObjects }
        'GIT_ALTERNATE_OBJECT_DIRECTORIES' = @{ GIT_ALTERNATE_OBJECT_DIRECTORIES = $foreignObjects }
    }
    if ([int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT) { $cases['git_dir, in lower case'] = @{ git_dir = $foreignGit } }
    $saved = @{}
    foreach ($entry in @([Environment]::GetEnvironmentVariables('Process').GetEnumerator())) {
        $name = [string]$entry.Key
        if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $saved[$name] = [string]$entry.Value }
    }
    foreach ($name in @($saved.Keys)) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') }
    $failures = [Collections.Generic.List[string]]::new()
    try {
        foreach ($case in $cases.Keys) {
            $set = $cases[$case]
            foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, $set[$name], 'Process') }
            $message = ''
            try { $null = Test-Listed $own $sha } catch { $message = $_.Exception.Message }
            finally { foreach ($name in $set.Keys) { [Environment]::SetEnvironmentVariable($name, [NullString]::Value, 'Process') } }
            if (-not [string]::Equals($message, $script:ListedRefusals.Absent, [StringComparison]::Ordinal)) { $failures.Add("${case}: '$message'") }
        }
    } finally {
        foreach ($name in @($saved.Keys)) { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
    }
    Assert ($failures.Count -eq 0) "L1-F2: $($failures -join '; ')"
}
Check 'listing: a malformed or oversized W1b refuses' {
    $root = New-ListedRepository 'malformed'
    foreach ($text in @('', 'not json', '[]', '"approved"', (Listed-Policy).Substring(1), ((Listed-Policy) + '}'),
            ('[' + (Listed-Policy) + ']'),
            (Listed-Policy).Replace('{"approved_records":', '{"approved_records":[],"approved_records":'))) {
        RefusesWith { Test-Listed $root (Commit-Listed $root $text) } $script:ListedRefusals.Malformed
    }
    # A case alias of status that would hide the draft is a duplicate key, not a second field.
    $alias = (Listed-Policy -Status 'draft').Replace('"status":"draft"', '"Status":"approved","status":"draft"')
    RefusesWith { Test-Listed $root (Commit-Listed $root $alias) } $script:ListedRefusals.Malformed
    # serde_json reads UTF-8 strictly: a byte that is not UTF-8 refuses, even inside a string W1b never reads.
    $noted = (Listed-Policy).Replace('"status":"approved"', '"status":"approved","note":"x"')
    $bytes = [Text.Encoding]::ASCII.GetBytes($noted)
    $bytes[$noted.IndexOf('"note":"x"', [StringComparison]::Ordinal) + 8] = 0xFF
    Assert ([Text.Encoding]::ASCII.GetString($bytes).Contains('"note":"?"')) 'the invalid byte is not inside the note'
    RefusesWith { Test-Listed $root (Commit-Listed $root ([byte[]]$bytes)) } $script:ListedRefusals.Malformed
    # policy.rs: a policy over 65536 bytes refuses; at the bound it is read.
    $policy = Listed-Policy
    $pad = 65536 - $policy.Length - ',"pad":""'.Length
    $atBound = $policy.Substring(0, $policy.Length - 1) + ',"pad":"' + ('x' * $pad) + '"}'
    Equal $atBound.Length 65536
    Equal @(Test-Listed $root (Commit-Listed $root $atBound)).Count 0
    $over = $policy.Substring(0, $policy.Length - 1) + ',"pad":"' + ('x' * ($pad + 1)) + '"}'
    RefusesWith { Test-Listed $root (Commit-Listed $root $over) } $script:ListedRefusals.Size
}
Check 'listing: the record''s SHA-256 is lowercase hex' {
    $root = New-ListedRepository 'record'
    $sha = Commit-Listed $root (Listed-Policy)
    foreach ($record in @($script:ListedRecord.ToUpperInvariant(), $script:ListedRecord.Substring(1), '', ('g' * 64))) {
        RefusesWith { Test-Listed $root $sha $record } 's8_capacity_refused: SHA256 syntax'
    }
}
Check 'listing: the pinned path, bound and criterion are the product''s' {
    $constants = Get-VLiteS8CapacityConstants
    Equal $constants.ACCEPTOR_POLICY_PATH $script:ListedPath
    Equal $constants.ACCEPTOR_POLICY_MAX_BYTES 65536
    Assert ((Source 'src\server\tenant_provisioning\trusted_invocation.rs').Contains('include_bytes!("d9_readers/s8-acceptor-policy.json")')) 'the product no longer compiles W1b in from the pinned path'
    Assert ((Source 'deploy\azure-container-apps\ha\s8-acceptor-policy.ps1').Contains("`$script:VLiteS8AcceptorPolicyPath = '$($script:ListedPath)'")) 'the acceptor module writes W1b elsewhere'
    $policyRs = Source 'src\server\tenant_provisioning\d9_readers\policy.rs'
    Assert ($policyRs.Contains('if bytes.len() > 65_536 {')) 'policy.rs changed its size bound'
    Assert ($policyRs -cmatch '#\[serde\(rename_all = "lowercase"\)\]\s*pub\(in crate::server\) enum PolicyStatus \{\s*Draft,\s*Approved,\s*\}') 'policy.rs changed PolicyStatus'
    Assert ($policyRs.Contains('pub approved_records: Vec<String>,')) 'policy.rs changed approved_records'
    $authorize = Source 'src\server\tenant_provisioning\d9_readers\authorize.rs'
    Assert ($authorize -cmatch 'if policy\.status != PolicyStatus::Approved \{\s*return Err\(missing\("acceptor policy is a draft"\)\);') 'G no longer refuses the draft by its status'
}
Check 'errors never echo listing input' {
    $root = New-ListedRepository 'echo'
    $sha = Commit-Listed $root (Listed-Policy)
    Refuses { Test-Listed $root $sha $script:Sentinel }
    Refuses { Test-Listed $root $script:Sentinel }
    Refuses { Test-Listed $root (Commit-Listed $root ('{"' + $script:Sentinel + '":')) }
}
Check 'errors never echo registry input' {
    Refuses { Get-VLiteS8BinaryHashTask -Registry ($script:Sentinel + ';') -Repository 'vlite-s8' -Digest ('sha256:' + $script:Binary) }
}
Check 'errors never echo repository input' {
    Refuses { Get-VLiteS8BinaryHashTask -Registry 'vhas8racr' -Repository ($script:Sentinel + ';') -Digest ('sha256:' + $script:Binary) }
}
Check 'errors never echo digest input' {
    Refuses { Get-VLiteS8BinaryHashTask -Registry 'vhas8racr' -Repository 'vlite-s8' -Digest $script:Sentinel }
}
Check 'errors never echo marker log input' {
    Refuses { Read-VLiteS8BinaryHash -Status 'Succeeded' -Log ('VLITE_S8_BINARY_SHA256=' + $script:Sentinel) }
}
Check 'errors never echo malformed JSON input' {
    Refuses { Read-RecordText ('{"schema":' + $script:Sentinel) }
    Refuses { Read-MeasurementText ('{"schema":' + $script:Sentinel) }
}
Check 'errors never echo journal input' {
    Refuses { Get-VLiteS8JournalBytes -Snapshots $script:Sentinel -Checkpoints '0' -FailedAppends '0' }
}
Check 'errors never echo writer row id or count input' {
    $doc = Record-Document; $doc.budget_bytes = [decimal]1
    $row = Writer-Row; $row.id = $script:Sentinel
    Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record $doc) -Rows @($row) }
    $row.retainedSpools = $script:Sentinel
    Refuses { Measure-VLiteS8CapacityBudget -Record (Read-Record) -Rows @($row) }
}
Check 'errors never echo volume record values' {
    $doc = Record-Document; $doc.measurement_profile_id = $script:Sentinel
    $observed = Measurement-Document; $observed.volume.available_bytes = [decimal]0
    Refuses { Assert-VLiteS8CapacityVolume -Record (Read-Record $doc) -Measurement (Read-Measurement $observed) -Cpu '4' }
}
Check 'errors never echo image root input' {
    Refuses { Assert-VLiteS8ImageRoot -Root ('/data/' + $script:Sentinel + '/') }
}

if (Test-Path -LiteralPath $script:ProfileScratch) { Remove-Item -LiteralPath $script:ProfileScratch -Recurse -Force }
Exit-VLiteS8AzGuard $azGuard
Write-Host "s8-capacity: $script:Checks checks, $script:Failures failed"
if ($script:Failures -gt 0) { exit 1 }
exit 0
