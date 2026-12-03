# DD-009 S3 admission evidence: producer, verifier and E5 adapter (pool brief)

Rust, test-first, on VLite at this brief's base (batch 30: HA + E1 `contract.rs` + K1 `enrollment::verify` + E5
`failover_suffix/driver.rs`).

**The normative design** is `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s3-admission.md`, section
"Admission evidence: the producer behind E5's `AdmissionPort`" (about lines 1743-1891). Read it in full: the record
(item 2), the producer (3-4), `admitted` with its 8 rows (5), races (6), the adapter (7), the tests (8) and the mutants
(8, table). Implement exactly that design.

## Coordinator rulings on the design's open points (item 10); final

1. A superseded successor (row 3) answers `Refused` with 409 `writer_fenced`.
2. Retries run every 30 s and their outcome goes to logs only. Change no status or API.
3. No new process barrier site. The opening-to-record window is covered by the in-process tests only.

## Update since the design: E5 now exists

Implement the adapter as a real `impl crate::server::failover_suffix::driver::AdmissionPort` (driver.rs, about lines
31-41: `first_head(&self, landed: &TransferLanded, startup: &contract::StartupBinding) -> Result<StartupBinding, PortError>`
and `admitted(&self, startup) -> Result<contract::ReceiptRef, PortError>`).
- Use `PortError::Pending(contract::PendingReason)` and `PortError::Refused(ApiError)`, per item 7.
- Admission has no effect, so it never returns `Unresolved`.
- The adapter is constructed from the coordination `Sets`, the archive target bytes, T's record (`landed.record()`)
  and the route-binding generation.
- Add NO production caller or constructor site. That is CR-S3-8 (E7's), not yours.

## Exclusive write scope: the S3 owner's fence (S3's live 31(c) and flip work edits neighbouring code)

- `src/server/writer_admission.rs` (NEW): the record, its name, codec and publication, the verifier and the adapter.
  - Declare it in `writer_fence.rs`'s existing `#[path]` module block (about lines 21-37, where `first_head` is
    declared), e.g. `#[path = "writer_admission.rs"] pub(super) mod admission_record;`.
- `src/server/writer_admission_tests.rs` (NEW): ALL new tests. Declare it from `writer_admission.rs` with
  `#[cfg(test)] #[path = "writer_admission_tests.rs"] mod tests;`.
- `src/server/archive_admission.rs`: free (record state, kept first-head digest, log field).
- `src/server/writer_fence.rs`: free in `confirm_snapshot`, the retry in `confirm_checkpoint`, and a new
  `retry_admission_record`, plus the one `#[path]` declaration.
- `src/server/ops.rs`: exactly ONE call-site hunk in `run_loop` (about lines 361-430), beside
  `runtime.poll_ha_archive(&handle);` (about line 421). Nothing else in `ops.rs`; in particular nothing at about 960-1030.
- `src/server/backup_policy.rs`: preferably NO edit.
  - Keep the 30 s pacing inside your new module, with its own constant equal to `RETRY_MS` and documented as such.
  - Only if truly unavoidable, add one new method in a NEW `impl Runtime` block placed just before `poll_ha_archive`
    (about line 1860). NEVER touch the `Runtime` struct, `Runtime::load`, `Spooling`/`Staged`/`Copied`,
    `attempt_work`, `spool`, `archive_once`, `publish`, or the module declarations at the end of the file.
- `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s3-admission-evidence.md` (NEW): your evidence.

Not allowed:
- Do NOT edit `backup_policy_s3_tests.rs`, `backup_policy_b2_tests.rs`, `dd009-s3-admission.md`, `docs/HA-ACA.md`,
  any S7 doc, `Cargo.toml`, or any other file.
- If you need an existing private test fixture (e.g. a disposable setup in `backup_policy_s3_tests.rs`), copy what
  you need into your own test file. Otherwise list it under "Needed from S3" in the evidence doc (name, file:line,
  the `pub(super)` you need) and make that test use a local fixture.
- No dependency, error code or API change.

## Tests (write them first; record a behavioural red, not a compile error)

The design's item 8, exactly:
- **Producer:** 11 tests, from `the_admission_record_follows_the_latch_opening` to
  `the_runtime_loop_retries_a_pending_admission_record`, plus the legacy-fence pin and (f)'s unchanged golden.
- **Verifier:** 8, including the end-to-end `a_published_admission_record_verifies_against_its_startup` with a real
  disposable fence on the fake store, and the adapter's `first_head` cases.

The A01/B05 row assertions are NOT yours; they come with S3's rows.

## Mutants (each in a temporary source copy OUTSIDE the checkout; explicitly authorized and required)

All mutants in the design's table, with one mutant per row-8 field. Each must compile and be killed by its named test
(exit 101, `test result: FAILED`); a compile error is not a kill. Restore the pristine copy between mutants. Put a
table in the evidence doc: mutant, diff, killing test, the observed result line.

## Required checks (all must actually run; build output outside the checkout)

- `cargo fmt --all -- --check`
- `cargo clippy --locked --features server --lib --tests -- -D warnings`
- `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings`
- `cargo test --locked --features server --lib -- server::writer_fence server::backup_policy server::failover_suffix`
- `cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_fence`
- `cargo test --locked --features server --lib`

Record the exact counts. Report honestly anything not run. Do not commit, push or switch branches.
