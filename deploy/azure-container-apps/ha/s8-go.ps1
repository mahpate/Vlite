#Requires -Version 5.1
# S8 go: the candidate is the record-only child of the reviewed commit.
$script:VLiteS8GoPath = 'deploy/azure-container-apps/ha/s8-go.json'
$script:VLiteS8GoSchema = 'vlite.s8-go/2'
# Version 1 (go-1b's and go-2's records) stays admitted, for Image and Rehearsal only: it can't attest landed (batch 74).
$script:VLiteS8GoSchemaOne = 'vlite.s8-go/1'
$script:VLiteS8GoHours = 72
$script:VLiteS8GoSkewSeconds = 300
# The go's modes (coordinator rulings 1 and 2, and batch 73's Run ruling). A record names a nonempty, sorted, unique
# subset, and the gate asks for one; both compare names ordinally, through this one list.
$script:VLiteS8GoModes = [string[]]@('Image', 'Rehearsal', 'Run')
# Batch 74 (the coordinator's ruling Q4): a record naming Run attests what has landed, a sorted, unique subset of the
# scenario table's prerequisites. s8-scenarios.ps1 holds that list, the one source; it is loaded here unless a caller
# has loaded it already. Get-Variable reads the unset list as null, so a caller under Set-StrictMode -Version Latest
# (s8-capacity.ps1's suite) loads the go alone.
if ($null -eq (Get-Variable -Name VLiteS8ScenarioPrerequisites -Scope Script -ValueOnly -ErrorAction Ignore)) { . (Join-Path $PSScriptRoot 's8-scenarios.ps1') }

function Stop-VLiteS8Go([string]$Rule) {
    throw "s8_go_refused: $Rule"
}

function Test-VLiteS8GoMode([string]$Name) {
    foreach ($mode in $script:VLiteS8GoModes) {
        if ([string]::Equals($Name, $mode, [StringComparison]::Ordinal)) { return $true }
    }
    return $false
}

function Test-VLiteS8GoLanded([string]$Name) {
    # A prerequisite the scenario table lists, compared ordinally. Without the list no name is one.
    $known = $false
    foreach ($prerequisite in $script:VLiteS8ScenarioPrerequisites) {
        if ([string]::Equals([string]$prerequisite, $Name, [StringComparison]::Ordinal)) { $known = $true }
    }
    return $known
}

function ConvertTo-VLiteS8GoRecord {
    # One record's canonical bytes for its own version, or a refusal. Version 2 holds landed exactly when it names Run
    # (an empty list attests that nothing has landed); version 1 holds neither. The constructor writes version 2, and
    # the gate rebuilds the record it read.
    param([string]$Schema, [string]$Reviewed, [string[]]$Modes, [bool]$Attests, [string[]]$Landed)
    if (-not ($Reviewed -cmatch '\A[0-9a-f]{40}\z')) { Stop-VLiteS8Go 'record' }
    if ($null -eq $Modes -or $Modes.Count -eq 0) { Stop-VLiteS8Go 'record' }
    $sorted = [string[]]$Modes.Clone()
    [Array]::Sort($sorted, [StringComparer]::Ordinal)
    $run = $false
    for ($i = 0; $i -lt $sorted.Length; $i++) {
        if (-not (Test-VLiteS8GoMode $sorted[$i]) -or
            ($i -gt 0 -and [string]::Equals($sorted[$i], $sorted[$i - 1], [StringComparison]::Ordinal))) { Stop-VLiteS8Go 'record' }
        if ([string]::Equals($sorted[$i], 'Run', [StringComparison]::Ordinal)) { $run = $true }
    }
    if ([string]::Equals($Schema, $script:VLiteS8GoSchema, [StringComparison]::Ordinal)) {
        if ($run -and -not $Attests) { Stop-VLiteS8Go 'record' }
        if ($Attests -and -not $run) { Stop-VLiteS8Go 'record' }
    } elseif ([string]::Equals($Schema, $script:VLiteS8GoSchemaOne, [StringComparison]::Ordinal)) {
        if ($run -or $Attests) { Stop-VLiteS8Go 'record' }
    } else { Stop-VLiteS8Go 'record' }
    $text = '{'
    if ($Attests) {
        if ($null -eq $Landed) { Stop-VLiteS8Go 'record' }
        $attested = [string[]]$Landed.Clone()
        [Array]::Sort($attested, [StringComparer]::Ordinal)
        for ($j = 0; $j -lt $attested.Length; $j++) {
            if (-not (Test-VLiteS8GoLanded $attested[$j])) { Stop-VLiteS8Go 'record' }
            if ($j -gt 0 -and [string]::Equals($attested[$j], $attested[$j - 1], [StringComparison]::Ordinal)) { Stop-VLiteS8Go 'record' }
        }
        $items = ''
        if ($attested.Length -gt 0) { $items = '"' + ($attested -join '","') + '"' }
        $text += '"landed":[' + $items + '],'
    }
    $names = '"' + ($sorted -join '","') + '"'
    $text += '"modes":[' + $names + '],"reviewed":"' + $Reviewed +
        '","schema":"' + $Schema + '"}' + "`n"
    return ,([Text.UTF8Encoding]::new($false, $true).GetBytes($text))
}

function New-VLiteS8GoRecord {
    # Version 2. Landed is given exactly for a record naming Run: an empty list attests that nothing has landed, and a
    # record without it attests nothing.
    param([string]$Reviewed, [string[]]$Modes, [string[]]$Landed)
    $bytes = ConvertTo-VLiteS8GoRecord -Schema $script:VLiteS8GoSchema -Reviewed $Reviewed -Modes $Modes `
        -Attests ($PSBoundParameters.ContainsKey('Landed')) -Landed $Landed
    return ,$bytes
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
    $attests = $false
    $landed = $null
    try {
        $record = ConvertFrom-Json -InputObject $utf8.GetString($bytes) -ErrorAction Stop
        if ($record -isnot [Management.Automation.PSCustomObject] -or $record.schema -isnot [string] -or
            $record.reviewed -isnot [string] -or $record.modes -isnot [array]) { Stop-VLiteS8Go 'record' }
        foreach ($name in $record.modes) {
            if ($name -isnot [string]) { Stop-VLiteS8Go 'record' }
        }
        # Batch 74: landed is found by its exact name, as the canonical bytes spell it, and is a list of names. A record
        # without it attests nothing.
        foreach ($member in $record.PSObject.Properties) {
            if ([string]::Equals($member.Name, 'landed', [StringComparison]::Ordinal)) {
                $attests = $true
                $landed = $member.Value
            }
        }
        if ($attests) {
            if ($landed -isnot [array]) { Stop-VLiteS8Go 'record' }
            foreach ($name in $landed) {
                if ($name -isnot [string]) { Stop-VLiteS8Go 'record' }
            }
        }
        $canonical = ConvertTo-VLiteS8GoRecord -Schema $record.schema -Reviewed $record.reviewed -Modes $record.modes `
            -Attests $attests -Landed $landed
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
    # landed is the record's own (sorted, as its canonical bytes are), and empty for a record that does not name Run.
    $attestation = [string[]]@()
    if ($attests) { $attestation = [string[]]$landed }
    return [ordered]@{
        go = $Head
        reviewed = $record.reviewed
        modes = [string[]]$record.modes
        landed = $attestation
        committedAt = $committedAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
        expiresAt = $expiresAt.ToString("yyyy-MM-ddTHH:mm:ssZ", [Globalization.CultureInfo]::InvariantCulture)
    }
}
