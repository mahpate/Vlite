param(
    [Parameter(Mandatory)][string]$MutantsFile,
    [Parameter(Mandatory)][string]$Scratch,
    [string]$Suite = 'deploy\azure-container-apps\ha\s8-scenarios.test.ps1',
    [string]$Shell = 'pwsh'
)
# Sequential runner for repository mutants (decision 21 evidence): product-source and doc edits
# that the HA suites' drift guards must catch. Each mutant edits files of the scratch worktree in
# place (every find must match exactly once when applied), writes them anew, runs the suite with the
# scratch as its repository, then restores the exact original bytes and checks their SHA-256.
# Nonzero exit = killed. Sequential, because every mutant shares the scratch's src.
$ErrorActionPreference = 'Stop'
$mutants = @(Get-Content -LiteralPath $MutantsFile -Raw | ConvertFrom-Json)
$sha = [Security.Cryptography.SHA256]::Create()
function Hash([byte[]]$Bytes) { [BitConverter]::ToString($sha.ComputeHash($Bytes)).Replace('-', '') }
$results = foreach ($mutant in $mutants) {
    $path = Join-Path $Scratch $mutant.file
    $original = [IO.File]::ReadAllBytes($path)
    $before = Hash $original
    $text = [Text.UTF8Encoding]::new($false).GetString($original)
    $badEdit = $false
    foreach ($edit in @($mutant.edits)) {
        $count = ([regex]::Matches($text, [regex]::Escape($edit.find))).Count
        if ($count -ne 1 -or $edit.find -ceq $edit.replace) { $badEdit = $true; break }
        $text = $text.Replace($edit.find, $edit.replace)
    }
    if ($badEdit) {
        [pscustomobject]@{ Id = $mutant.id; Result = 'BAD-MUTANT'; Exit = $null; Seconds = 0; Evidence = '' }
        continue
    }
    $clock = [Diagnostics.Stopwatch]::StartNew()
    try {
        [IO.File]::WriteAllBytes($path, [Text.UTF8Encoding]::new($false).GetBytes($text))
        $out = @(& $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File (Join-Path $Scratch $Suite) 2>&1 | ForEach-Object { [string]$_ })
        $exit = $LASTEXITCODE
    } finally {
        [IO.File]::WriteAllBytes($path, $original)
    }
    if ((Hash ([IO.File]::ReadAllBytes($path))) -cne $before) { throw "$($mutant.id): $path was not restored" }
    $reason = @($out | Where-Object { $_ -match '\|\s+\S' -or $_ -match 'checks passed' -or $_ -match '^\S.*(re-derive|no longer|changed|not )' } | Select-Object -Last 1)
    $fails = @($out | Where-Object { $_ -match '^FAIL ' })
    $summary = @($out | Where-Object { $_ -match '^\S+: \d+ checks' } | Select-Object -Last 1)
    [pscustomobject]@{ Id = $mutant.id; Result = $(if ($exit -ne 0) { 'killed' } else { 'SURVIVED' }); Exit = $exit
        Seconds = [math]::Round($clock.Elapsed.TotalSeconds, 1); Evidence = $(if ($reason) { ([string]$reason[0]).Trim() } else { '' })
        Failed = $fails.Count; FirstFail = $(if ($fails) { ($fails[0] -replace '^FAIL ', '' -replace ' : .*$', '').Trim() } else { '' })
        Summary = $(if ($summary) { ([string]$summary[0]).Trim() } else { '' }) }
}
if ($env:VLITE_MUTANT_DETAIL) {
    $results | Select-Object Id, Result, Exit, Failed, Summary, FirstFail | Format-List | Out-String -Width 400 | Write-Output
}
$results | Format-Table -AutoSize -Wrap | Out-String -Width 260 | Write-Output
$survived = @($results | Where-Object { $_.Result -ne 'killed' })
Write-Output "MUTANTS=$(@($results).Count) KILLED=$(@($results | Where-Object Result -eq 'killed').Count) NOT_KILLED=$($survived.Count)"
