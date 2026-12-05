# Batch 72 external mutants, round 2 (CI child, evidence only)

`run-ext-mutants.ps1` runs the mutants in a spec against this commit's tree. Each mutant edits one module in place,
then runs `qualify-disposable-writer.test.ps1` (or its prefix through the mutant's cut line) or
`s8-arm-transport.test.ps1` in a new process of the chosen shell. It then restores the module's exact bytes and checks
their SHA-256. A nonzero exit without a parse error counts as killed. Each comment-only control (`Q00`, `A00`, `PI00`,
`PC00`) must survive. If a control is killed, that lane proves nothing.

| Spec | Mutants |
| --- | --- |
| `b72-mutants.json` | Built by `b72-spec.ps1`: QDW's live go, its runners, gates, cleanup wiring and Run's W1b listing call, and the ARM sender's gate |
| `b72-mutants-pi.json` | Image's admission of the run folder and its four outputs (lane 1, F4) |
| `b72-mutants-pc.json` | Plan's and the command scope's R2b probe listing |

**Run from git's own top-level.** QDW's suite asserts that `git rev-parse --show-toplevel` is the checkout the harness
was loaded from. Reached through a junction or another spelling, every mutant then fails on that assertion before it is
tested. Round 1 had this problem: every lane-A mutant read "The suite's checkout … is not the harness's". So:

```powershell
$root = [IO.Path]::GetFullPath((git rev-parse --show-toplevel).Trim())
Set-Location -LiteralPath $root
pwsh -NoProfile -File pool-briefs/b72-mut2/run-ext-mutants.ps1 -MutantsFile pool-briefs/b72-mut2/<spec> `
    -Root $root -Shell pwsh -Ids <ids> -Out pool-results/<name>.md
```

Results go to `pool-results/b72-mut2-<lane>-pwsh.md`. The runner removes its prefix files when it finishes.
