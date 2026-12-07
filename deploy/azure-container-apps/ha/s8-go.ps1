#Requires -Version 5.1
# S8 go: the candidate is the record-only child of the reviewed commit.
$script:VLiteS8GoPath = 'deploy/azure-container-apps/ha/s8-go.json'
$script:VLiteS8GoSchema = 'vlite.s8-go/1'
$script:VLiteS8GoHours = 72
$script:VLiteS8GoSkewSeconds = 300
# The go's modes (coordinator rulings 1 and 2, and batch 73's Run ruling). A record names a nonempty, sorted, unique
# subset, and the gate asks for one; both compare names ordinally, through this one list.
$script:VLiteS8GoModes = [string[]]@('Image', 'Rehearsal', 'Run')

function Stop-VLiteS8Go([string]$Rule) {
    throw "s8_go_refused: $Rule"
}

function Test-VLiteS8GoMode([string]$Name) {
    foreach ($mode in $script:VLiteS8GoModes) {
        if ([string]::Equals($Name, $mode, [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function New-VLiteS8GoRecord {
    param([string]$Reviewed, [string[]]$Modes)
    if (-not ($Reviewed -cmatch '\A[0-9a-f]{40}\z')) { Stop-VLiteS8Go 'record' }
    if ($null -eq $Modes -or $Modes.Count -eq 0) { Stop-VLiteS8Go 'record' }
    $sorted = [string[]]$Modes.Clone()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    for ($i = 0; $i -lt $sorted.Length; $i++) {
        if (-not (Test-VLiteS8GoMode $sorted[$i]) -or
            ($i -gt 0 -and [string]::Equals($sorted[$i], $sorted[$i - 1], [StringComparison]::Ordinal))) { Stop-VLiteS8Go 'record' }
    }
    $names = '"' + ($sorted -join '","') + '"'
    $text = '{"modes":[' + $names + '],"reviewed":"' + $Reviewed +
        '","schema":"' + $script:VLiteS8GoSchema + '"}' + "`n"
    return ,([Text.UTF8Encoding]::new($false, $true).GetBytes($text))
}

function Clear-VLiteS8GitEnvironment {
    # L1-F2: a verification git process inherits no GIT_* variable. Git honours each as an override: the ones git
    # rev-parse --local-env-vars names, and GIT_NAMESPACE, GIT_CEILING_DIRECTORIES and GIT_EXEC_PATH, route it to
    # another repository, object store, index or namespace, and GIT_CONFIG* injects configuration. Names match without
    # case: Windows names are case-insensitive, and Git for Windows reads them so.
    param([Diagnostics.ProcessStartInfo]$Info)
    $variables = $Info.EnvironmentVariables
    foreach ($name in [string[]]@($variables.Keys)) {
        if ($name.ToUpperInvariant().StartsWith('GIT_', [StringComparison]::Ordinal)) { $variables.Remove($name) }
    }
}

function Test-VLiteS8GitTopLevel {
    # L1-F2: the checkout git read is the one named. Its top level, as git prints it, is Repository. GetFullPath gives
    # both one spelling (separators, 8.3 names), and case is ignored on Windows. Git prints the real path of a junction,
    # symbolic link or subst drive, so a checkout named through one is not bound.
    param([string]$TopLevel, [string]$Repository)
    try {
        $resolved = [IO.Path]::GetFullPath($TopLevel).TrimEnd([char[]]@('\', '/'))
        $named = [IO.Path]::GetFullPath($Repository).TrimEnd([char[]]@('\', '/'))
    } catch { return $false }
    $comparison = [StringComparison]::Ordinal
    if ([int][Environment]::OSVersion.Platform -eq [int][PlatformID]::Win32NT) { $comparison = [StringComparison]::OrdinalIgnoreCase }
    return [string]::Equals($resolved, $named, $comparison)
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
    Clear-VLiteS8GitEnvironment $info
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
        if ($null -eq $result -or $result.ExitCode -isnot [int] -or
            $result.ExitCode -ne 0 -or $result.Stdout -isnot [byte[]]) { Stop-VLiteS8Go $Rule }
        return ,$result.Stdout
    } catch { Stop-VLiteS8Go $Rule }
}

function Test-VLiteS8Go {
    param([string]$Repository, [string]$Head, [string]$Mode, $Now, [scriptblock]$Git)
    if (-not (Test-VLiteS8GoMode $Mode)) { Stop-VLiteS8Go 'mode' }
    if (-not ($Head -cmatch '\A[0-9a-f]{40}\z')) { Stop-VLiteS8Go 'head' }
    if ($Now -isnot [DateTime] -or [int]$Now.Kind -ne [int][DateTimeKind]::Utc) { Stop-VLiteS8Go 'now' }
    if ($null -eq $Git) { $Git = ${function:Invoke-VLiteS8GoGit} }
    $utf8 = [Text.UTF8Encoding]::new($false, $true)
    # L1-F2: the repository git reads is Repository itself, not a checkout above it or one an override names.
    try {
        $top = $utf8.GetString((Read-VLiteS8GoGit $Git $Repository @('rev-parse', '--show-toplevel') 'repository'))
    } catch { Stop-VLiteS8Go 'repository' }
    if (-not ($top -cmatch '\A[^\r\n]+\n\z') -or -not (Test-VLiteS8GitTopLevel $top.TrimEnd([char]10) $Repository)) {
        Stop-VLiteS8Go 'repository'
    }
    $object = "${Head}:$script:VLiteS8GoPath"
    $null = Read-VLiteS8GoGit $Git $Repository @('cat-file', '-e', $object) 'absent'
    $bytes = Read-VLiteS8GoGit $Git $Repository @('cat-file', 'blob', $object) 'record'
    try {
        $record = ConvertFrom-Json -InputObject $utf8.GetString($bytes) -ErrorAction Stop
        if ($record -isnot [Management.Automation.PSCustomObject] -or
            $record.reviewed -isnot [string] -or $record.modes -isnot [array]) { Stop-VLiteS8Go 'record' }
        foreach ($name in $record.modes) {
            if ($name -isnot [string]) { Stop-VLiteS8Go 'record' }
        }
        $canonical = New-VLiteS8GoRecord $record.reviewed $record.modes
        if ($bytes.Length -ne $canonical.Length) { Stop-VLiteS8Go 'record' }
        for ($i = 0; $i -lt $bytes.Length; $i++) {
            if ([int]$bytes[$i] -ne [int]$canonical[$i]) { Stop-VLiteS8Go 'record' }
        }
    } catch { Stop-VLiteS8Go 'record' }
    $named = $false
    foreach ($name in $record.modes) { if ([string]::Equals($name, $Mode, [StringComparison]::Ordinal)) { $named = $true } }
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
        if ([long]$committedAt.Subtract($Now).Ticks -gt [long]([long]$script:VLiteS8GoSkewSeconds * [TimeSpan]::TicksPerSecond)) {
            Stop-VLiteS8Go 'future'
        }
    } catch { Stop-VLiteS8Go 'future' }
    if ([long]$Now.Ticks -ge [long]$expiresAt.Ticks) { Stop-VLiteS8Go 'expired' }
    return [ordered]@{
        go = $Head
        reviewed = $record.reviewed
        modes = [string[]]$record.modes
        committedAt = $committedAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
        expiresAt = $expiresAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
    }
}
