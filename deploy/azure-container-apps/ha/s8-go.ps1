#Requires -Version 5.1
# S8 go: the candidate is the record-only child of the reviewed commit.
$script:VLiteS8GoPath = 'deploy/azure-container-apps/ha/s8-go.json'
$script:VLiteS8GoSchema = 'vlite.s8-go/1'
$script:VLiteS8GoHours = 72
$script:VLiteS8GoSkewSeconds = 300

function Stop-VLiteS8Go([string]$Rule) {
    throw "s8_go_refused: $Rule"
}

function New-VLiteS8GoRecord {
    param([string]$Reviewed, [string[]]$Modes)
    if (-not ($Reviewed -cmatch '\A[0-9a-f]{40}\z')) { Stop-VLiteS8Go 'record' }
    if ($null -ceq $Modes -or $Modes.Count -ceq 0) { Stop-VLiteS8Go 'record' }
    $sorted = [string[]]$Modes.Clone()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    for ($i = 0; $i -lt $sorted.Length; $i++) {
        if (($sorted[$i] -cne 'Image' -and $sorted[$i] -cne 'Rehearsal') -or
            ($i -gt 0 -and $sorted[$i] -ceq $sorted[$i - 1])) { Stop-VLiteS8Go 'record' }
    }
    $names = '"' + ($sorted -join '","') + '"'
    $text = '{"modes":[' + $names + '],"reviewed":"' + $Reviewed +
        '","schema":"' + $script:VLiteS8GoSchema + '"}' + "`n"
    return ,([Text.UTF8Encoding]::new($false, $true).GetBytes($text))
}

function Invoke-VLiteS8GoGit {
    param([string]$Repository, [string[]]$Arguments)
    # Windows argv quoting also handles a repository path ending in a backslash.
    $quoted = foreach ($arg in (@('-C', $Repository, '-c', 'core.autocrlf=false') + $Arguments)) {
        '"' + [regex]::Replace([regex]::Replace($arg, '(\\*)"', '$1$1\"'), '(\\+)$', '$1$1') + '"'
    }
    $info = [Diagnostics.ProcessStartInfo]::new()
    $info.FileName = 'git'
    $info.Arguments = $quoted -join ' '
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $process = [Diagnostics.Process]::new()
    $process.StartInfo = $info
    $bytes = [IO.MemoryStream]::new()
    try {
        $null = $process.Start()
        $stderr = $process.StandardError.ReadToEndAsync()
        $process.StandardOutput.BaseStream.CopyTo($bytes)
        $process.WaitForExit()
        $null = $stderr.GetAwaiter().GetResult()
        return @{ ExitCode = $process.ExitCode; Stdout = $bytes.ToArray() }
    } finally {
        $bytes.Dispose()
        $process.Dispose()
    }
}

function Read-VLiteS8GoGit {
    param([scriptblock]$Git, [string]$Repository, [string[]]$Arguments, [string]$Rule)
    try {
        $result = & $Git -Repository $Repository -Arguments $Arguments
        if ($null -ceq $result -or $result.ExitCode -isnot [int] -or
            $result.ExitCode -cne 0 -or $result.Stdout -isnot [byte[]]) { Stop-VLiteS8Go $Rule }
        return ,$result.Stdout
    } catch { Stop-VLiteS8Go $Rule }
}

function Test-VLiteS8Go {
    param([string]$Repository, [string]$Head, [string]$Mode, $Now, [scriptblock]$Git)
    if ($Mode -cne 'Image' -and $Mode -cne 'Rehearsal') { Stop-VLiteS8Go 'mode' }
    if (-not ($Head -cmatch '\A[0-9a-f]{40}\z')) { Stop-VLiteS8Go 'head' }
    if ($Now -isnot [DateTime] -or $Now.Kind -cne [DateTimeKind]::Utc) { Stop-VLiteS8Go 'now' }
    if ($null -ceq $Git) { $Git = ${function:Invoke-VLiteS8GoGit} }
    $object = "${Head}:$script:VLiteS8GoPath"
    $null = Read-VLiteS8GoGit $Git $Repository @('cat-file', '-e', $object) 'absent'
    $bytes = Read-VLiteS8GoGit $Git $Repository @('cat-file', 'blob', $object) 'record'
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    try {
        $record = ConvertFrom-Json -InputObject $utf8.GetString($bytes) -ErrorAction Stop
        if ($record -isnot [Management.Automation.PSCustomObject] -or
            $record.reviewed -isnot [string] -or $record.modes -isnot [array]) { Stop-VLiteS8Go 'record' }
        foreach ($name in $record.modes) {
            if ($name -isnot [string]) { Stop-VLiteS8Go 'record' }
        }
        $canonical = New-VLiteS8GoRecord $record.reviewed $record.modes
        if ($bytes.Length -cne $canonical.Length) { Stop-VLiteS8Go 'record' }
        for ($i = 0; $i -lt $bytes.Length; $i++) {
            if ($bytes[$i] -cne $canonical[$i]) { Stop-VLiteS8Go 'record' }
        }
    } catch { Stop-VLiteS8Go 'record' }
    $named = $false
    foreach ($name in $record.modes) { if ($name -ceq $Mode) { $named = $true } }
    if (-not $named) { Stop-VLiteS8Go 'mode-not-named' }
    try {
        $parents = $utf8.GetString((Read-VLiteS8GoGit $Git $Repository @('rev-list', '--parents', '-n', '1', $Head) 'parents'))
    } catch { Stop-VLiteS8Go 'parents' }
    if (-not [string]::Equals($parents, "$Head $($record.reviewed)`n", [StringComparison]::Ordinal)) {
        Stop-VLiteS8Go 'parents'
    }
    try {
        $diff = $utf8.GetString((Read-VLiteS8GoGit $Git $Repository @('diff', '--no-renames', '--name-status', $record.reviewed, $Head) 'diff'))
    } catch { Stop-VLiteS8Go 'diff' }
    if (-not [string]::Equals($diff, "A`t$script:VLiteS8GoPath`n", [StringComparison]::Ordinal)) {
        Stop-VLiteS8Go 'diff'
    }
    try {
        $time = $utf8.GetString((Read-VLiteS8GoGit $Git $Repository @('show', '-s', '--format=%ct', $Head) 'future'))
        if (-not ($time -cmatch '\A[0-9]+\n\z')) { Stop-VLiteS8Go 'future' }
        $seconds = [long]::Parse($time.TrimEnd([char]10), [Globalization.CultureInfo]::InvariantCulture)
        $epoch = [DateTime]::new(1970, 1, 1, 0, 0, 0, [DateTimeKind]::Utc)
        $committedAt = $epoch.AddSeconds($seconds)
        $expiresAt = $committedAt.AddHours($script:VLiteS8GoHours)
        if ($committedAt.Subtract($Now).Ticks -gt ([long]$script:VLiteS8GoSkewSeconds * [TimeSpan]::TicksPerSecond)) {
            Stop-VLiteS8Go 'future'
        }
    } catch { Stop-VLiteS8Go 'future' }
    if ($Now -ge $expiresAt) { Stop-VLiteS8Go 'expired' }
    return [ordered]@{
        go = $Head
        reviewed = $record.reviewed
        modes = [string[]]$record.modes
        committedAt = $committedAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
        expiresAt = $expiresAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
    }
}
