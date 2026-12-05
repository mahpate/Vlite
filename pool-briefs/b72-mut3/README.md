# Batch 72 external mutants, round 3 (CI child, evidence only)

Round 3 reruns round 2's open lanes at `ad31a960` and later, under the empty Azure CLI profile rule (coordinator,
2026-12-05). Round 2 ran at `8a45ac5e`, before that guard. There, one mutant (CW07) dropped an injected seam and
reached a live default that asked the worker's signed-in `az` for a token.

`run-ext-mutants.ps1` runs the mutants in a spec against this commit's tree. For each mutant it:

1. edits one module in place;
2. runs `qualify-disposable-writer.test.ps1`, or its prefix through the mutant's cut line, or `s8-arm-transport.test.ps1`,
   in a new process of the chosen shell;
3. restores the module's exact bytes and checks their SHA-256.

A nonzero exit without a parse error counts as killed. Each comment-only control (`Q00`, `A00`, `PI00`, `PC00`) must
survive; if a control is killed, that lane proves nothing.

| Spec | Mutants |
| --- | --- |
| `b72-mutants.json` | Built by `b72-spec.ps1`: QDW's live go, its runners, gates, cleanup wiring and Run's W1b listing call, and the ARM sender's gate |
| `b72-mutants-pi.json` | Image's admission of the run folder and its four outputs (lane 1, F4) |
| `b72-mutants-pc.json` | Plan's and the command scope's R2b probe listing, and PC07: Plan's probes in the runner's order |

## Safety: no Azure, ever

- **Never run `az`**, and never run a suite directly. Run suites only through `run-ext-mutants.ps1`.
- Before anything else, point your shell at a new empty Azure CLI profile:

  ```powershell
  $env:AZURE_CONFIG_DIR = Join-Path ([IO.Path]::GetTempPath()) ('vlite-az-empty-' + [guid]::NewGuid().ToString('N'))
  $null = New-Item -ItemType Directory $env:AZURE_CONFIG_DIR
  $env:AZURE_CORE_COLLECT_TELEMETRY = 'false'
  ```

- The runner then sets its own empty profile, with CLI telemetry off, for every suite it starts. Its last result line is
  `AZURE_CONFIG_DIR_EMPTY=True` or `False`. `False` means some case ran the Azure CLI (with no token to give). Report it
  at the top of your summary, with the files listed. QDW's suite also runs with its own empty profile from `ad31a960`.

## Run from git's own top-level

QDW's suite asserts that `git rev-parse --show-toplevel` is the checkout the harness was loaded from. If the suite is
reached through a junction or another spelling, every mutant fails on that assertion before it is tested. So:

```powershell
$root = [IO.Path]::GetFullPath((git rev-parse --show-toplevel).Trim())
Set-Location -LiteralPath $root
pwsh -NoProfile -File pool-briefs/b72-mut3/run-ext-mutants.ps1 -MutantsFile pool-briefs/b72-mut3/<spec> `
    -Root $root -Shell pwsh -Ids <ids> -Out pool-results/<name>.md
```

Results go to `pool-results/b72-mut3-<lane>-pwsh.md`. The runner removes its prefix files when it finishes. Leave the
result files uncommitted, and change nothing else.
