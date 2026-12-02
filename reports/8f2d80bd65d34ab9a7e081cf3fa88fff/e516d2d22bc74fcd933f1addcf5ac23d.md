# VLite DD-009 S7a review

**Review completed by static inspection; runtime validation INCOMPLETE.** Reviewed commit `a8b14447` as merged into checked-out base `d609b886542361f38f31f25ef296a6e448dbdb50`. The reviewed source/CI files have no intervening changes between those revisions. There are **five major findings and four minor findings**, including an inherited CI safety gap identified separately below. No blocker is asserted. Windows checks passed, but they do not validate the Unix harness or its Azurite behavior.

All finding scenarios below are **STATIC deductions from cited source**, not executed reproductions. File references are checkout-relative, with line numbers at the reviewed base. `support\...` below abbreviates `tests\support\ha_disposable_writer\...`.

## Checks actually executed

| Check | Observed result | Boundary |
|---|---|---|
| `git status --short`, ancestry check, commit diff inspection | Initially clean; `a8b14447` is an ancestor of HEAD. Diff of the reviewed source/CI paths from `a8b14447` to HEAD was empty. | Read-only Git inspection, not runtime validation. |
| `cargo check --locked --features server,ha-fault-barriers --tests` | Exit 0; finished in 2m 50s without a reported warning. Cargo/rustc 1.99.1, Windows. | `tests\ha_disposable_writer_azurite.rs:17` excludes the entire target on Windows. This checks the Windows-visible configuration, **not** compilation of these Unix support modules. |
| `python -B tests\ci_workflows.py` with bytecode generation disabled | Exit 0; 72 tests, OK, in 5.397s; Python 3.13.17. | Includes the new S7a workflow assertion. These are source/policy and mocked-fixture checks, not a GitHub Actions or Azurite replay. The printed example CI URL is mocked test output, not a run observed by this review. |

Cargo target output, Cargo cache, and compile temporary data were redirected to the task-specific directory `%TEMP%\vlite-s7a-review-e516d2d2`, outside the checkout. It was removed after the check. No server, emulator, or other persistent service was started. No source was changed, and no commit, push, or branch switch was performed.

## Findings

### F1 - major: an uncertain create is treated as proof of ownership and can delete a foreign container

**Evidence:** `support\fixture.rs:124-125,197-239,247-256`; `support\blob.rs:102-110`; `support\http.rs:72-95`.

`Roster::create_all` marks every transport error `Unknown`. `ContainerState::owned` includes `Unknown`, and cleanup deletes it by name. `BlobClient` also discards the transport's `sent` distinction. Thus neither a create request nor a durable intent proves this fixture created the container.

**Failing scenario:** reuse the preselected-pair mechanism exercised at `tests\ha_disposable_writer_azurite.rs:419-445`: another owner already holds the coordination container. Let the PUT reach Azurite, but lose/reset its 409 response before `exchange` returns. The fixture records `Unknown`, and its constructor's cleanup deletes the other owner's container. A connection failure before sending PUT has the same ownership ambiguity if cleanup later reconnects. Exact-name/prefix scoping does not fix this: the foreign container has the exact expected `dd009` name.

**Minimal fix:** do not make an unproven `Unknown` entry deletable. Retain/report the uncertain name for reconciliation instead of deleting it. If automatic recovery of uncertain creates is required, add a per-run ownership marker and a race-safe ownership protocol before deletion; a plain existence probe is insufficient. Prefer an explicitly reported possible leak over deleting a foreign owner's data.

**Coverage gap:** the existing conflict test only receives an intact 409. Add a lost-409-response test, plus a no-request-sent error test, and assert no DELETE is issued.

### F2 - major: the secret scanner leaks a token when the token is in a filename

**Evidence:** `support\evidence.rs:167-179,246-260`; `support\fixture.rs:307-308,720-731,762-769,885-894,915-924`.

Filename checks correctly detect secret bytes, but their error includes the complete unsanitized relative path: `in the name of {rel}`. `fail_inner` appends this error after it has already built its redacted manifest-problems list, returns the raw `problems`, and `Retained::describe` prints those strings. Fixture drop and `run_case` print that description.

**Failing scenario:** create a capability, then put a clean file at `logs/<that token's hex>.log` and fail the case. Packaging is refused, but the scanner's error contains the token itself. The test/CI log is outside the fixture's scanned artifact tree, so refusing the artifact does not undo the disclosure. The directory-name branch has the same defect. Existing planted-secret tests only place secrets in file contents (`tests\ha_disposable_writer_azurite.rs:626-666`).

**Minimal fix:** redact the entire diagnostic path and every error string before returning or printing it, including errors accumulated after the first manifest is written. Ensure scanner labels cannot themselves reintroduce secrets. Add filename and directory-name canaries asserting the token is absent from both returned diagnostics and captured stderr, while scan failure remains explicit.

### F3 - major: the test's emergency reaper breaks the lock/PID-identity invariant

**Evidence:** `tests\ha_disposable_writer_azurite.rs:98-118`; `support\process.rs:244-251,335-350,361-388`.

`reaped(pid)` calls `waitpid(WNOHANG)` outside `ChildCell`'s lock. On result 0 it subsequently sends raw `kill(pid, SIGKILL)` and performs a blocking `waitpid`. Meanwhile the exit watcher can reap under its own lock. The comment that a result of 0 keeps the PID unreaped until the later kill is not valid across those two threads.

**Failing scenario:** when a broken/late guard leaves a child unreaped and this verification helper is reached, the helper sees result 0, the child exits and the watcher reaps it, and the helper then signals the numeric PID after it becomes reusable. Alternatively, the helper reaps an exited child itself; the watcher receives ECHILD and `reap(Some(error))` calls `child.kill()` on the stale child before marking it lost. Both are failure-recovery paths this helper explicitly claims to make safe. This is not a claim that the ordinary single-reaper happy path recycles PIDs.

**Minimal fix:** never signal or consume an exit status outside the owning `ChildCell`. Make verification a non-reaping observation, and route emergency cleanup through the locked owner. On ECHILD, transition to `Lost` without signaling the now-unproven PID. Add a synchronized concurrent-exit test for the helper/error path; preserve the real termination failure rather than repairing it through a second reaper.

### F4 - major: fixture construction has no cleanup guard while it creates containers

**Evidence:** `support\fixture.rs:203-207,433-484,627-647,871-884`; `tests\ha_disposable_writer_azurite.rs:389-394`.

The root and key are prepared before `roster.create_all`, but the `Fixture` with its destructor is constructed only after both creates succeed. A panic in the supplied observer bypasses the explicit `if let Err` cleanup. The observer used in the existing roster test contains `expect` calls, so it is a genuinely fallible extension point, not just an imagined callback.

**Failing scenarios:**

- The first container is created; the second observer invocation panics. Unwinding drops the watchdog, but neither a `Roster` destructor nor a provisional fixture guard cleans the first container, removes the key, or packages a failure.
- Creation returns an error and cleanup also fails, such as a transport outage. Lines 466-475 retain the root, but never call `remove_secret_files` or scan/package it. The retained root still contains `secrets\emulator.key`. That file holds the published emulator key rather than a real Azure credential, but retaining it violates the explicit key-file/evidence contract.

**Minimal fix:** establish the fixture/provisional RAII guard, including the key and roster, before the first container operation. Route both returned errors and unwinding through bounded cleanup and failure retention; remove secret files even if container cleanup fails. Test a panic before the second create and a create-error-plus-delete-error sequence.

### F5 - major: upload is not gated on successful sanitization

**Evidence:** `.github\workflows\ci.yml:767-785`; `tests\ci_workflows.py:528-533`.

The new deletion runs before `sed` and upload in the text, as required on the happy path. But the upload step has only `if: failure()`. A failed sanitizer also makes `failure()` true, so upload is still eligible. The new policy test checks text order, not successful sanitization as an upload prerequisite.

**Failing scenario:** on an already failing test run, the sanitizer cannot delete a readable `.capability`/`.key` file because its parent is not writable, or cannot complete an in-place `sed` operation. The sanitize step fails; the next step can still upload the unsanitized log directory, including readable files the failed cleanup was supposed to remove. A sanitizer error is not an artifact-release authorization.

**Minimal fix:** give the sanitize step an ID and require its `outcome == 'success'` in the upload condition, in addition to the job-failure predicate. Better, sanitize into a separate staging directory and upload only that directory after complete verification. Keep the overall job failed if sanitization fails.

**Attribution:** the upload predicate and sanitizer arrangement predate S7a. This is an inherited safety gap in the specifically requested CI scope, made relevant to S7a by its new evidence and secret-file deletion fallback; it is not misattributed as a newly introduced predicate. No sanitizer-failure replay was run on Windows.

### F6 - minor: the fallback process destructor has an unbounded wait

**Evidence:** `support\process.rs:45-48,653-660,859-869,895-905`; `support\fixture.rs:556-563`.

If creation of the exit-watcher thread fails after the server is spawned, `WriterProcess` is dropped with `watcher == None`. Its fallback ignores `child.kill()`'s result and directly calls blocking `child.wait()`, without `DROP_REAP` or another deadline. At this point `Fixture::spawn_writer` has not registered the child with the fixture/watchdog.

**Failing scenario:** thread creation returns EAGAIN/resource exhaustion, and the child does not complete exit promptly after KILL, for example while blocked in uninterruptible filesystem I/O. The destructor can block indefinitely rather than returning after the claimed five-second reap budget. Ignoring a kill error also leaves a blocking wait with no guaranteed termination.

**Minimal fix:** replace the inline blocking wait with deadline-bounded `try_wait` polling, report kill/reap errors, and preserve explicit ownership/reaping responsibility on timeout. A bound cannot guarantee immediate reaping of an OS-unkillable process; document that limit rather than claiming both a hard deadline and unconditional reap. Test the watcher-start failure path separately from the current injection, which runs only after watcher startup.

### F7 - minor: not every final retained file is included in the secret-scan proof

**Evidence:** `support\fixture.rs:720-755,773-787,817-824`; `tests\ha_disposable_writer_azurite.rs:157-161`.

The full-tree scan and its report precede container cleanup. Cleanup rewrites `containers.roster` and then creates `cleanup.json`. These late files are scanned only inside `copy_late`, which runs only when an artifact copy exists.

**Failing scenario:** fail a fixture using `ArtifactDir::Disabled` (used throughout the self-tests), or with no evidence environment variable. `Retained::scan` can be `Some` and `secret-scan.json` can say `self_check: passed`, but the final cleanup file was never scanned and the roster's final version was not scanned. An artifact-copy failure takes the same path. This is a concrete coverage/proof defect; current structured cleanup messages do not by themselves establish a token disclosure.

**Minimal fix:** scan the late retained files regardless of whether an artifact destination exists, and record their coverage or regenerate the final scan report after cleanup. Keep upload conditional on a complete passing proof. Add a no-artifact test that verifies all final regular files are represented.

### F8 - minor: the forced-KILL test assumes SIGSTOP delivery is synchronous and asserts less than its configured maximum

**Evidence:** `tests\ha_disposable_writer_azurite.rs:1074-1082,1100-1102,1135-1141`; `support\process.rs:244-252,293-310`.

The reap test sends SIGSTOP and immediately calls TERM-based termination. A successful `kill(SIGSTOP)` means the signal was sent, not that the whole child has entered the stopped state. If SIGTERM is handled before stopping completes, a healthy implementation can return `AfterTerm`, which the test rejects. The other stopped-child tests similarly do not establish the state on which their explanation relies.

The reap test also allows a 1.5-second TERM grace plus a 10-second KILL/reap grace, but asserts elapsed time is less than 11 seconds. A reap that legitimately completes near the configured grace can fail this assertion.

**Minimal fix:** wait with a deadline for an observed stop using the owning process abstraction, without introducing a second exit-status reaper. Then terminate. Derive the elapsed assertion from both configured grace periods plus a scheduling allowance, or assert phase/status semantics separately from a generous outer deadline. Do not replace the missing state observation with a fixed sleep.

### F9 - minor: live stdout protocol validation stops at the first LISTENING frame

**Evidence:** `support\process.rs:548-552,805-837`; `support\frames.rs:368-437`; `tests\ha_disposable_writer_azurite.rs:1195-1198`.

`StdoutProtocol` itself rejects duplicate announcements and accepts CONTROL_READY before or after LISTENING. But the process integration feeds it frames only in `wait_listening`, which returns immediately at LISTENING; later calls return the cached port. Drains continue enqueueing raw frames, not validating them.

**Failing scenario:** a child emits LISTENING and then a duplicate/malformed announcement. A data call and fixture finish can succeed without the protocol error ever being observed. The synthetic late-CONTROL_READY case is supported by the parser, not by this live process-consumption path. Consequently the process comment that every stdout frame passes the strict protocol, and the documentation's per-child guarantee, are too strong.

**Minimal fix:** validate the full stdout stream in its single consumer/drain, record protocol errors in shared process state, and make waits/finish surface them. Preserve nonblocking pipe drains when publishing protocol events. Add a trailing-duplicate case and a late-CONTROL_READY case at the process-integration level.

## Server protocol comparison at this base

**No field-name, emitted-frame-format, JSON object-order, nonce-format, or token-authentication encoding mismatch was found by static inspection.** No real control request or frame was executed here. The following lists the actual agreement and the two ordering/coverage differences, rather than treating a synthetic parser test as a handshake test.

| Surface | Server contract/evidence | Harness result |
|---|---|---|
| Capability file | `control.rs:79-119` reads exactly `run` and `token`, verifies owned regular singly-linked 0600 file, and decodes 64 hex digits. | `support\capability.rs:87-146` writes exactly those fields, creates a fresh token, sets/verifies 0600 and ownership/link constraints. Agrees. |
| Ready line and address | `control.rs:798-799,1050-1061`: IPv4 loopback ephemeral control listener; journal `control_bound`, print/flush `CONTROL_READY <decimal port>`, then wait for go. | `support\frames.rs:328-348` accepts the emitted decimal format; included `tests\support\ha_control\mod.rs:93-110` connects to IPv4 loopback. Agrees. |
| Wire site | `control.rs:131-155,896-923`: `tenant`, `attempt`, `epoch`, `request`; nonce is 32 nonzero lowercase hex digits, positive epoch, null request on announcement. | `support\frames.rs:450-526` checks the same site, exact keys, expected tenant/epoch, and null request. Agrees; JSON member order is intentionally irrelevant. |
| Journal | `control.rs:303-315,920-925`: eight keys `schema,event,run,pid,id,site,command,detail`; compact schema `vlite.ha-control/1`; attempt-announced detail equals its site. | `support\frames.rs:17-22,537-595` expects those keys and values. The compact schema marker matches the server's `json!` display. No emitted-order mismatch. |
| Requests/authentication | `control.rs:178-184,650-682`: `run`, `token`, numeric `id`, flattened kebab-case `op`; decode and constant-time compare the token, then check run. | Included `tests\support\ha_control\mod.rs:95-125,178-190` supplies those fields/encodings. Capabilities supply accepted run/token values. No authentication encoding mismatch found. S7a itself never constructs/runs this handshake. |
| Startup ordering | `control.rs:372-395,1028-1062` requires go before other operations; CONTROL_READY is emitted before startup proceeds toward a data listener. | `StdoutProtocol` deliberately also accepts data-before-control (`frames.rs:403-437`; synthetic test at `ha_disposable_writer_azurite.rs:1195-1198`). This is **more permissive than controlled server startup**, not a rejection of a real frame. It cannot certify correct startup order. The live consumer additionally stops at LISTENING: F9. |

The absence of a fixture-level control client/handshake is explicitly declared pending in `docs\projects\feature-aca-ha\design-tenant-provisioning\dd009-s7-harness.md:329,350`. It is not reported as an S7a implementation defect. Authentic token rejection, go/wait-attempt/continue ordering, barrier behavior, and server-generated announcement parsing remain **unverified at runtime**.

## Verified-correct properties by static inspection

These are source-level conclusions, not claims that Unix tests passed:

- **Ordinary process ownership:** `support\process.rs:193-204,244-310,335-388` uses one `ChildCell` lock for normal signaling/reaping; `waitid(WNOWAIT)` preserves PID identity until the locked reap. Successful terminate/kill store the actual `ExitStatus`, including signal exits, in `ChildState::Exited` and return it through `Termination` (`process.rs:145-173,313-331`). The external helper/error path in F3 is the identified exception.
- **Spawn/fixture teardown:** once the watcher starts, the post-spawn injected failure runs under the process guard (`process.rs:635-676`). WriterProcess drop kills during unwinding. Fixture holds shared child/drain handles, so dropping the fixture while a WriterProcess is still held can still terminate/reap it (`fixture.rs:556-563,649-680,871-894`). Fixture cleanup is not skipped merely because a caller still has the process wrapper. Watchdog targets are weak references upgraded to `ChildCell`s, not an independent list of raw PIDs (`watchdog.rs:77-93,187-204`).
- **Drain backpressure:** stdout/stderr have separate threads; protocol publication uses `try_send`, so a full event queue marks overflow rather than blocking a drain (`process.rs:541-555,677-714`). FrameReader consumes/discards overlong line suffixes with bounded retained memory (`frames.rs:76-128`); the ring and logs have explicit caps (`process.rs:40-44,489-507`; `frames.rs:170-187`). No channel-full pipe deadlock was found. Blocking filesystem I/O, failure to obtain EOF, and detached drain threads are not proven impossible: drain deadlines produce errors (`process.rs:844-855,873-879`; `fixture.rs:670-675`), but a failed drain wait does not stop `fail_inner` from attempting packaging.
- **Watchdog/failure result:** the watchdog uses `ChildCell::terminate` and records outcomes (`watchdog.rs:193-205`). `finish` treats watchdog firing and termination/drain/cleanup errors as failure; `run_case` propagates functional errors/panics instead of converting them to success (`fixture.rs:574-619,902-927`). The watchdog only manages registered server children; it is not a hard deadline on every scan, filesystem syscall, or registry subprocess.
- **Capability isolation:** tokens are generated from OS randomness, rejected if all zero, are not Debug-printed, and reach a child through a file path rather than argv/token environment values (`mod.rs:38-49`; `capability.rs:72-79,87-146,161-175`; `process.rs:119-136`). Files use create-new, no-follow and close-on-exec; capability files are explicitly fchmod'd to 0600. The key is created with mode 0600 under private directories (`fixture.rs:400-429`), subject to umask narrowing; unlike the capability, its exact resulting mode is not reverified/fchmod'd. No broader-than-0600 creation mode was found.
- **Evidence selection:** normal retention removes registered capability/key files before initial scan, copies only manifest/scan/roster/logs, never the database/control/secrets directories, and scans the artifact copy (`fixture.rs:693-729,808-814`). Secret scanning checks text/raw key and lower/upper/raw tokens, crosses read chunk boundaries, self-tests its needles, and rejects symlinks/special files/empty trees (`fixture.rs:478-483,533-539`; `capability.rs:166-175`; `evidence.rs:105-164,207-281`). F2, F4, and F7 bound these assurances.
- **Endpoint isolation:** `endpoint.rs:58-87,95-153` reads only the two emulator variables, requires plain HTTP to a loopback IP literal and the development account, rejects userinfo/query/fragment/non-loopback/zero port, and refuses nondevelopment keys without echoing them. `http::exchange` connects directly to the parsed `SocketAddr`, without DNS/proxy/redirect handling (`http.rs:54-66`). No route to a real Azure hostname or nonloopback destination was found. This is an endpoint boundary, not cryptographic proof that a process listening on loopback is Azurite.
- **Container scope on known outcomes:** `ContainerPair` has private fields and generates only a fresh `dd009-<pid>-<random>-data/coord` pair (`blob.rs:148-191`). Both intents are durably persisted before creating, and the first outcome before the second create (`fixture.rs:197-240`; `evidence.rs:326-369`). Known 409 is foreign and skipped by cleanup; known 201 is owned. Cleanup only traverses the roster, never lists, accepts 202/404, and skips those final states on repeated calls (`fixture.rs:214-225,247-281`). This is idempotent for known ownership while the names remain assigned to that owner; F1 is the uncertain-create exception.
- **Data-port counters:** serialization refuses overlapping calls; unknown sent outcomes or request-ID mismatch poison later use instead of resynchronizing (`http.rs:413-518`). HTTP connect/read operations recompute remaining time, cap response bytes and do not retry (`http.rs:44-95`). The rogue raw socket in the data-port self-test has no explicit timeout (`ha_disposable_writer_azurite.rs:1039-1043`); its fixture watchdog is the indirect child-exit backstop.

## CI review

The Cargo target requires both features (`Cargo.toml:160-166`); its crate cfg also requires Unix (`ha_disposable_writer_azurite.rs:17`). In **this ha-azurite job**, the five legacy targets build/run with `server`, and only the new selected target gets `server,ha-fault-barriers` and `VLITE_HA_S7_EVIDENCE_DIR` (`ci.yml:675-684,736-744`). This does not claim that crate features are target-private in a shared Cargo invocation; separate invocations provide the intended isolation.

The job has a 60-minute timeout, the run step a 45-minute timeout, and the build step relies on the enclosing job timeout (`ci.yml:661,674-686`). There is no per-target shell timeout inside the loop, so one hung target can exhaust the run step before later targets execute. The self-registry test's `Command::output` also has no fixture watchdog or local deadline (`ha_disposable_writer_azurite.rs:1286-1295`). These are bounded only by CI's step/job ceiling, not the advertised 60-second fixture budget. The emulator's readiness sleep is part of a bounded poll, not a correctness-timing sleep (`ci.yml:704-715`).

For ordinary Cargo failures, status handling is sound: the loop captures Cargo's actual exit status, requires a positive passed count, increments a failure accumulator and exits nonzero after all completed targets (`ci.yml:743-766`). The required aggregator includes ha-azurite and requires success when applicable (`ci.yml:834-859`). A timeout/failing target is not excused or retried. Logging pipeline status is narrower: `PIPESTATUS[0]` does not independently require `tee` success, so logging failure is not itself covered by the per-target pass condition.

Artifact paths agree: the per-case copy is under `$RUNNER_TEMP/ha-azurite-logs/ha_disposable_writer_azurite`, and upload targets the containing logs directory (`ci.yml:690-691,741,783-785`; `fixture.rs:790-805`). Deleting `*.capability`/`*.key` precedes sanitization and upload on a successful sanitizer execution (`ci.yml:773-784`), but F5 prevents a fail-closed claim. The new workflow test pins flags, paths, textual ordering, and timeout values; it does not execute Bash, force sanitizer failure, verify full-stream parsing, or exercise process/container failure recovery.

## Uncertainties, required follow-up, and documentation impact

**NOT RUN / INCOMPLETE:** Linux compilation of the cfg(unix) target, all 32 ignored S7a tests against Azurite, real server/control handshake, process-stop/PID-race reproductions, lost-response/container ownership tests, sanitizer-failure and full CI replay, macOS behavior, MSRV compilation, and mutation campaigns. These cannot be inferred from the successful Windows compile or Python checks. The assignment expressly excludes running this target on this Windows worker, and no attempt was made to run it. No Azure operations were performed.

Historical Linux/mutant/CI-replay results in the document's evidence ledger (`dd009-s7-harness.md:378-395`) are author-reported results at other bases, not checks rerun by this review. The ledger accurately labels synthetic protocol coverage and missing scenario rows; it does not resolve the failure paths above.

After fixes, update the S7a implementation contracts at `dd009-s7-harness.md:344-348`: uncertain create ownership (F1), secret-free diagnostics and final scan coverage (F2/F7), provisional-fixture cleanup (F4), bounded-drop caveats (F6), and full-stream versus synthetic-only protocol enforcement (F9). Preserve the honest pending-handshake/row status at line 329. The highest-priority trade-off is **refuse destructive cleanup without proved ownership**, even when that means retaining an uncertain container; the next is **withhold all upload when sanitization/proof fails**, even when that loses diagnostic artifacts.
