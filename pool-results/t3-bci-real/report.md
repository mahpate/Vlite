# T3 real B-CI prerequisite evidence

Both kinds passed on Windows, run once each in order (`s3-b2`, then
`cr-s4-1`), with no retries or product changes. Combined stdout and stderr
are preserved in the adjacent `.log` files; runner summaries are in the
adjacent `.json` files.

## Environment

- OS: Microsoft Windows 10.0.26200
- `cargo --version`: `cargo 1.99.1 (5f94df478 2026-08-27)`
- `rustc --version`: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- `python --version`: `Python 3.13.17`
- `CARGO_PROFILE_DEV_DEBUG=line-tables-only`
- `CARGO_PROFILE_TEST_DEBUG=line-tables-only`

Elapsed seconds were measured with a PowerShell stopwatch around each
Python runner invocation, including compilation and output capture.
Both summaries use policy SHA-256
`afe85841dd8fb524369e38e37a067d28945b8ad022350009f5c8462dc24aa1e6`.

## s3-b2

Exit code: **0**. Wall-clock seconds: **245.197**.
Summary: `job_name=ha-s3-b2`, `result=pass`.

Target `lib`:

```text
running 32 tests
test result: ok. 32 passed; 0 failed; 0 ignored; 0 measured; 4034 filtered out; finished in 2.91s
tested-executable lib sha256=a9ac0fec89bfa3cd399c618bc98bffb34f2663e0c58b50f21926a84636408b76
```

Summary per-target result: `lib`: `expected=32`, `passed=32`,
`result=pass`; all 32 required case outcomes are `ok`. Its
`tested_executables` contains exactly the SHA-256 printed above.

## cr-s4-1

Exit code: **0**. Wall-clock seconds: **98.150**.
Summary: `job_name=ha-cr-s4-1`, `result=pass`.

Target `lib`:

```text
running 19 tests
test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 4047 filtered out; finished in 0.95s
tested-executable lib sha256=a9ac0fec89bfa3cd399c618bc98bffb34f2663e0c58b50f21926a84636408b76
```

Target `server_reader_apply_cli`:

```text
running 2 tests
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 17 filtered out; finished in 6.33s
tested-executable server_reader_apply_cli sha256=f599adff0c7cb0d88661fc70a13a31a794b945eef8cce3673aa7f93422893cbd
```

Summary per-target results:

| Target | Expected | Passed | Result |
|---|---:|---:|---|
| lib | 19 | 19 | pass |
| server_reader_apply_cli | 2 | 2 | pass |

All 21 required case outcomes are `ok`. Each target's `tested_executables`
contains exactly its SHA-256 printed above.

## Parsing and diagnostics

No outcome-like lines were missed by the runner's `OUTCOME`, `RESULT`, or
`RUNNING` patterns. All individual `test ... ok` lines, all three
`test result:` lines, and all three Cargo `Running` executable lines
matched the corresponding pattern. Lowercase `running N tests` lines
are informational counts, not Cargo executable or individual outcome lines.

The CLI target compilation emitted an incremental-cache diagnostic:
`did not finalize incremental compilation session directory` with
`Access is denied. (os error 5)`. Cargo noted that the next build cannot
reuse work from that compilation; this did not prevent compilation,
execution, hashing, or a passing summary. The full diagnostic is retained
in `cr-s4-1.log`.

No failing cases, panic messages, or failed assertions occurred.
All requested checks ran; none were blocked or omitted.
