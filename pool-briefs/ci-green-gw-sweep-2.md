# Pool brief: gw-sweep-2: make three load-sensitive gateway tests load-independent (test-only)

You are a worker for the HA CI-green session of `mahpate/Vlite`. The coordinator approved this follow-up to `7fa31a0f` on 2026-12-04, under the user's delegation:
- it is test-only;
- it must be red under load first;
- it is a separate commit from `7fa31a0f`.

Your result is ONE commit on this task's branch, with two parts:
- the test change, all inside `#[cfg(test)] mod tests` of `src/server/gateway_mode.rs`;
- the report `pool-results/gw-sweep-2.md`.

## Background: what `7fa31a0f` did, already in this checkout

The gateway test helper `routed_gateway` sets `upstream_timeout: Duration::from_millis(100)`. In `GatewayMode`, `upstream_timeout` bounds the connect, the wait for the response head, and the body, **for each upstream attempt**. The reader attempt and the writer fallback each get the same value.

Under CPU load, the local round trip itself can outlast 100 ms. A test whose subject is a header check, not a timeout, then answers 504 `backend_timeout` instead of its status. `7fa31a0f` made `assert_reader_fallback(status, headers, delay, upstream_timeout)` take the timeout per call. Three tests now pass 10 s:
- `missing_or_mismatched_reader_lineage_falls_back_to_writer`;
- `stale_missing_or_invalid_reader_epoch_falls_back_to_writer`;
- `reader_response_with_matching_identity_is_returned_unchanged`, which sets its own 10 s.

`7fa31a0f`'s message recorded three tests it left alone, measured under the load below. These are your three targets:

1. **`missing_mismatched_or_invalid_reader_binding_generation_falls_back_to_writer`**: it failed 17/20 red and 15/20 green. Its subject is the binding-generation header check, yet it still passes 100 ms to `assert_reader_fallback`.
2. **`gateway_connection_nominated_epoch_refused`**: it failed 3/20 and 5/20. Its subject is the refusal of an epoch header that the writer's `Connection` header nominates, yet it inherits `routed_gateway`'s 100 ms.
3. **`reader_response_head_timeout_falls_back_to_writer`**: run alone with the other targets, it failed 6/20 red and 8/20 green, with 504. Its subject IS the reader head timeout: the reader delays its head by 1 s against a 100 ms timeout. But the same 100 ms also bounds the writer fallback, which under load can itself time out (504 instead of the writer's 503).

## Requirements

- **Targets 1 and 2.** Give each the per-test 10 s budget, as `7fa31a0f` did for its three. Add a one-line comment saying the subject is the header check, not the upstream timeout. Change nothing else in them.
- **Target 3, the head-timeout test.** The coordinator ruled the following.
  - **Do NOT widen its 100 ms.**
  - Make the timeout fire deterministically. For example, make the reader an upstream that accepts and reads the request but **never sends a response head**, so no starvation can let the reader's head win the race. A test-local helper is fine.
  - Keep its assertions: the response is the writer's 503, exactly one identical request to each upstream, and the principal envelope present with no `Authorization`. Do not weaken any assertion.
  - If the remaining sensitivity (the writer fallback bounded by the same 100 ms) still fails it under load, and you find **no load-independent oracle** within these rules, say so in the report with the measured rate. Leave it as a known flake, with a short comment at the test.
  - In the report, though **not committed**, you may measure and describe an alternative oracle. Example: the writer *eventually* receives exactly one request identical to the reader's, polled with a generous deadline, while the status is the writer's 503 or a 504 `backend_timeout`. Report its rate under the same load. The coordinator decides whether to adopt it.
  - `tokio`'s `test-util` (paused time) is NOT enabled in this crate. Do not add it: no dependency or feature changes at all.
- Production code stays unchanged. The whole diff must be inside `#[cfg(test)] mod tests` of `src/server/gateway_mode.rs`. Verify that with `git diff`.

## Method (each step's evidence goes in the report)

1. **Build** the lib test binary, the way CI builds: `cargo test --locked --features server --lib --no-run`, with env `CARGO_PROFILE_DEV_DEBUG=line-tables-only` and `CARGO_PROFILE_TEST_DEBUG=line-tables-only`. Note the `unittests src/lib.rs` executable path cargo prints. The server code needs `--features server`, because default features are empty and the `server` module is feature-gated.
2. **Baseline, no load:** `<exe> server::gateway_mode --test-threads 4`. All pass (55 at the base). Record the count.
3. **Red under load, at the base, before your change.** Use `pool-briefs/run-under-load.ps1`, the runner `7fa31a0f` used. It starts N busy-loop `powershell.exe` burners plus concurrent runner jobs, and stops every burner by its own process ID at the end.
   - `pwsh -NoProfile -File pool-briefs\run-under-load.ps1 -Binary <exe> -Burners <2 x logical CPUs> -Workers 1 -RunsPerWorker 20 -Test 'server::gateway_mode::tests::' -Prefix -Log <file outside the checkout>`. This is the whole module at `--test-threads 4`, 20 runs.
   - Then the three targets alone: one runner call per target with `-Test 'server::gateway_mode::tests::<name>'` without `-Prefix`. That is `--exact` at `--test-threads 1`, 20 runs each.
   - Record each target's failures out of 20, with the first failure line.
   - If the load does not reproduce the failures, raise the burners, or the workers to 2-4. Record what reproduced it. If even heavy load doesn't fail a target at the base, report that honestly for that target.
4. **Change** the tests as required. Rebuild with `--no-run`.
5. **Green under the same load:** the same runs as step 3. Targets 1 and 2 must fail 0/20. For target 3, report its rate: 0/20, or the known-flake analysis above. The whole module under load must show no new failure caused by your change.
6. **No load:** `cargo test --locked --features server --lib server::gateway_mode`. All pass; record the count.
7. **Mutants**, each rebuilt and run with no load, then restored byte for byte:
   - G1: target 1 passes 100 ms again. It must still pass without load; this shows the change is load-only.
   - G2: target 2 inherits 100 ms again. It must still pass without load.
   - G3, test side: target 3's reader answers its head immediately, with valid reader headers. Target 3 must FAIL: no fallback happens, so the status is 200, not 503.
   - G4, production side, in the test build only and restored afterwards: find where `GatewayMode` falls back to the writer after a reader attempt's head timeout. Make that timeout final instead, i.e. answer `backend_timeout` without the writer attempt. Target 3 must FAIL. This is the test's teeth, and its first failure line goes in the report.
   - G0: the restored final tree, all pass.

   Report each one's outcome. A suite that hangs counts as killed only when a bounded wrapper stopped it; record the bound.
8. Commit only `src/server/gateway_mode.rs` and `pool-results/gw-sweep-2.md`. Message: `DD-009 gateway tests: <summary> (test-only)`, with the trailer `Co-authored-by: Copilot App <223556219+Copilot@users.noreply.github.com>`.

## Rules

- Keep build output, logs and scratch copies OUTSIDE the checkout. Set `CARGO_TARGET_DIR` to a directory outside it, e.g. `C:\t\gws2-target`, so the checkout gains no `target/` directory.
- No network calls apart from git and cargo's crate fetch; no Azure.
- Stop processes only by literal PID; the runner already does.
- The report is the single source of truth. Include:
  - every command;
  - the logical CPU count and burner counts;
  - red and green rates per target, with first failure lines;
  - the no-load counts;
  - the mutant outcomes;
  - the final `git diff --stat`.
