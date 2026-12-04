# Pool brief: run the h-steps repository mutants (DD-009 S8, decision 35(h) ruling 3)

You are a worker for the HA CI-green session of `mahpate/Vlite`. This is a **validation-only** task. Do not change any tracked file. You produce exactly one new file, the results file named below.

**Explicitly allowed, and required by this task.** These do not breach the checkout-only or no-commit rules, because nothing in this task's own checkout changes except the results file:
- `git worktree add --detach` scratch worktrees **outside** this checkout;
- the suite's own fixture, which creates a temporary foreign git repository with a commit under `%TEMP%`, outside the checkout. This runs on every invocation; CI does the same;
- the runner's in-place edits inside those scratch worktrees, each restored byte for byte.

Do not refuse on these grounds. A previous attempt marked all 47 NOT RUN for this reason. Another worker ran the identical brief on Windows PowerShell 5.1 without issue.

## What is under test

The base commit of this task's checkout contains the h-steps commit. It is the parent of the commit that added this `pool-briefs/` directory. That commit binds the S8 harness's two driver steps, `seed` (`authority seed-publish`) and `binding` (`tenant-deployment campaign-binding`), in `deploy/azure-container-apps/ha/s8-driver-steps.ps1`. It also does the following:
- schema-checks the archive policy;
- adds `archive-policy-g1` to drv's secret set (`s8-secrets.ps1`);
- retires `identity.lineage` (`qualify-disposable-writer.ps1`);
- adds the tests in `deploy/azure-container-apps/ha/qualify-disposable-writer.test.ps1`.

`pool-briefs/hs-mutants.json` holds 47 mutants:
- **H00**, a comment-only control, which must SURVIVE.
- **H01-H33**, production edits, each of which must be KILLED.
- **R01-R13**, product-source and Dockerfile drift edits, each of which must be KILLED.

Each mutant is `{id, file, edits:[{find, replace}]}`. Every `find` must match exactly once in its file.

`pool-briefs/run-repo-mutants.ps1` is the sequential runner:
1. It applies one mutant to a scratch worktree in place.
2. It runs the suite from that scratch: the suite takes its checkout from its own `$PSScriptRoot`.
3. It restores the original bytes and re-checks their SHA-256.
4. A nonzero suite exit means killed.

Its parameters are `-MutantsFile <json> -Scratch <worktree root> -Suite <relative suite path> -Shell <pwsh|powershell.exe>`. With `VLITE_MUTANT_DETAIL=1` set, it also prints per-mutant detail.

## Shell for this task

The task title names the shell: **pwsh** (PowerShell 7) or **Windows PowerShell 5.1** (`powershell.exe`). Use that shell as `-Shell`. Run the runner itself with `pwsh`.

## Steps

1. Record the environment:
   - `git rev-parse HEAD` and `git rev-parse HEAD~1`;
   - `$PSVersionTable.PSVersion` for both pwsh and powershell.exe;
   - the logical CPU count.
2. Create **three** scratch worktrees **outside this checkout**, with `git worktree add --detach <dir> HEAD`. Use short paths, for example `C:\t\hsm1`, `C:\t\hsm2` and `C:\t\hsm3`, or a sibling of the checkout. Never put them inside the checkout.
3. **Baseline.** In scratch 1, run the unmutated suite once with the task's shell:

   `& <shell> -NoProfile -NonInteractive -ExecutionPolicy Bypass -File <scratch1>\deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1`

   It must exit 0 and print `qualify-disposable-writer: <N> checks passed`. Record N and the duration.
   - If the baseline fails, stop. Report its last 60 output lines and do not run the mutants.
4. Split the 47 mutants into three lanes by index modulo 3, keeping their order. Write each lane's JSON array to a file **outside the checkout**, for example `C:\t\lane1.json`.
5. Run the three lanes **concurrently**, one runner process per lane, each on its own scratch. For example, run `Start-Process pwsh` with `-RedirectStandardOutput` to a log outside the checkout, with env `VLITE_MUTANT_DETAIL=1`:

   `pwsh -NoProfile -File <checkout>\pool-briefs\run-repo-mutants.ps1 -MutantsFile C:\t\laneK.json -Scratch C:\t\hsmK -Suite deploy\azure-container-apps\ha\qualify-disposable-writer.test.ps1 -Shell <shell>`

   Wait for all three to finish. A lane can take more than an hour: each mutant runs the suite, which takes about 4.5 minutes on pwsh and about 7 on 5.1 when it passes.
6. After the lanes finish, run `git -C <scratch> status --porcelain` in every scratch. Each must be clean: the runner restores every file. Then remove the worktrees with `git worktree remove --force`.
7. Confirm that `git status --porcelain` in this checkout shows only the results file.

## Results file (the ONLY file you create)

Write `pool-results/hs-mutants-<shell>.md`, where `<shell>` is `pwsh` or `51`, matching the task's write scope. It contains:
- the environment from step 1, the baseline's N and its duration;
- one table row per mutant: Id, Result (killed, SURVIVED or BAD-MUTANT), Exit, Seconds, Failed, Summary, and FirstFail or Evidence (the runner's fields);
- the totals line `MUTANTS=47 KILLED=<k> NOT_KILLED=<n>`, and whether that matches the expectation: only H00 survives;
- for any survivor other than H00, or any BAD-MUTANT: the mutant's id and edits, and the last 40 lines of its suite output. To get that output, re-run that single mutant alone with the same runner, a one-element JSON, after the lanes are done.
- each lane's raw runner output, appended verbatim in a fenced block at the end.

## Rules

- Do not edit any tracked file, the tests or the mutants. If something is unexpected, report it; do not fix it.
- No network calls apart from git's own, no Azure, no cargo builds. The suite is offline PowerShell; its drift guards read the Rust sources as text.
- Use `Stop-Process` only with a literal PID.
- Commit only the results file.
