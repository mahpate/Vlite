#Requires -Version 7.4
# Offline tests for standalone-fixture/collector-protocol.ps1, the PowerShell client half of the
# collect.py operator protocol. A synthetic in-memory collector emulates Channel.operator and ACA
# exec framing; nothing here runs a command, opens a connection, writes a file or uses a secret.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$protocolPath = Join-Path $PSScriptRoot 'standalone-fixture' 'collector-protocol.ps1'
. $protocolPath

function Assert($Condition, [string]$Message) {
    if (-not $Condition) { throw $Message }
}

function Test-Same([string]$Left, [string]$Right) { [string]::Equals($Left, $Right, [StringComparison]::Ordinal) }

$script:refusals = 0
function Assert-Refused([scriptblock]$Action, [string]$Pattern, [string]$Label) {
    $refusal = $null
    try { $null = & $Action } catch { $refusal = $_.Exception.Message }
    if ($null -eq $refusal) { throw "$Label`: was accepted" }
    if ($refusal -cnotlike $Pattern) { throw "$Label`: unexpected refusal: $refusal" }
    $script:refusals++
}

$run = '0123456789abcdef0123456789abcdef'
$otherRun = 'fedcba9876543210fedcba9876543210'
$op = '0f' * 16
$rev = 'a1' * 16
$digest = '0123456789abcdef' * 4
$program = '/usr/bin/python3 -I -B /run/vlite-collector/collect.py'
$chunkSize = 24576
$commandRefused = 'collector_command_refused:*'
$replyRefused = 'collector_reply_refused:*'
$exportRefused = 'collector_export_refused:*'

# --- New-VLiteHaCollectorCommand ------------------------------------------------------------
$validCommands = @(
    @{ A = @('status') }
    @{ A = @('close') }
    @{ A = @('chunk', '0') }
    @{ A = @('chunk', '24576') }
    @{ A = @('chunk', '33546240') }  # 1365 * 24576: the last aligned offset below 32 MiB.
    @{ A = @('begin-manual', '42', $op, $rev) }
    @{ A = @('end-manual', '18446744073709551615', $op, $rev) }
    @{ A = @('begin-scheduled', '1') }
    @{ A = @('end-scheduled', '9007199254740993', $op, $rev) }
)
foreach ($entry in $validCommands) {
    $out = @(New-VLiteHaCollectorCommand -Run $run -Arguments $entry.A)
    Assert ($out.Count -eq 1 -and $out[0] -is [string] -and (Test-Same $out[0] "$program $run $($entry.A -join ' ')")) "command $($entry.A[0]): wrong command string"
}
Assert (Test-Same (New-VLiteHaCollectorCommand -Run $run -Arguments ([string[]]@('begin-scheduled', '7'))) "$program $run begin-scheduled 7") 'typed string[] arguments were not accepted'

$badRuns = @(
    @{ L = 'null'; R = $null }
    @{ L = 'empty'; R = '' }
    @{ L = 'short'; R = $run.Substring(1) }
    @{ L = 'long'; R = "${run}0" }
    @{ L = 'uppercase'; R = $run.ToUpperInvariant() }
    @{ L = 'non-hex'; R = 'g' + $run.Substring(1) }
    @{ L = 'trailing newline'; R = "$run`n" }
    @{ L = 'leading space'; R = " $run" }
    @{ L = 'zero-width'; R = $run.Substring(0, 16) + "`u{200B}" + $run.Substring(16) }
    @{ L = 'integer'; R = 12345 }
    @{ L = 'array'; R = @($run) }
    @{ L = 'char array'; R = $run.ToCharArray() }
)
foreach ($bad in $badRuns) {
    Assert-Refused { New-VLiteHaCollectorCommand -Run $bad.R -Arguments @('status') } $commandRefused "builder run $($bad.L)"
    Assert-Refused { ConvertFrom-VLiteHaCollectorFrames -Run $bad.R -Arguments @('status') -Frames @() } $commandRefused "frames run $($bad.L)"
}

$badArguments = @(
    @{ L = 'null'; A = $null }
    @{ L = 'empty'; A = @() }
    @{ L = 'scalar string'; A = 'status' }
    @{ L = 'nested array'; A = @(, @('status')) }
    @{ L = 'list'; A = [Collections.Generic.List[string]]::new([string[]]@('status')) }
    @{ L = 'null element'; A = @($null) }
    @{ L = 'integer floor'; A = @('begin-scheduled', 42) }
    @{ L = 'integer offset'; A = @('chunk', 0) }
    @{ L = 'case variant'; A = @('Status') }
    @{ L = 'uppercase'; A = @('CLOSE') }
    @{ L = 'zero-width verb'; A = @("sta`u{200B}tus") }
    @{ L = 'soft hyphen verb'; A = @("clo`u{00AD}se") }
    @{ L = 'failed is a state'; A = @('failed') }
    @{ L = 'unknown verb'; A = @('export') }
    @{ L = 'shell metacharacters'; A = @('status;id') }
    @{ L = 'program path'; A = @('/bin/sh') }
    @{ L = 'status operand'; A = @('status', 'now') }
    @{ L = 'close operand'; A = @('close', '') }
    @{ L = 'chunk without offset'; A = @('chunk') }
    @{ L = 'unaligned chunk'; A = @('chunk', '1') }
    @{ L = 'negative chunk'; A = @('chunk', '-24576') }
    @{ L = 'leading-zero chunk'; A = @('chunk', '00') }
    @{ L = 'signed chunk'; A = @('chunk', '+0') }
    @{ L = 'padded chunk'; A = @('chunk', ' 0') }
    @{ L = 'newline chunk'; A = @('chunk', "0`n") }
    @{ L = 'chunk beyond 32 MiB'; A = @('chunk', '33570816') }
    @{ L = 'nine-digit chunk'; A = @('chunk', '100000000') }
    @{ L = 'two offsets'; A = @('chunk', '0', '24576') }
    @{ L = 'zero floor'; A = @('begin-manual', '0', $op, $rev) }
    @{ L = 'leading-zero floor'; A = @('begin-manual', '042', $op, $rev) }
    @{ L = 'u64 overflow'; A = @('end-manual', '18446744073709551616', $op, $rev) }
    @{ L = 'twenty nines'; A = @('end-scheduled', '99999999999999999999', $op, $rev) }
    @{ L = 'twenty-one digits'; A = @('begin-scheduled', '100000000000000000000') }
    @{ L = 'non-ASCII digit'; A = @('begin-scheduled', [string][char]0x0661) }
    @{ L = 'negative floor'; A = @('begin-scheduled', '-1') }
    @{ L = 'uppercase operation'; A = @('begin-manual', '42', $op.ToUpperInvariant(), $rev) }
    @{ L = 'short operation'; A = @('begin-manual', '42', $op.Substring(1), $rev) }
    @{ L = 'newline revision'; A = @('end-manual', '42', $op, "$rev`n") }
    @{ L = 'missing revision'; A = @('begin-manual', '42', $op) }
    @{ L = 'extra operand'; A = @('end-scheduled', '42', $op, $rev, 'x') }
    @{ L = 'scheduled begin with operation'; A = @('begin-scheduled', '42', $op) }
)
foreach ($bad in $badArguments) {
    Assert-Refused { New-VLiteHaCollectorCommand -Run $run -Arguments $bad.A } $commandRefused "builder arguments $($bad.L)"
    Assert-Refused { ConvertFrom-VLiteHaCollectorFrames -Run $run -Arguments $bad.A -Frames @() } $commandRefused "frames arguments $($bad.L)"
}

# --- ConvertFrom-VLiteHaCollectorFrames -----------------------------------------------------
function New-Frame([byte[]]$Header, [byte[]]$Body) {
    $frame = [byte[]]::new($Header.Length + $Body.Length)
    [Buffer]::BlockCopy($Header, 0, $frame, 0, $Header.Length)
    [Buffer]::BlockCopy($Body, 0, $frame, $Header.Length, $Body.Length)
    , $frame
}
function New-StdoutFrame([string]$Text) { New-Frame @(0, 1) ([Text.Encoding]::Latin1.GetBytes($Text)) }
function New-StderrFrame([string]$Text) { New-Frame @(0, 2) ([Text.Encoding]::Latin1.GetBytes($Text)) }
function New-ProxyFrame([string]$Text) { New-Frame @(1) ([Text.Encoding]::Latin1.GetBytes($Text)) }
function New-Line([string]$Reply, [string]$ForRun = $script:run) { "vlite.collector/1 $ForRun $Reply`n" }
function Read-Reply($Arguments, $Frames) { ConvertFrom-VLiteHaCollectorFrames -Run $run -Arguments $Arguments -Frames $Frames }
function New-Frames([int]$EmptyStdout, [byte[]]$Last) {
    $list = [Collections.Generic.List[byte[]]]::new()
    for ($i = 0; $i -lt $EmptyStdout; $i++) { $list.Add([byte[]]@(0, 1)) }
    $list.Add($Last)
    , $list.ToArray()
}

$states = @('ready', 'sampling-manual', 'complete-manual', 'sampling-scheduled', 'complete-scheduled',
    "closed 1 $digest", "closed 49152 $digest", "closed 33554432 $digest")
foreach ($state in $states) {
    $out = @(Read-Reply @('status') @((New-ProxyFrame 'connected'), (New-StdoutFrame (New-Line $state))))
    Assert ($out.Count -eq 1 -and $out[0] -is [string] -and (Test-Same $out[0] $state)) "status $state was not returned exactly"
}
foreach ($submit in @(@{ A = @('begin-manual', '42', $op, $rev) }, @{ A = @('end-manual', '43', $op, $rev) },
        @{ A = @('begin-scheduled', '44') }, @{ A = @('end-scheduled', '45', $op, $rev) }, @{ A = @('close') })) {
    Assert (Test-Same (Read-Reply $submit.A @(, (New-StdoutFrame (New-Line 'submitted')))) 'submitted') "submit $($submit.A[0])"
}
Assert (Test-Same (Read-Reply @('status') @(, (New-StdoutFrame "vlite.collector/1 $run ready`r`n"))) 'ready') 'TTY CRLF terminator'
$line = New-Line 'sampling-manual'
$split = [byte[][]]@((New-ProxyFrame 'connected'), (New-StdoutFrame $line.Substring(0, 5)), ([byte[]]@(0, 1)), (New-StdoutFrame $line.Substring(5)))
Assert (Test-Same (Read-Reply @('status') $split) 'sampling-manual') 'a line split across typed frames was not reassembled'
Assert (Test-Same (Read-Reply @('status') (New-Frames 255 (New-StdoutFrame (New-Line 'ready')))) 'ready') '256 frames must be accepted'

$fullChunk = [byte[]]::new($chunkSize)
[Random]::new(46).NextBytes($fullChunk)
$fullText = [Convert]::ToBase64String($fullChunk)
$fullLine = "vlite.collector/1 $run $fullText`r`n"  # 32821 bytes: the stdout bound.
$pieces = for ($at = 0; $at -lt $fullLine.Length; $at += 7000) { , (New-StdoutFrame $fullLine.Substring($at, [Math]::Min(7000, $fullLine.Length - $at))) }
$out = @(Read-Reply @('chunk', '24576') (@(, (New-ProxyFrame 'connected')) + @($pieces)))
Assert ($out.Count -eq 1 -and (Test-Same $out[0] $fullText)) 'a full 24576-byte chunk across frames was not returned exactly'
Assert (Test-Same (Read-Reply @('chunk', '0') @(, (New-StdoutFrame (New-Line 'QUJD')))) 'QUJD') 'short final chunk'
Assert (Test-Same (Read-Reply @('chunk', '0') @(, (New-StdoutFrame (New-Line 'QQ==')))) 'QQ==') 'padded final chunk'

$valid = New-StdoutFrame (New-Line 'ready')
$frameCases = @(
    @{ L = 'null frames'; F = $null }
    @{ L = 'no frames'; F = @() }
    @{ L = 'bare frame'; F = $valid }
    @{ L = 'string frame'; F = @(New-Line 'ready') }
    @{ L = 'list of frames'; F = [Collections.Generic.List[byte[]]]::new([byte[][]]@(, $valid)) }
    @{ L = 'two-dimensional frames'; F = [byte[,]]::new(1, 1) }
    @{ L = 'int frame'; F = @(, [int[]]@(0, 1)) }
    @{ L = 'object frame'; F = @(, [object[]]@([byte]0, [byte]1)) }
    @{ L = 'null frame'; F = @($valid, $null) }
    @{ L = 'empty frame'; F = @($valid, [byte[]]::new(0)) }
    @{ L = 'type without channel'; F = @($valid, [byte[]]@(0)) }
    @{ L = 'stderr after stdout'; F = @($valid, (New-StderrFrame "collector refused`n")) }
    @{ L = 'empty stderr frame'; F = @([byte[]]@(0, 2), $valid) }
    @{ L = 'stdin channel'; F = @([byte[]]@(0, 0, 65), $valid) }
    @{ L = 'unknown channel'; F = @([byte[]]@(0, 3, 65), $valid) }
    @{ L = 'proxy error'; F = @((New-Frame @(2) ([Text.Encoding]::ASCII.GetBytes('error'))), $valid) }
    @{ L = 'unknown frame type'; F = @([byte[]]@(255, 1), $valid) }
    @{ L = 'only proxy information'; F = @(, (New-ProxyFrame 'connected')) }
    @{ L = 'only empty stdout'; F = @(, [byte[]]@(0, 1)) }
    @{ L = 'too many frames'; F = (New-Frames 256 $valid) }
    @{ L = 'too many exec bytes'; F = @((New-ProxyFrame ('p' * 33000)), (New-ProxyFrame ('p' * 33000)), $valid) }
    @{ L = 'oversized stdout'; F = @(, (New-StdoutFrame ((New-Line 'ready') + ' ' * 33000))) }
    @{ L = 'non-ASCII byte'; F = @(, (New-Frame @(0, 1) ([Text.Encoding]::UTF8.GetBytes((New-Line "r`u{00E9}ady"))))) }
    @{ L = 'NUL byte'; F = @(, (New-StdoutFrame "vlite.collector/1 $run ready`0`n")) }
    @{ L = 'missing terminator'; F = @(, (New-StdoutFrame "vlite.collector/1 $run ready")) }
    @{ L = 'bare CR terminator'; F = @(, (New-StdoutFrame "vlite.collector/1 $run ready`r")) }
    @{ L = 'double CR'; F = @(, (New-StdoutFrame "vlite.collector/1 $run ready`r`r`n")) }
    @{ L = 'blank second line'; F = @(, (New-StdoutFrame "vlite.collector/1 $run ready`n`n")) }
    @{ L = 'repeated line'; F = @((New-StdoutFrame (New-Line 'ready')), (New-StdoutFrame (New-Line 'ready'))) }
    @{ L = 'leading output'; F = @(, (New-StdoutFrame ("warning`n" + (New-Line 'ready')))) }
    @{ L = 'embedded CR'; F = @(, (New-StdoutFrame "vlite.collector/1 $run re`rady`n")) }
    @{ L = 'wrong version'; F = @(, (New-StdoutFrame "vlite.collector/2 $run ready`n")) }
    @{ L = 'marker case'; F = @(, (New-StdoutFrame "Vlite.collector/1 $run ready`n")) }
    @{ L = 'other run'; F = @(, (New-StdoutFrame (New-Line 'ready' $otherRun))) }
    @{ L = 'uppercase run'; F = @(, (New-StdoutFrame (New-Line 'ready' $run.ToUpperInvariant()))) }
    @{ L = 'missing separator'; F = @(, (New-StdoutFrame "vlite.collector/1 ${run}ready`n")) }
    @{ L = 'tab separator'; F = @(, (New-StdoutFrame "vlite.collector/1 $run`tready`n")) }
    @{ L = 'TTY-merged stderr'; F = @(, (New-StdoutFrame "collector refused`r`n")) }
    @{ L = 'double space'; R = ' ready' }
    @{ L = 'trailing space'; R = 'ready ' }
    @{ L = 'case variant state'; R = 'Ready' }
    @{ L = 'unknown state'; R = 'starting' }
    @{ L = 'empty reply'; R = '' }
    @{ L = 'closed without fields'; R = 'closed' }
    @{ L = 'closed zero length'; R = "closed 0 $digest" }
    @{ L = 'closed leading zero'; R = "closed 01 $digest" }
    @{ L = 'closed above 32 MiB'; R = "closed 33554433 $digest" }
    @{ L = 'closed nine digits'; R = "closed 100000000 $digest" }
    @{ L = 'closed uppercase digest'; R = "closed 12 $($digest.ToUpperInvariant())" }
    @{ L = 'closed short digest'; R = "closed 12 $($digest.Substring(1))" }
    @{ L = 'closed long digest'; R = "closed 12 ${digest}0" }
    @{ L = 'closed double space'; R = "closed  12 $digest" }
    @{ L = 'closed extra field'; R = "closed 12 $digest x" }
    @{ L = 'submitted to status'; R = 'submitted' }
    @{ L = 'chunk to status'; R = 'QUJD' }
    @{ L = 'case variant submit'; A = @('close'); R = 'Submitted' }
    @{ L = 'padded submit'; A = @('close'); R = 'submitted ' }
    @{ L = 'state to submit'; A = @('close'); R = 'complete-scheduled' }
    @{ L = 'failed to submit'; A = @('begin-scheduled', '9'); R = 'failed' }
    @{ L = 'empty chunk'; A = @('chunk', '0'); R = '' }
    @{ L = 'non-canonical chunk'; A = @('chunk', '0'); R = 'QR==' }
    @{ L = 'unpadded chunk'; A = @('chunk', '0'); R = 'QQ' }
    @{ L = 'over-padded chunk'; A = @('chunk', '0'); R = 'Q===' }
    @{ L = 'only padding'; A = @('chunk', '0'); R = '====' }
    @{ L = 'inner padding'; A = @('chunk', '0'); R = 'QQ==QQ==' }
    @{ L = 'chunk whitespace'; A = @('chunk', '0'); R = 'QQ =' }
    @{ L = 'chunk tab'; A = @('chunk', '0'); R = "QQ==`t" }
    @{ L = 'base64url chunk'; A = @('chunk', '0'); R = 'QUJD-_8A' }
    @{ L = 'state to chunk'; A = @('chunk', '0'); R = 'ready' }
    @{ L = 'oversized chunk'; A = @('chunk', '0'); R = 'A' * 32772 }
)
foreach ($case in $frameCases) {
    # Plain assignments: an if-expression would unroll one-element arrays.
    $arguments = @('status')
    if ($case.ContainsKey('A')) { $arguments = $case.A }
    if ($case.ContainsKey('F')) { $frames = $case.F } else { $frames = @(, (New-StdoutFrame (New-Line $case.R))) }
    Assert-Refused { Read-Reply $arguments $frames } $replyRefused "frames $($case.L)"
}
Assert-Refused { Read-Reply @('status') @(, (New-StdoutFrame (New-Line 'failed'))) } 'collector_failed:*' 'failed state'
Assert-Refused { Read-Reply @('status') @((New-ProxyFrame 'connected'), (New-StdoutFrame "vlite.collector/1 $run failed`r`n")) } 'collector_failed:*' 'failed state over TTY'

# --- Receive-VLiteHaCollectorExport through a synthetic collector -------------------------
function Get-Digest([byte[]]$Bytes) { [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($Bytes)).ToLowerInvariant() }

function New-Fake([int]$Length, [bool]$Tty = $false) {
    $bytes = [byte[]]::new($Length)
    [Random]::new($Length).NextBytes($bytes)
    @{
        Run = $script:run; CollectorRun = $script:run; Archive = $bytes; State = "closed $Length $(Get-Digest $bytes)"
        Tty = $Tty; Hook = $null; Calls = [Collections.Generic.List[string]]::new(); Leaks = $null
    }
}

function ConvertTo-ExecFrames([string]$Text, [byte]$Channel) {
    # Proxy information first, then the output in 8 KiB WebSocket messages.
    $bytes = [Text.Encoding]::ASCII.GetBytes($Text)
    $list = [Collections.Generic.List[byte[]]]::new()
    $list.Add((New-ProxyFrame 'connected'))
    for ($at = 0; $at -lt $bytes.Length; $at += 8192) {
        $count = [Math]::Min(8192, $bytes.Length - $at)
        $frame = [byte[]]::new($count + 2)
        $frame[1] = $Channel
        [Buffer]::BlockCopy($bytes, $at, $frame, 2, $count)
        $list.Add($frame)
    }
    , $list.ToArray()
}

function Invoke-SyntheticExec([string]$Command) {
    # Emulates collect.py main() and Channel.operator for one closed run on one replica.
    $index = $fake.Calls.Count
    $fake.Calls.Add($Command)
    $words = $Command.Substring($program.Length + 1).Split(' ')
    $argv = [string[]]$words[1..($words.Length - 1)]
    $reply = $null
    if (Test-Same $words[0] $fake.CollectorRun) {
        if (Test-Same $argv[0] 'status') { $reply = $fake.State }
        elseif (Test-Same $argv[0] 'chunk') {
            $closed = [regex]::Match($fake.State, '\Aclosed ([0-9]+) ')
            $offset = [int]$argv[1]
            if ($closed.Success -and $offset -lt [int]$closed.Groups[1].Value) {
                $count = [Math]::Min($chunkSize, [int]$closed.Groups[1].Value - $offset)
                if ($offset + $count -le $fake.Archive.Length) {
                    $slice = [byte[]]::new($count)
                    [Buffer]::BlockCopy($fake.Archive, $offset, $slice, 0, $count)
                    $reply = [Convert]::ToBase64String($slice)
                }
            }
        }
    }
    if ($null -ne $fake.Hook) { $reply = & $fake.Hook $index $argv $reply }
    $eol = if ($fake.Tty) { "`r`n" } else { "`n" }
    if ($null -eq $reply) {
        # sys.exit("collector refused"): stderr, which an exec TTY merges into stdout.
        if ($fake.Tty) { return , (ConvertTo-ExecFrames "collector refused$eol" 1) }
        return , (ConvertTo-ExecFrames "collector refused$eol" 2)
    }
    , (ConvertTo-ExecFrames "vlite.collector/1 $($fake.CollectorRun) $reply$eol" 1)
}

$syntheticInvoke = {
    param([string[]]$Arguments)
    $command = New-VLiteHaCollectorCommand -Run $fake.Run -Arguments $Arguments
    $frames = Invoke-SyntheticExec $command
    ConvertFrom-VLiteHaCollectorFrames -Run $fake.Run -Arguments $Arguments -Frames $frames
}

function Get-ExpectedCalls([int]$Length) {
    $calls = [Collections.Generic.List[string]]::new()
    $calls.Add("$program $run status")
    for ($at = 0; $at -lt $Length; $at += $chunkSize) { $calls.Add("$program $run chunk $at") }
    $calls.Add("$program $run status")
    , $calls.ToArray()
}

function Assert-Export($Out, $Fake, [string]$Label) {
    Assert ($Out.Count -eq 1 -and $Out[0] -is [Collections.Specialized.OrderedDictionary]) "$Label`: expected one ordered dictionary"
    $result = $Out[0]
    Assert (Test-Same (@($result.Keys) -join ',') 'archive,sha256,qualified') "$Label`: wrong keys"
    Assert (-not $result.Contains('Archive') -and -not $result.Contains('SHA256') -and -not $result.Contains('Qualified')) "$Label`: keys are not ordinal"
    Assert ($result['archive'] -is [byte[]] -and $result['archive'].Length -eq $Fake.Archive.Length) "$Label`: wrong archive type or length"
    Assert (Test-Same ([Convert]::ToBase64String($result['archive'])) ([Convert]::ToBase64String($Fake.Archive))) "$Label`: archive bytes differ"
    Assert ($result['sha256'] -is [string] -and (Test-Same $result['sha256'] (Get-Digest $Fake.Archive))) "$Label`: wrong digest"
    Assert ($result['qualified'] -is [bool] -and $result['qualified'] -eq $false) "$Label`: qualified must be boolean false"
    $expected = Get-ExpectedCalls $Fake.Archive.Length
    Assert ($Fake.Calls.Count -eq $expected.Count) "$Label`: expected $($expected.Count) operations, saw $($Fake.Calls.Count)"
    for ($i = 0; $i -lt $expected.Count; $i++) {
        Assert (Test-Same $Fake.Calls[$i] $expected[$i]) "$Label`: wrong operation $i"
    }
}

foreach ($length in @(1, 1000, 24575, 24576, 24577, 49152, 50152)) {
    foreach ($tty in @($false, $true)) {
        $fake = New-Fake $length $tty
        Assert-Export @(Receive-VLiteHaCollectorExport -Invoke $syntheticInvoke) $fake "export $length tty=$tty"
    }
}
$fake = New-Fake 33554432 $true
$clock = [Diagnostics.Stopwatch]::StartNew()
Assert-Export @(Receive-VLiteHaCollectorExport -Invoke $syntheticInvoke) $fake 'export at the 32 MiB bound'
"32 MiB export: $([Math]::Round($clock.Elapsed.TotalSeconds, 1)) s over $($fake.Calls.Count) operations"
$fake = $null

# Receive keeps its buffers private from the callback; only the caller gets the bytes.
$fake = New-Fake 50152
$fake.Hook = {
    param($Index, $Argv, $Reply)
    if ($Index -gt 0 -and (Test-Same $Argv[0] 'status')) {
        $tail = [Convert]::ToBase64String($fake.Archive, 49152, 1000)
        $full = [Convert]::ToBase64String($fake.Archive)
        $fake.Leaks = @(Get-Variable | Where-Object {
                $_.Value -is [byte[]] -and -not [object]::ReferenceEquals($_.Value, $fake.Archive) -and
                ((Test-Same ([Convert]::ToBase64String($_.Value)) $full) -or (Test-Same ([Convert]::ToBase64String($_.Value)) $tail))
            }).Count
    }
    $Reply
}
Assert-Export @(Receive-VLiteHaCollectorExport -Invoke $syntheticInvoke) $fake 'private buffers'
Assert ($fake.Leaks -is [int] -and $fake.Leaks -eq 0) 'Receive exposed archive or chunk bytes to the operation callback.'

# The callback may mutate its argument array without changing what Receive asks for next.
$fake = New-Fake 50152
$mutating = {
    param([string[]]$Arguments)
    $payload = & $syntheticInvoke $Arguments
    $Arguments[0] = 'close'
    if ($Arguments.Length -gt 1) { $Arguments[1] = '0' }
    $payload
}
Assert-Export @(Receive-VLiteHaCollectorExport -Invoke $mutating) $fake 'mutating callback'

function Get-FlippedChunk([string]$Text) {
    $bytes = [Convert]::FromBase64String($Text)
    $bytes[$bytes.Length - 1] = $bytes[$bytes.Length - 1] -bxor 1
    [Convert]::ToBase64String($bytes)
}
$otherDigest = 'fe' * 32
$exportCases = @(
    @{ L = 'initial status not closed'; Calls = 1; Setup = { $fake.State = 'complete-scheduled' } }
    @{ L = 'initial status failed'; Calls = 1; Setup = { $fake.State = 'failed' } }
    @{ L = 'collector of another run'; Calls = 1; Setup = { $fake.CollectorRun = $otherRun } }
    @{ L = 'final status stale digest'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 4) { "closed 50152 $otherDigest" } else { $r } } } }
    @{ L = 'final status other length'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 4) { $r -creplace '^closed 50152 ', 'closed 50153 ' } else { $r } } } }
    @{ L = 'final status reopened'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 4) { 'ready' } else { $r } } } }
    @{ L = 'final status failed'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 4) { 'failed' } else { $r } } } }
    @{ L = 'final status refused'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 4) { $null } else { $r } } } }
    @{ L = 'corrupt middle chunk'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 2) { Get-FlippedChunk $r } else { $r } } } }
    @{ L = 'stale chunk repeats offset 0'; Calls = 5; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 2) { [Convert]::ToBase64String($fake.Archive, 0, 24576) } else { $r } } } }
    @{ L = 'short non-final chunk'; Calls = 2; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 1) { [Convert]::ToBase64String($fake.Archive, 0, 24575) } else { $r } } } }
    @{ L = 'long final chunk'; Calls = 4; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 3) { [Convert]::ToBase64String($fake.Archive, 49152, 1000) + 'AAAA' } else { $r } } } }
    @{ L = 'long final chunk bytes'; Calls = 4; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 3) { [Convert]::ToBase64String($fake.Archive, 48152, 2000) } else { $r } } } }
    @{ L = 'short final chunk'; Calls = 4; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 3) { [Convert]::ToBase64String($fake.Archive, 49152, 999) } else { $r } } } }
    @{ L = 'chunk refused'; Calls = 3; Setup = { $fake.Hook = { param($i, $a, $r) if ($i -eq 2) { $null } else { $r } } } }
    @{ L = 'status beyond archive'; Calls = 4; Setup = { $fake.State = "closed 50153 $(Get-Digest $fake.Archive)" } }
    @{ L = 'digest of other bytes'; Calls = 5; Setup = { $fake.State = "closed 50152 $otherDigest" } }
)
foreach ($case in $exportCases) {
    foreach ($tty in @($false, $true)) {
        $fake = New-Fake 50152 $tty
        & $case.Setup
        Assert-Refused { Receive-VLiteHaCollectorExport -Invoke $syntheticInvoke } $exportRefused "export $($case.L) tty=$tty"
        Assert ($fake.Calls.Count -eq $case.Calls) "export $($case.L) tty=$tty`: expected $($case.Calls) operations, saw $($fake.Calls.Count)"
    }
}

# Payloads returned directly by the callback are revalidated, not trusted.
$oneDigest = Get-Digest ([byte[]]@(65))
$direct = @{}
$directInvoke = {
    param([string[]]$Arguments)
    $direct.Calls++
    if (-not (Test-Same $Arguments[0] 'status')) { return $direct.Chunk }
    if ($direct.Calls -eq 1) { $direct.Status } else { $direct.Final }
}
$directGood = @{ Status = "closed 1 $oneDigest"; Chunk = 'QQ=='; Final = "closed 1 $oneDigest" }
$direct = $directGood.Clone(); $direct.Calls = 0
$out = @(Receive-VLiteHaCollectorExport -Invoke $directInvoke)
Assert ($out.Count -eq 1 -and $out[0]['archive'] -is [byte[]] -and $out[0]['archive'].Length -eq 1 -and $out[0]['archive'][0] -eq 65 -and
    (Test-Same $out[0]['sha256'] $oneDigest) -and $direct.Calls -eq 3) 'direct one-byte export'
$directCases = @(
    @{ L = 'failed status'; Status = 'failed'; P = 'collector_failed:*' }
    @{ L = 'zero-width failed status'; Status = "fai`u{200B}led"; P = $replyRefused }
    @{ L = 'zero-width closed status'; Status = "clo`u{200B}sed 1 $oneDigest"; P = $replyRefused }
    @{ L = 'uppercase closed digest'; Status = "closed 1 $($oneDigest.ToUpperInvariant())"; P = $replyRefused }
    @{ L = 'submitted for status'; Status = 'submitted'; P = $replyRefused }
    @{ L = 'chunk for status'; Status = 'QQ=='; P = $replyRefused }
    @{ L = 'status with newline'; Status = "closed 1 $oneDigest`n"; P = $replyRefused }
    @{ L = 'non-canonical chunk'; Chunk = 'QR=='; P = $replyRefused }
    @{ L = 'chunk with newline'; Chunk = "QQ==`n"; P = $replyRefused }
    @{ L = 'chunk with space'; Chunk = ' QQ=='; P = $replyRefused }
    @{ L = 'empty chunk'; Chunk = ''; P = $replyRefused }
    @{ L = 'status for chunk'; Chunk = "closed 1 $oneDigest"; P = $replyRefused }
    @{ L = 'two-byte chunk'; Chunk = 'QUI='; P = $exportRefused }
    @{ L = 'other byte'; Chunk = 'Qg=='; P = $exportRefused }
    @{ L = 'final status differs'; Final = 'complete-scheduled'; P = $exportRefused }
    @{ L = 'final status zero-width'; Final = "closed 1 $oneDigest`u{200B}"; P = $replyRefused }
)
foreach ($case in $directCases) {
    $direct = $directGood.Clone(); $direct.Calls = 0
    foreach ($key in @('Status', 'Chunk', 'Final')) { if ($case.ContainsKey($key)) { $direct[$key] = $case[$key] } }
    Assert-Refused { Receive-VLiteHaCollectorExport -Invoke $directInvoke } $case.P "direct $($case.L)"
}

$callbackCases = @(
    @{ L = 'two payloads'; I = { param([string[]]$Arguments) "closed 1 $oneDigest"; "closed 1 $oneDigest" } }
    @{ L = 'no payload'; I = { param([string[]]$Arguments) } }
    @{ L = 'null payload'; I = { param([string[]]$Arguments) $null } }
    @{ L = 'integer payload'; I = { param([string[]]$Arguments) 1 } }
    @{ L = 'byte payload'; I = { param([string[]]$Arguments) , [byte[]]@(65) } }
    @{ L = 'string array payload'; I = { param([string[]]$Arguments) , [string[]]@("closed 1 $oneDigest") } }
    @{ L = 'char array payload'; I = { param([string[]]$Arguments) , "closed 1 $oneDigest".ToCharArray() } }
    @{ L = 'warning with payload'; I = { param([string[]]$Arguments) Write-Warning 'synthetic'; "closed 1 $oneDigest" } }
    @{ L = 'host output with payload'; I = { param([string[]]$Arguments) Write-Host 'synthetic'; "closed 1 $oneDigest" } }
    @{ L = 'non-terminating error'; I = { param([string[]]$Arguments) Write-Error 'synthetic'; "closed 1 $oneDigest" } }
    @{ L = 'callback throws'; I = { param([string[]]$Arguments) throw 'synthetic-withheld-detail' } }
)
foreach ($case in $callbackCases) {
    Assert-Refused { Receive-VLiteHaCollectorExport -Invoke $case.I } $exportRefused "callback $($case.L)"
}
try { $null = Receive-VLiteHaCollectorExport -Invoke { param([string[]]$Arguments) throw 'synthetic-withheld-detail' } } catch {
    Assert (-not $_.Exception.Message.Contains('synthetic-withheld-detail')) 'callback failure details must be withheld'
    Assert ($null -eq $_.Exception.InnerException) 'callback failure must not be chained'
}
foreach ($notCallback in @($null, 'status', @{ Invoke = $syntheticInvoke }, @($syntheticInvoke))) {
    Assert-Refused { Receive-VLiteHaCollectorExport -Invoke $notCallback } $exportRefused 'non-scriptblock callback'
}

# --- Static surface: no command execution, filesystem, network or logging --------------------
$tokens = $null; $parseErrors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($protocolPath, [ref]$tokens, [ref]$parseErrors)
Assert ($parseErrors.Count -eq 0) 'collector-protocol.ps1 does not parse'
$defined = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] }, $true) | ForEach-Object { $_.Name })
$external = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.CommandAst] }, $true) |
        Where-Object { $defined -cnotcontains $_.GetCommandName() })
Assert ($external.Count -eq 1 -and $external[0].InvocationOperator -eq 'Ampersand' -and
    (Test-Same $external[0].CommandElements[0].Extent.Text '$Invoke')) 'the only non-local command must be the -Invoke callback'
$allowedTypes = @('array', 'Buffer', 'byte[]', 'Collections.Specialized.OrderedDictionary', 'Convert', 'Globalization.CultureInfo',
    'Globalization.NumberStyles', 'int', 'Math', 'ref', 'regex', 'scriptblock', 'Security.Cryptography.SHA256', 'string', 'string[]',
    'StringComparer', 'StringComparison', 'Text.DecoderFallback', 'Text.EncoderFallback', 'Text.Encoding', 'UInt64')
$types = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.TypeExpressionAst] -or $n -is [Management.Automation.Language.TypeConstraintAst] }, $true) |
        ForEach-Object { $_.TypeName.FullName } | Sort-Object -Unique)
foreach ($type in $types) { Assert ($allowedTypes -ccontains $type) "unexpected type [$type] in collector-protocol.ps1" }
$allowedMembers = @('Add', 'BlockCopy', 'Clone', 'Equals', 'FromBase64String', 'GetEncoding', 'GetString', 'HashData', 'IsMatch', 'Match',
    'Min', 'new', 'StartsWith', 'Substring', 'ToBase64String', 'ToHexString', 'ToLowerInvariant', 'ToString', 'TryParse')
$members = @($ast.FindAll({ param($n) $n -is [Management.Automation.Language.InvokeMemberExpressionAst] }, $true) |
        ForEach-Object { $_.Member.Extent.Text } | Sort-Object -Unique)
foreach ($member in $members) { Assert ($allowedMembers -ccontains $member) "unexpected method $member in collector-protocol.ps1" }

"collector protocol tests passed: $script:refusals refusals"
