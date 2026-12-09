# M10: the safety-probe suite's mutant table (CI child, evidence only)

This scratch commit's parent is `b4d0b171` on `mahpate-ha-ci-m10-probes`: ruling M10 (coordinator, 2026-12-08). Every
probe record now names where its two readbacks differ (`changedPaths`, schema `vlite.s8-safety-probe/4`), and an app
container's `""`, null and absent `ephemeralStorage` are one value, as a job container's are.
`deploy/azure-container-apps/ha/s8-safety-probes.test.ps1 -Mutants` runs the suite's own mutant table. It first runs the
suite's 58 cases, then each mutant in its own copy under `-Scratch`, outside the checkout, with the shell that runs the
suite. `S00`, a comment-only change, must survive. Each other mutant prints `<id> KILLED by <case>` or
`<id> SURVIVED`. `run-probe-mutants.ps1` runs one lane of IDs in one shell.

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
pwsh -NoProfile -File pool-briefs/m10/run-probe-mutants.ps1 -Root $root -Shell <pwsh|powershell.exe> -Ids <ids> -Out pool-results/<name>.md
```

The runner always runs under `pwsh`; `-Shell` chooses the shell the suite runs in. It writes `<name>.md`, the result
lines, and `<name>.log`, the suite's whole output, then removes its temporary directory. Leave both files
uncommitted, and change nothing else. Expect about 40 s per mutant on pwsh and about 80 s on 5.1.

When it finishes, end your summary with the whole content of `<name>.md`. Its last lines say either
`s8-safety-probes mutants: every mutant killed, the control survived, the checkout unchanged` or what went wrong.

## Rerun with kill sites: run-probe-mutants-sited.ps1

`run-probe-mutants-sited.ps1` applies the suite's own mutant table exactly as `-Mutants` does: a copy of the ha scripts
and `dd009-s8-safety.md` per mutant, outside the checkout, the find matching exactly once, `S00` a comment-only control.
It also records, for each kill, the killing case, its message and its throw site: `assertion` (the suite's `Assert`),
`module` (a module's own `s8_*_refused` or `s8_*_stopped` throw), `module-untyped` (any other throw from a module's own
line), `suite-other` (any other throw from the suite's own lines: its fakes, fixtures and worlds) or `unknown`. Every
failing case is read; the line names the first one with the best site in that order, and counts the failing cases by
site. Each mutant is bounded, at 300 s on pwsh and 600 s on 5.1, and one that runs longer is recorded as `TIMEOUT`. The
safety rules above apply unchanged.

```powershell
$root = [IO.Path]::GetFullPath((git rev-parse --show-toplevel).Trim())
Set-Location -LiteralPath $root
pwsh -NoProfile -File pool-briefs/m10/run-probe-mutants-sited.ps1 -Root $root -Shell <pwsh|powershell.exe> -Ids <ids> -Out pool-results/<name>.md
```

It writes only `pool-results/<name>.md`: a header, one tab-separated line per mutant (id, verdict, site, seconds, case,
message, site location, failing cases by site), a tally, and the last lines described above. Leave it uncommitted, and
change nothing else. End your summary with its whole content.