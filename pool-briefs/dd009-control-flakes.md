# DD-009 D7 control channel: two tests that flaked under load

Repository mahpate/Vlite. The base is this commit: S2's head 6fd6ff4a plus this brief.

The module is `src/server/writer_authority/barrier/control.rs`, tested by `control_tests.rs`. It is the HA fault-barrier control channel (D7, with F3 and F3b: every control failure path disarms the barriers it owns). Its contract is in:
- docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s2-interface.md
- dd009-s2-image.md
- dd009-s7-harness.md

Each test below failed once under heavy machine load and passed in every other run.

## Flake 1 (Linux): `parking_timeout_fails_closed_and_drop_disarms_owned_barriers`

The test binds `Config { timeout: 20 ms }`. That value also bounds the request-frame read, so under load the very first `go` request failed with `ERR timeout "request frame deadline expired"` (control_tests.rs about line 715).

The test is meant to prove that a park times out and fails closed. It must not depend on how fast a frame is read.

## Flake 2 (Windows): `transfer_timeout_disarms_owned_barriers_without_drop`

It failed at the journal-order assertion `index("transfer_observed") < disarm_index` (control_tests.rs about line 572), on the child process's `vlite.ha-control/1` event stream on stderr.

## Tasks

### A. Flake 2: protocol guarantee, or an assertion that is too strict?

Decide whether "transfer_observed is journaled before owned_barriers_disarmed" is a protocol guarantee. Base the decision on the code and the docs above.

Find the interleaving that produced the reverse order: which threads emit each event, and what orders them.
- **If it is a guarantee:** enforce it in `control.rs`, never with sleeps. Add a deterministic test, using a test-only delay seam if needed, that fails before the fix.
- **If it is not a guarantee:** assert only what is guaranteed, and explain why in a test comment.

Do not weaken F3b: every failure path must still disarm exactly the barriers it owns, and only once.

### B. Flake 1: fix it without weakening what it proves

- If production intentionally uses one bound for both the parking wait and the frame read, do not change production semantics. Instead make the test robust: for example, use a timeout of about 2 s that still proves fail-closed parking.
- If the code already has a separate parking deadline, use it in the test.
- Record the choice and the reason in the commit message.

### C. Stress evidence

Run each test at least 200 times before and after your change, under parallel load. For example, loop the selected tests with `--test-threads 16` while a CPU-heavy job runs. Report the pass and fail counts for each test, before and after.

## Exclusive write scope

You may write only:
- `src/server/writer_authority/barrier/control.rs`
- `src/server/writer_authority/barrier/control_tests.rs`

Add no dependency and no other file. Scratch files go outside the checkout.

## Checks (Windows; report each result in the commit message)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings`
- `cargo test --locked --features "server ha-fault-barriers" --lib -- writer_authority::barrier`, which must be all green
- `cargo test --locked --features server --lib -- writer_authority`, which must be all green

Do not claim Linux runs you did not do.
