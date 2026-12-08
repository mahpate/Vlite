param(
    [Parameter(Mandatory)][string]$Root,
    [Parameter(Mandatory)][ValidateSet('pwsh', 'powershell.exe')][string]$Shell,
    [Parameter(Mandatory)][string]$Ids,
    [Parameter(Mandatory)][string]$Out
)
# One lane of s8-safety-probes.test.ps1's own mutant table (-Mutants -MutantIds) in the chosen shell: a short TEMP and
# TMP, an empty Azure CLI profile, no CLI telemetry, and for Windows PowerShell 5.1 the Machine PSModulePath.
$PSNativeCommandUseErrorActionPreference = $false
$Root = [IO.Path]::GetFullPath($Root)
Set-Location -LiteralPath $Root
$short = Join-Path 'C:\t' ([guid]::NewGuid().ToString('N').Substring(0, 8))
$null = New-Item -ItemType Directory -Force -Path $short
$env:TEMP = $short
$env:TMP = $short
$azureEmpty = Join-Path $short 'az'
$null = New-Item -ItemType Directory -Path $azureEmpty
$env:AZURE_CONFIG_DIR = $azureEmpty
$env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
if ($Shell -ceq 'powershell.exe') { $env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine') }
$suite = Join-Path $Root 'deploy\azure-container-apps\ha\s8-safety-probes.test.ps1'
$head = (& git -C $Root rev-parse HEAD).Trim()
$version = (& $Shell -NoProfile -Command '$PSVersionTable.PSVersion.ToString()' | Select-Object -Last 1)
$clock = [Diagnostics.Stopwatch]::StartNew()
$output = @(& $Shell -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $suite -Mutants -Scratch (Join-Path $short 's') -MutantIds $Ids 2>&1 |
    ForEach-Object { [string]$_ })
$code = $LASTEXITCODE
$clock.Stop()
$lines = [Collections.Generic.List[string]]::new()
$lines.Add("# s8-safety-probes mutants, $Shell $version, at $head ($(Get-Date -Format o))")
$lines.Add("exit $code, $([math]::Round($clock.Elapsed.TotalSeconds)) s, ids $Ids")
$lines.Add('')
foreach ($line in $output) {
    if ($line -cmatch '^[A-Z][0-9]{2} (KILLED|SURVIVED)' -or $line -cmatch '^s8-safety-probes') { $lines.Add($line.Substring(0, [Math]::Min(400, $line.Length))) }
}
$lines.Add("AZURE_CONFIG_DIR_EMPTY=$(@(Get-ChildItem -LiteralPath $azureEmpty -Recurse -Force).Count -eq 0)")
$target = Join-Path $Root $Out
$null = New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target)
[IO.File]::WriteAllLines($target, [string[]]$lines)
[IO.File]::WriteAllLines(($target -replace '\.md$', '.log'), [string[]]$output)
Set-Location -LiteralPath $Root
Remove-Item -LiteralPath $short -Recurse -Force -ErrorAction SilentlyContinue
