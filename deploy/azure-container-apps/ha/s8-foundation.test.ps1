#Requires -Version 5.1
# DD-009 S8 C3 foundation (the coordinator's rulings (i) and (ii) on foundation conflict (a)): the platform check, the
# ReadRaw sender, the CANDIDATE gate, the ledger it is taken over, and the foundation's reads and commands against
# ReadRaw's admission, offline. Phase 2's end through the foundation runs in qualify-disposable-writer.test.ps1 over the
# fake ARM. -Mutation <name> runs the suite against one mutant; -Mutants runs every mutant in its own process.
param([string]$Mutation = '', [switch]$Mutants)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 's8-az-guard.test-helper.ps1')
$azGuard = Enter-VLiteS8AzGuard
$modulePath = Join-Path $PSScriptRoot 's8-foundation.ps1'
# name -> exact text, found once in the module, and its replacement.
$mutantTable = [ordered]@{
    control = @("DD-009 S8 phase 2's foundation (C3:", "DD-009 S8 phase 2's foundation (comment-only control; C3:")
    capacityMissing = @('if ($Capacity -isnot [Collections.IDictionary] -or -not $Capacity.Contains(''platform'')) { throw $script:VLiteS8CapacityMissing }', '')
    platformKeys = @('if (-not [string]::Equals((Get-VLiteS8SortedKeys $platform), ''architecture,binary_sha256,filesystem,os'', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }', '')
    fieldString = @('foreach ($field in @(''os'', ''architecture'', ''filesystem'', ''binary_sha256'')) { if ($platform[$field] -isnot [string]) { throw $script:VLiteS8PlatformRefusal } }', '')
    os = @('if (-not [string]::Equals($platform[''os''], ''linux'', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }', '')
    architecture = @('if (-not [string]::Equals($platform[''architecture''], ''x86_64'', [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformRefusal }', '')
    filesystemGrammar = @('if ($platform[''filesystem''] -cnotmatch $script:VLiteS8FilesystemPattern) { throw $script:VLiteS8PlatformRefusal }', '')
    filesystemCase = @('if ($platform[''filesystem''] -cnotmatch $script:VLiteS8FilesystemPattern)', 'if ($platform[''filesystem''] -notmatch $script:VLiteS8FilesystemPattern)')
    filesystemFirst = @("'\A[a-z0-9][a-z0-9._-]{0,63}\z'", "'\A[a-z0-9._-]{1,64}\z'")
    filesystemMax = @("'\A[a-z0-9][a-z0-9._-]{0,63}\z'", "'\A[a-z0-9][a-z0-9._-]{0,64}\z'")
    overlay = @('if ([string]::Equals($platform[''filesystem''], ''overlay'', [StringComparison]::Ordinal)) { throw $script:VLiteS8OverlayRefusal }', '')
    binary = @('if (-not [string]::Equals($platform[''binary_sha256''], $BinarySha256, [StringComparison]::Ordinal)) { throw $script:VLiteS8PlatformBinaryRefusal }', '')
    binaryCase = @('$BinarySha256, [StringComparison]::Ordinal)', '$BinarySha256, [StringComparison]::OrdinalIgnoreCase)')
    platformShape = @('filesystem = $platform[''filesystem''] }', 'filesystem = $platform[''filesystem'']; binary_sha256 = $platform[''binary_sha256''] }')
    sendMethod = @('if (-not [string]::Equals($Method, ''GET'', [StringComparison]::Ordinal) -or -not', 'if (-not')
    sendMethodCase = @('[string]::Equals($Method, ''GET'', [StringComparison]::Ordinal)', '[string]::Equals($Method, ''GET'', [StringComparison]::OrdinalIgnoreCase)')
    sendBody = @(' -or -not [string]::IsNullOrEmpty($Body)) { throw', ') { throw')
    sendStatus = @(' -or $read[''status''] -isnot [int]', '')
    sendBytes = @(' -or $read[''bytes''] -isnot [byte[]]', '')
    sendStrict = @('[Text.UTF8Encoding]::new($false, $true).GetString([byte[]]$read[''bytes''])', '[Text.UTF8Encoding]::new($false, $false).GetString([byte[]]$read[''bytes''])')
    ledgerMoved = @('if (-not [string]::Equals((Get-VLiteS8Sha256 $bytes), [string]$Result.checkpoint.ledger.raw_sha256, [StringComparison]::Ordinal)) { throw $script:VLiteS8LedgerMoved }', '')
    candidate = @('if (-not [string]::Equals([string]$Foundation.result, ''CANDIDATE'', [StringComparison]::Ordinal)) {', 'if ($false) {')
    candidateCase = @('''CANDIDATE'', [StringComparison]::Ordinal)', '''CANDIDATE'', [StringComparison]::OrdinalIgnoreCase)')
    codes = @('if (@($Foundation.codes).Count -gt 0) { $codes = @($Foundation.codes) -join '', '' }', '')
    originalTemplate = @('$templates[[string]$originalApp.id] = $originalApp.template', '$templates[[string]$originalApp.id] = $originalApp.configuration')
    originalId = @('$templates[[string]$originalApp.id] = $originalApp.template', '$templates[[string]$originalApp.latestRevisionName] = $originalApp.template')
    # Batch 80 (ruling 1): the foundation's collection shares its retention's refs cache, Run's.
    foundationCache = @('Publish = $Retention.Publish; Cache = $Retention.Cache }', 'Publish = $Retention.Publish }')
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
        else { Write-Output "$name KILLED ($(@($output | Where-Object { $_ -match '\S' }) | Select-Object -Last 1))" }
    }
    if ($failures.Count -gt 0) { throw ("s8-foundation mutants: " + ($failures -join '; ')) }
    Exit-VLiteS8AzGuard $azGuard
    Write-Output "s8-foundation mutants: $($mutantTable.Count - 1) killed, the control survives"
    return
}
# The module loads the harness (qualify-disposable-writer.ps1), which loads the module itself; a mutant is defined over it.
. (Join-Path $PSScriptRoot 'qualify-disposable-writer.ps1')
if ($Mutation) {
    if (-not $mutantTable.Contains($Mutation)) { throw "Unknown mutant $Mutation" }
    $source = [IO.File]::ReadAllText($modulePath)
    $pair = $mutantTable[$Mutation]
    $at = $source.IndexOf($pair[0], [StringComparison]::Ordinal)
    if ($at -lt 0 -or $source.IndexOf($pair[0], $at + 1, [StringComparison]::Ordinal) -ge 0) { throw "Mutant anchor must match exactly once: $Mutation" }
    $source = $source.Replace($pair[0], $pair[1])
    # A dynamically compiled block has no script filename, hence no automatic PSScriptRoot.
    $source = $source.Replace('$PSScriptRoot', ("'" + $PSScriptRoot.Replace("'", "''") + "'"))
    . ([scriptblock]::Create($source))
}

$script:Checks = 0
function Assert($Value, [string]$Message) {
    $script:Checks++
    if (-not $Value) { throw $Message }
}
function Refuses([scriptblock]$Action, [string]$Message) {
    $text = ''
    try { $null = & $Action } catch { $text = [string]$_.Exception.Message }
    Assert ([string]::Equals($text, $Message, [StringComparison]::Ordinal)) "Expected '$Message', got '$text'"
}
$utf8 = [Text.UTF8Encoding]::new($false)

# The pinned stops: phase 2 and its suites name them by these texts.
Assert ($script:VLiteS8CapacityMissing -ceq 'the writer image''s capacity file was not admitted in this run, so the foundation''s platform has no source (foundation ruling (ii)); phase 2 stops at the checkpoint' -and
    $script:VLiteS8PlatformRefusal -ceq 'the admitted capacity file''s platform is not linux and x86_64 with a filesystem in packet B''s grammar; phase 2 stops at the checkpoint' -and
    $script:VLiteS8OverlayRefusal -ceq 'the capacity probe measured an overlay filesystem at the writer image root, so /data is not the EmptyDir volume (foundation ruling (i)); phase 2 stops at the checkpoint' -and
    $script:VLiteS8PlatformBinaryRefusal -ceq 'the admitted capacity file''s platform.binary_sha256 is not the image receipt''s binary_sha256; phase 2 stops at the checkpoint' -and
    $script:VLiteS8LedgerMoved -ceq 'the ledger changed after the checkpoint retained it; the foundation is not produced' -and
    $script:VLiteS8FoundationNotCandidate -ceq 'the foundation packet is {0} ({1}); phase 2 stops before any request step' -and
    $script:VLiteS8AfterFoundation -ceq 'the foundation packet is CANDIDATE and retained; the campaign after it is B-POLICY''s wiring (decision 41), so phase 2 stops here') 'A pinned foundation stop changed'

# Ruling (ii), mode (a): the platform is the admitted capacity file's, for the receipt's binary. S2 measured ACA's
# EmptyDir at /data as ext4 (0xef53) on the qual environment, 2026-12-04.
$binary = 'b7' * 32
function New-Capacity($Filesystem = 'ext4', $Binary = $binary, $Os = 'linux', $Architecture = 'x86_64') {
    [ordered]@{ platform = [ordered]@{ os = $Os; architecture = $Architecture; filesystem = $Filesystem; binary_sha256 = $Binary }
        fileBytes = [byte[]]@(1, 2, 3) }
}
$platform = Get-VLiteS8FoundationPlatform (New-Capacity) $binary
Assert ((ConvertTo-VLiteS8Canonical $platform) -ceq '{"architecture":"x86_64","filesystem":"ext4","os":"linux"}' -and
    (@($platform.Keys) -join ',') -ceq 'os,architecture,filesystem') "The platform is not os, architecture and filesystem: $(ConvertTo-VLiteS8Canonical $platform)"
# Packet B's grammar, which every spelling the capacity probe prints fits (capacity.rs: ext4, xfs, tmpfs, btrfs or the
# magic in hex), at its edges.
foreach ($filesystem in @('xfs', 'tmpfs', 'btrfs', '0x9123683e', 'a', ('a' * 64), 'z.9_-')) {
    Assert ((Get-VLiteS8FoundationPlatform (New-Capacity $filesystem) $binary).filesystem -ceq $filesystem) "The platform refused the filesystem '$filesystem'"
}
foreach ($filesystem in @('EXT4', 'Ext4', '', '.ext4', '-ext4', 'ext 4', 'ext4/', ('a' * 65), "ext4$([char]0xE9)", ('ext4' + [char]10))) {
    Refuses { Get-VLiteS8FoundationPlatform (New-Capacity $filesystem) $binary } $script:VLiteS8PlatformRefusal
}
# Ruling (i): an overlay is refused at the checkpoint, before the binary is compared.
Refuses { Get-VLiteS8FoundationPlatform (New-Capacity 'overlay') $binary } $script:VLiteS8OverlayRefusal
Refuses { Get-VLiteS8FoundationPlatform (New-Capacity 'overlay' ('c' * 64)) $binary } $script:VLiteS8OverlayRefusal
Refuses { Get-VLiteS8FoundationPlatform (New-Capacity 'Overlay') $binary } $script:VLiteS8PlatformRefusal
# The capacity file is this run's admitted one, or the foundation has no platform.
foreach ($capacity in @($null, 'ext4', @{}, [ordered]@{ fileBytes = [byte[]]@(1) }, [pscustomobject]@{ platform = (New-Capacity).platform })) {
    Refuses { Get-VLiteS8FoundationPlatform $capacity $binary } $script:VLiteS8CapacityMissing
}
foreach ($change in @(
    { param($c) $c.platform = $null }, { param($c) $c.platform = 'linux/x86_64/ext4' }, { param($c) $c.platform = [pscustomobject]@{ os = 'linux' } },
    { param($c) $c.platform.measured = 'statfs' }, { param($c) $c.platform.Remove('binary_sha256') }, { param($c) $c.platform.Remove('os') },
    { param($c) $c.platform.os = 'windows' }, { param($c) $c.platform.os = 'Linux' }, { param($c) $c.platform.architecture = 'aarch64' },
    { param($c) $c.platform.architecture = 'amd64' }, { param($c) $c.platform.architecture = 'X86_64' }, { param($c) $c.platform.filesystem = 7 },
    { param($c) $c.platform.filesystem = @('ext4') }, { param($c) $c.platform.os = @('linux') }, { param($c) $c.platform.binary_sha256 = $null })) {
    $capacity = New-Capacity
    $null = & $change $capacity
    Refuses { Get-VLiteS8FoundationPlatform $capacity $binary } $script:VLiteS8PlatformRefusal
}
foreach ($other in @(('c' * 64), $binary.ToUpperInvariant(), ''))  {
    Refuses { Get-VLiteS8FoundationPlatform (New-Capacity 'ext4' $other) $binary } $script:VLiteS8PlatformBinaryRefusal
}

# The sender: one GET without a body through ReadRaw, its exact bytes strictly decoded.
$paths = [Collections.Generic.List[string]]::new()
$answer = @{ value = @{ status = 200; bytes = $utf8.GetBytes("{`"id`":`"x`",`"name`":`"caf$([char]0xE9)`"}"); headers = @{ ETag = '"0x1"' } } }
$armGet = { param([string]$Path) $paths.Add($Path); $answer.value }.GetNewClosure()
$send = New-VLiteS8FoundationSend $armGet
$response = & $send 'GET' '/subscriptions/x/resources?api-version=2021-04-01' $null @{}
Assert ($response.StatusCode -is [int] -and $response.StatusCode -eq 200 -and $response.Body -ceq "{`"id`":`"x`",`"name`":`"caf$([char]0xE9)`"}" -and
    $response.Headers.ETag -ceq '"0x1"' -and ($paths -join ',') -ceq '/subscriptions/x/resources?api-version=2021-04-01') 'The sender did not answer one ReadRaw GET with its decoded bytes'
$answer.value = @{ status = 404; bytes = [byte[]]::new(0); headers = @{} }
$response = & $send 'GET' '/p' ''
Assert ($response.StatusCode -eq 404 -and $response.Body -ceq '') 'The sender did not pass a 404 with an empty body through'
$paths.Clear()
foreach ($case in @(@('PUT', $null), @('get', $null), @('POST', ''), @('DELETE', $null), @('GET', '{}'))) {
    Refuses { & $send $case[0] '/p' $case[1] } 's8_c4_refused: non-GET'
}
Assert ($paths.Count -eq 0) 'The sender read before refusing another method or a body'
foreach ($bad in @($null, 'text', @{ status = '200'; bytes = [byte[]]@(123, 125) }, @{ status = 200; bytes = '{}' }, @{ status = 200 }, @{ bytes = [byte[]]@(123, 125) })) {
    $answer.value = $bad
    Refuses { & $send 'GET' '/p' $null } 'malformed ARM response'
}
foreach ($bytes in @([byte[]]@(0xC3, 0x28), [byte[]]@(0xFF), [byte[]]@(0xED, 0xA0, 0x80))) {
    $answer.value = @{ status = 200; bytes = $bytes; headers = @{} }
    Refuses { & $send 'GET' '/p' $null } 'ARM response is not valid UTF-8'
}

# The CANDIDATE gate: anything else stops phase 2, naming the packet's finding codes.
Assert-VLiteS8FoundationCandidate @{ result = 'CANDIDATE'; codes = @() }
Refuses { Assert-VLiteS8FoundationCandidate @{ result = 'INCOMPLETE'; codes = @('c4_scan_incomplete') } } 'the foundation packet is INCOMPLETE (c4_scan_incomplete); phase 2 stops before any request step'
Refuses { Assert-VLiteS8FoundationCandidate @{ result = 'REFUSED'; codes = @('c4_grant_mismatch', 'c4_unadmitted_workload') } } 'the foundation packet is REFUSED (c4_grant_mismatch, c4_unadmitted_workload); phase 2 stops before any request step'
Refuses { Assert-VLiteS8FoundationCandidate @{ result = 'REFUSED'; codes = @() } } 'the foundation packet is REFUSED (no findings); phase 2 stops before any request step'
Refuses { Assert-VLiteS8FoundationCandidate @{ result = 'candidate'; codes = @() } } 'the foundation packet is candidate (no findings); phase 2 stops before any request step'

# The packet is taken over the ledger bytes the checkpoint retained, or not at all.
$scratch = Join-Path ([IO.Path]::GetTempPath()) ('vlite-s8-foundation-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($scratch)
try {
    $ledgerPath = Join-Path $scratch 'ledger.jsonl'
    $ledgerBytes = $utf8.GetBytes("{`"resourceId`":`"x`"}`n")
    [IO.File]::WriteAllBytes($ledgerPath, $ledgerBytes)
    $result = @{ checkpoint = @{ ledger = @{ raw_sha256 = (Get-VLiteS8Sha256 $utf8.GetBytes("{`"resourceId`":`"y`"}`n")) } } }
    Refuses { Invoke-VLiteS8Foundation $null $null $result $ledgerPath { throw 'no read' } $null } $script:VLiteS8LedgerMoved
    # The same bytes pass the check (and the foundation then needs its plan).
    $result.checkpoint.ledger.raw_sha256 = Get-VLiteS8Sha256 $ledgerBytes
    $text = ''
    try { $null = Invoke-VLiteS8Foundation $null $null $result $ledgerPath { throw 'no read' } $null } catch { $text = $_.Exception.Message }
    Assert ($text.Length -gt 0 -and -not [string]::Equals($text, $script:VLiteS8LedgerMoved, [StringComparison]::Ordinal)) "The retained ledger's own bytes were refused as moved: $text"
    # Batch 80 (ruling 1): the foundation's collection takes its retention's publisher and refs cache, Run's, so the live
    # packets that follow reuse the refs it retained. The collector is stubbed to keep the state it is given.
    $kept = @{}
    foreach ($name in @('New-VLiteS8FoundationExpected', 'Read-VLiteS8Ledger', 'Get-VLiteS8LatestByResource', 'New-VLiteS8C4Foundation')) {
        $kept[$name] = (Get-Item -LiteralPath "Function:\$name").ScriptBlock
    }
    try {
        Set-Item -LiteralPath Function:\New-VLiteS8FoundationExpected -Value { param($Plan, $Inputs, $Result) return @{ binding = 'fixture' } }
        Set-Item -LiteralPath Function:\Read-VLiteS8Ledger -Value { param($Path, $Plan) return @() }
        Set-Item -LiteralPath Function:\Get-VLiteS8LatestByResource -Value { param($Records) return ,@() }
        Set-Item -LiteralPath Function:\New-VLiteS8C4Foundation -Value { param($State) $script:FoundationState = $State; throw 'fixture collector: the state is kept' }
        $runCache = New-VLiteS8C4RefsCache
        $retention = New-VLiteS8C4Retention { param($Name, $Bytes, $MediaType) '"0x8DD1"' } $runCache
        $script:FoundationState = $null
        $text = ''
        try { $null = Invoke-VLiteS8Foundation $null $null $result $ledgerPath { throw 'no read' } $retention } catch { $text = $_.Exception.Message }
        Assert ($text -ceq 'fixture collector: the state is kept' -and $script:FoundationState -is [Collections.IDictionary] -and
            [object]::ReferenceEquals($script:FoundationState['Cache'], $runCache) -and [object]::ReferenceEquals($script:FoundationState['Publish'], $retention.Publish)) "batch 80: the foundation's collection takes its retention's publisher and refs cache ('$text')"
    } finally { foreach ($name in @($kept.Keys)) { Set-Item -LiteralPath "Function:\$name" -Value $kept[$name] } }
} finally { Remove-Item -LiteralPath $scratch -Recurse -Force }

# The foundation's reads (Get-VLiteS8FoundationReads) in Invoke-VLiteS8C4Collect's order, each one ReadRaw admits, and a
# list's $skiptoken continuation too; the run actor's principal list is concrete, the identities' and the role
# definitions' take their IDs at run time.
$runId = '0123456789ab'
$ids = Get-VLiteS8RunIds $runId
$actor = New-VLiteS8Guid 'fixture-run-actor'
$plan = @{ runId = $runId; runActor = @{ objectId = $actor; principalType = 'User' }; originals = $script:VLiteS8Originals
    resources = (Get-VLiteS8PlanResources $runId); grants = @() }
$reads = Get-VLiteS8FoundationReads $plan
$requestJobs = @(@($plan.resources) | Where-Object { $_.type -ceq 'Microsoft.App/jobs' -and $null -ne $_.requestStep } | ForEach-Object { $_.id })
$originalApp = @($script:VLiteS8Originals | Where-Object { $_.type -ceq 'Microsoft.App/containerApps' })[0].id
# The batch-62 audit (N2): the original app is held to the template projection the phase-1 baseline recorded, by its ID.
$baselineOriginal = [ordered]@{ id = $originalApp; managedEnvironmentId = 'environment'; latestRevisionName = 'vlite-ha-test-20261126--r7'
    template = ('5a' * 32); configuration = ('c0' * 32) }
$originalTemplates = Get-VLiteS8FoundationOriginalTemplates @{ safety = @{ originalApp = $baselineOriginal } }
Assert ($originalTemplates -is [Collections.IDictionary] -and (@($originalTemplates.Keys) -join "`n") -ceq $originalApp -and
    $originalTemplates[$originalApp] -ceq ('5a' * 32)) "The original app is not held to the baseline's template projection by its ID: $(ConvertTo-VLiteS8Canonical $originalTemplates)"
function Get-Sorted($Values) { $strings = [string[]]@($Values); [Array]::Sort($strings, [StringComparer]::Ordinal); , $strings }
$wantKinds = @('resources', 'account', 'containers') +
    @(foreach ($id in (Get-Sorted @($ids.containers.Values))) { "container:$($id.ToLowerInvariant())"; "container-assignments:$($id.ToLowerInvariant())" }) +
    @('rg-assignments', 'eligibility', 'local-users') +
    @(foreach ($id in (Get-Sorted @($ids.identities.Values))) { "identity:$($id.ToLowerInvariant())"; "federation:$($id.ToLowerInvariant())" }) +
    @('principal-assignments:run', 'principal-assignments:w0', 'principal-assignments:gw', 'principal-assignments:drv', 'apps') +
    @(foreach ($id in (Get-Sorted (@($ids.apps.Values) + @($originalApp)))) { "revisions:$($id.ToLowerInvariant())" }) + @('jobs') +
    @(foreach ($id in (Get-Sorted (@($ids.job) + $requestJobs))) { "executions:$($id.ToLowerInvariant())" }) + @('role-definition')
Assert ($requestJobs.Count -eq 14 -and $reads.Count -eq 45 -and (@($reads | ForEach-Object { $_.kind }) -join "`n") -ceq ($wantKinds -join "`n")) "The foundation's reads are not the C4 matrix in the collector's order:`n$(@($reads | ForEach-Object { $_.kind }) -join "`n")"
$admitted = 0
foreach ($read in $reads) {
    $path = $read.path.Replace('<principal-guid-from-ledger>', (New-VLiteS8Guid 'fixture-principal')).Replace('<role-definition-guid>', 'ba92f5b4-2d11-453d-a403-e96b0029c9fe')
    Assert-VLiteS8ArmReadPath $path
    $continued = $path + '&%24skiptoken=fixture'
    if ($read.list) { Assert-VLiteS8ArmReadPath $continued } else { Refuses { Assert-VLiteS8ArmReadPath $continued } 'ReadRaw path not admitted' }
    $admitted++
}
Assert ($admitted -eq 45) 'Not every foundation read was checked against ReadRaw''s admission'
$principals = @($reads | Where-Object { $null -ne $_.principalFrom })
Assert ((@($principals | ForEach-Object { "$($_.principalFrom) $($_.path)" }) -join "`n") -ceq (@("runActor $(Get-VLiteS8PrincipalAssignmentsPath $actor)") +
    @(foreach ($role in 'w0', 'gw', 'drv') { "$($ids.identities[$role]) $(Get-VLiteS8PrincipalCommandPath)" }) -join "`n")) 'The principal lists are not the run actor''s, then each identity''s by its principal'
Assert ((@($reads | Where-Object { $_.list } | ForEach-Object { $_.kind.Split(':')[0] } | Select-Object -Unique) -join ',') -ceq
    'resources,containers,container-assignments,rg-assignments,eligibility,local-users,federation,principal-assignments,apps,revisions,jobs,executions') 'The foundation''s lists are not the C4 matrix''s'

# Its commands: each scan's request published, its GET, its response published; then the ledger, whose create meets the
# checkpoint's object, and the packet.
$commands = Get-VLiteS8FoundationCommands $plan
$evidence = "https://vhas8$runId.blob.core.windows.net/s8-evidence/s8/objects/<raw-sha256>"
Assert ($commands.Count -eq 45 * 5 + 4) "The foundation lists $($commands.Count) commands"
for ($i = 0; $i -lt 45; $i++) {
    $scan = @($commands[(5 * $i)..(5 * $i + 4)])
    Assert ((@($scan | ForEach-Object { "$($_.phase) $($_.step) $($_.method) $($_.path)$($_.url) $($_.purpose)" }) -join "`n") -ceq (@(
        "run foundation PUT $evidence publish", "run foundation GET $evidence readback", "run foundation GET $($reads[$i].path) $(if ($null -ne $reads[$i].principalFrom) { 'principal-assignments' } else { 'c4-scan' })",
        "run foundation PUT $evidence publish", "run foundation GET $evidence readback") -join "`n") -and $scan[2].scan -ceq $reads[$i].kind -and
        $scan[0].object -ceq "the $($reads[$i].kind) scan's request" -and $scan[3].object -ceq "the $($reads[$i].kind) scan's response" -and
        (ConvertTo-VLiteS8Canonical $scan[0].headers) -ceq '{"If-None-Match":"*"}' -and $null -eq $scan[2].body) "The foundation's scan $i ($($reads[$i].kind)) is not its request's publish, its GET and its response's publish"
}
Assert ((@($commands[-4..-1] | ForEach-Object { "$($_.method) $($_.object)" }) -join "`n") -ceq (@('PUT the ledger through the checkpoint', 'GET ', 'PUT the foundation packet', 'GET ') -join "`n") -and
    $commands[-4].when -ceq 'the checkpoint retained these bytes: 409 BlobAlreadyExists, and the readback reuses them') 'The foundation does not end with the ledger''s and the packet''s publishes'
$roleRead = @($commands | Where-Object { $_.scan -ceq 'role-definition' })
$runRead = @($commands | Where-Object { $_.scan -ceq 'principal-assignments:run' })
Assert ($roleRead.Count -eq 1 -and $roleRead[0].when -ceq 'one per distinct role definition GUID the assignment scans name, in ordinal order' -and
    $runRead.Count -eq 1 -and $runRead[0].when.StartsWith('with the identities'' three, one per bound object ID in ordinal order of the IDs; each nextLink page', [StringComparison]::Ordinal) -and
    @($commands | Where-Object { $_.method -ceq 'GET' -and $_.Contains('path') -and @($reads | ForEach-Object { $_.path }) -cnotcontains $_.path }).Count -eq 0) 'The foundation''s run-time reads do not say how many there are'

Exit-VLiteS8AzGuard $azGuard
Write-Output "s8-foundation: $script:Checks checks passed"
