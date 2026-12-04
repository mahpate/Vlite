# Pool brief T3: run the real D9 prerequisite cases through the B-CI runner on Windows (evidence only)

You are a pool worker for the CI child of the VLite HA effort (repository mahpate/Vlite). This is an evidence
task: run two commands and record their results. Do not change any source, test or workflow file. Do not commit,
push or switch branches: the pool collects your changes.

## Context

`deploy/azure-container-apps/ha/s8-required-cases.py` (read it, and its docstring) runs the required cases that
W1b (`src/server/tenant_provisioning/d9_readers/s8-acceptor-policy.json`) names for a DD-009 prerequisite kind,
by exact path with libtest. CI's `ha-s3-b2` and `ha-cr-s4-1` jobs run it on Linux. Offline tests and a scratch
crate prove the runner; this task runs the real cases.

## Steps (from the repository root, PowerShell 7)

1. Record `cargo --version`, `rustc --version` and `python --version`.
2. Set `$env:CARGO_PROFILE_DEV_DEBUG = 'line-tables-only'` and `$env:CARGO_PROFILE_TEST_DEBUG = 'line-tables-only'`,
   as CI does. Create `pool-results/t3-bci-real/`.
3. For each kind in `s3-b2`, then `cr-s4-1`, run
   `python deploy/azure-container-apps/ha/s8-required-cases.py --kind <kind> --summary pool-results/t3-bci-real/<kind>.json`.
   Capture its combined stdout and stderr to `pool-results/t3-bci-real/<kind>.log`, and record the exit code and
   the wall-clock seconds.
   - Expected: s3-b2 exits 0 with 32 cases (lib only).
   - Expected: cr-s4-1 exits 0 with 21 cases: 19 lib cases, plus 2 in target `server_reader_apply_cli`.
4. Do not retry. If a kind fails, keep its log and summary, and in the report quote the failing cases' output (the
   panic message and the assertion). Do not try to fix product code.

## Report (`pool-results/t3-bci-real/report.md`)

For each kind:
- the exit code and seconds;
- each target's `running N tests` and `test result:` lines;
- the `tested-executable` lines;
- the summary's per-target result.

Also include the tool versions, the machine's OS version, and any line in the logs that the runner's patterns
(OUTCOME, RESULT, RUNNING in the script) would not have parsed even though it looks like a test outcome.

## Write scope (exclusive)

- `pool-results/t3-bci-real/s3-b2.json`
- `pool-results/t3-bci-real/s3-b2.log`
- `pool-results/t3-bci-real/cr-s4-1.json`
- `pool-results/t3-bci-real/cr-s4-1.log`
- `pool-results/t3-bci-real/report.md`
