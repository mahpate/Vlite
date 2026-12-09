param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][ValidateSet('pwsh', 'powershell.exe')][string]$Shell,
    [Parameter(Mandatory)][string]$Ids,
    [Parameter(Mandatory)][string]$Out,
    [string]$ShortRoot = 'C:\t',
    [int]$MutantSeconds = 0
)
# One lane of s8-safety-probes.test.ps1's own mutant table, applied exactly as its -Mutants harness applies it (a copy of
# the ha scripts and dd009-s8-safety.md per mutant, the find matching once, S00 a comment-only control), with two
# additions for the record: each copy's Case also prints the throw site of its failure, and each mutant is bounded by
# MutantSeconds. Each result line: id, verdict, kill site, seconds, killing case, message, site. A kill site is
# "assertion" (the suite's Assert), "module" (a module's own s8_*_refused or s8_*_stopped throw) or "other".
$PSNativeCommandUseErrorActionPreference = $false
$ErrorActionPreference = 'Stop'
$Root = [IO.Path]::GetFullPath($Root)
Set-Location -LiteralPath $Root
$short = Join-Path $ShortRoot ([guid]::NewGuid().ToString('N').Substring(0, 8))
$null = New-Item -ItemType Directory -Force -Path $short
$env:TEMP = $short
$env:TMP = $short
$azureEmpty = Join-Path $short 'az'
$null = New-Item -ItemType Directory -Path $azureEmpty
$env:AZURE_CONFIG_DIR = $azureEmpty
$env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
if ($Shell -ceq 'powershell.exe') { $env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine') }
if ($MutantSeconds -le 0) { $MutantSeconds = if ($Shell -ceq 'powershell.exe') { 600 } else { 300 } }
$ha = Join-Path $Root 'deploy\azure-container-apps\ha'
$suitePath = Join-Path $ha 's8-safety-probes.test.ps1'
$doc = 'docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s8-safety.md'
$text = [IO.File]::ReadAllText($suitePath)
$start = $text.IndexOf("    `$table = @'", [StringComparison]::Ordinal)
$end = $text.IndexOf("`n'@", $start + 1, [StringComparison]::Ordinal)
if ($start -lt 0 -or $end -lt 0) { throw 'the suite''s mutant table was not found' }
$table = $text.Substring($start, $end - $start)
$table = $table.Substring($table.IndexOf("`n", [StringComparison]::Ordinal) + 1)
$changes = @(foreach ($line in ($table -split "`r?`n")) { if ($line.Trim()) { ,($line -split ' @@ ') } })
$byId = @{}
foreach ($change in $changes) { $byId[$change[0]] = $change }
$wanted = @($Ids.Split(',') | Where-Object { $_ })
$unknown = @($wanted | Where-Object { $_ -cne 'S00' -and -not $byId.ContainsKey($_) })
if ($unknown.Count -gt 0) { throw "Unknown mutant IDs: $($unknown -join ',')" }
$caseAnchor = 'try { $null = & $Body } catch { $script:Failed.Add($Name); Write-Output "FAIL $Name : $($_.Exception.Message)" }'
$caseSited = 'try { $null = & $Body } catch { $script:Failed.Add($Name); Write-Output "FAIL $Name : $($_.Exception.Message) @@AT $($_.InvocationInfo.ScriptName):$($_.InvocationInfo.ScriptLineNumber)" }'
$assertText = '    if (-not $Value) { throw $Message }'
$sources = @(Get-ChildItem -LiteralPath $ha -Filter '*.ps1' | ForEach-Object { $_.FullName }) + @(Join-Path $Root $doc)
$hashes = @{}
foreach ($source in $sources) { $hashes[$source] = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash }
$head = (& git -C $Root rev-parse HEAD).Trim()
$version = (& $Shell -NoProfile -Command '$PSVersionTable.PSVersion.ToString()' | Select-Object -Last 1)
$lines = [Collections.Generic.List[string]]::new()
$lines.Add("# s8-safety-probes mutants with kill sites, $Shell $version, at $head ($(Get-Date -Format o)), bound $MutantSeconds s")
$lines.Add("ids $Ids")
$lines.Add('')
$target = Join-Path $Root $Out
$null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target)
$clock = [Diagnostics.Stopwatch]::StartNew()
$wrong = [Collections.Generic.List[string]]::new()
$tally = @{}
foreach ($id in $wanted) {
    $copy = Join-Path $short "s\$id"
    $directory = Join-Path $copy 'deploy\azure-container-apps\ha'
    $null = [IO.Directory]::CreateDirectory($directory)
    Copy-Item -Path (Join-Path $ha '*.ps1') -Destination $directory
    $null = [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName((Join-Path $copy $doc)))
    Copy-Item -LiteralPath (Join-Path $Root $doc) -Destination (Join-Path $copy $doc)
    if ($id -ceq 'S00') {
        $path = Join-Path $directory 's8-safety-probes.ps1'
        $mutated = [IO.File]::ReadAllText($path) + "# Comment-only control.`r`n"
    } else {
        $change = $byId[$id]
        $path = Join-Path $directory $change[1]
        if ($change[1] -ceq 'dd009-s8-safety.md') { $path = Join-Path $copy $doc }
        $source = [IO.File]::ReadAllText($path)
        $count = [regex]::Matches($source, [regex]::Escape($change[2])).Count
        if ($count -ne 1) { throw "Mutant $id must match exactly once, matched $($count): $($change[2])" }
        $replacement = $change[3]
        if ($replacement -ceq '<nothing>') { $replacement = '' }
        $mutated = $source.Replace($change[2], $replacement)
    }
    [IO.File]::WriteAllText($path, $mutated, [Text.UTF8Encoding]::new($false))
    $copySuite = Join-Path $directory 's8-safety-probes.test.ps1'
    $suiteText = [IO.File]::ReadAllText($copySuite)
    if ([regex]::Matches($suiteText, [regex]::Escape($caseAnchor)).Count -ne 1) { throw 'the copy''s Case was not found once' }
    [IO.File]::WriteAllText($copySuite, $suiteText.Replace($caseAnchor, $caseSited), [Text.UTF8Encoding]::new($false))
    $suiteLines = [IO.File]::ReadAllLines($copySuite)
    $assertLine = 0
    for ($i = 0; $i -lt $suiteLines.Count; $i++) { if ($suiteLines[$i] -ceq $assertText) { $assertLine = $i + 1 } }
    $one = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::new()
    $process.StartInfo.FileName = (Get-Command $Shell).Source
    $process.StartInfo.Arguments = '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + $copySuite + '"'
    $process.StartInfo.WorkingDirectory = $Root
    $process.StartInfo.UseShellExecute = $false
    $process.StartInfo.RedirectStandardOutput = $true
    $process.StartInfo.RedirectStandardError = $true
    $null = $process.Start()
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    $timedOut = -not $process.WaitForExit($MutantSeconds * 1000)
    if ($timedOut) { try { $process.Kill($true) } catch { } ; $null = $process.WaitForExit(30000) }
    $output = $stdout.Result + $stderr.Result
    $exitCode = if ($timedOut) { -1 } else { $process.ExitCode }
    $process.Dispose()
    $secs = [int]$one.Elapsed.TotalSeconds
    Remove-Item -LiteralPath $copy -Recurse -Force -ErrorAction SilentlyContinue
    $fail = @($output -split "`r?`n" | Where-Object { $_.StartsWith('FAIL ') } | Select-Object -First 1)
    $case = ''; $message = ''; $at = ''; $site = ''
    if ($fail.Count -eq 1) {
        $body = $fail[0].Substring(5)
        $parts = $body.Split([string[]]@(' : '), 2, [StringSplitOptions]::None)
        $case = $parts[0]
        $rest = if ($parts.Count -gt 1) { $parts[1] } else { '' }
        $cut = $rest.LastIndexOf(' @@AT ', [StringComparison]::Ordinal)
        if ($cut -ge 0) { $message = $rest.Substring(0, $cut); $at = $rest.Substring($cut + 6) } else { $message = $rest }
        if ($at -ceq ($copySuite + ':' + $assertLine)) { $site = 'assertion' }
        elseif ($message -cmatch '\As8_[a-z0-9_]+_(refused|stopped)\b' -and -not $at.StartsWith($copySuite, [StringComparison]::OrdinalIgnoreCase)) { $site = 'module' }
        else { $site = 'other' }
        $at = $at.Replace($copy, '<copy>')
    }
    if ($id -ceq 'S00') {
        $verdict = if ($exitCode -eq 0) { 'SURVIVED (the comment-only control)' } else { $wrong.Add('S00 killed'); 'KILLED (the control)' }
    } elseif ($timedOut) {
        $verdict = 'TIMEOUT'; $wrong.Add("$id timed out")
    } elseif ($exitCode -ne 0 -and $output -notmatch 'ParserError|Unexpected token|Missing closing' -and $fail.Count -eq 1) {
        $verdict = 'KILLED'
    } else {
        $verdict = 'SURVIVED'; $wrong.Add($id)
    }
    if (-not $tally.ContainsKey("$verdict/$site")) { $tally["$verdict/$site"] = 0 }
    $tally["$verdict/$site"]++
    $message = $message -replace '\s+', ' '
    if ($message.Length -gt 300) { $message = $message.Substring(0, 300) + '...' }
    $line = "$id`t$verdict`t$site`t${secs}s`t$case`t$message`t$at"
    $lines.Add($line)
    [IO.File]::WriteAllLines($target, [string[]]$lines)
}
foreach ($source in $sources) {
    if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -cne $hashes[$source]) { $wrong.Add("changed $source") }
}
$lines.Add('')
$lines.Add("tally: $((@($tally.Keys | Sort-Object | ForEach-Object { "$_=$($tally[$_])" })) -join ' '); $([math]::Round($clock.Elapsed.TotalSeconds)) s")
if ($wrong.Count) { $lines.Add("s8-safety-probes mutants: wrong: $($wrong -join ', ')") }
else { $lines.Add('s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged') }
$lines.Add("AZURE_CONFIG_DIR_EMPTY=$(@(Get-ChildItem -LiteralPath $azureEmpty -Recurse -Force).Count -eq 0)")
[IO.File]::WriteAllLines($target, [string[]]$lines)
Set-Location -LiteralPath $Root
Remove-Item -LiteralPath $short -Recurse -Force -ErrorAction SilentlyContinue