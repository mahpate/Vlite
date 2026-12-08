# Batch 73, the M6 amendment: the safety-probe suite's mutant table (CI child, evidence only)

This scratch commit's parent is batch 73's `6bbdd5ea`: the coordinator's amendment of M6 (a job container's `""`,
null and absent `ephemeralStorage` are one value), over the shape-probe rulings M2-M7 and the fake ARM's live-shape
defaults. `deploy/azure-container-apps/ha/s8-safety-probes.test.ps1 -Mutants` runs the suite's own mutant table. It
first runs the suite's 56 cases, then each mutant in its own copy under `-Scratch`, outside the checkout, with the
shell that runs the suite. `S00`, a comment-only change, must survive. Each other mutant prints `<id> KILLED by <case>`
or `<id> SURVIVED`. `run-probe-mutants.ps1` runs one lane of IDs in one shell.

## Safety: no Azure, ever

- **Never run `az`**, and never run a suite directly. Run only `run-probe-mutants.ps1`.
- Before anything else, point your shell at a new empty Azure CLI profile:

  ```powershell
  $env:AZURE_CONFIG_DIR = Join-Path ([IO.Path]::GetTempPath()) ('vlite-az-empty-' + [guid]::NewGuid().ToString('N'))
  $null = New-Item -ItemType Directory $env:AZURE_CONFIG_DIR
  $env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
  ```

- The runner sets its own empty profile, with CLI telemetry off, for the suite. Its result's last line is
  `AZURE_CONFIG_DIR_EMPTY=True` or `False`. If it is `False`, report it at the top of your summary.
- The runner also sets `TEMP` and `TMP` to a short new directory under `C:\t`, because the pool's long `TEMP` breaks
  path bounds in these suites. For Windows PowerShell 5.1 it sets `PSModulePath` to the Machine value.

## Run from git's own top-level

The suites assert that `git rev-parse --show-toplevel` is the checkout they were loaded from, so start there:

```powershell
$root = [IO.Path]::GetFullPath((git rev-parse --show-toplevel).Trim())
Set-Location -LiteralPath $root
pwsh -NoProfile -File pool-briefs/b73-amend/run-probe-mutants.ps1 -Root $root -Shell <pwsh|powershell.exe> -Ids <ids> -Out pool-results/<name>.md
```

The runner always runs under `pwsh`; `-Shell` chooses the shell the suite runs in. It writes `<name>.md`, the result
lines, and `<name>.log`, the suite's whole output, then removes its temporary directory. Leave both files
uncommitted, and change nothing else. Expect about 75 s per mutant on pwsh and about 135 s on 5.1.
