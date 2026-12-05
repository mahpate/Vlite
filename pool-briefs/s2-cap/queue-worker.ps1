param([Parameter(Mandatory)][string]$Scratch, [Parameter(Mandatory)][string]$Shell, [Parameter(Mandatory)][string]$Queue,
    [Parameter(Mandatory)][string]$Worker, [Parameter(Mandatory)][string]$Runner)
# A mutant-queue worker (S2's queue-worker.ps1, after the CI child's d41 one): claims one job at a time by an atomic
# rename, runs that one mutant with the runner in its own scratch worktree against the suite its prefix names, and
# keeps the runner's output per job.
$ErrorActionPreference = 'Stop'
$suites = @{
    q = 'qualify-disposable-writer.test.ps1'; r = 'qualify-disposable-writer.test.ps1'; z = 's8-scenarios.test.ps1'
    k = 's8-capacity.test.ps1'; l = 's8-log-channel.test.ps1'; t = 'disposable-writer-template.test.ps1'
}
$claimed = Join-Path $Queue 'claimed'
$done = Join-Path $Queue 'done'
$null = New-Item -ItemType Directory -Force -Path $claimed, $done
$env:VLITE_MUTANT_DETAIL = '1'
while ($true) {
    $job = $null
    foreach ($file in @(Get-ChildItem -LiteralPath $Queue -File -Filter '*.json' | Sort-Object Name)) {
        $target = Join-Path $claimed "$($file.BaseName).$Worker.json"
        try { Move-Item -LiteralPath $file.FullName -Destination $target -ErrorAction Stop; $job = Get-Item -LiteralPath $target; break }
        catch { continue }
    }
    if ($null -eq $job) { break }
    $suite = 'deploy\azure-container-apps\ha\' + $suites[$job.BaseName.Split('-')[1]]
    $log = Join-Path $done "$($job.BaseName).log"
    $clock = [Diagnostics.Stopwatch]::StartNew()
    & pwsh -NoProfile -File $Runner -MutantsFile $job.FullName -Scratch $Scratch -Suite $suite -Shell $Shell *>&1 |
        ForEach-Object { [string]$_ } | Set-Content -LiteralPath $log -Encoding utf8
    $last = @(Get-Content -LiteralPath $log | Where-Object { $_ -match '^MUTANTS=' } | Select-Object -Last 1)
    $killer = @(Get-Content -LiteralPath $log | Where-Object { $_ -match '^Killer\s+:' } | Select-Object -First 1)
    Add-Content -LiteralPath (Join-Path $Queue 'summary.md') -Value ("{0} {1} {2} {3:N1} min: {4} {5}" -f (Get-Date -Format s), $Worker,
        $job.BaseName, $clock.Elapsed.TotalMinutes, ($last -join ''), ($killer -join ''))
}
Add-Content -LiteralPath (Join-Path $Queue 'summary.md') -Value "$Worker DONE $(Get-Date -Format o)"
