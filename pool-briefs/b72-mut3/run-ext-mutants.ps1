param(
    [Parameter(Mandatory)][string]$MutantsFile,
    [Parameter(Mandatory)][string]$Root,
    [ValidateSet('pwsh', 'powershell.exe')][string]$Shell = 'pwsh',
    [string[]]$Ids = @(),
    [string]$Out = '',
    [switch]$CheckOnly
)
# Sequential runner for batch 72's external mutants (QDW and ARM sender). Each mutant edits one module of the checkout at
# Root in place: every find must match exactly once when applied, in order, and differ from its replacement. It then runs
# its suite, or the suite's prefix through the exact cut line plus the suite's own summary line and finally block, in a new
# process of Shell, restores the module's exact bytes and checks their SHA-256. Nonzero exit without a parse error =
# killed. A mutant with no edits is the comment-only control: one comment line is appended, and it must survive.
# -CheckOnly applies and restores every mutant's edits without running anything.
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path -LiteralPath $Root).Path
if ($Out -and -not [IO.Path]::IsPathRooted($Out)) { $Out = Join-Path $Root $Out }
$mutants = @(Get-Content -LiteralPath $MutantsFile -Raw | ConvertFrom-Json)
$Ids = @($Ids | ForEach-Object { $_ -split ',' } | Where-Object { $_ })
if ($Ids.Count) {
    $unknown = @($Ids | Where-Object { $_ -cnotin @($mutants | ForEach-Object { $_.id }) })
    if ($unknown.Count) { throw "unknown mutant IDs: $($unknown -join ',')" }
    $mutants = @($mutants | Where-Object { $Ids -ccontains $_.id })
}
$utf8 = [Text.UTF8Encoding]::new($false)
$hasher = [Security.Cryptography.SHA256]::Create()
# Coordinator rule (2026-12-05): every suite runs with an empty Azure CLI profile and no CLI telemetry, so a mutant that
# drops an injected seam can't get a token from the signed-in profile; the profile must still be empty at the end.
$azureEmpty = Join-Path ([IO.Path]::GetTempPath()) ('vlite-az-empty-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory $azureEmpty
$env:AZURE_CONFIG_DIR = $azureEmpty
$env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
function Get-Hash([byte[]]$Bytes) { [BitConverter]::ToString($hasher.ComputeHash($Bytes)).Replace('-', '') }

# One prefix per suite and cut, from the unmutated suite (mutants edit modules only).
$prefixes = @{}
function Get-SuitePath($Mutant) {
    $suite = Join-Path $Root $Mutant.suite
    if ([string]::IsNullOrEmpty([string]$Mutant.cut)) { return $suite }
    $key = "$($Mutant.suite)|$($Mutant.cut)"
    if ($prefixes.ContainsKey($key)) { return $prefixes[$key] }
    $lines = [IO.File]::ReadAllLines($suite)
    $cut = @(for ($i = 0; $i -lt $lines.Count; $i++) { if ([string]::Equals($lines[$i], [string]$Mutant.cut, [StringComparison]::Ordinal)) { $i } })
    if ($cut.Count -ne 1) { throw "$($Mutant.id): the cut line must occur once in $($Mutant.suite), found $($cut.Count)" }
    $summary = -1
    for ($i = $lines.Count - 1; $i -ge 0; $i--) { if ($lines[$i] -match 'Write-Output ".*: \$script:Checks checks passed"') { $summary = $i; break } }
    if ($summary -le $cut[0]) { throw "$($Mutant.id): no summary line after the cut" }
    $name = 'zz-mut-' + (Get-Hash ($utf8.GetBytes($key))).Substring(0, 8).ToLowerInvariant() + '.test.ps1'
    $path = Join-Path (Split-Path -Parent $suite) $name
    $prefix = @($lines[0..$cut[0]]) + @($lines[$summary..($lines.Count - 1)])
    [IO.File]::WriteAllText($path, (($prefix -join "`r`n") + "`r`n"), $utf8)
    $prefixes[$key] = $path
    return $path
}

function Get-Killer([string[]]$Out) {
    # Windows PowerShell 5.1 prints a throw as its message, then "At <file>:<line> char:<n>", hard-wrapped at 119
    # columns; pwsh's concise view wraps the message on "     | " lines after its "~~~" marker, with ANSI colours.
    $plain = @($Out | ForEach-Object { $_ -replace '\x1b\[[0-9;]*m', '' })
    $at = @(for ($i = 1; $i -lt $plain.Count; $i++) {
            if ($plain[$i] -match '^At .+:\d+ char:\d+') {
                $k = $i - 1
                while ($k -gt 0 -and $plain[$k - 1].Length -eq 119 -and ($i - $k) -lt 12) { $k-- }
                ($plain[$k..($i - 1)] -join '')
            }
        })
    if ($at.Count) { return ([string]$at[0]).Trim() }
    $wrapped = ''
    for ($i = 0; $i -lt $plain.Count; $i++) {
        if ($plain[$i] -notmatch '^\s+\|\s+~+\s*$') { continue }
        $parts = [Collections.Generic.List[string]]::new()
        for ($j = $i + 1; $j -lt $plain.Count -and $plain[$j] -match '^\s+\|\s(.*)$'; $j++) { $parts.Add($Matches[1].Trim()) }
        if ($parts.Count) { $wrapped = $parts -join ' ' }
    }
    if ($wrapped) { return $wrapped }
    $last = @($plain | Where-Object { $_.Trim() } | Select-Object -Last 1)
    if ($last.Count) { return ([string]$last[0]).Trim() }
    return ''
}

$results = [Collections.Generic.List[object]]::new()
try {
    foreach ($mutant in $mutants) {
        $path = Join-Path $Root $mutant.file
        $original = [IO.File]::ReadAllBytes($path)
        $before = Get-Hash $original
        $text = $utf8.GetString($original)
        $bad = ''
        $edits = @($mutant.edits)
        if ($edits.Count -eq 0) { $text = $text + "# Comment-only control.`r`n" }
        foreach ($edit in $edits) {
            $count = ([regex]::Matches($text, [regex]::Escape([string]$edit.find))).Count
            if ($count -ne 1 -or [string]::Equals([string]$edit.find, [string]$edit.replace, [StringComparison]::Ordinal)) {
                $bad = "find matched $count times: $(([string]$edit.find).Substring(0, [Math]::Min(80, ([string]$edit.find).Length)))"
                break
            }
            $text = $text.Replace([string]$edit.find, [string]$edit.replace)
        }
        if ($bad) {
            $results.Add([pscustomobject]@{ Id = $mutant.id; Result = 'BAD-MUTANT'; Exit = $null; Seconds = 0; Killer = $bad; Why = $mutant.why })
            continue
        }
        if ($CheckOnly) {
            $results.Add([pscustomobject]@{ Id = $mutant.id; Result = 'applies'; Exit = $null; Seconds = 0; Killer = ''; Why = $mutant.why })
            continue
        }
        $suite = Get-SuitePath $mutant
        $clock = [Diagnostics.Stopwatch]::StartNew()
        try {
            [IO.File]::WriteAllBytes($path, $utf8.GetBytes($text))
            $output = @(& $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $suite 2>&1 | ForEach-Object { [string]$_ })
            $exit = $LASTEXITCODE
        } finally {
            [IO.File]::WriteAllBytes($path, $original)
        }
        if ((Get-Hash ([IO.File]::ReadAllBytes($path))) -cne $before) { throw "$($mutant.id): $path was not restored" }
        $parse = @($output | Where-Object { $_ -match 'ParserError|Unexpected token|Missing closing|The term .* is not recognized' })
        $control = $edits.Count -eq 0
        $result = if ($control) { if ($exit -eq 0) { 'survived (control)' } else { 'CONTROL-FAILED' } }
            elseif ($exit -ne 0 -and $parse.Count -eq 0) { 'killed' } elseif ($exit -ne 0) { 'BROKEN' } else { 'SURVIVED' }
        $summary = @($output | Where-Object { $_ -match ': \d+ checks passed' } | Select-Object -Last 1)
        $killer = if ($exit -ne 0) { Get-Killer $output } elseif ($summary.Count) { ([string]$summary[0]).Trim() } else { '' }
        $results.Add([pscustomobject]@{ Id = $mutant.id; Result = $result; Exit = $exit; Seconds = [math]::Round($clock.Elapsed.TotalSeconds, 1)
            Killer = $killer; Why = $mutant.why })
        Write-Output ("{0} {1} ({2} s): {3}" -f $mutant.id, $result, [math]::Round($clock.Elapsed.TotalSeconds), $killer.Substring(0, [Math]::Min(200, $killer.Length)))
    }
} finally {
    foreach ($prefix in @($prefixes.Values)) { Remove-Item -LiteralPath $prefix -Force -ErrorAction SilentlyContinue }
}
$version = (& $Shell -NoProfile -Command '$PSVersionTable.PSVersion.ToString()').Trim()
$head = (& git -C $Root rev-parse HEAD).Trim()
$lines = [Collections.Generic.List[string]]::new()
$lines.Add("# External mutants: $Shell $version at $head ($(Get-Date -Format o))")
$lines.Add('')
$lines.Add('| ID | Mutant | Result | Exit | s | Deciding message |')
$lines.Add('|---|---|---|---|---|---|')
foreach ($r in $results) {
    $lines.Add(('| {0} | {1} | {2} | {3} | {4} | {5} |' -f $r.Id, ([string]$r.Why).Replace('|', '&#124;'), $r.Result, $r.Exit, $r.Seconds,
        ([string]$r.Killer).Replace('|', '&#124;').Substring(0, [Math]::Min(300, ([string]$r.Killer).Length))))
}
$notKilled = @($results | Where-Object { $_.Result -notin @('killed', 'survived (control)', 'applies') })
$lines.Add('')
$lines.Add("MUTANTS=$($results.Count) KILLED=$(@($results | Where-Object Result -eq 'killed').Count) CONTROLS_SURVIVED=$(@($results | Where-Object Result -eq 'survived (control)').Count) OTHER=$($notKilled.Count)")
$azureFiles = @(Get-ChildItem -LiteralPath $azureEmpty -Recurse -Force | ForEach-Object { $_.FullName.Substring($azureEmpty.Length) })
$lines.Add("AZURE_CONFIG_DIR_EMPTY=$($azureFiles.Count -eq 0)$(if ($azureFiles.Count) { ' (' + ($azureFiles -join ', ') + ')' })")
Remove-Item -LiteralPath $azureEmpty -Recurse -Force -ErrorAction SilentlyContinue
if ($Out) {
    $outDirectory = Split-Path -Parent ([IO.Path]::GetFullPath($Out))
    $null = [IO.Directory]::CreateDirectory($outDirectory)
    [IO.File]::WriteAllLines($Out, [string[]]$lines)
}
$lines | Write-Output
