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
    # h-wiring: Windows PowerShell 5.1 prints a throw as its message, then "At <file>:<line> char:<n>"; keep that message.
    # HW4: 5.1 hard-wraps it at 119 columns here, so a full-width line before its last one is part of it.
    $at = @(for ($i = 1; $i -lt $out.Count; $i++) {
            if ($out[$i] -match '^At .+:\d+ char:\d+') {
                $k = $i - 1
                while ($k -gt 0 -and $out[$k - 1].Length -eq 119 -and ($i - $k) -lt 12) { $k-- }
                ($out[$k..($i - 1)] -join '')
            }
        })
    # h-wiring HW4: pwsh's concise view wraps the message on "     | " lines after its "~~~" marker, with ANSI colours;
    # strip them, then join the last message.
    $plain = @($out | ForEach-Object { $_ -replace '\x1b\[[0-9;]*m', '' })
    $wrapped = ''
    for ($i = 0; $i -lt $plain.Count; $i++) {
        if ($plain[$i] -notmatch '^\s+\|\s+~+\s*$') { continue }
        $parts = [Collections.Generic.List[string]]::new()
        for ($j = $i + 1; $j -lt $plain.Count -and $plain[$j] -match '^\s+\|\s(.*)$'; $j++) { $parts.Add($Matches[1].Trim()) }
        if ($parts.Count) { $wrapped = $parts -join ' ' }
    }
    if (-not $at -and $wrapped) { $at = @($wrapped) }
    [pscustomobject]@{ Id = $mutant.id; Result = $(if ($exit -ne 0) { 'killed' } else { 'SURVIVED' }); Exit = $exit
        Seconds = [math]::Round($clock.Elapsed.TotalSeconds, 1); Evidence = $(if ($reason) { ([string]$reason[0]).Trim() } else { '' })
        Failed = $fails.Count; FirstFail = $(if ($fails) { ($fails[0] -replace '^FAIL ', '' -replace ' : .*$', '').Trim() } else { '' })
        Summary = $(if ($summary) { ([string]$summary[0]).Trim() } else { '' }); Killer = $(if ($at) { ([string]$at[0]).Trim() } else { '' }) }
}
if ($env:VLITE_MUTANT_DETAIL) {
    $results | Select-Object Id, Result, Exit, Seconds, Killer, Summary | Format-List | Out-String -Width 400 | Write-Output
}
$results | Format-Table -AutoSize -Wrap | Out-String -Width 260 | Write-Output
$survived = @($results | Where-Object { $_.Result -ne 'killed' })
Write-Output "MUTANTS=$(@($results).Count) KILLED=$(@($results | Where-Object Result -eq 'killed').Count) NOT_KILLED=$($survived.Count)"
