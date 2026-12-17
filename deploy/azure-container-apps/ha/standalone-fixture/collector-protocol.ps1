#Requires -Version 7.4
# Client half of the single-replica collector operator protocol (collect.py; README "Collector protocol").
# New-VLiteHaCollectorCommand builds the one fixed exec command for a validated operation.
# ConvertFrom-VLiteHaCollectorFrames turns ACA exec frames into the single validated reply payload.
# Receive-VLiteHaCollectorExport reassembles a closed run in memory through a caller-supplied
# operation callback. Transport, persistence and logging stay with the caller; this file runs no
# command, opens no connection and writes no file.

$script:VLiteHaCollectorProgram = '/usr/bin/python3 -I -B /run/vlite-collector/collect.py'
$script:VLiteHaCollectorMarker = 'vlite.collector/1 '
$script:VLiteHaCollectorChunkBytes = 24576
$script:VLiteHaCollectorMaxBytes = 33554432
$script:VLiteHaCollectorMaxChunkText = 32768
$script:VLiteHaCollectorMaxFrames = 256
$script:VLiteHaCollectorMaxExecBytes = 65536
# Marker, run, separator, one full base64 chunk and a TTY CRLF.
$script:VLiteHaCollectorMaxStdoutBytes = 32821
$script:VLiteHaCollectorAscii = [Text.Encoding]::GetEncoding('us-ascii', [Text.EncoderFallback]::ExceptionFallback, [Text.DecoderFallback]::ExceptionFallback)

function Assert-VLiteHaCollectorRun {
    param($Value)
    if ($Value -isnot [string] -or -not [regex]::IsMatch($Value, '\A[0-9a-f]{32}\z')) {
        throw 'collector_command_refused: the run must be 32 lowercase hexadecimal characters.'
    }
}

function ConvertFrom-VLiteHaCollectorDecimal {
    # Returns the UInt64 for canonical ASCII decimal text matching Pattern, otherwise $null.
    param([string]$Text, [string]$Pattern)
    $number = [UInt64]0
    if (-not [regex]::IsMatch($Text, $Pattern) -or
        -not [UInt64]::TryParse($Text, [Globalization.NumberStyles]::None, [Globalization.CultureInfo]::InvariantCulture, [ref]$number)) {
        return $null
    }
    $number
}

function ConvertTo-VLiteHaCollectorArguments {
    # Returns a private string[] copy of one operation collect.py accepts, or refuses.
    param($Value)
    $refusal = 'collector_command_refused: the arguments must be one supported collector operation.'
    if ($Value -isnot [array] -or $Value.Rank -ne 1 -or $Value.Length -lt 1 -or $Value.Length -gt 4) { throw $refusal }
    foreach ($item in $Value) { if ($item -isnot [string]) { throw $refusal } }
    $verb = $Value[0]
    $count = $Value.Length
    $valid = $false
    if ([regex]::IsMatch($verb, '\A(?:status|close)\z')) { $valid = $count -eq 1 }
    elseif ([regex]::IsMatch($verb, '\Achunk\z')) {
        if ($count -eq 2) {
            $offset = ConvertFrom-VLiteHaCollectorDecimal $Value[1] '\A(?:0|[1-9][0-9]{0,7})\z'
            $valid = $null -ne $offset -and $offset % $script:VLiteHaCollectorChunkBytes -eq 0 -and $offset -lt $script:VLiteHaCollectorMaxBytes
        }
    }
    elseif ([regex]::IsMatch($verb, '\Abegin-scheduled\z')) {
        $valid = $count -eq 2 -and $null -ne (ConvertFrom-VLiteHaCollectorDecimal $Value[1] '\A[1-9][0-9]{0,19}\z')
    }
    elseif ([regex]::IsMatch($verb, '\A(?:begin-manual|end-manual|end-scheduled)\z')) {
        $valid = $count -eq 4 -and $null -ne (ConvertFrom-VLiteHaCollectorDecimal $Value[1] '\A[1-9][0-9]{0,19}\z') -and
            [regex]::IsMatch($Value[2], '\A[0-9a-f]{32}\z') -and [regex]::IsMatch($Value[3], '\A[0-9a-f]{32}\z')
    }
    if (-not $valid) { throw $refusal }
    , [string[]]$Value.Clone()
}

function ConvertFrom-VLiteHaCollectorClosedStatus {
    # Returns @{ Size; Digest } for "closed LENGTH SHA256", otherwise $null.
    param([string]$Reply)
    $match = [regex]::Match($Reply, '\Aclosed ([1-9][0-9]{0,7}) ([0-9a-f]{64})\z')
    if (-not $match.Success) { return $null }
    $size = ConvertFrom-VLiteHaCollectorDecimal $match.Groups[1].Value '\A[1-9][0-9]{0,7}\z'
    if ($null -eq $size -or $size -gt $script:VLiteHaCollectorMaxBytes) { return $null }
    @{ Size = [int]$size; Digest = $match.Groups[2].Value }
}

function ConvertFrom-VLiteHaCollectorChunk {
    # Returns the bytes of one non-empty canonical padded base64 chunk, otherwise $null.
    param([string]$Text)
    if ($Text.Length -lt 4 -or $Text.Length -gt $script:VLiteHaCollectorMaxChunkText -or $Text.Length % 4 -ne 0 -or
        -not [regex]::IsMatch($Text, '\A[A-Za-z0-9+/]*(?:[A-Za-z0-9+/]{4}|[A-Za-z0-9+/]{3}=|[A-Za-z0-9+/]{2}==)\z')) {
        return $null
    }
    $bytes = [Convert]::FromBase64String($Text)
    if (-not [string]::Equals([Convert]::ToBase64String($bytes), $Text, [StringComparison]::Ordinal)) { return $null }
    , $bytes
}

function Assert-VLiteHaCollectorReply {
    # Arguments must already be validated by ConvertTo-VLiteHaCollectorArguments.
    param([string[]]$Arguments, $Reply)
    $refusal = 'collector_reply_refused: the collector reply did not match the operation; output is withheld.'
    if ($Reply -isnot [string]) { throw $refusal }
    if ([regex]::IsMatch($Arguments[0], '\Astatus\z')) {
        if ([string]::Equals($Reply, 'failed', [StringComparison]::Ordinal)) {
            throw 'collector_failed: the collector run failed; start a new run.'
        }
        if (-not [regex]::IsMatch($Reply, '\A(?:ready|sampling-manual|complete-manual|sampling-scheduled|complete-scheduled)\z') -and
            $null -eq (ConvertFrom-VLiteHaCollectorClosedStatus $Reply)) {
            throw $refusal
        }
    }
    elseif ([regex]::IsMatch($Arguments[0], '\Achunk\z')) {
        if ($null -eq (ConvertFrom-VLiteHaCollectorChunk $Reply)) { throw $refusal }
    }
    elseif (-not [string]::Equals($Reply, 'submitted', [StringComparison]::Ordinal)) { throw $refusal }
}

function New-VLiteHaCollectorCommand {
    [CmdletBinding(PositionalBinding = $false)]
    [OutputType([string])]
    param($Run, $Arguments)
    Assert-VLiteHaCollectorRun $Run
    $argv = ConvertTo-VLiteHaCollectorArguments $Arguments
    $script:VLiteHaCollectorProgram + ' ' + $Run + ' ' + ($argv -join ' ')
}

function ConvertFrom-VLiteHaCollectorFrames {
    [CmdletBinding(PositionalBinding = $false)]
    [OutputType([string])]
    param($Run, $Arguments, $Frames)
    Assert-VLiteHaCollectorRun $Run
    $argv = ConvertTo-VLiteHaCollectorArguments $Arguments
    $refusal = 'collector_reply_refused: the collector exec output was not exactly one reply line; output is withheld.'
    if ($Frames -isnot [array] -or $Frames.Rank -ne 1 -or $Frames.Length -gt $script:VLiteHaCollectorMaxFrames) { throw $refusal }
    $stdout = [byte[]]::new($script:VLiteHaCollectorMaxStdoutBytes)
    $used = 0
    $total = 0
    foreach ($frame in $Frames) {
        if ($frame -isnot [byte[]] -or $frame.Length -lt 1) { throw $refusal }
        $total += $frame.Length
        if ($total -gt $script:VLiteHaCollectorMaxExecBytes) { throw $refusal }
        if ($frame[0] -eq 1) { continue }  # Proxy information, as in secret-projection-collection.ps1.
        if ($frame.Length -lt 2 -or $frame[0] -ne 0 -or $frame[1] -ne 1) { throw $refusal }  # Only stdout.
        $count = $frame.Length - 2
        if ($used + $count -gt $stdout.Length) { throw $refusal }
        [Buffer]::BlockCopy($frame, 2, $stdout, $used, $count)
        $used += $count
    }
    $text = $null
    try { $text = $script:VLiteHaCollectorAscii.GetString($stdout, 0, $used) } catch { throw $refusal }
    $line = [regex]::Match($text, '\A([\x20-\x7E]*)\r?\n\z')
    $prefix = $script:VLiteHaCollectorMarker + $Run + ' '
    if (-not $line.Success -or -not $line.Groups[1].Value.StartsWith($prefix, [StringComparison]::Ordinal)) { throw $refusal }
    $reply = $line.Groups[1].Value.Substring($prefix.Length)
    Assert-VLiteHaCollectorReply $argv $reply
    $reply
}

function Invoke-VLiteHaCollectorOperation {
    # Gives the callback its own copy of the operation and revalidates whatever it returns.
    param([scriptblock]$Invoke, [string[]]$Arguments)
    $argv = ConvertTo-VLiteHaCollectorArguments $Arguments
    $output = $null
    try { $output = @(& $Invoke ([string[]]$argv.Clone()) *>&1) }
    catch { throw 'collector_export_refused: the collector operation failed; details are withheld.' }
    if ($output.Count -ne 1 -or $output[0] -isnot [string]) {
        throw 'collector_export_refused: the collector operation did not return exactly one reply; output is withheld.'
    }
    Assert-VLiteHaCollectorReply $argv $output[0]
    [string]$output[0]
}

function Receive-VLiteHaCollectorExport {
    [CmdletBinding(PositionalBinding = $false)]
    [OutputType([Collections.Specialized.OrderedDictionary])]
    param($Invoke)
    if ($Invoke -isnot [scriptblock]) { throw 'collector_export_refused: -Invoke must be a scriptblock.' }
    # Private locals keep the archive and chunks out of the callback's dynamic scope.
    $private:initial = Invoke-VLiteHaCollectorOperation $Invoke @('status')
    $private:closed = ConvertFrom-VLiteHaCollectorClosedStatus $initial
    if ($null -eq $closed) { throw 'collector_export_refused: the collector run is not closed.' }
    $private:archive = [byte[]]::new($closed.Size)
    for ($private:offset = 0; $offset -lt $closed.Size; $offset += $script:VLiteHaCollectorChunkBytes) {
        $private:text = Invoke-VLiteHaCollectorOperation $Invoke @('chunk', $offset.ToString([Globalization.CultureInfo]::InvariantCulture))
        $private:bytes = ConvertFrom-VLiteHaCollectorChunk $text
        if ($null -eq $bytes -or $bytes.Length -ne [Math]::Min($script:VLiteHaCollectorChunkBytes, $closed.Size - $offset)) {
            throw 'collector_export_refused: a chunk did not have the closed run length.'
        }
        [Buffer]::BlockCopy($bytes, 0, $archive, $offset, $bytes.Length)
    }
    $private:final = Invoke-VLiteHaCollectorOperation $Invoke @('status')
    if (-not [string]::Equals($final, $initial, [StringComparison]::Ordinal)) {
        throw 'collector_export_refused: the collector status changed during retrieval.'
    }
    $private:digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($archive)).ToLowerInvariant()
    if (-not [string]::Equals($digest, $closed.Digest, [StringComparison]::Ordinal)) {
        throw 'collector_export_refused: the retrieved archive does not match the closed run digest.'
    }
    $private:result = [Collections.Specialized.OrderedDictionary]::new([StringComparer]::Ordinal)
    $result.Add('archive', $archive)
    $result.Add('sha256', $digest)
    $result.Add('qualified', $false)
    $result
}
