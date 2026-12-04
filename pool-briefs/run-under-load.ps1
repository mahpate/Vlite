param([Parameter(Mandatory)][string]$Binary, [int]$Burners = 32, [int]$Workers = 4, [int]$RunsPerWorker = 5,
    [string]$Test = 'server::gateway_mode::tests::gateway_checks_epoch_before_stream', [Parameter(Mandatory)][string]$Log, [switch]$Prefix)
# Runs one lib test repeatedly under CPU load: $Burners busy-loop processes plus $Workers concurrent
# runners. Every burner is stopped by its own process ID at the end, whatever happens.
$started = [Collections.Generic.List[object]]::new()
try {
    for ($i = 0; $i -lt $Burners; $i++) {
        $started.Add((Start-Process -FilePath 'powershell.exe' -ArgumentList '-NoProfile', '-NonInteractive', '-Command', 'while ($true) { }' -WindowStyle Hidden -PassThru))
    }
    Start-Sleep -Seconds 3
    $jobs = for ($w = 0; $w -lt $Workers; $w++) {
        Start-Job -ScriptBlock { param($Binary, $Test, $Runs, $Worker, $Prefix)
            for ($r = 0; $r -lt $Runs; $r++) {
                $filter = if ($Prefix) { @($Test, '--test-threads', '4') } else { @('--exact', $Test, '--test-threads', '1') }
                $out = @(& $Binary @filter 2>&1 | ForEach-Object { [string]$_ })
                $why = @($out | Where-Object { $_ -match 'panicked|left:|right:|backend_timeout|504|test result|FAILED' } | Select-Object -First 40) -join ' | '
                [pscustomobject]@{ Worker = $Worker; Run = $r; Exit = $LASTEXITCODE; Why = $why }
            }
        } -ArgumentList $Binary, $Test, $RunsPerWorker, $w, $Prefix.IsPresent
    }
    $results = @($jobs | Wait-Job | Receive-Job)
} finally {
    foreach ($p in $started) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue } }
}
$failed = @($results | Where-Object Exit -ne 0)
$lines = @("binary=$Binary burners=$Burners workers=$Workers runs=$($results.Count) failed=$($failed.Count)")
$lines += @($failed | ForEach-Object { "  worker $($_.Worker) run $($_.Run) exit $($_.Exit): $($_.Why)" })
$lines | Set-Content -LiteralPath $Log
$lines
