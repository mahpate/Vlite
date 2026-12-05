param([Parameter(Mandatory)][string]$Jobs, [Parameter(Mandatory)][string]$Result, [int]$Lanes = 3,
    [string]$Shell = 'powershell.exe')
# Pool driver for S2's capacity mutants (evidence only). Runs every single-mutant job in -Jobs over -Lanes detached
# worktrees of HEAD, created outside the checkout, each lane a queue-worker.ps1 that claims one job at a time and runs
# it with run-repo-mutants-hw.ps1 (the CI child's runner, unchanged) under -Shell. It writes exactly two files into the
# checkout, <Result>.md (the table) and <Result>.log (every job's runner output), and removes its worktrees.
$ErrorActionPreference = 'Stop'
if (-not (Get-Command pwsh -ErrorAction SilentlyContinue)) { throw 'pwsh (PowerShell 7) is required to host the runner' }
$repo = (git rev-parse --show-toplevel).Trim()
$head = (git rev-parse HEAD).Trim()
$jobDir = (Resolve-Path -LiteralPath $Jobs).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ('s2cap-mutants-' + [guid]::NewGuid().ToString('N').Substring(0, 12))
$queue = Join-Path $work 'queue'
$null = New-Item -ItemType Directory -Force -Path $queue
Copy-Item -Path (Join-Path $jobDir '*.json') -Destination $queue
$jobCount = @(Get-ChildItem -LiteralPath $queue -Filter '*.json').Count
$shellVersion = (& $Shell -NoProfile -NonInteractive -Command '$PSVersionTable.PSVersion.ToString()' | Out-String).Trim()
$started = Get-Date -Format o
Write-Output "WORK=$work"
Write-Output "PROGRESS=$(Join-Path $queue 'summary.md')"
Write-Output "HEAD=$head JOBS=$jobCount LANES=$Lanes SHELL=$Shell $shellVersion"
$lanePaths = @(for ($i = 1; $i -le $Lanes; $i++) {
        $lane = Join-Path $work "lane$i"
        $null = git -C $repo worktree add --detach $lane $head 2>&1
        if ($LASTEXITCODE -ne 0) { throw "git worktree add failed for $lane" }
        $lane
    })
$worker = Join-Path $PSScriptRoot 'queue-worker.ps1'
$runner = Join-Path $PSScriptRoot 'run-repo-mutants-hw.ps1'
$procs = @(for ($i = 0; $i -lt $Lanes; $i++) {
        $arguments = '-NoProfile -File "{0}" -Scratch "{1}" -Shell "{2}" -Queue "{3}" -Worker L{4} -Runner "{5}"' -f $worker,
            $lanePaths[$i], $Shell, $queue, ($i + 1), $runner
        Start-Process -FilePath pwsh -ArgumentList $arguments -NoNewWindow -PassThru
    })
foreach ($proc in $procs) { $proc.WaitForExit() }
$finished = Get-Date -Format o
$rows = foreach ($log in @(Get-ChildItem -LiteralPath (Join-Path $queue 'done') -Filter '*.log' | Sort-Object Name)) {
    $text = @(Get-Content -LiteralPath $log.FullName)
    $field = { param($name) $line = @($text | Where-Object { $_ -match "^$name\s+:" } | Select-Object -First 1)
        if ($line) { ($line[0] -replace "^$name\s+:\s*", '').Trim() } else { '' } }
    [pscustomobject]@{ Job = $log.BaseName; Id = (& $field 'Id'); Result = (& $field 'Result'); Seconds = (& $field 'Seconds')
        Killer = ((& $field 'Killer') -replace '\|', '&#124;'); Totals = (@($text | Where-Object { $_ -match '^MUTANTS=' }) -join '') }
}
$killed = @($rows | Where-Object { $_.Result -eq 'killed' }).Count
$table = [Collections.Generic.List[string]]::new()
$table.Add("# S2 capacity mutants: $(Split-Path -Leaf $Result)")
$table.Add('')
$table.Add("HEAD $head, $env:COMPUTERNAME, $Shell $shellVersion, $Lanes lanes, $started to $finished.")
$table.Add('')
$table.Add('| Job | Id | Result | Seconds | Killer |')
$table.Add('|---|---|---|---|---|')
foreach ($row in $rows) { $table.Add("| $($row.Job) | $($row.Id) | $($row.Result) | $($row.Seconds) | $($row.Killer) |") }
$table.Add('')
$table.Add("TOTAL jobs=$jobCount ran=$(@($rows).Count) killed=$killed not_killed=$(@($rows).Count - $killed)")
$resultPath = Join-Path $repo $Result
$null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $resultPath)
[IO.File]::WriteAllText("$resultPath.md", ($table -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
$logs = foreach ($log in @(Get-ChildItem -LiteralPath (Join-Path $queue 'done') -Filter '*.log' | Sort-Object Name)) {
    "===== $($log.BaseName)"; Get-Content -LiteralPath $log.FullName
}
$summary = @(Get-Content -LiteralPath (Join-Path $queue 'summary.md') -ErrorAction SilentlyContinue)
[IO.File]::WriteAllText("$resultPath.log", ((@("===== summary.md") + $summary + @($logs)) -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
foreach ($lane in $lanePaths) { $null = git -C $repo worktree remove --force $lane 2>&1 }
$null = git -C $repo worktree prune 2>&1
Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
$status = @(git -C $repo status --porcelain --untracked-files=all)
Write-Output ($table | Select-Object -Last 1)
Write-Output 'GIT STATUS:'
$status | Write-Output
$expected = @("$Result.md", "$Result.log" | ForEach-Object { '?? ' + ($_ -replace '\\', '/') })
$extra = @($status | Where-Object { $expected -notcontains $_ })
if ($extra) { Write-Output "UNEXPECTED CHANGES (restore them): $($extra -join '; ')"; exit 2 }
