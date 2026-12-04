# DD-009 S3: archive authorization, data admission and the unarchived budget (offline evidence)

- **Authority.** Coordinator decision 6, made under the user's delegation ("Don't stop untill HA is delivered, take your best judement in my absens for any approval."), assigned this slice; a later coordinator addendum added slice (g) (quarantine-only collection, decision 2f) and the fault-barrier placements. It is an agent implementation record, not an owner confirmation, a qualification or a gate change. The owner session folds it into the PRDs; this file does not edit them.
- **Design.** The accepted S3 design report, `3698b802:reports/80cdbbd218fe4b159da72bc3f467a052/989786585f024aeda191dcf56cacfe8b.md`: sections 3.1-3.4 (design), 4.1-4.2 (failing-first matrix) and 5 (regression risks). The coordinator's binding conditions apply on top:
  1. D-S8-2: the budget is a hard cap with atomic per-frame reservations. Equality is admitted, projected-over is refused, an indeterminate append never refunds, there is no default and zero is allowed.
  2. The engine hook is crate-private and absent for legacy databases.
  3. Every test is run red before its implementation.
  4. S2's identity is consumed through a minimal new type.
  5. Only this attempt's confirmed baseline opens the latch; recheck, cached status or a late receipt never do.
  6. New 503 codes `writer_archive_not_ready`, `writer_archive_position_unknown` and `writer_unarchived_budget_exceeded`; existing codes stay at their layers.
- **Base.** Branch `mahpate-ha-s3-admission`, created from `origin/mahpate-vlite-ha-continue` at `68a4d5fc7f5e21ea67273789f0145d7261c4a7ac` (CI green). Baseline on stable 1.99.1: `cargo test --locked --features server --lib --no-fail-fast` 2970 passed, 0 failed, 10 ignored; `tests/api_reference.py` OK (952 public API items, Rust 390); `cargo fmt --check` passes.
- **Write scope.** `src/server/writer_fence.rs`, `writer_fence_wiring_tests.rs`, `backup_policy.rs`, `group_commit.rs`, `ops.rs`, `src/lib.rs` (the commit-admission hook and its tests only), the new `src/server/archive_admission.rs`, `writer_attempt.rs` and `archive_meter_tests.rs` (declared from `writer_fence.rs` as `writer_fence::admission`, `writer_fence::attempt` and the test-only `writer_fence::meter_tests`), the new `src/server/backup_policy_s3_tests.rs` (declared from `backup_policy.rs`), slice (f)'s new `src/server/backup_policy_legacy_tests.rs` (declared from `backup_policy.rs` as `legacy_tests`) with its golden transcript `backup_policy_legacy_tests.golden`, and this file. The coordinator added two `src/server.rs` sites for CR-S3-4 only: the last arm of `From<Error> for ApiError` and the first statement of `Service::successor`. Decision 24(h) lent `src/server/cloud_backup.rs` and `cloud_backup/archive.rs` for slices (d) and (g); slice (d) adds only the two barrier call sites in `Sets::publish_ha` and `Sets::append_checkpoint_ha`, and slice (e), as the coordinator approved, changes one line in `Sets::publish_ha` (an unconfirmed set-record commit answers through the `Api` variant). Slice (d) also adds `src/server/archive_barrier.rs`, declared from `writer_fence.rs` as `writer_fence::barrier_site` and compiled only for tests and the `ha-fault-barriers` feature, and part 2 adds `src/server/writer_first_head.rs`, declared as `writer_fence::first_head`. Slice (g) adds `src/server/cloud_backup/tests/quarantine.rs`, a child of `cloud_backup`'s test module. At the coordinator's request it also edits `docs/HA-ACA.md` (the retention paragraph and the refusal codes), and, as an approved REG-008 opt-in edit, the collect route in `src/openapi.json` with two `APPROVED_OPENAPI_ADDITION_EDITS` entries in `tests/graph_surface_parity.rs`; later, the same way, the drill and restore routes' 409 codes. S6 slice B2 adds two files, `src/server/cloud_backup/work.rs` (declared from `cloud_backup.rs` as `cloud_backup::work`) and `src/server/backup_policy_b2_tests.rs` (declared from `backup_policy.rs` as `b2_tests`). In the lent `cloud_backup.rs` and `cloud_backup/archive.rs`, B2 factors the download and replay bodies (S2's C1) and adds the two step hooks, and it adds two `docs/HA-ACA.md` rows. No other S2, S5, integrator, `Cargo.*`, `.github`, `deploy` or PRD file is edited; needed changes there are change requests (CR-S3-n) at the end.
- **Method.** As in `dd009-s5-prefix.md`. Each test is written first and run against the code before its implementation. Where a test needs an API that does not exist yet, a compiling scaffold that keeps the old behaviour is added first, so the red is behavioural, not a compile error; the scaffold is recorded with its red. After the implementation, each guard is reverted by one exact, unique text replacement (`mutate.ps1`: the file is restored and its SHA-256 re-checked) and the failing tests are listed. Negative cases that already held before the change are named and do not count as failing-first evidence.
- **Mutation selector** (unless a row says otherwise): `cargo test --locked --features server --lib --no-fail-fast -- server::writer_fence server::backup_policy`.
- **Validation per pushed slice.** `cargo fmt --check`; `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` (CI's lint toolchain); `cargo test --locked --features server --lib --no-fail-fast` on stable 1.99.1; `python tests/api_reference.py`.

## (a) Policy schema, strict parsing and profile binding

- **Finding.** The writer archive policy had no budget field (`Policy` is `deny_unknown_fields`, so any budget was refused as an unknown field), and nothing carried S2's enrollment evidence to S3. Design section 3.3 requires both caps, no default and no conversion of a legacy writer by the presence of a field.
- **Decision.**
  - `Policy.disposable_writer: Option<DisposableWriterPolicy>` with `max_unarchived_commits: u64` and `max_unarchived_bytes: u64`. Both are required JSON integers (`deny_unknown_fields`, no `serde(default)`), so a missing cap, a string, a fraction, a negative number, a value beyond `u64` or an unknown field refuses. The field is omitted when absent, so a legacy policy document and its capture hash are byte-for-byte unchanged. Zero is a valid budget: no unarchived frame is ever admitted, while the baseline and archiver still run.
  - `Policy::validate` refuses `disposable_writer` without `enabled` and `archive.enabled`, and with `retention_enabled: true`. The second rule is addendum item 1 (decision 2f: quarantine only). Startup parsing (`read_writer_policy`) keeps its `invalid_arguments: archive_policy_invalid: ...` refusal. Retention stays available to every other policy.
  - `writer_attempt.rs` is the S2 -> S3 handoff type. `AttemptIdentity { installation_id, scope_id, lineage, target, epoch, writer_id, attempt: AttemptNonce }` has an opaque 128-bit `AttemptNonce([u8; 16])`. `check(&Claim)` refuses a malformed identity (ids, 16- and 32-character lowercase hex, an invalid target, epoch 0), an all-zero nonce, and an identity whose E or writer ID differs from the claim. S3 never builds one: the owner maps S2's `PreparedImage` and claim onto it, and E is never derived from the journal, policy A or a local counter.
  - `admission::bind(enrollment, policy) -> Profile` returns `Legacy` only with no enrollment and no budget. It returns `Disposable { identity, budget }` only with both, a valid policy and a matching target. Every other combination refuses with `archive_policy_invalid`; a target mismatch refuses with `writer_authority_target_mismatch`.
- **Scaffold for the red stage.** `writer_attempt.rs` with `check` returning `Ok(())`, `archive_admission.rs` with `Budget`, `Profile` and `bind` returning `Ok(Profile::Legacy)`, and no policy field.
- **Tests.**
  - `server::writer_fence::admission::tests::disposable_profile_needs_both_enrollment_and_budget`: the bind matrix above, including an explicit zero budget.
  - `server::writer_fence::admission::tests::attempt_identity_must_be_well_formed_and_name_the_claim`: ten malformed or mismatched identities (zero nonce, epoch 0, E differs from the claim, writer differs, short or uppercase lineage, short writer, empty installation, bad scope, invalid target).
  - `server::backup_policy::s3_tests::disposable_budget_requires_explicit_complete_configuration`: `read_writer_policy` on real files. It accepts `(0,0)`, `(1,1)`, `(5,4096)` and `(u64::MAX,u64::MAX)` and serializes them back unchanged. It refuses a missing cap (each, both), a string, `1.5`, `-1`, `null` caps, an unknown field, a non-object, `18446744073709551616`, a disabled policy or archive, and retention. Retention on a legacy policy still parses.
- **Red (scaffold).** `test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 2980 filtered out`.
  - `disposable_profile_needs_both_enrollment_and_budget` panicked at `archive_admission.rs:84:39`: ``called `Result::unwrap()` on an `Err` value: Error("unknown field `disposable_writer`, expected one of `target`, `enabled`, `interval_secs`, `retention_enabled`, `keep_sets`, `keep_days`, `orphan_grace_hours`, `drill_every`, `archive`", line: 0, column: 0)``.
  - `attempt_identity_must_be_well_formed_and_name_the_claim` panicked at `archive_admission.rs:166:13`: `zero nonce` (the scaffold accepted it).
  - `disposable_budget_requires_explicit_complete_configuration` panicked at `backup_policy_s3_tests.rs:29:82`: ``called `Result::unwrap()` on an `Err` value: "invalid_arguments: archive_policy_invalid: invalid or unavailable archive policy file"`` (a complete budget was refused).
  - Already holding before the change: every refusal row of the parsing test, because the old schema refused any `disposable_writer`. They are regression guards, not failing-first evidence; the accepting rows and the mutations below are.
- **Green.** `cargo test --locked --features server --lib -- server::writer_fence::admission server::backup_policy::s3_tests`: 3 passed, 0 failed.
- **Mutations** (mutation selector: 93 tests, 4 ignored).

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Ma1 | `#[serde(deny_unknown_fields)]` removed from `DisposableWriterPolicy` | 92 passed, 1 failed | `disposable_budget_requires_explicit_complete_configuration` |
  | Ma2 | `#[serde(default)]` added to `max_unarchived_bytes` | 92 passed, 1 failed | `disposable_budget_requires_explicit_complete_configuration` |
  | Ma3 | `if self.retention_enabled {` -> `if false && self.retention_enabled {` | 92 passed, 1 failed | `disposable_budget_requires_explicit_complete_configuration` |
  | Ma4 | `bind`: `(None, _, Some(_)) => Err(invalid(...))` -> `(None, _, Some(_)) => Ok(Profile::Legacy)` | 92 passed, 1 failed | `disposable_profile_needs_both_enrollment_and_budget` |
  | Ma5 | `bind`: the `check_writer_target(...)?` call -> `let _ = check_writer_target;` | 92 passed, 1 failed | `disposable_profile_needs_both_enrollment_and_budget` |
  | Ma6 | `check`: `\|\| self.attempt.0 == [0; 16]` -> `\|\| false` | 92 passed, 1 failed | `attempt_identity_must_be_well_formed_and_name_the_claim` |
  | Ma7 | `check`: `claim.epoch != self.epoch \|\| ` dropped from the claim comparison | 92 passed, 1 failed | `attempt_identity_must_be_well_formed_and_name_the_claim` |

  A first Ma4 attempt (`if false` guard on the arm) did not compile (`E0004` non-exhaustive match) and is not counted.
- **Validation.** `cargo fmt --check` passes. `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes after one fix (`large_enum_variant` on `Profile`, which is built once per startup; allowed with that reason, as `authority.rs` does for `AuthorityError`). Full server lib: 2973 passed, 0 failed, 10 ignored. `tests/api_reference.py`: OK, 952 public API items (unchanged).
- **What this does not do.** Nothing calls `bind` in production yet: the startup wiring is CR-S3-1. A `disposable_writer` field still never changes a legacy writer's behaviour, and a legacy runtime that is given one is refused in slice (b).

## (b) The data latch: archive authorization split from data admission

- **Finding.** At the base, `WriterFence::ready()` and `admit_mutation()` were "`Disabled` or `Serving`" (`writer_fence.rs:203-213`), and a successful claim goes `Claiming -> Recovering -> Serving` at once (`writer_authority.rs:410-449`). A claimed writer therefore served reads, writes and `/ready` before any archive of its epoch existed (design 2.5, gap G8). The archive runtime already used the ownership-only `verify_before_commit` as its authority (`backup_policy.rs:510-545,1126-1131`), so no coupling had to be removed there, but nothing named the split.
- **Coordinator decision 9** (accepted amendment to `dd009-s2-interface.md` section 9 step 9). Ownership reaches `Serving` at the claim, as today, and the S3 latch keeps data, reads and `/ready` closed until this attempt's confirmed baseline. Holding the fence in `Recovering` instead would deadlock the first head (`verify` and so `archive_authorized` need `Serving` or `AuthorityUnavailable`) and would stop the ownership recheck (`recheck()` returns unless `Serving` or `AuthorityUnavailable`, `writer_authority.rs:509-512` at `23ff83a8`). Its five conditions, and where they are met:
  1. The latch gates every data path. Routes and reads are covered here. The engine commit path and background mutators come with the engine hook in slice (c).
  2. Only `confirm_snapshot` opens the latch, and only for this attempt. Covered here, with the identity comparison mutation-tested (Mb12-Mb14).
  3. Ownership is rechecked while the latch waits. Covered here: `disposable_recheck_fences_a_transfer_before_the_first_head`.
  4. `/ready` stays false until the latch opens, and archive capability stays separate. Covered here.
  5. Legacy is byte-for-byte unchanged. Here: legacy fences take the old branches, and the existing suites pass. The full regression test is slice (f)'s `legacy_archive_and_admission_are_byte_compatible`.
- **Decision.**
  - `WriterFence::disposable(store, claim, identity, budget)` builds the fence of a DD-009 disposable writer. It refuses an `AttemptIdentity` that does not name the claim, keeps the budget immutable on the fence (`budget()`, `is_disposable()`, no lock) and holds the latch state (`admission::Admission`) under the existing gate mutex. `WriterFence::new` is unchanged: no admission, no budget, so every legacy predicate takes its old branch.
  - `archive_authorized()` is ownership only (`verify_before_commit`); `Handle::check_authority`, `Handle::ha_error` and `Runtime::authorized` now call it. It never consults the latch, the archived position or the budget, which only archive work can restore.
  - Data admission, disposable writers only:
    - `admit_read` refuses `writer_archive_not_ready` until the first baseline; afterwards reads follow the existing fence rules, through archive or budget backpressure.
    - `admit_mutation` (new writes and `/ready`) refuses `writer_archive_not_ready` before the first baseline, `writer_archive_position_unknown` while the position is unknown, and `writer_unarchived_budget_exceeded` once `C - H >= max_unarchived_commits` or `B_C - B_H >= max_unarchived_bytes`, when no positive next frame can fit. Slice (c)'s per-frame reservation stays the authoritative check.
    - `ready()`, the post-success acknowledgement guard (`server.rs:1764-1781`), is `Serving` plus a confirmed baseline. It never depends on budget headroom or the archived position, so a write that legitimately committed keeps its success (design 3.1 and 3.3).
  - Opening the latch:
    - `begin_ledger(C0)` starts the attempt-local ledger once, at `(C = C0, B_C = 0)`.
    - `cut_snapshot(sequence)`, taken under the same database lock as the snapshot capture (slice d), mints a `CutToken` with the attempt nonce, E, the writer, `C`, `B_C` and the generation of the last unknown mark. A database whose sequence differs from the ledger makes the position unknown (`ledger_diverged`).
    - `confirm_snapshot(cut, receipt)` revalidates ownership and applies the receipt in the same critical section that accepts the check (`verify_then`, the existing generation pattern), so a fence, drain or uncertain commit that happened meanwhile wins. It accepts only a cut that this attempt minted (nonce, E, writer) after the last unknown mark. The receipt's record must name this attempt (E, writer, installation, scope, lineage), and its head must be this E's snapshot head (no index) of this set and database object at exactly the cut's sequence. Then `H = cut.C`, `B_H = cut.B_C` and the baseline is confirmed. The first confirmation logs `writer_archive_baseline_confirmed`. An inconsistent receipt makes the position unknown and logs `writer_archive_receipt_refused`; a regressed one is refused.
    - `mark_archive_unknown(reason)` refuses new writes until a snapshot cut after the mark is confirmed. Neither a recheck nor an earlier cut clears it. Losing a known position logs `writer_archive_position_unknown`.
  - `Runtime::configure` refuses with 409 `archive_policy_invalid` any policy whose `disposable_writer` differs from the fence's startup budget. A legacy writer never gets one, and a disposable writer's budget can be neither removed nor changed during its attempt (design 3.4 item 4). This check is local and runs before any authority read.
  - `SnapshotReceipt { observed, set_id, database_sha256 }` is the exact observation `Sets::publish_ha` already returns, plus the set and database object the runtime meant to publish. Slice (d) carries it; nothing is derived from report JSON or counters.
  - Two guards in the first draft could not be reached, so they were removed rather than left as untestable code. One was `check_cut`'s "cut beyond the ledger" (the ledger only grows). The other was the byte half of the regression check (frames have positive length, so bytes regress exactly with the sequence). `unarchived()` keeps `checked_sub`, so an impossible `H > C` still refuses instead of wrapping.
- **Scaffold for the red stage.** `disposable()` returned a plain fence (`WriterFence::new(..).with_target(..)`), `is_disposable()` was false, `budget()` was `None`, `archive_authorized()` was `verify_before_commit()`, `begin_ledger` returned `Ok`, `cut_snapshot` returned a temporary `CutToken::scaffold(sequence)` naming no attempt, and `confirm_snapshot` and `mark_archive_unknown` were no-ops; `Runtime::configure` was unchanged. The scaffold constructor was removed with the implementation.
- **Tests** (all new; the fixtures `attempt_identity`, `disposable_fence` and `receipt` live in `writer_fence::admission::tests` so later slices reuse them).
  - `server::writer_fence::tests::disposable_claim_authorizes_archive_but_not_data`: after the claim, archive authorization succeeds twice while reads, writes and `ready()` stay closed (`writer_archive_not_ready`) and a successful recheck leaves them closed. `WriterFence::disposable` refuses an identity whose E is not the claim's. A legacy fence is unchanged.
  - `server::writer_fence::tests::disposable_baseline_opens_data_and_unknown_position_refuses_writes`: a confirmed baseline opens reads, writes and `ready()`. An unknown mark refuses writes (`writer_archive_position_unknown`) but not reads or `ready()`, survives a recheck, and refuses a receipt for a cut taken before the mark. A cut of a database outside the ledger is refused and marks the position unknown; a fresh cut recovers. The ledger begins once. Zero commits, zero bytes, or both, admit nothing while `ready()` stays true; `(1,1)` admits.
  - `server::writer_fence::tests::disposable_latch_opens_only_for_this_attempts_exact_receipt`: on a fresh attempt, cuts minted by attempts that differ only in the nonce, only in the writer, or only in E are refused, and this attempt's own cut then opens the latch with the same receipt. On a second attempt, eleven altered receipts (record epoch, writer, installation, scope, lineage; head epoch, a checkpoint head, set, database object, head sequence; no head) are refused and leave the latch closed until an exact one opens it.
  - `server::writer_fence::tests::disposable_recheck_or_late_receipt_never_reopens_terminal_gate`: after a fence (with the record restored), an uncertain commit, a drain, and a fence that lands while the confirmation's ownership read is paused (one-shot `Memory` hook with channels and a 30 s timeout, so a missing read fails instead of hanging), the confirmation and a later one are refused and nothing reopens.
  - `server::writer_fence::tests::disposable_recheck_fences_a_transfer_before_the_first_head` (decision 9 condition 3): the real recheck loop (`writer_authority::recheck_for_measurement`, called, not edited) keeps verifying while the latch is closed. A real `prepare_transfer` to E+1 then fences the writer and ends the loop. This attempt's own receipt from before the transfer is refused (`writer_authority_unavailable`), and reads, writes and `ready()` stay closed.
  - `server::writer_fence_wiring_tests::disposable_router_serves_no_data_before_its_first_baseline`: through the real router, without and with group commit. Before the baseline, `PUT /v1/vectors/1`, `GET /v1/vectors/1`, `POST /v1/search`, `GET /v1/database` and `GET /ready` answer 503 `writer_archive_not_ready` with the epoch header, `/health`, `/metrics` and `/v1/admin/serve-status` answer 2xx, and no request reads the authority, before and after a successful recheck. After `begin_ledger`, a cut and a confirmed receipt, the same instance serves the `PUT` (two authority reads, as for legacy writers), the `GET` and `/ready`.
  - `server::backup_policy::s3_tests::runtime_policy_budget_matches_the_writer_profile`: a legacy runtime refuses a budget, before and after a legacy policy is configured, and keeps its policy. A disposable runtime refuses no budget and either changed cap, then accepts exactly its own budget.
- **Red.**
  - Fence and router tests, against the scaffold: `test result: FAILED. 0 passed; 5 failed; 0 ignored; 0 measured; 2983 filtered out`.
    - `disposable_claim_authorizes_archive_but_not_data` panicked at `writer_fence.rs:828:13`: ``called `Result::unwrap_err()` on an `Ok` value: ()``. A claimed writer admitted a write before any baseline.
    - `disposable_baseline_opens_data_and_unknown_position_refuses_writes` panicked at `writer_fence.rs:873:13`, the same message: a write was admitted with the position marked unknown.
    - `disposable_latch_opens_only_for_this_attempts_exact_receipt` panicked at `writer_fence.rs:968:13`, the same message: a write was admitted after a mismatched receipt.
    - `disposable_router_serves_no_data_before_its_first_baseline` panicked at `writer_fence_wiring_tests.rs:413:17`: `left: 204`, `right: 503`. The router committed the `PUT` before any baseline.
    - `disposable_recheck_or_late_receipt_never_reopens_terminal_gate` panicked at `writer_fence.rs:1064:13`: `fenced: the late receipt was refused`. Only the scaffold's `confirm` result failed. Its protective assertions (no `ready()`, refused admission and verification after a fence, drain or uncertain commit) already held before the change, because those states were already terminal. It is a regression guard, not failing-first evidence.
  - Runtime test, against the implemented fence before the `configure` check: `test result: FAILED. 0 passed; 1 failed`. It panicked at `backup_policy_s3_tests.rs:143:9`: `expected an error`, because a legacy runtime accepted a budget.
  - Added after green, so their failing-first evidence is the mutants they kill, not a scaffold run: `disposable_recheck_fences_a_transfer_before_the_first_head` (decision 9 condition 3; kills Mb1 and Mb16) and the identity-refusal assertion in `disposable_claim_authorizes_archive_but_not_data` (added when Mb23 survived; kills Mb23).
- **Green.** `cargo test --locked --features server --lib --no-fail-fast -- server::writer_fence::tests::disposable server::writer_fence_wiring_tests::disposable server::backup_policy::s3_tests`: 8 passed, 0 failed (the seven new tests and slice (a)'s parsing test).
- **Mutations.** Selector `server::writer_fence::tests::disposable server::writer_fence_wiring_tests::disposable server::backup_policy::s3_tests` (7 tests when the batch ran). Test names are shortened to their distinctive part.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mb1 | `ready()`: `.is_none_or(admission::Admission::baseline_confirmed)` -> `.is_none_or(\|_\| true)` | 5 passed, 2 failed | `claim_authorizes_archive`, `latch_opens_only` |
  | Mb2 | `admit_mutation`: `Some(admission) => admission.admit_data().map_err(ApiError::from),` -> `Some(_) => Ok(()),` | 3 passed, 4 failed | `claim_authorizes_archive`, `latch_opens_only`, `baseline_opens_data`, `router_serves_no_data` |
  | Mb3 | `admit_read`: `Some(admission) => admission.admit_reads().map_err(ApiError::from),` -> `Some(_) => Ok(()),` | 5 passed, 2 failed | `claim_authorizes_archive`, `router_serves_no_data` |
  | Mb4 | `admit_data`: `commits >= self.budget.commits` -> `commits > self.budget.commits` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb5 | `admit_data`: `bytes >= self.budget.bytes` -> `bytes > self.budget.bytes` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb6 | `confirm_snapshot`: `if !named \|\| !exact {` -> `if !exact {` | 6 passed, 1 failed | `latch_opens_only` |
  | Mb7 | `confirm_snapshot`: `if !named \|\| !exact {` -> `if !named {` | 6 passed, 1 failed | `latch_opens_only` |
  | Mb8 | `&& record.installation_id == identity.installation_id` removed | 6 passed, 1 failed | `latch_opens_only` |
  | Mb9 | `&& record.lineage == identity.lineage` removed | 6 passed, 1 failed | `latch_opens_only` |
  | Mb10 | `&& head.index_sha256.is_none()` removed | 6 passed, 1 failed | `latch_opens_only` |
  | Mb11 | `&& head.sequence == cut.sequence` removed | 6 passed, 1 failed | `latch_opens_only` |
  | Mb12 | `check_cut`: `cut.attempt != identity.attempt \|\| ` removed | first run 7 passed (survived); after the test fix 6 passed, 1 failed | `latch_opens_only` |
  | Mb13 | `check_cut`: `\|\| cut.writer_id != identity.writer_id` removed | first run 7 passed (survived); after the test fix 6 passed, 1 failed | `latch_opens_only` |
  | Mb14 | `check_cut`: `\|\| cut.epoch != identity.epoch` removed | first run 7 passed (survived); after the test fix 6 passed, 1 failed | `latch_opens_only` |
  | Mb15 | `check_cut`: `if cut.generation != self.generation {` -> `if false {` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb16 | `confirm_snapshot` applies the receipt under the gate lock without `verify_then` (no ownership read, state or generation check) | 6 passed, 1 failed | `never_reopens_terminal_gate` |
  | Mb17 | `mark_unknown`: `self.position = Position::Unknown(reason);` removed | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb18 | `cut_snapshot`: `if ledger.sequence != database_sequence {` -> `if false {` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb19 | `begin_ledger`: `if self.ledger.is_some() {` -> `if false {` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb20 | `confirm_snapshot`: `self.baseline = true;` removed | 4 passed, 3 failed | `baseline_opens_data`, `latch_opens_only`, `router_serves_no_data` |
  | Mb21 | `Runtime::configure`: `!= handle.writer_fence.budget()` -> `!= handle.writer_fence.budget() && false` | 6 passed, 1 failed | `runtime_policy_budget` |
  | Mb22 | `Runtime::configure`: the budget comparison reduced to presence (`.is_some() != handle.writer_fence.budget().is_some()`) | 6 passed, 1 failed | `runtime_policy_budget` |
  | Mb23 | `disposable()`: `identity.check(&claim)?;` removed | first run 7 passed (survived: no test); after the new assertion 6 passed, 1 failed | `claim_authorizes_archive` |
  | Mb24 | `budget: admission.as_ref().map(admission::Admission::budget),` -> `budget: None,` | 1 passed, 6 failed (30 s: the paused case's arrival timeout fired, as designed) | every new test except the slice (a) parsing test |
  | Mb25 | `archive_authorized()` also calls `self.admit_mutation()?` (archive work gated by the data latch) | 5 passed, 2 failed | `claim_authorizes_archive`, `runtime_policy_budget` (`configure`'s ownership check refused before the baseline) |
  | Mb26 | `ready()` gated by budget headroom: `.is_none_or(\|admission\| admission.admit_data().is_ok())` | 6 passed, 1 failed | `baseline_opens_data` |
  | Mb1-recheck | Mb1, selector `disposable_recheck_fences_a_transfer_before_the_first_head` | 0 passed, 1 failed | `recheck_fences_a_transfer` |
  | Mb16-recheck | Mb16, same selector | 0 passed, 1 failed | `recheck_fences_a_transfer` |

  Mb12-Mb14 first survived because of a test fault. The foreign cuts were minted by fresh fences at unknown-generation 0, while the attempt under test had already recorded eleven unknown marks, so the stale-cut check refused them before the identity check ran. The foreign cuts are now checked against a fresh attempt, where only the identity comparison can refuse them; all three are killed.
- **Validation.**
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes. A dead-code warning for `CommitRefusal::WriterClosed` was avoided by moving that variant to slice (c), where the engine meter first uses it.
  - Full server lib: 2980 passed, 0 failed, 10 ignored (2973 after slice (a), plus 7).
  - `tests/api_reference.py`: OK, 952 public API items (unchanged).
  - Design section 5 legacy regressions, `-- server::writer_authority server::writer_fence server::backup_policy server::cloud_backup`: 202 passed, 0 failed, 5 ignored. The named guards all pass: `initial_base_runs_only_without_a_published_set_and_records_failure`, `runtime_ha_publish_and_archive_follow_authority_not_local_status`, `runtime_ha_disabled_keeps_legacy_manifest_bytes_and_never_reads_authority`, `cloud_backup::archive::tests::ha_off_wire_and_archive_unchanged`, `mutation_reads_authority_before_commit_and_before_ack`, `read_routes_do_not_read_authority_while_serving` and `unavailable_after_commit_answers_write_outcome_unknown`.
- **What this does not do.**
  - No production path builds a disposable fence yet (CR-S3-1).
  - There is no engine meter until slice (c): the ledger does not advance with commits, so the receipt-regression refusal becomes reachable, and is tested, only then. Background mutators and engine paths (decision 9 condition 1) are gated there.
  - Archive-control admin routes are still data mutations for admission (CR-S3-2).

## (b2) The archive trigger and the drill rule (coordinator decision 12)

- **Base.** As instructed, HA `24200a3b` was merged into this branch before the slice (`cac83b98`). That brings the barrier API, the S2 interface freeze, G9, the S6 quarantine core and S5 G1-G5. None of those files overlaps slice (b).
- **Decision 12a** (answers CR-S3-2, for `POST /v1/admin/cloud-backup/run` only).
  - Match the exact method and axum route template; never a prefix.
  - Disposable fences only; legacy is unchanged.
  - Admit with the legacy `admit_mutation` semantics (state `Serving`), skipping the data latch and the budget. `Fenced`, `Draining` and `Stopped` still refuse.
  - Admitting the trigger never confirms or advances the latch; only the cut → `confirm_snapshot` path does.
- **Decision 12b.**
  - The drill is not exempted: a drill downloads a whole set into `staging()` under the attempt's private backup state, on the image volume, outside S2's free-space check and S6's reservation.
  - `validate` refuses a `disposable_writer` policy with `drill_every > 0`, with exactly `disposable_writer needs drill_every 0`; the S7 template renders the same text.
  - The manual drill route's refusal on disposable fences comes with slice (c), alongside restore, compaction and successor.
- **Change.**
  - `WriterFence::admit`: on a disposable fence, `POST` with the route template exactly `ARCHIVE_TRIGGER_ROUTE` (`/v1/admin/cloud-backup/run`) goes to the new `admit_archive_trigger`. That is `Serving` or 503 `writer_authority_unavailable`, the check `admit_mutation` makes for a plain writer. It reads no latch, position or budget and changes nothing. Every other request, and every request to a plain or disabled fence, takes the unchanged branches.
    - The route literal stays in `backup_policy::routes`, because `tests/admin_route_coverage.py` inventories `.route("…")` literals. The router test proves the two agree: a disposable trigger reaches its handler.
  - The handler is unchanged. `run_now` still checks ownership against the store (`Runtime::authorized` → `archive_authorized`) under the existing busy guard, and confirms nothing until slice (d) carries the cut and receipt.
  - `Policy::validate`: inside the `disposable_writer` block, after the retention rule, `drill_every > 0` returns `disposable_writer needs drill_every 0`. The default is 24, so a disposable policy must say `"drill_every": 0`.
    - A startup file maps the refusal to `archive_policy_invalid`, as it does every validation error.
    - `PUT /v1/admin/cloud-backup` (`Runtime::configure`) answers 422 `invalid_input` with the exact text, before the budget check and before any authority read.
    - Every other policy is unchanged.
- **Tests** (new, except where noted).
  - `server::writer_fence::tests::disposable_archive_trigger_needs_ownership_only`, on a zero budget.
    - The trigger is admitted twice before the baseline, then after it with the budget exhausted, and again with the position unknown. Admitting it never makes `ready()` true.
    - In each of those states these stay refused with the state's code (`writer_archive_not_ready`, `writer_unarchived_budget_exceeded`, `writer_archive_position_unknown`):
      - `PUT`, `DELETE` and `PATCH` on the trigger route;
      - the routes it prefixes: `/run/now`, `/runs`;
      - `collect`, `PUT /v1/admin/cloud-backup`, `drill`, `restore`, `pins` and pin `DELETE`;
      - `/v1/admin/restores` and a data `PUT`.
    - `GET` on the trigger route is a read and stays `writer_archive_not_ready` before the baseline.
    - An outage refuses the trigger until a fresh check succeeds. A fence, its drain and the stop refuse it for good, and so do `Starting` and `Recovering`.
    - A plain fence admits the trigger and every other route as before, and refuses after a fence.
  - `server::writer_fence_wiring_tests::disposable_router_admits_only_the_archive_trigger`, through the real middleware, on budgets `(8, 1 MiB)` and `(0, 0)`. This router has no cloud runtime, so a request that passes admission gets the handler's 409 `admin_directory_disabled`; a refused one gets the middleware's 503.
    - Before the baseline, twice: the trigger reaches its handler. `collect`, `PUT /v1/admin/cloud-backup`, `drill`, `restore`, `pins` and `PUT /v1/vectors/1` answer 503 `writer_archive_not_ready` with the epoch header, as do `GET /v1/database` and `GET /ready`.
    - After the exact receipt, the trigger still reaches its handler and `GET /v1/database` succeeds.
      - With budget left, the `PUT` and `/ready` succeed.
      - With the budget exhausted, the six routes and `/ready` answer 503 `writer_unarchived_budget_exceeded`.
    - After a real `prepare_transfer` to E+1 fences the writer, the trigger answers 503 `writer_authority_unavailable` before its handler.
  - `server::backup_policy::s3_tests::disposable_policy_needs_drill_every_zero`.
    - A disposable policy with `drill_every` omitted (24), 1 or 100 fails `validate()` with exactly `disposable_writer needs drill_every 0`; 0 passes.
    - A startup file with 24 is refused with `archive_policy_invalid`.
    - A disposable runtime's `configure` answers 422 `invalid_input` with the exact text and keeps no policy.
    - The same policy without `disposable_writer`, and a startup file without it, still drill.
  - Changed: in slice (a)'s `disposable_budget_requires_explicit_complete_configuration`, the raw u64-overflow document now says `"drill_every": 0`, so the overflow alone still refuses it.
- **Red.** Taken at `bfb54ad5` plus the new tests, before the merge (which touches none of these files): `test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 2990 filtered out`.
  - `disposable_policy_needs_drill_every_zero` panicked at `backup_policy_s3_tests.rs:116:9` with ``assertion `left == right` failed: the default``, `left: Ok(())`, `right: Err("disposable_writer needs drill_every 0")`.
  - `disposable_archive_trigger_needs_ownership_only` panicked at `writer_fence.rs:1325:31` with ``called `Result::unwrap()` on an `Err` value: ApiError { status: 503, code: "writer_archive_not_ready", .. }``: the trigger was refused before the baseline.
  - `disposable_router_admits_only_the_archive_trigger` panicked at `writer_fence_wiring_tests.rs:495:13` with `left: (503, Some("writer_archive_not_ready"))`, `right: (409, Some("admin_directory_disabled"))`: the middleware refused the trigger before its handler.
  - Already true before the change, so regression guards rather than failing-first evidence: every refusal (other routes and methods, non-`Serving` states, the fenced trigger in the router) and the legacy fence and non-disposable policy acceptances.
  - On the merged tree, Mb2-7 (no exemption) and Mb2-8 (no drill rule) reproduce the red with the same tests.
- **Green.** On the merged tree, `cargo test --locked --features server --lib --no-fail-fast -- disposable_ runtime_policy_budget_matches_the_writer_profile attempt_identity_must_be_well_formed`: 13 passed, 0 failed.
- **Mutations.** Selector `server::writer_fence::tests::disposable server::writer_fence_wiring_tests::disposable server::backup_policy::s3_tests` (11 tests).

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mb2-1 | `admit`: `&& route == ARCHIVE_TRIGGER_ROUTE` -> `&& route.starts_with("/v1/admin/cloud-backup")` | 9 passed, 2 failed | `archive_trigger_needs_ownership_only`, `router_admits_only_the_archive_trigger` |
  | Mb2-2 | `admit`: `&& route == ARCHIVE_TRIGGER_ROUTE` -> `&& route.starts_with(ARCHIVE_TRIGGER_ROUTE)` | 10 passed, 1 failed | `archive_trigger_needs_ownership_only` (`/run/now`, `/runs`) |
  | Mb2-3 | `admit_archive_trigger`: the `state != State::Serving` refusal removed | 9 passed, 2 failed | `archive_trigger_needs_ownership_only`, `router_admits_only_the_archive_trigger` |
  | Mb2-4 | `admit`: `&& (route == ARCHIVE_TRIGGER_ROUTE \|\| route == "/v1/admin/cloud-backup/sets/{id}/restore")` | 9 passed, 2 failed | `archive_trigger_needs_ownership_only`, `router_admits_only_the_archive_trigger` |
  | Mb2-5 | `admit`: `&& method == axum::http::Method::POST` removed | 10 passed, 1 failed | `archive_trigger_needs_ownership_only` (`PUT`, `DELETE`, `PATCH`) |
  | Mb2-6 | `admit`: `self.is_disposable() &&` removed (plain fences use the trigger path too) | 11 passed (survived) | none: equivalent mutant, see below |
  | Mb2-7 | `admit`: `self.admit_archive_trigger()` -> `self.admit_mutation()` | 9 passed, 2 failed | `archive_trigger_needs_ownership_only`, `router_admits_only_the_archive_trigger` |
  | Mb2-8 | `validate`: `if self.drill_every > 0 {` -> `if false {` | 10 passed, 1 failed | `policy_needs_drill_every_zero` |
  | Mb2-9 | `validate`: `if self.drill_every > 0 {` -> `if self.drill_every > 1 {` | 10 passed, 1 failed | `policy_needs_drill_every_zero` |
  | Mb2-10 | `validate`: the refusal text `drill_every 0` -> `drill_every zero` | 10 passed, 1 failed | `policy_needs_drill_every_zero` |
  | Mb2-11 | `validate`: the drill rule moved before `if self.disposable_writer.is_some()`, so it applies to every policy | 10 passed, 1 failed | `policy_needs_drill_every_zero` (the non-disposable policy) |

  Mb2-6 is equivalent. For a plain fence, `admit_mutation` is exactly "`Serving` or 503 `writer_authority_unavailable`" (it has no admission), and so is `admit_archive_trigger`. A disabled fence returns `Ok` from both. The `is_disposable()` guard (an immutable field, no lock) keeps plain fences on the unchanged code path, so decision 12a's "legacy unchanged" holds by construction, not just by behaviour.
- **Validation** (merged tree: HA `24200a3b` + (b) + (b2)).
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes.
  - Full server lib: 3026 passed, 0 failed, 10 ignored.
  - `tests/api_reference.py`: OK, 952 public API items (unchanged).
  - `tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths (unchanged).
  - Design section 5 legacy regressions, `-- server::writer_authority server::writer_fence server::backup_policy server::cloud_backup`: 209 passed, 0 failed, 5 ignored, with the seven named guards from slice (b) passing.
- **What this does not do.**
  - The trigger's handler cannot open the latch until slice (d) carries the cut and receipt. Until then only `confirm_snapshot` does, as in slice (b).
  - The manual drill route and restore still reach their handlers on a disposable writer once data is open with budget left. Their refusal is slice (c) (decision 12b), and collection's is slice (g).
  - Status reads (`GET /v1/admin/cloud-backup`, `GET .../sets`) stay ordinary reads, refused before the first baseline like every non-diagnostic read (decision 9 condition 1). During the wait, `/v1/admin/serve-status` stays available.

## (c) The engine commit meter, the ledger and every data path (coordinator decisions 9, 12b and 12c)

- **Base.** As instructed, HA `6005c9df` (which carries slice (b)) was merged before the slice was committed (`6fa3f2ce`). It brings S4 strict reader, the S5 lifecycle coordinator, the S6 image quarantine and G9, and touches no S3 file. The red runs below were taken before the merge on `fdb95007` plus the scaffold and tests; green, mutations and validation ran on the merged tree.
- **Finding.**
  - D-S8-2 needs an authoritative per-frame check. Through (b2), a disposable writer's latch and budget lived only in request admission (`WriterFence::admit`). Nothing stopped a request admitted with one slot left from committing after a concurrent write took that slot, grouped or queued behind the owner lock. Nothing stopped a path that never passes the middleware either. The ledger also never advanced, so the budget could not run out.
  - The log grows at exactly two sites. `commit_frame_with_sync` takes every frame: put, update, delete, batch, import, collection, settings, `vectors.rs` and `property_graph`, all through `commit_frame`. `replica_extend` is replica apply. `memory/replay.rs` is test-only.
  - Decision 9 condition 1, every data path, class by class:

    | Class | Where it is gated for a disposable writer |
    |---|---|
    | Every HTTP route, reads included | `observe` -> `WriterFence::admit` (slice b); `run_read` re-checks `admit_read` |
    | Every engine frame, whatever reaches it (HTTP, group commit, background, a future transport) | the commit meter (this slice) |
    | Replica apply | `replica_extend` refuses a metered database (this slice) |
    | Automatic maintenance (`Ops::scheduled_tick`: derived HNSW rebuilds, no frames) | never starts before the first baseline (this slice) |
    | Cloud drill and restore (whole-set downloads) | refused, 409 (this slice, decision 12b) |
    | TTL and expiry | no background purge exists: expiry is filtered at read time and `ttl_feed` only reports |
    | Imports, graph writes, KV, collections | HTTP routes plus the meter (their frames) |
    | gRPC | writer authority refuses `--grpc-bind` (`vlite-server.rs:479`); the meter is the backstop |
    | MCP | a separate binary that calls the REST API |
    | Webhooks (change-feed readers), managed compaction and its scheduler, local scheduled backups and drills, admin restores, tenant deployments | all need `VLITE_ADMIN_DIR`, which a disposable writer cannot have today (`--archive-policy-file` with `VLITE_ADMIN_DIR` is refused at `vlite-server.rs:687`, and `bind` needs a policy for an enrolled attempt); CR-S3-3 asks S2 to pin it |
    | Compaction successor (`Service::successor`) | clones the fence onto a new database without the meter; unreachable without an admin directory, and refused since CR-S3-4 (section below) |
- **Decision.**
  - **Engine hook** (`lib.rs`, crate-private, `#[cfg(feature = "server")]`). `CommitMeter { admit(sequence, bytes), indeterminate() }` is a trait. The database holds `commit_meter: Option<Box<dyn CommitMeter>>`, `None` unless `install_commit_meter` is called, which refuses a second meter. A legacy database never has one, so every branch below is skipped and its frames and I/O are unchanged.
    - `commit_frame_with_sync` consults the meter once per frame, after the exact output is built (time anchor and encryption included) and before `append_and_sync`. Frames inside a group reserve one by one, at their own commit.
    - A refusal returns `Error::Io(io::Error::other(CommitRefusal))`, so the public `Error` type gains no variant (`commit_refusal(&Error)` recovers it). It appends nothing, keeps the handle healthy and is never indeterminate. The next admitted frame takes the same sequence.
    - An append failure after admission, or a group's shared sync failure, calls `indeterminate()` once and poisons the handle as before. It is never a refund.
    - A panic inside a group and a failed periodic flush also poison the handle, so nothing can commit or snapshot afterwards and no meter call is needed; they are not reported.
    - `replica_extend` refuses a metered database (`InvalidQuery`): a writer's log grows only through its meter.
  - **Reservation** (`Admission::reserve`, under the fence's gate mutex), in order:
    1. `unarchived()`: `ArchiveNotReady` before the first baseline, `ArchivePositionUnknown` with no known position.
    2. The frame must be exactly `C + 1`. A replayed or skipped sequence, meaning a frame committed outside the meter, marks the position unknown (`ledger_diverged`).
    3. `B_C + bytes` must not overflow `u64`, else the position becomes unknown (`ledger_overflow`).
    4. `C - H >= max_unarchived_commits` or `(B_C - B_H) + bytes > max_unarchived_bytes` refuses `UnarchivedBudgetExceeded`. Reaching a cap exactly is admitted, and any projected excess is refused.
    5. Otherwise `C` and `B_C` advance. A reservation is never refunded.
  - **Fence side** (`writer_fence.rs`).
    - `install_meter(&mut Database)`, for disposable fences only, begins the ledger at the opened database's sequence C0 and installs `Meter`. This replaces CR-S3-1's separate `begin_ledger` call.
    - `Meter::admit` takes the gate mutex, always after the database owner lock, never the reverse. It never holds it across an append, a sync or an authority read; it may log to stderr under it, as the existing fence events do. Any state other than `Serving` refuses `WriterClosed`; otherwise it reserves. When the reservation makes the position unknown, it logs `writer_archive_position_unknown`.
    - `Meter::indeterminate` is `mark_archive_unknown("append_indeterminate")`.
  - **Codes.** `CommitRefusal::WriterClosed` is new and crate-private. It answers the existing 503 `writer_authority_unavailable`, as a write refused before the engine does. The three S3 refusals keep their 503 codes. `admission::engine_error(Error)` maps a meter refusal to that code and anything else as before. `server.rs` does not do this yet (CR-S3-4; since done, and `engine_error` removed).
  - **Decision 12c.** On a disposable fence, `GET` with the route template exactly `ARCHIVE_STATUS_ROUTE` (`/v1/admin/cloud-backup`, the status view) goes to `admit_archive_status`. That skips the data latch and the budget only: `Fenced`, `Draining` and `Stopped` answer 503 `writer_authority_unavailable`, as for any read. `HEAD`, `.../sets`, restores and every other read keep the latch, and plain fences are unchanged.
  - **Decision 12b.** `Handle::refuse_disposable` answers 409 `cloud_backup_drill_disabled` as the first statement of `Runtime::drill`. It answers 409 `cloud_backup_restore_disabled` as the first statement of `Runtime::restore`, and in the restore route before the admin-directory check, which a disposable writer never passes. `Handle::new` moved above that check; it has no side effect. Lift both only once the download scratch is off the image volume or covered by an S6 reservation.
  - **Maintenance.** `Ops::scheduled_tick` returns first when `Handle::data_latched()`: a disposable fence whose `admit_read` refuses, either before the baseline or once fenced, draining or stopped. No permit, owner lock or tick is taken. For a plain writer it reads only the fence's immutable profile (no lock) and ticks as before.
- **Scaffold for the red stage.** It kept the old behaviour everywhere:
  - in `lib.rs`, the trait, the field, `install_commit_meter`, `commit_refusal` and `CommitRefusal::WriterClosed`, with the meter never consulted;
  - in the fence, `install_meter` beginning the ledger, and `Meter` admitting every frame and ignoring indeterminate appends;
  - `Admission::reserve` returning `Ok(())` without advancing the ledger;
  - no 12c branch, no drill or restore refusal, and no maintenance gate.
- **Tests** (all new).
  - Engine, `lib.rs` `tests` (a recording `TestMeter`):
    - `commit_meter_reserves_each_frames_exact_output_before_append`: plain, timestamped (fixed clock) and encrypted files. For put, a 300-byte payload, batch, delete, `create_collection`, `create_graph` and two grouped puts, the meter sees exactly the appended length at consecutive sequences. A dimension failure reserves nothing.
    - `commit_meter_refusal_appends_nothing_and_keeps_the_handle_healthy`: a refused put leaves the sequence, `end` and file length unchanged and is not indeterminate. A refusal inside a group is that job's own error, the other job commits, and the next frame takes the same sequence. After reopening, exactly the admitted records exist.
    - `commit_meter_reports_an_indeterminate_append_or_group_sync_once`: a failed append and a failed shared group sync each report exactly one indeterminate outcome after reserving, and the handle is poisoned as before.
    - `metered_database_refuses_replica_apply`: a metered follower refuses a segment and is unchanged; an unmetered copy applies the same segment.
  - Meter against a real database, `server::writer_fence::meter_tests` (new file `archive_meter_tests.rs`):
    - `disposable_commit_and_byte_caps_are_independent`: a 3-commit cap admits three puts. The frame that exhausts it keeps its success; the fourth is refused with nothing appended. The next confirmed cut is at C and carries exactly the three frames' bytes, and then admits again. Byte caps of `s1+s2`, `s1+s2-1`, `s1`, `s1-1` and 0 admit 2, 1, 1, 0 and 0 frames, and an explicit zero commit cap admits none.
    - `disposable_meter_refuses_every_engine_writer_until_admitted`: put, expiring put, batch, delete, collection, graph and import frames are all refused, with nothing appended:
      - before the baseline (`ArchiveNotReady`);
      - with the position unknown (`ArchivePositionUnknown`);
      - during an authority outage, and once fenced, draining and stopped (`WriterClosed`, answered as `writer_authority_unavailable`).
    - `disposable_indeterminate_commit_never_refunds_unknown_exposure`: on a fully durable file, a failed append and a failed group sync each make the position unknown. Writes then answer `writer_archive_position_unknown`, while reads and `ready()` are unchanged. Only a cut at the reserved head, `C0+2` or `C0+3`, is consistent; one below it is refused.
    - `disposable_group_and_queued_writes_cannot_oversubscribe`: with the owner lock held, ten writes queue through `Service::run_mutation`, grouped and not. On release exactly three commit, seven answer `writer_unarchived_budget_exceeded`, and the sequence is `C0+3`.
  - Fence unit tests, `server::writer_fence::tests`:
    - `disposable_archive_status_view_needs_no_baseline` (12c): the view is admitted before the baseline, with the budget exhausted and with the position unknown. `HEAD`, `/v1/admin/cloud-backups`, `.../sets`, data reads, `PUT` on the view, restores and `/v1/admin/restores` keep the latch. An outage admits the view; a fence, its drain and the stop refuse it. A plain fence reads it as any route.
    - `disposable_meter_refuses_a_frame_the_ledger_did_not_expect`: a replayed (C), skipped (C+2) and `u64::MAX` sequence, and a byte total past `u64`, each make the position unknown and are refused, as is the next correct frame, until a cut after the mark is confirmed.
  - Router tests, `server::writer_fence_wiring_tests`, with the meter installed:
    - `disposable_router_last_admitted_write_keeps_its_success`: on a 1-commit budget, grouped and not, the `PUT` that exhausts it answers 2xx. The next answers 503 `writer_unarchived_budget_exceeded` twice with nothing committed, reads serve, and the next confirmed cut admits again.
    - `disposable_router_refuses_every_data_class_before_its_baseline`: 20 write routes and 12 read routes, grouped and not. Writes cover vectors, batches, collections, KV, imports, graphs, admin backups and their schedule, admin restores and select, compaction jobs, maintenance configure and ticks (both) and webhooks. Reads add search, database, the listings and the archive sets. All answer 503 `writer_archive_not_ready` before the baseline. With the budget exhausted after it, every write answers `writer_unarchived_budget_exceeded` and every read passes the fence. The sequence never moves.
    - `disposable_router_admits_the_archive_status_view` (12c): this router has no cloud runtime, so an admitted view gets its handler's 409 `admin_directory_disabled`. The view is admitted twice before the baseline on a zero budget, while `.../sets`, data reads, `/ready`, a cloud restore, `/v1/admin/restores` and a data `PUT` answer `writer_archive_not_ready`. After the receipt, the view and the set listing are admitted and the writes answer `writer_unarchived_budget_exceeded`. After a real `prepare_transfer` to E+1, the view answers 503 `writer_authority_unavailable` before its handler.
  - `server::ops::s3_tests::disposable_auto_maintenance_never_starts_before_the_baseline`: before the baseline, two scheduled ticks take nothing (ticks and busy-skips stay 0); after it, one ticks. A plain writer with a disabled fence, and one whose plain fence is fenced, tick as before.
  - `server::backup_policy::s3_tests::disposable_writer_never_drills_or_restores` (12b): at the runtime, a disposable drill and restore answer their 409 codes and the admin directory stays empty. At the route, a cloud runtime without an admin directory answers the same 409 codes. A plain writer on the same runtime goes on to look the set up.
- **Red** (scaffold, before the merge): `test result: FAILED. 1 passed; 13 failed; 0 ignored; 0 measured; 3036 filtered out`.
  - `commit_meter_reserves_each_frames_exact_output_before_append`, `lib.rs:5361`: ``assertion `left == right` failed: plain``, `left: []`, `right: [(1, 63), (2, 360), (3, 92), (4, 52), (5, 91), (6, 72), (7, 60), (8, 60)]`. The meter was never consulted.
  - `commit_meter_refusal_appends_nothing_and_keeps_the_handle_healthy`, `lib.rs:5385`: ``called `Result::unwrap_err()` on an `Ok` value: ()``. The refused put committed.
  - `commit_meter_reports_an_indeterminate_append_or_group_sync_once`, `lib.rs:5434`: `left: []`, `right: [(1, 56)]`.
  - `metered_database_refuses_replica_apply`, `lib.rs:5478`: ``called `Result::unwrap_err()` on an `Ok` value: ()``. The metered follower applied the segment.
  - `disposable_commit_and_byte_caps_are_independent`, `archive_meter_tests.rs:124`: `the meter admitted the frame` (a fourth put over a 3-commit cap).
  - `disposable_meter_refuses_every_engine_writer_until_admitted`, `archive_meter_tests.rs:236`: `the meter admitted the frame` (a put before the baseline).
  - `disposable_indeterminate_commit_never_refunds_unknown_exposure`, `archive_meter_tests.rs:318`: ``called `Result::unwrap_err()` on an `Ok` value: ()``. Writes were admitted after an indeterminate append.
  - `disposable_group_and_queued_writes_cannot_oversubscribe`, `archive_meter_tests.rs:416`: ``assertion `left == right` failed: false``, `left: (10, 0)`, `right: (3, 7)`. The ungrouped leg committed all ten.
    - The grouped leg never ran, because the ungrouped leg failed first. As first written, it also had a test fault: `max_requests: 4` caps group commit's `slots` semaphore, so six of the ten writes answered `busy` at once and the queue wait timed out. It now uses the default configuration.
    - The grouped leg's own red ran on the implementation, with the meter consult removed and the loop restricted to the grouped case; both files were restored and their hashes re-checked. It failed at `archive_meter_tests.rs:413` with `left: (10, 0)`, `right: (3, 7)`.
  - `disposable_archive_status_view_needs_no_baseline`, `writer_fence.rs:1500`: ``called `Result::unwrap()` on an `Err` value: ApiError { status: 503, code: "writer_archive_not_ready", .. }``.
  - `disposable_router_last_admitted_write_keeps_its_success`, `writer_fence_wiring_tests.rs:633`: `left: 204`, `right: 503`. The second `PUT` committed, because a ledger that never advances shows no backlog.
  - `disposable_router_admits_the_archive_status_view`, `writer_fence_wiring_tests.rs:777`: `left: (503, Some("writer_archive_not_ready"))`, `right: (409, Some("admin_directory_disabled"))`.
  - `disposable_auto_maintenance_never_starts_before_the_baseline`, `ops.rs:1422`: `left: (1, 0)`, `right: (0, 0)`. A tick ran before the baseline.
  - `disposable_writer_never_drills_or_restores`, `backup_policy_s3_tests.rs:262`: `left: (404, "cloud_set_not_found")`, `right: (409, "cloud_backup_drill_disabled")`. The drill went on to look the set up.
  - Already green, so a regression guard rather than failing-first evidence: `disposable_router_refuses_every_data_class_before_its_baseline`, because slice (b)'s middleware already refuses every route class. So are the plain-writer halves of the ops, drill and restore, and 12c tests.
  - Added after green, so their failing-first evidence is the mutants they kill, not a scaffold run: `disposable_meter_refuses_a_frame_the_ledger_did_not_expect` (Mc10, Mc11), and the fenced plain writer in the ops test (Mc29).
- **Green** (merged tree). The 14 tests above (`-- commit_meter_ metered_database_refuses_replica_apply server::writer_fence::meter_tests:: disposable_router_last_admitted_write_keeps_its_success disposable_router_refuses_every_data_class_before_its_baseline disposable_router_admits_the_archive_status_view disposable_archive_status_view_needs_no_baseline server::ops::s3_tests:: disposable_writer_never_drills_or_restores`) pass 14 of 14, and the ledger test passes too.
- **Mutations.** Selector `tests::commit_meter_ tests::metered_database_refuses_replica_apply server::writer_fence server::ops::s3_tests server::backup_policy::s3_tests`: 64 tests, 3 ignored, including the fence, router and runtime tests of slices (a)-(b2). The batch script is `c-mutations.ps1`, driving `mutate.ps1`; every file was restored and its SHA-256 re-checked. Test names are shortened to their distinctive part.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mc1 | `commit_frame_with_sync`: the meter consult -> `if self.commit_meter.is_some() {}` | 56 passed, 8 failed | `reserves_each_frames_exact_output`, `refusal_appends_nothing`, `reports_an_indeterminate`, `caps_are_independent`, `refuses_every_engine_writer`, `indeterminate_commit_never_refunds`, `cannot_oversubscribe`, `last_admitted_write_keeps_its_success` |
  | Mc2 | `.admit(sequence, output.len() as u64)` -> `.admit(sequence, frame.len() as u64)` (no time anchor, no seal) | 63 passed, 1 failed | `reserves_each_frames_exact_output` |
  | Mc3 | after a failed append: `meter.indeterminate();` -> `let _ = meter;` | 62 passed, 2 failed | `reports_an_indeterminate`, `indeterminate_commit_never_refunds` |
  | Mc4 | after a failed group sync: the same | 62 passed, 2 failed | `reports_an_indeterminate`, `indeterminate_commit_never_refunds` |
  | Mc5 | `replica_extend`: the metered refusal -> `if self.commit_meter.is_some() {}` | 63 passed, 1 failed | `refuses_replica_apply` |
  | Mc6 | `commit_refusal`: `Error::Io(error) => error.get_ref()?.downcast_ref().copied(),` -> `Error::Io(_) => None,` | 60 passed, 4 failed | `refusal_appends_nothing`, `caps_are_independent`, `refuses_every_engine_writer`, `cannot_oversubscribe` |
  | Mc7 | `reserve`: `commits >= self.budget.commits` -> `commits > self.budget.commits` | 62 passed, 2 failed | `caps_are_independent`, `cannot_oversubscribe` |
  | Mc8 | `reserve`: `unarchived.saturating_add(bytes) > self.budget.bytes` -> `>=` | 62 passed, 2 failed | `caps_are_independent`, `ledger_did_not_expect` |
  | Mc9 | `reserve`: `unarchived.saturating_add(bytes) > self.budget.bytes` -> `unarchived > self.budget.bytes` (no projection) | 63 passed, 1 failed | `caps_are_independent` |
  | Mc10 | `reserve`: the `ledger_diverged` check removed | 63 passed, 1 failed | `ledger_did_not_expect` |
  | Mc11 | `reserve`: the `checked_add` and `ledger_overflow` -> `let total = ledger.bytes.wrapping_add(bytes);` | 63 passed, 1 failed | `ledger_did_not_expect` |
  | Mc12 | `reserve`: the ledger update -> `let _ = total;` | 59 passed, 5 failed | `caps_are_independent`, `indeterminate_commit_never_refunds`, `cannot_oversubscribe`, `ledger_did_not_expect`, `last_admitted_write_keeps_its_success` |
  | Mc13 | `reserve`: `bytes: total,` -> `bytes: ledger.bytes,` | 62 passed, 2 failed | `caps_are_independent`, `ledger_did_not_expect` |
  | Mc14 | `From<CommitRefusal>`: `WriterClosed => return AuthorityError::Unavailable.into(),` -> `WriterClosed => ("writer_closed", "closed"),` | 63 passed, 1 failed | `refuses_every_engine_writer` |
  | Mc15 | `engine_error`: `Some(refusal) => refusal.into(),` -> `Some(_) => error.into(),` | 63 passed, 1 failed | `cannot_oversubscribe` |
  | Mc16 | `Meter::admit`: the `state != State::Serving` refusal removed | 63 passed, 1 failed | `refuses_every_engine_writer` |
  | Mc17 | `Meter::admit`: `gate.state != State::Serving` -> `matches!(gate.state, State::Fenced \| State::Draining \| State::Stopped)` (an outage admits) | 63 passed, 1 failed | `refuses_every_engine_writer` |
  | Mc18 | `Meter::indeterminate`: `self.0.mark_archive_unknown("append_indeterminate");` -> `let _ = &self.0;` | 63 passed, 1 failed | `indeterminate_commit_never_refunds` |
  | Mc19 | `install_meter`: `self.begin_ledger(database.sequence)?;` -> `self.begin_ledger(0)?;` | 61 passed, 3 failed | `caps_are_independent`, `refuses_every_engine_writer`, `cannot_oversubscribe` |
  | Mc20 | `admit`: `&& route == ARCHIVE_STATUS_ROUTE` -> `&& route.starts_with(ARCHIVE_STATUS_ROUTE)` | 60 passed, 4 failed | `status_view_needs_no_baseline`, `trigger_needs_ownership_only` (`GET .../run`), `admits_the_archive_status_view` and `refuses_every_data_class` (`GET .../sets` reached its handler) |
  | Mc21 | `admit_archive_status`: the `Fenced \| Draining \| Stopped` refusal removed | 62 passed, 2 failed | `status_view_needs_no_baseline`, `admits_the_archive_status_view` |
  | Mc22 | `admit`: `self.is_disposable()` removed from the 12c branch, so plain fences take it too | 64 passed (survived) | none: equivalent, see below |
  | Mc23 | `admit`: `&& method == axum::http::Method::GET` removed from the 12c branch | 63 passed, 1 failed | `status_view_needs_no_baseline` (`HEAD`) |
  | Mc24 | `admit`: `self.admit_archive_status()` -> `self.admit_read()` | 62 passed, 2 failed | `status_view_needs_no_baseline`, `admits_the_archive_status_view` |
  | Mc25 | `Runtime::drill`: the `cloud_backup_drill_disabled` refusal removed | 63 passed, 1 failed | `never_drills_or_restores` (`404 cloud_set_not_found`) |
  | Mc26 | `Runtime::restore`: the `cloud_backup_restore_disabled` refusal removed | 63 passed, 1 failed | `never_drills_or_restores` (`404 cloud_set_not_found`) |
  | Mc27 | restore route: the refusal before the admin-directory check removed | 63 passed, 1 failed | `never_drills_or_restores` (`503 unavailable` from the directory check) |
  | Mc28 | `refuse_disposable`: `if self.writer_fence.is_disposable() {` -> `if true {` | 63 passed, 1 failed | `never_drills_or_restores` (the plain writer was refused) |
  | Mc29 | `data_latched`: `self.writer_fence.is_disposable() && ` removed | 63 passed, 1 failed | `maintenance_never_starts` (the fenced plain writer did not tick) |
  | Mc30 | `data_latched` -> `false` | 63 passed, 1 failed | `maintenance_never_starts` |
  | Mc31 | `scheduled_tick`: the `data_latched()` early return removed | 63 passed, 1 failed | `maintenance_never_starts` |

  Mc22 is equivalent, as Mb2-6 was. For a plain fence, `admit_read` refuses exactly `Fenced`, `Draining` and `Stopped`, because it has no admission, and so does `admit_archive_status`; a disabled fence admits in both. The `is_disposable()` guard (an immutable field, no lock) keeps plain fences on the unchanged path by construction, so decision 12c's "legacy unchanged" does not rest on behaviour alone.
- **Validation** (merged tree: HA `6005c9df` + (b2) + (c)).
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes.
  - Full server lib on stable 1.99.1: 3062 passed, 0 failed, 10 ignored. That is 3026 after (b2), plus 21 from the HA merge and the 15 tests of this slice.
  - `tests/api_reference.py`: OK, 952 public API items, unchanged; the hook, the trait and the refusal type are crate-private.
  - `tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths (unchanged).
  - Design section 5 legacy regressions, `-- server::writer_authority server::writer_fence server::backup_policy server::cloud_backup`: 219 passed, 0 failed, 5 ignored. That is 209 after (b2) plus the 10 new tests in those modules, and slice (b)'s seven named guards pass.
- **Interface for S2** (CR-S3-1 step 3; `WriterFence::disposable` and `begin_ledger` are unchanged).
  - `WriterFence::install_meter(&self, database: &mut Database) -> Result<(), String>` is the startup call. Make it once per attempt, after the restored database is open and before the handle serves; it begins the ledger at C0 and installs the meter.
  - Do not also call `begin_ledger`: the ledger begins once, so either order refuses the second call.
  - It refuses a plain fence with `internal_error: not a DD-009 disposable writer`.
- **What this does not do.**
  - Nothing calls `install_meter` in production yet (CR-S3-1).
  - The archive runtime does not cut or confirm yet. Slice (d) carries `CutToken` and `SnapshotReceipt` through publish, under the same owner lock as the capture. Until then, only an explicit `confirm_snapshot` releases budget.
  - A meter refusal that reaches a handler through `?` still answers 500 `internal`, with nothing appended, until `server.rs` maps it (CR-S3-4, since done). The race the meter exists for is the main case.
  - Fault barriers (`BeforeNewWriteAdmission` in `Meter::admit` before `reserve`, among others) come in the barrier slice.

## CR-S3-4: engine refusals answer their own code, and a disposable writer has no successor (coordinator, 2026-12-02)

- **Base.** `86b8b799` (slice c). The coordinator asked for both parts before slice (d) and allowed these two `server.rs` sites only.
- **Finding.**
  - A meter refusal travels as `Error::Io`, and `impl From<Error> for ApiError` had no arm for it. So a write that passed request admission and was then refused at its frame answered 500 `internal_error`, with nothing appended. That happens in the queued or grouped race, or when the position becomes unknown while the write queues.
  - The (c) oversubscribe test hid this: its closure mapped errors with `admission::engine_error`, not with the conversion every handler applies through `?`.
  - `Service::successor` copied the fence onto a new database without a meter. Its only production caller is the compaction rebuild (`compaction.rs:626`), which a disposable writer cannot reach: compaction needs the admin directory (CR-S3-3). So refusing it is purely fail-closed.
- **Change.**
  - `server.rs`, `From<Error> for ApiError`: the final arm is now `error => match crate::commit_refusal(&error) { Some(refusal) => refusal.into(), None => internal(error) }`.
    - A meter refusal answers its own 503: `writer_unarchived_budget_exceeded`, `writer_archive_position_unknown`, `writer_archive_not_ready`, or `writer_authority_unavailable` for `WriterClosed`.
    - Every other error maps as before. A legacy database has no meter, so it never produces a refusal.
  - `server.rs`, `Service::successor`: the first statement refuses a disposable fence with the `io::Error` "a DD-009 disposable writer cannot start a successor generation". It builds nothing and does not reinstall the meter. A plain or disabled fence is unchanged.
  - `admission::engine_error` is removed, because the server conversion now does the same. The (c) oversubscribe test maps with `ApiError::from`, as the handlers' `?` does.
- **Tests.**
  - `server::writer_fence_wiring_tests::disposable_router_answers_a_queued_meter_refusal_with_its_code` (new). Through the real router, grouped and not, three `PUT`s pass request admission and queue behind the held owner lock.
    - Budget leg, on a 1-commit budget: exactly one commits, and two answer 503 `writer_unarchived_budget_exceeded`. The sequence is `C0+1`.
    - Unknown leg: the position is marked unknown while they queue. None commits, all three answer 503 `writer_archive_position_unknown`, and the sequence is `C0`.
  - `server::writer_fence_wiring_tests::disposable_writer_refuses_a_successor_generation` (new). `successor` on a disposable service refuses with a message naming the disposable writer. Afterwards, on the original handle:
    - the fence still admits, so the position is still known;
    - a `PUT` commits;
    - a direct engine write past the cap is refused by the same meter (`UnarchivedBudgetExceeded`);
    - the sequence is `C0+1`.
  - `server::writer_fence::meter_tests::disposable_group_and_queued_writes_cannot_oversubscribe` (changed): it maps with `ApiError::from` instead of `engine_error`.
  - `successor_shares_the_latched_fence` (plain fence) is unchanged, as a regression guard.
- **Red** (`86b8b799` plus the tests, `server.rs` unchanged): `test result: FAILED. 1 passed; 3 failed; 0 ignored; 0 measured; 3070 filtered out`.
  - `disposable_router_answers_a_queued_meter_refusal_with_its_code`, `writer_fence_wiring_tests.rs:877`: `left: 500`, `right: 503`, body `{"error": {"code": "internal_error", ..}}`. The ungrouped budget leg ran first.
    - The unknown leg's own red ran through `mutate.ps1` with the budget leg removed; the file was restored and its hash re-checked. It failed at `writer_fence_wiring_tests.rs:876` with `left: 500`, logging `{"event":"internal_error"}` three times, once per queued write.
  - `disposable_group_and_queued_writes_cannot_oversubscribe`, `archive_meter_tests.rs:402`: `left: "internal_error"`, `right: "writer_unarchived_budget_exceeded"` (`ApiError { status: 500, code: "internal_error", .. }`).
  - `disposable_writer_refuses_a_successor_generation`, `writer_fence_wiring_tests.rs:907`: `a disposable writer started a successor generation`.
  - `successor_shares_the_latched_fence` passed, as a regression guard.
- **Green.** The four tests pass 4 of 4.
- **Mutations.** Selector: the three tests above plus `server::writer_fence_wiring_tests`, 23 tests. The batch script is `cr4-mutations.ps1`, driving `mutate.ps1`; every file was restored and its SHA-256 re-checked.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mcr1 | the new arm -> `error => internal(error),` (the fix reverted) | 21 passed, 2 failed | `cannot_oversubscribe`, `answers_a_queued_meter_refusal_with_its_code` |
  | Mcr2 | `Some(refusal) => refusal.into(),` -> `Some(_) => crate::CommitRefusal::UnarchivedBudgetExceeded.into(),` (one fixed code) | 22 passed, 1 failed | `answers_a_queued_meter_refusal_with_its_code` (its unknown leg) |
  | Mcr3 | `successor`: `if self.writer_fence.is_disposable() {` -> `if false {` | 22 passed, 1 failed | `refuses_a_successor_generation` |
  | Mcr4 | `successor`: `if self.writer_fence.is_disposable() {` -> `if self.writer_fence.authority().is_some() {` (every authority fence) | 22 passed, 1 failed | `successor_shares_the_latched_fence` |

- **Validation.**
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes.
  - `cargo test --locked --features server --lib --no-fail-fast`: 3064 passed, 0 failed, 10 ignored (3062 plus the two new tests).
  - `python tests/api_reference.py`: OK, 952 items, unchanged; no public API was added.
  - `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 222 passed, 0 failed, 5 ignored.
  - `cargo test --locked --features "server compaction-test-hooks" --test server_compaction`: 9 passed. The compaction restart that calls `successor` is unchanged for a plain service.

## (d) The runtime carries cuts and receipts, and places the first-head and set-protocol barriers (design 3.2 and 3.3; coordinator decision 22)

- **Base.** `82622b1b` (CR-S3-4). Coordinator decision 22 (the S7 harness contracts) arrived during this slice and is folded in: the A01 oracle (22a), the frozen barrier sites (22d) and the post-bind first-head worker (22e). Decision 24(h) then lent this slice `cloud_backup.rs` and `cloud_backup/archive.rs` for (d) and (g), so the two set-protocol sites are placed here and no CR is needed for them.
- **Finding.**
  - Through (c), nothing in the archive runtime cut the ledger or confirmed a receipt, so only an explicit `confirm_snapshot` opened the latch or released budget. A disposable writer started by S2 would stay closed for good.
  - `Runtime::publish` discarded `publish_ha`'s `Observed`: the exact observation of its head CAS, which is the snapshot receipt.
  - `append_checkpoint_ha` returns its `HaCheckpoint` only after `advance_head` succeeded or was read back exactly, but discards that observation.
  - `initial_base` skipped on the runtime directory's `published > 0`.
  - `archive_cycle` answered `pitr_baseline_missing` while an authority had no head and no base, and otherwise appended checkpoints whatever the archived position.
  - No barrier was placed anywhere yet.
- **Decision: cuts and receipts.**
  - **Snapshot** (`Runtime::publish`).
    - Under the same owner write lock as `ops::snapshot`, a disposable writer cuts the ledger at `db.sequence` (`cut_snapshot`). The staged copy holds exactly the frames up to the cut, and its `inspection.commits` is that sequence, which `publish_ha` puts in the head.
    - After the existing check that the selected head is this run's set, `confirm_snapshot` takes `SnapshotReceipt { observed, set_id, database_sha256 }`. `observed` is `publish_ha`'s returned observation, and `database_sha256` the database object's hash, which is the head's `chain_sha256`.
    - A refused confirmation fails the run. The latch and position stay as they were, or become unknown on a mismatch.
  - **Checkpoint** (`Runtime::archive_once`).
    - Under the read lock that exports the segment, `cut_checkpoint(db.sequence, &segment)` accepts the segment only if:
      - it continues the archived position H exactly;
      - it is not truncated (`last_sequence == head_sequence`);
      - the database is still at the ledger's C;
      - `B_H + frames == B_C` holds exactly. Since frames have positive length, only the whole tail after H can carry exactly the reserved bytes.
    - Otherwise the position becomes unknown, with reason `archive_diverged`, `segment_truncated` or `ledger_diverged`, and the next archive cycle takes a snapshot. The cut is at (C, B_C) and records the base H it continues.
    - After `append_checkpoint_ha` returns, `confirm_checkpoint` takes `CheckpointReceipt { set_id, checkpoint }`.
      - It revalidates ownership (`verify_then`). In the same critical section it checks that the authority record that check read is still this attempt's: epoch, writer, installation, scope and lineage.
      - The record's head must be exactly this checkpoint: E, an index, the set, the cut's sequence and the checkpoint's chain hash.
      - The receipt must continue H (`base_sequence`) and end at the cut.
    - A snapshot cut, a foreign or stale cut, or a position moved since the cut confirms nothing. Any other mismatch also makes the position unknown.
  - **Startup and the scheduler.**
    - A disposable writer's `initial_base` never skips: only this attempt's own confirmed baseline opens its latch. The legacy skip on `published > 0` is unchanged.
    - `archive_cycle` takes a snapshot instead of a checkpoint while `WriterFence::needs_snapshot()`, that is, while a disposable writer has no known archived position (before its first baseline, or after an unknown mark). A failed first baseline is retried every archive interval with a fresh capture, and an unknown position recovers through a new confirmed snapshot. Legacy writers are unchanged.
  - **Fence.** `verify_then` hands its closure the authority observation it read. Existing callers ignore it, so their behaviour is unchanged.
  - **`CutToken.continues`** is `None` for a snapshot cut and `Some(H)` for a checkpoint cut, so neither kind confirms as the other.
  - **Test fixture.** `setup_disposable` now starts the writer as S2 will: serve mode writer, and `install_meter` before it serves. `setup_disposable_as` and `configured_as` take the attempt nonce, so tests that arm a barrier or read the process-wide log own their site. The (b2) and (c) tests that use the fixture stay green.
- **Decision: barriers** (D-S8-1; decision 22(d); `dd009-s2-interface.md` section 9 steps 11-13).
  - **Site.** `AttemptIdentity::barrier_site` is the S2 interface's barrier event identity (section 7): tenant = `scope_id`, attempt = the nonce's 32 hex characters, epoch = E, and no request id.
    - `WriterFence::barrier_site` returns it for a disposable writer.
    - `WriterFence::first_head_site` returns it only while the attempt's baseline is unconfirmed.
    - Both return `None` for every other writer.
  - **`after-claim-before-first-head`.** The first statement of `Runtime::initial_base`, the startup first-head path, while the baseline is unconfirmed. This is before `run_now` takes the run slot.
    - So while the startup worker is parked there, an exact `POST /v1/admin/cloud-backup/run` can still publish the first head and answer 201 (A01).
    - A run that holds the slot answers 409 `cloud_backup_busy`, as before.
    - Decision 22(h): this is the second of the barrier's two occurrences. S2d places the first before the data listener binds, after its `claim.json` publication; B04, R01 and R02 arm it before go. This one is on the post-bind first-head worker, which A01 arms after bind, so the two never compete for one run's arming. Occurrences count since arming.
  - **`after-first-head-before-ready`.** `Runtime::publish`, after `publish_ha` and the selected-head check, immediately before `confirm_snapshot` applies the first receipt to the latch, while the baseline is unconfirmed.
  - **`after-upload-before-response`.** The payload is uploaded, nothing is published, and no further authorization has run.
    - In `Sets::publish_ha`, after the upload loop and before the manifest's authorization.
    - In `Sets::append_checkpoint_ha`, after the segment, bundle and index uploads and before `open_archive_ha_at` and the final authorization.
  - **`before-head-cas`.** In both functions, after the final `authorize()?`, immediately before `advance_head` with the observation captured before the uploads, which is never re-read.
  - **How the set protocol learns the site.** A thread-local context, in the new `src/server/archive_barrier.rs` (`writer_fence::barrier_site`).
    - The runtime enters the disposable writer's site around exactly one `publish_ha` or `append_checkpoint_ha` call. A guard restores the enclosing site, so a blocking-pool thread carries none into its next job.
    - No signature changed. Cloud recovery, reader apply and every legacy writer enter no site and reach nothing.
  - **Gating.** Every call site, the site construction, the accessors and the module are gated `#[cfg(any(test, feature = "ha-fault-barriers"))]`. Ordinary builds compile none of it, and `barrier.rs` is not edited.
- **Decision 22(a), A01.** The A01 behaviour was already built in (b2), (c) and the cuts above, and is now pinned through the whole router with the runtime installed; see the A01 test below.
  - The exact trigger is admitted on ownership and answers 201 once its first head is confirmed.
  - The exact status view answers 200.
  - Data routes, the set listing and `/ready` answer 503 `writer_archive_not_ready` with `x-vlite-epoch`.
  - A wrong method or path matches no exemption: an unmatched path's route is `unmatched`.
  - A 409 `admin_directory_disabled` appears only in router fixtures without a runtime.
- **Decision 22(e), the post-bind first-head worker.**
  - Nothing in S3 blocks it. `initial_base` needs archive authorization only (`check_authority` and `authorize` use `archive_authorized`), never the data latch, and holds the run slot only while it runs.
  - It is safe on S2d's post-bind worker. `disposable_no_data_before_the_runtimes_confirmed_first_head` runs it on its own thread while HTTP requests are served.
  - Today `vlite-server.rs:1303` awaits `initialize_archive_base` before `serve`, so HTTP is not observable until the first publication ends. Moving it to a task after bind is S2d's change.
- **Scaffolds for the red stage.**
  - Cuts and receipts: `CheckpointReceipt`, `CutToken.continues` and the fence wrappers existed. `Admission::cut_checkpoint` cut without any check, `confirm_checkpoint` confirmed nothing and `needs_snapshot` was always false. The runtime had none of the wiring.
  - Barriers: `barrier_site`, `first_head_site` and the `archive_barrier` module existed, and nothing called them.
- **Tests: cuts and receipts** (all new).
  - `server::backup_policy::s3_tests` (`backup_policy_s3_tests.rs`), runtime against the `Memory` stores:
    - `disposable_no_data_before_the_runtimes_confirmed_first_head` (design 4.1 row 2), through the real router.
      - The first publication runs on its own thread and waits in a hook just before its head CAS.
      - Meanwhile a tenant `PUT`, a tenant `GET` and `/ready` answer 503 `writer_archive_not_ready`; there is no head and no commit.
      - After the release the head is the baseline at C0 with no index, and the same service admits all three.
    - `disposable_initial_base_never_skips_and_retries_until_confirmed` (design 3.2 step 2; 4.1 rows 3, 4 and 12).
      - The runtime directory claims `published` 3 and a `last_set`.
      - One definite object upload refusal makes `initial_base` record its error, keeping no head, a closed latch and `ready()` false.
      - The next `initial_base` publishes, sets `published` 4 and `last_set` to the head's set, and opens the latch.
    - `disposable_first_head_opens_only_on_its_exact_confirmation` (design 4.1 rows 7-9):
      - A same-owner CAS conflict (`AuthorityStore::barrier` in a hook just before the head CAS) answers `writer_rebase_required` with no head and a closed latch. The retry publishes a set that did not exist before and opens it.
      - A lost CAS response (`Fault::After`) read back exactly opens it.
      - A transfer during the object upload fences the writer with no head. That leg is a regression guard: the latch never opened before this slice.
    - `disposable_archive_cycle_takes_a_snapshot_until_the_position_is_known`.
      - Before any baseline, the archive cycle publishes the baseline at C0 and opens the latch.
      - After a write and an unknown mark, it publishes a new set (no index, at C0+1) instead of a checkpoint, and the position is known again.
    - `disposable_cut_receipt_releases_only_captured_bytes` (design 4.2 row 307), for a checkpoint and for a later snapshot.
      - On a 2-commit budget, one write follows the baseline.
      - A hook on the first object upload, after the cut and before the head CAS, commits a second write through the meter.
      - The head lands at C0+1, the cut, so exactly one frame stays charged: one more write fits and the next is refused (`UnarchivedBudgetExceeded`).
  - `server::writer_fence::tests::disposable_checkpoint_advances_only_to_its_exact_cut`, at the fence against a real authority record (baseline at 4, then frames of 100 and 50 bytes):
    - Each cut rule refuses and makes the position unknown with its own reason: a segment from 5 (`archive_diverged`), 149 and 151 frame bytes (`ledger_diverged`), a segment truncated at 5 (`segment_truncated`), and a database at 7 (`ledger_diverged`).
    - Receipt and head mismatches are refused and make the position unknown:
      - receipt: set, chain, sequence 5, base 5;
      - head: set, chain, sequence 7, a snapshot head with no index;
      - an authority record with another installation, scope or lineage.
    - These confirm nothing:
      - a snapshot cut, which confirms no checkpoint;
      - a cut older than an unknown mark, still refused after a new baseline;
      - a cut whose base the position has left, after which the new position stays known;
      - a checkpoint cut that another attempt (same claim, nonce 8) minted for the same tail. This case was added after the mutation batch, to kill Md15. The position stays known, and the real cut then confirms.
    - The exact receipt moves the position to (6, 150), the cut. A frame reserved after the cut stays charged: two more fit the 3-commit cap and the third is refused.
- **Tests: barriers and A01** (all new; `server::backup_policy::s3_tests` unless named).
  - `disposable_first_head_barriers_pause_exactly_on_the_first_head_path` (nonce `d7`).
    - The site is tenant `runtime`, attempt `d7`x16, E and no request.
    - Parked at `after-claim-before-first-head`: there is no head, data answers `writer_archive_not_ready`, and the run slot is free (`try_busy` succeeds).
    - Parked at `after-first-head-before-ready`: the head is at the authority (E, no index), but data still answers `writer_archive_not_ready`, `ready()` is false, the run slot is held (`cloud_backup_busy`) and no baseline-confirmed event is logged.
    - Released, the latch opens with exactly one `writer_archive_baseline_confirmed` event for the attempt.
    - Afterwards `first_head_site()` is `None`, and a second `initial_base` with both barriers armed reaches neither and publishes a new set.
  - `disposable_first_head_receipt_after_a_transfer_never_opens_the_latch` (decision 22(d) and decision 9 condition 3; nonce `d8`).
    - Parked at `after-first-head-before-ready` with the head landed, the authority is moved to E+1 (`prepare_transfer`).
    - Released: the confirmation fails its authority check, and the writer is `Fenced`.
    - `ready()` is false, and writes and reads answer `writer_authority_unavailable`, which is also the status's last error.
    - The log holds no `writer_archive_baseline_confirmed` event for the attempt.
  - `disposable_set_protocol_barriers_pause_before_the_head_moves` (nonce `d9`).
    - First head, at `after-upload-before-response`: two objects are uploaded, there is no manifest and no head, and data is refused.
    - First head, at `before-head-cas`: the manifest exists and there is no head.
      - A same-owner authority rewrite during the pause (`AuthorityStore::barrier`) makes the CAS fail with `writer_rebase_required`, because the CAS keeps its captured observation.
      - After the pause exactly one ownership check runs, `Handle::ha_error`'s. The final authorization had already run, so none runs between the barrier and the CAS.
      - The next run publishes and opens.
    - Checkpoint: paused after its three uploads (the head is still the baseline), then before its CAS (still the baseline).
      - Exactly one ownership check runs between the two pauses (the final authorization), and one after the CAS (the receipt's revalidation).
      - The head then moves to the checkpoint (index, sequence +1).
  - `disposable_a01_admits_only_the_exact_run_and_status_before_its_receipt` (decision 22(a); nonce `a1`). Through `configured_routes` with the runtime installed as an archive policy installs it (no admin directory):
    - Before any baseline:
      - `GET /v1/admin/cloud-backup` answers 200 with the disposable budget and `published` 0.
      - `PUT`/`GET /v1/vectors`, `POST /v1/search`, `GET /v1/database`, `GET /v1/admin/cloud-backup/sets` and `/ready` answer 503 `writer_archive_not_ready` with `x-vlite-epoch` E.
      - So do `GET` and `PUT` on the run route, `POST /v1/admin/cloud-backup/run/`, `POST /v1/admin/cloud-backup` and `GET /v1/admin/cloud-backup/`.
      - `/health`, `/metrics` and `/v1/admin/serve-status` answer 200 with E.
    - The exact `POST .../run` is admitted. While it is parked at `after-first-head-before-ready` with its head landed:
      - the status view still answers 200;
      - every data probe still answers `writer_archive_not_ready`;
      - nothing commits.
    - Released, it answers 201 with the head's set, and the data probes succeed (one commit).
  - `server::writer_fence::barrier_site::tests::an_entered_site_ends_with_its_guard`. A nested guard restores the enclosing site, and once the outer guard drops the thread reaches no site.
  - Each barrier test arms through `Armed`, which disarms its barrier when dropped, so a failing assertion never leaves a thread parked at a barrier.
- **Red: cuts and receipts** (`82622b1b` plus the scaffold and tests): `test result: FAILED. 4 passed; 6 failed; 0 ignored; 0 measured; 3070 filtered out`.
  - `disposable_checkpoint_advances_only_to_its_exact_cut`, `writer_fence.rs:1758`: `another base`. The scaffold cut a segment that does not continue H.
    - After the red run, its cases were relabelled with their unknown reasons and assert them.
    - The record, stale-base, second-stale and foreign-attempt cases were added later. Their failing-first evidence is the mutants they kill.
  - `disposable_archive_cycle_takes_a_snapshot_until_the_position_is_known`, `backup_policy_s3_tests.rs:527`: ``called `Result::unwrap()` on an `Err` value: ApiError { status: 409, code: "pitr_baseline_missing", .. }``.
  - `disposable_initial_base_never_skips_and_retries_until_confirmed`, `:436`: the status had `"last_error":null` and `"published":3`; the initial base skipped.
  - `disposable_first_head_opens_only_on_its_exact_confirmation`, `:486`: the retry after the conflict published, but `admit_mutation` answered `ApiError { status: 503, code: "writer_archive_not_ready", .. }`.
  - `disposable_cut_receipt_releases_only_captured_bytes`, `:558`: `Io(Custom { kind: Other, error: ArchiveNotReady })` on the first write after the initial base. That is earlier than the property under test, which the mutants pin (Md2, Md7, Md24).
  - `disposable_no_data_before_the_runtimes_confirmed_first_head`, `:410`: `PUT /v1/vectors/10: 503 Service Unavailable Some("writer_archive_not_ready")` after the release. The probes during the pause had passed.
  - Already green, as regression guards: the four earlier S3 runtime tests on the new `setup_disposable`, and the transfer leg above.
- **Red: barriers** (the implementation above plus the barrier scaffold and tests, no `reach` or `enter` call).
  - `test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 3080 filtered out`. Each failed with ``called `Result::unwrap()` on an `Err` value: "ha_fault_barrier_not_arrived: the armed barrier was not reached"``:
    - `disposable_first_head_receipt_after_a_transfer_never_opens_the_latch` at `backup_policy_s3_tests.rs:728:89`;
    - `disposable_first_head_barriers_pause_exactly_on_the_first_head_path` at `:666:62`;
    - `disposable_a01_admits_only_the_exact_run_and_status_before_its_receipt` at `:867:6`.
  - `disposable_set_protocol_barriers_pause_before_the_head_moves`, run on its own: `test result: FAILED. 0 passed; 1 failed`, the same error at `:784:62`.
  - A01's probes before its pause passed in the red run: status 200, data 503 with E, the wrong methods and paths, health and diagnostics. They are guards for (b2), (c) and the cuts above, not failing-first evidence. So are the transfer test's assertions after its pause: the property held before the barrier existed, and the barrier only makes the window reachable.
  - `an_entered_site_ends_with_its_guard` was written with the module. Its evidence is the mutants it kills (Md41, Md42).
- **Green.**
  - Cuts and receipts: `-- server::backup_policy::s3_tests disposable_checkpoint_advances_only_to_its_exact_cut runtime_ha_ initial_base_runs_only`: 17 of 17, including the seven legacy HA runtime tests. With `server::writer_fence` added: 74 passed, 0 failed, 3 ignored.
  - Everything: `-- server::backup_policy::s3_tests server::writer_fence`: 72 passed, 0 failed, 3 ignored. With `server::backup_policy server::writer_fence server::cloud_backup`: 211 passed, 0 failed, 5 ignored.
- **Mutations.**
  - Md1-Md25: selector `server::backup_policy::s3_tests server::writer_fence runtime_ha_ initial_base_runs_only` (74 tests), batch `d-mutations.ps1`. They ran before the barrier code existed; the logic they mutate is unchanged since.
  - Md26-Md45: selector `server::backup_policy::s3_tests server::writer_fence`, batch `d22-mutations.ps1`.
  - Both batches drive `mutate.ps1`, and every file was restored and its SHA-256 re-checked.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Md1 | `publish`: the snapshot cut `if handle.writer_fence.is_disposable() {` -> `if false {` | 69 passed, 5 failed | the five runtime tests (D1-D5) |
  | Md2 | `publish`: `if let Some(cut) = &cut {` -> `cut.as_ref().filter(\|_\| false)` (no `confirm_snapshot`) | 69 passed, 5 failed | D1-D5 |
  | Md3 | snapshot receipt `database_sha256` -> `uploads[1].sha256.clone()` (the bundle's hash) | 69 passed, 5 failed | D1-D5 |
  | Md4 | `initial_base`: `if !handle.writer_fence.is_disposable() && lock(..)?.status.published > 0` -> `if lock(..)?.status.published > 0` | 73 passed, 1 failed | `initial_base_never_skips_and_retries_until_confirmed` |
  | Md5 | `archive_cycle`: `if handle.writer_fence.needs_snapshot()` -> `if false` | 73 passed, 1 failed | `archive_cycle_takes_a_snapshot_until_the_position_is_known` |
  | Md6 | `archive_once`: the checkpoint cut `if handle.writer_fence.is_disposable() {` -> `if false {` | 73 passed, 1 failed | `cut_receipt_releases_only_captured_bytes` |
  | Md7 | `archive_once`: no `confirm_checkpoint` (`cut.as_ref().filter(\|_\| false)`) | 73 passed, 1 failed | `cut_receipt_releases_only_captured_bytes` |
  | Md8 | checkpoint receipt `set_id: archive.set_id.clone()` -> `String::new()` | 73 passed, 1 failed | `cut_receipt_releases_only_captured_bytes` |
  | Md9 | `needs_snapshot`: `!admission.position_known()` -> `admission.position_known()` | 72 passed, 2 failed | `archive_cycle_takes_a_snapshot_..`, `cut_receipt_releases_only_..` |
  | Md10 | `cut_checkpoint`: `if segment.base_sequence != sequence {` -> `if false {` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md11 | `cut_checkpoint`: `} else if segment.last_sequence != segment.head_sequence {` -> `} else if false {` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md12 | `cut_checkpoint`: `ledger.sequence != database_sequence` -> `false` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md13 | `cut_checkpoint`: the byte equality -> `false` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md14 | `cut_checkpoint`: the byte equality `!=` -> `>` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md15 | `confirm_checkpoint`: `self.check_cut(cut)?;` removed | first 74 passed (survived); after the foreign-attempt case was added, 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` (`writer_fence.rs:1915`, `confirm_checkpoint(&other, ..).is_err()`) |
  | Md16 | `confirm_checkpoint`: the stale-base check removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md17 | `confirm_checkpoint`: `if !named \|\| !exact` -> `if !exact` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md18 | `confirm_checkpoint`: `checkpoint.base_sequence == base &&` removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md19 | `confirm_checkpoint`: `checkpoint.sequence == cut.sequence &&` removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md20 | `confirm_checkpoint`: `head.index_sha256.is_some() &&` removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md21 | `confirm_checkpoint`: `head.set_id == receipt.set_id &&` removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md22 | `confirm_checkpoint`: `head.sequence == cut.sequence &&` removed | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md23 | `confirm_checkpoint`: `head.chain_sha256 == checkpoint.chain_sha256` -> `!head.chain_sha256.is_empty()` | 73 passed, 1 failed | `checkpoint_advances_only_to_its_exact_cut` |
  | Md24 | `confirm_checkpoint`: the position advances to the live ledger instead of the cut | 72 passed, 2 failed | `cut_receipt_releases_only_..`, `checkpoint_advances_only_..` |
  | Md25 | `cut_checkpoint`: `continues: Some(sequence)` -> `None` | 72 passed, 2 failed | `cut_receipt_releases_only_..`, `checkpoint_advances_only_..` |
  | Md26 | `initial_base`: `barrier::reach(Barrier::AfterClaimBeforeFirstHead, &site);` -> `let _ = site;` | 71 passed, 1 failed | `first_head_barriers_pause_exactly_on_the_first_head_path` (D7) |
  | Md27 | `initial_base`: the site from `first_head_site()` -> `barrier_site()`, so a later `initial_base` reaches it too | 71 passed, 1 failed | D7 |
  | Md28 | `Admission::first_head_site`: `(!self.baseline).then(\|\| self.barrier_site())` -> `Some(self.barrier_site())` | 71 passed, 1 failed | D7 |
  | Md29 | `publish`: `barrier::reach(Barrier::AfterFirstHeadBeforeReady, &site);` -> `let _ = site;` | 69 passed, 3 failed | D7, `first_head_receipt_after_a_transfer_..` (D8), A01 |
  | Md30 | `publish`: `after-first-head-before-ready` moved after `confirm_snapshot` | first run: D7 and D8 failed, then A01 hung (see below); rerun with the `Armed` guard: 69 passed, 3 failed | D7, D8, A01 |
  | Md31 | `WriterFence::confirm_snapshot`: the receipt applied under the gate mutex without `verify_then` (no ownership revalidation) | 69 passed, 3 failed | D8, `disposable_recheck_fences_a_transfer_before_the_first_head`, `disposable_recheck_or_late_receipt_never_reopens_terminal_gate` |
  | Md32 | `publish_ha`: the `after-upload-before-response` reach removed | 71 passed, 1 failed | `set_protocol_barriers_pause_before_the_head_moves` (D10) |
  | Md33 | `publish_ha`: the `before-head-cas` reach removed | 71 passed, 1 failed | D10 |
  | Md34 | `publish_ha`: `before-head-cas` moved before the final `authorize()?` | 71 passed, 1 failed | D10 (an ownership check now runs between the pause and the CAS) |
  | Md35 | `append_checkpoint_ha`: the `after-upload-before-response` reach removed | 71 passed, 1 failed | D10 |
  | Md36 | `append_checkpoint_ha`: the `before-head-cas` reach removed | 71 passed, 1 failed | D10 |
  | Md37 | `append_checkpoint_ha`: `before-head-cas` moved before the final `authorize()?` | 71 passed, 1 failed | D10 |
  | Md38 | `append_checkpoint_ha`: `after-upload-before-response` moved after `open_archive_ha_at` and the final `authorize()?` | 71 passed, 1 failed | D10 |
  | Md39 | `publish`: `enter(handle.writer_fence.barrier_site())` -> `enter(None)` around `publish_ha` | 71 passed, 1 failed | D10 |
  | Md40 | `archive_once`: `enter(..)` -> `enter(None)` around `append_checkpoint_ha` | 71 passed, 1 failed | D10 |
  | Md41 | `Entered::drop`: the enclosing site is not restored (`let _ = previous;`) | 71 passed, 1 failed | `an_entered_site_ends_with_its_guard` |
  | Md42 | `Entered::drop`: the site is cleared instead of restored | 71 passed, 1 failed | `an_entered_site_ends_with_its_guard` |
  | Md43 | `AttemptIdentity::barrier_site`: attempt = the writer id instead of the nonce | 71 passed, 1 failed | D7 |
  | Md44 | `AttemptIdentity::barrier_site`: tenant = the installation id instead of the scope | 71 passed, 1 failed | D7 |
  | Md45 | `AttemptIdentity::barrier_site`: epoch E+1 | 70 passed, 2 failed | D7, D8 |

  - All 45 are killed. Md15 needed the foreign-attempt case above, and Md30 needed the guard below.
  - **Batch incident (Md30-Md34).**
    - Md30's first run armed `after-first-head-before-ready`, which the mutant reaches after the confirmation. D7 and D8 failed. In A01 the assertion failed while the POST's blocking thread was parked at the barrier, so dropping the tokio runtime waited for it forever. I stopped that test process by PID, and `mutate.ps1` restored the file.
    - Then the shared Q: volume filled (0 bytes free; another process was writing). The first runs of Md31-Md34 failed to compile and are not counted. The restore of `cloud_backup.rs` truncated the file, so I rebuilt it from `git show` plus the two barrier edits and matched its SHA-256 to the pre-batch hash (`D477D7C313D5748B…`).
    - The fix: the barrier tests now arm through `Armed`, a guard that disarms its barrier when dropped. A failing assertion can no longer leave a thread parked.
    - Md30-Md45 were rerun with build output on C: (`CARGO_TARGET_DIR`). Every restored file was re-hashed against the pre-batch tree.
- **Validation** (at the commit below, after the Md26-Md45 batch and the `Armed` guard).
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes. With all features, the barrier code is compiled.
  - `cargo check --locked --features server --lib` (no barriers compiled) and `--features "server ha-fault-barriers" --lib` both finish with no warning. They ran before the batch; the `Armed` guard since then is test-only.
  - `cargo test --locked --features server --lib --no-fail-fast`: 3075 passed, 0 failed, 10 ignored. That is 3064 plus 11 new: the five runtime tests, the fence test, four barrier and A01 tests, and the guard test.
  - `python tests/api_reference.py`: OK, 952 items, unchanged.
  - `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged.
  - `python tests/graph_build_boundary.py`: 10 tests OK. The feature stays test-only.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 233 passed, 0 failed, 5 ignored (222 plus the 11 new).
  - `cargo test --locked --features "server compaction-test-hooks" --test server_compaction`: 9 passed.
- **Interface for S2** (CR-S3-1, now binding on order).
  - `install_meter` must run before the runtime's first publication, `Service::initialize_archive_base` (`initial_base`). A disposable cut needs the ledger, so a publication before it fails closed with 503 `writer_archive_position_unknown`, and the latch stays closed.
  - `initialize_archive_base` may run on a post-bind worker (22e).
  - No signature changed.
- **What this does not do.**
  - Unresolved head outcomes (an unreadable readback, `writer_authority_unresolved`) and receipts that cannot be applied fail the run at the runtime but do not yet mark the position unknown. Slice (e) does (see its section). A `Fault::Before` head write, listed here at first, turned out to be a lost CAS with the head unchanged, which keeps the position in (e).
  - A truncated segment (more than one 64 MiB HA segment unarchived) makes the position unknown, so a snapshot follows and writes wait for it. S8 should keep `max_unarchived_bytes` below the segment limit.
  - The checkpoint receipt is the authority record read by the ownership revalidation, because `append_checkpoint_ha` discards its CAS observation (CR-S3-5).
  - The remaining barrier sites, as later settled:
    - `before-new-write-admission` and the group-commit leg of `after-commit-check-before-local-mutation`: placed by S2d in `server.rs` (`01930594`), not by S3 (coordinator correction, 2026-12-02). `WriterFence::admit` runs synchronously on a runtime worker, so a barrier wait inside it would block that worker. `group_commit.rs` is unchanged.
    - `before-local-flush`: S2d's single line in `Meter::admit`.
    - `before-backup-state-write`: placed in slice (g) part 1.
  - S7's deterministic test-only archive trigger is the pool hook core's, as the S2 interface section 9 says. `Runtime::run_now`/`initial_base` is the call it needs; no 60-second timer is involved.
  - Coordinator decision 26 (CR-S4-1b, I-5 to I-7) follows as part 2 below: the `vlite.writer-first-head/1` receipt, published create-only before the latch opens.

## (d) part 2: the first-head receipt (CR-S4-1b I-5 to I-7; coordinator decisions 26 and 27)

- **Base.** `cf82a265`, slice (d). Source: the CR-S4-1 design (`cr-s4-1-design.md` section 3.2, items I-5 to I-7) and decision 26; decision 27 (the binding generation) arrived during the mutation batch.
- **Finding.**
  - A strict reader enrolls only from authentic records (CR-S4-1 section 3.1).
  - Nothing remote named this attempt's first new-E head together with its nonce and claim. The `SnapshotReceipt` lived only in memory, and the next head CAS replaced the authority revision.
  - So a writer could become ready with no record that a strict reader could verify.
- **Decision.**
  - **I-4, the input.**
    - `writer_fence::attempt::ClaimLinkage { claim_receipt_sha256, memory_binding_generation }` is what S2 hands over beside `AttemptIdentity`, which does not change.
    - `WriterFence::disposable(store, claim, identity, linkage, budget)` refuses a malformed linkage: a digest that is not 64 lowercase hexadecimal characters, or a generation above 2^53 - 1.
  - **I-5, the receipt.** `FirstHead`, in the new `src/server/writer_first_head.rs` (`writer_fence::first_head`).
    - Schema `vlite.writer-first-head/1`, with `deny_unknown_fields`.
    - Fields, in this order: `schema`, `epoch`, `writer_id`, `attempt_nonce` (32 hex), `claim_receipt_sha256`, `head` (a `HeadRef`), `head_revision` and `head_etag` (the head CAS's `Observed`), and `memory_binding_generation`.
    - No timestamp. Compact JSON in field order is its one encoding.
    - Validation:
      - E is at least 1;
      - the writer, the nonce (never all zero) and the revision are 32 lowercase hex;
      - the digests are SHA-256 hex;
      - the head is a snapshot head of epoch E (`index_sha256` null) with a valid set id;
      - the ETag is 1-256 printable ASCII characters without spaces;
      - the generation is at most 2^53 - 1.
  - **I-7, the exports.**
    - `first_head_name(prefix, E)` is `{prefix}writer-attempts/v1/e-{E:020}/first-head.json`, under the authority record's prefix, beside S2's `claim.json`.
    - `decode_first_head` is the strict decoder. It accepts at most 64 KiB, exactly the receipt's fields with valid values, and only the canonical bytes: it decodes, re-encodes and compares.
  - **I-6, `WriterFence::confirm_snapshot` in three steps.**
    1. **Check**, under the gate mutex.
       - A gate that no longer serves (fenced, draining, stopped, or after an uncertain commit) answers `writer_authority_unavailable` before any I/O.
       - `Admission::check_snapshot` applies the old confirmation's exact-receipt rule: a mismatch still makes the position unknown. It opens and advances nothing.
       - Before the first baseline it returns the receipt bytes. The first receipt it accepts fixes them, so every retry gets the same bytes, whichever later baseline it confirms.
    2. **Publish**, with the gate mutex released.
       - `first_head::publish` writes create-only (`If-None-Match: *`) and reads back. Only the exact bytes confirm, including bytes an earlier lost response wrote.
       - A definite refusal is `first_head_unpublished`. An outcome the readback cannot settle is `first_head_unresolved`. Other bytes at the name are `first_head_conflict`.
       - Each answers 503 `writer_archive_position_unknown` with that reason, logs `writer_first_head_unpublished`, and keeps the latch closed.
       - A conflict is final: the position becomes unknown, and no later snapshot cut is taken, so nothing more is uploaded.
    3. **Open.** `verify_then` revalidates ownership, and `Admission::confirm_snapshot` opens the first baseline only once its receipt is `Published`. A fence, drain or uncertain commit since the check began opens nothing.
  - **I-7, the invariants.**
    - Every reservation before the first baseline is refused (`ArchiveNotReady`), so the first cut is at C0.
    - When the receipt's authority record carries the claim's frozen `base`, the first head's sequence must equal the base's. Otherwise nothing is published (`first_head_not_at_base`) and the latch stays closed.
    - A fresh tenant has no base.
  - **Placement.** The publication is inside `confirm_snapshot`, after `after-first-head-before-ready` (frozen in 22(d)). At that barrier no receipt is written yet.
  - **Log.**
    - New events: `writer_first_head_published`, and `writer_first_head_unpublished` with its `reason`.
    - Every S3 event now carries `first_head`: `unbuilt`, `pending`, `published` or `conflict`.
  - **Legacy.** A plain fence has no admission, never reaches this code, and its `confirm_snapshot` is refused as before. No route, code or store object changes for a legacy writer.
- **Scaffold for the red stage.**
  - Real: the types, `first_head_name` and the encoder.
  - Stubbed:
    - `decode_first_head` was a bare `serde_json::from_slice`;
    - `publish` returned `Ok(())` without writing;
    - `ClaimLinkage::check` accepted everything;
    - `check_snapshot` never returned bytes, and `first_head_published` did nothing;
    - the open step had no `Published` requirement, no base check and no conflict refusal.
- **Tests** (new unless marked).
  - `server::writer_fence::first_head::tests` (`writer_first_head.rs`):
    - `first_head_name_is_the_attempt_namespace_of_its_epoch`: E 7 and `u64::MAX`, in 20 digits.
    - `first_head_receipt_has_one_exact_encoding_without_a_timestamp`: the golden bytes of a sample receipt.
    - `first_head_decoder_is_strict`.
      - The canonical bytes decode.
      - Refused: pretty JSON, a trailing space, an unknown field, a missing field, an absent `index_sha256`, reordered keys and an oversized object.
      - Also refused: 14 invalid values, each also refused by the encoder. They are another schema, epoch 0, a head of another epoch, a 64-hex nonce, a zero nonce, an uppercase writer, a short claim digest, a checkpoint head, a bad set id, an uppercase manifest digest, a short revision, an ETag with a space, an empty ETag, and generation 2^53.
    - `first_head_publication_is_create_only_and_confirmed_by_readback`:
      - a fresh name is written and read back, and the same bytes again confirm;
      - another nonce's receipt is a conflict and is left untouched;
      - `Fault::After` confirms by its readback;
      - `Fault::Before` is unresolved, and the retry confirms;
      - `Fault::Refuse` writes nothing;
      - an unreadable readback is unresolved;
      - oversized bytes at the name are a conflict.
  - `server::writer_fence::admission::tests`:
    - `claim_linkage_must_be_well_formed`: a short, uppercase or empty digest, and generation 2^53, are refused by `check` and by `WriterFence::disposable`. 2^53 - 1 is accepted.
    - `a_first_baseline_opens_only_after_its_receipt_is_published`, the pure state machine:
      - there is no opening before the publication;
      - the first receipt fixes the bytes, and a later check returns them;
      - failed or unresolved outcomes, or other bytes confirmed, publish nothing;
      - once published, the check returns nothing more and the open opens;
      - later baselines publish nothing;
      - a conflict makes the position unknown and refuses the next cut.
  - `server::writer_fence::tests`, the fence against a real authority record over `Memory`:
    - `disposable_first_head_is_published_before_the_latch_opens`.
      - A hook in the receipt's PUT sees `ready()` false and a read refused with `writer_archive_not_ready`.
      - Afterwards the latch is open, and the stored bytes are exactly the expected receipt: nonce 9's, with the claim linkage and the head CAS's head, revision and ETag.
      - A later baseline writes nothing, and the receipt is the only object under `writer-attempts/`.
    - `disposable_failed_first_head_keeps_the_latch_closed_and_retries_the_same_bytes`.
      - `Fault::Refuse` answers `first_head_unpublished`, and `Fault::Before` answers `first_head_unresolved`. Each time the latch stays closed and no object exists.
      - The retry confirms a third baseline and writes the first receipt's bytes.
      - A write that landed but answered unknown (`Fault::After`) opens.
    - `disposable_foreign_first_head_never_opens_the_latch`: nonce 8's receipt for the same head is at the name.
      - The confirmation answers `first_head_conflict`, and the latch stays closed.
      - No later cut is taken (`writer_archive_position_unknown`), and a recheck opens nothing.
      - Nonce 8's bytes are untouched.
    - `disposable_first_head_is_the_first_cut_at_the_claims_base` (I-7).
      - A predecessor's head at 10 becomes E 2's frozen base through `prepare_transfer`.
      - E 2's attempt with C0 = 10 cannot reserve a frame before its baseline, cuts at 10, and writes its receipt at `e-00000000000000000002` with head sequence 10.
      - An attempt with C0 = 9 answers `first_head_not_at_base`, stays closed and writes nothing.
      - Its fence is handed generation 41, not the real 0, and the receipt carries 41 (decision 27, below).
    - `disposable_recheck_or_late_receipt_never_reopens_terminal_gate` (extended): a fenced, uncertain or draining gate writes no receipt.
    - `disposable_checkpoint_advances_only_to_its_exact_cut` (adjusted). Its artificial second attempt of the same claim (nonce 8) publishes its own receipt under a cleared name, and the first attempt's receipt is then put back. One claim never has two attempts.
  - `server::backup_policy::s3_tests`, the runtime:
    - `disposable_no_data_before_the_runtimes_confirmed_first_head` (extended): the receipt that let the latch open names the baseline at the authority.
    - `disposable_first_head_barriers_pause_exactly_on_the_first_head_path` (extended).
      - At `after-first-head-before-ready` no receipt is written.
      - After the release the receipt names the head, and `writer_first_head_published` precedes `writer_archive_baseline_confirmed` in the attempt's log.
- **Red** (`cf82a265` plus the scaffold and tests, `-- server::writer_fence server::backup_policy::s3_tests`): `test result: FAILED. 71 passed; 11 failed; 3 ignored; 0 measured; 3010 filtered out`.
  - `a_first_baseline_opens_only_after_its_receipt_is_published`, `archive_admission.rs:906`: `left: Ok(true)`, `right: Err("first_head_unpublished")`.
  - `claim_linkage_must_be_well_formed`, `archive_admission.rs:871`: `short digest`.
  - `first_head_decoder_is_strict`, `writer_first_head.rs:264`: `pretty`, decoded to `Ok(FirstHead { .. })`.
  - `first_head_publication_is_create_only_and_confirmed_by_readback`, `writer_first_head.rs:286`: `left: None`; nothing was written.
  - `disposable_first_head_is_published_before_the_latch_opens`, `writer_fence.rs:2095`: `the receipt is written while the latch is closed`, `left: None`.
  - `disposable_failed_first_head_keeps_the_latch_closed_and_retries_the_same_bytes`, `writer_fence.rs:2138`, and `disposable_foreign_first_head_never_opens_the_latch`, `:2184`: ``called `Result::unwrap_err()` on an `Ok` value: ()``. The latch opened.
  - `disposable_first_head_is_the_first_cut_at_the_claims_base`, `writer_fence.rs:2254`: ``called `Option::unwrap()` on a `None` value``. The latch opened with no receipt.
  - `disposable_checkpoint_advances_only_to_its_exact_cut`, `writer_fence.rs:1982`: `the first head published its receipt`, from the adjusted plumbing.
  - `disposable_no_data_before_the_runtimes_confirmed_first_head`, `backup_policy_s3_tests.rs:430`, and `disposable_first_head_barriers_pause_exactly_on_the_first_head_path`, `:717`: ``called `Option::unwrap()` on a `None` value``. The runtime opened the latch with no receipt.
  - Already green, as guards:
    - the name and golden-encoding tests, because the name and the encoder were real in the scaffold (their evidence is Mf9 and Mf3a);
    - the terminal-gate test's new assertion, because the scaffold wrote nothing (its evidence is Mf7).
- **Green.** Same selector: 82 passed, 0 failed, 3 ignored.
- **Mutations.** Selector `server::writer_fence server::backup_policy::s3_tests` (82 tests), batch `d2-mutations.ps1`, through `mutate.ps1`. Every file was restored and its SHA-256 re-checked.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mf1 | Decision 26 mutant 1, open the latch before the publication: `confirm_snapshot` marks the pending bytes published and opens through `verify_then` before it calls `first_head::publish` | 78 passed, 4 failed | `first_head_is_published_before_the_latch_opens` (D11), `failed_first_head_keeps_the_latch_closed_..` (D12), `foreign_first_head_never_opens_the_latch` (D13), `first_head_barriers_pause_exactly_on_the_first_head_path` (D7) |
  | Mf1b | `Admission::confirm_snapshot`: the `first_head_unpublished` refusal before the first baseline removed | 81 passed, 1 failed | `a_first_baseline_opens_only_after_its_receipt_is_published` (AD1) |
  | Mf2a | Decision 26 mutant 2, a failed publication is not fatal: the fence's `published.map_err(..)?` -> `let _ = published;` | 80 passed, 2 failed | D12, D13 |
  | Mf2b | `first_head_published`: `Ok(()) if pending.as_slice() == bytes` -> `_ if ..`, so any outcome publishes | 79 passed, 3 failed | AD1, D12, D13 |
  | Mf3a | Decision 26 mutant 3, a timestamp: `encode` adds `published_unix_ms` (the clock) to the object | 74 passed, 8 failed | `first_head_receipt_has_one_exact_encoding_without_a_timestamp` (FH2), `first_head_decoder_is_strict` (FH3), AD1, D11, D12, `first_head_is_the_first_cut_at_the_claims_base` (D14), `no_data_before_the_runtimes_confirmed_first_head` (D1), D7 |
  | Mf3b | `first_head_bytes`: the clock in place of `memory_binding_generation`, so a retry writes other bytes | 80 passed, 2 failed | D11, D12 |
  | Mf4a | Decision 26 mutant 4, another nonce's receipt confirmed: the readback arm `Ok(blob) if blob.bytes == bytes` -> `Ok(_)` | 80 passed, 2 failed | `first_head_publication_is_create_only_and_confirmed_by_readback` (FH4), D13 |
  | Mf4b | The readback compares only the decoded `head`, so nonce 8's receipt for the same head confirms | 80 passed, 2 failed | FH4, D13 |
  | Mf5 | `cut_snapshot`: the refusal after a conflict removed | 80 passed, 2 failed | AD1, D13 |
  | Mf6 | `first_head_bytes`: `base.sequence != head.sequence` -> `base.sequence != base.sequence` | 81 passed, 1 failed | D14 |
  | Mf7 | Check step: the pre-check of a gate that no longer serves removed | 81 passed, 1 failed | `recheck_or_late_receipt_never_reopens_terminal_gate` |
  | Mf8 | `first_head_published`: the `Conflict` arm (record it, mark the position unknown) removed | 80 passed, 2 failed | AD1, D13 |
  | Mf9 | `first_head_name`: `e-{epoch:020}` -> `e-{epoch}` | 80 passed, 2 failed | `first_head_name_is_the_attempt_namespace_of_its_epoch` (FH1), D14 |
  | Mf10 | `decode_first_head`: the canonical re-encode comparison dropped | 81 passed, 1 failed | FH3 |
  | Mf11 | `ClaimLinkage::check`: `\|\|` -> `&&` | 81 passed, 1 failed | `claim_linkage_must_be_well_formed` |
  | Mf12 | `FirstHead::valid`: `head.index_sha256.is_none()` removed | 81 passed, 1 failed | FH3 |
  | Mf13 | `FirstHead::valid`: the nonce's 32-character width dropped (any lowercase hex) | 81 passed, 1 failed | FH3 |
  | Mf14 | The open step without `verify_then`: the closure runs under the gate lock alone (Md31's rerun with the publication) | 80 passed, 2 failed (30.4 s: D8 waited out its barrier) | `first_head_receipt_after_a_transfer_never_opens_the_latch` (D8), `recheck_or_late_receipt_never_reopens_terminal_gate` |
  | Mf15 | `check_snapshot`: a retry rebuilds the bytes from its own baseline instead of returning the fixed ones | 80 passed, 2 failed | AD1, D12 |
  | Mf16 | Decision 27: `memory_binding_generation: self.linkage.memory_binding_generation` -> `memory_binding_generation: 0` | with the fixture at 0 and no nonzero case: 82 passed, 0 failed (survived); with D14's generation 41: 81 passed, 1 failed | D14 (`left: 0`, `right: 41`) |

  Mf1-Mf15 ran with the fixture's generation at 41, before decision 27. After it (fixture 0, D14 at 41), Mf3b was rerun: 79 passed, 3 failed (D11, D12, and now also D14). No other mutant depends on the generation's value.
- **Decision 27** (the binding generation).
  - S2 claims before `configured_service` installs memory bindings, so a disposable writer refuses any memory-bindings file at startup, and its claim-time generation is always 0.
  - The receipt writes `linkage.memory_binding_generation` exactly as handed. S3 never reads the `Service`'s generation, before or after bind.
  - The fixture `claim_linkage()` now uses 0, the real value. D14 hands 41 and asserts that the receipt carries 41, so the field is shown to be copied, not hard-coded (Mf16).
- **Validation** (at the commit below).
  - `cargo fmt --check` passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes.
  - `cargo check --locked --features server --lib` and `--features "server ha-fault-barriers" --lib` both finish with no warning.
  - `cargo test --locked --features server --lib --no-fail-fast`: 3085 passed, 0 failed, 10 ignored. That is 3075 plus 10 new: four in `first_head`, two admission tests and four fence tests.
  - `python tests/api_reference.py`: OK, 952 items, unchanged; every new item is crate-private. `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged. `python tests/graph_build_boundary.py`: OK.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 243 passed, 0 failed, 5 ignored (233 plus the 10 new).
    - The first run of this selector hung in `cloud_backup::azure::tests::staged_blocks_need_no_etag_but_the_block_list_commit_does`. Its fake server waits in `accept()` with no timeout, while other builds loaded the machine.
    - That test is not touched here and passed in the full run above. I stopped only that test process by PID, and the rerun passed.
    - After decision 27's test-only edit: full lib again 3085 passed, 0 failed, 10 ignored; these selectors again 243 passed, 0 failed, 5 ignored, with no hang; fmt and clippy clean.
- **Interface for S2** (CR-S3-1 step 2 is updated).
  - Call `WriterFence::disposable(store, claim, identity, linkage, budget)`.
    - `linkage.claim_receipt_sha256` is the SHA-256 of the exact `claim.json` bytes S2 publishes (CR-S4-1a I-1).
    - `linkage.memory_binding_generation` is the claim-time `Bindings::binding_generation()`. A disposable writer refuses any memory-bindings file at startup (decision 27), so it is always 0. S3 writes it as handed and never rereads it.
  - The fence's authority store and prefix name the receipt, so `claim.json` must be under the same prefix and epoch directory.
  - S3 binds the claim digest but never reads `claim.json`; a strict reader checks the chain (K1).
- **What this does not do.**
  - Verify anything as a reader. That is K1 (`reader_apply/enrollment.rs`).
  - Quarantine an attempt whose receipt conflicts. It stays closed until it is replaced; S2 owns `quarantine.json`.
  - Avoid a receipt after a transfer. If the authority moves after the head CAS but before the open, this attempt may already have written the receipt for E. The receipt truthfully names its first head at E, but the latch never opens, and readers of E+1 never read E's name.

## (g) Quarantine-only collection: S6 slice B1 (coordinator decision 24(h) and rulings 1-4)

- **Base.** `d7060fe3`: slice (d) part 2 (`8bf99950`) with HA `83e06f1b` merged. HA `63197e0f` is not merged yet: its `writer_authority/disposable.rs:319` calls the four-argument `WriterFence::disposable` that part 2 replaced, so the merge waits for batch 14 (part 2 with S2c2). Baseline `cargo test --locked --features server --lib --no-fail-fast` on `d7060fe3`: 3164 passed, 0 failed, 10 ignored.
- **Commits.** Two code commits, because S2d needed the constructor first:
  - **Part 1, `bfffc7e5`**: `Runtime::open_attempt` and its `before-backup-state-write` hook. It was pushed ahead at the coordinator's request, because the hook's site is captured by `open_attempt` and ships in the same commit (22(d) hook routing).
  - **Part 2, `260bd715`**, on top of it: the collector gate, the runtime refusals, the legacy goldens and the documentation. The next commit only adds the validation block below.
  - All of (g) was first built and mutation-tested as one local commit, `3bf2e1bc` (never pushed). Part 2 is that commit's code rebased on part 1: `git merge-file --ours`, with part 1's `open_attempt` region winning, plus the new legacy golden test. `cloud_backup.rs`, the quarantine tests, `writer_first_head.rs`, `openapi.json` and `graph_surface_parity.rs` are byte-identical to `3bf2e1bc`.
- **Source.** Decision 24(h) (S6 slice B; pool report `1a63162b`, `dd009-s6-wiring.md` section 3 and its slice B row), the first addendum (decision 2f, handoff H-S3), and the coordinator's rulings on my four proposed calls:
  1. An unreadable or invalid authority refuses `Sets::collect` with the authority's error, before `catalog()`.
  2. Managed history never downgrades: a missing or unmarked record is probed for `writer-attempts/`.
  3. This slice is B1 (guards and explicit refusal); B2 follows S2's slice C.
  4. S2d builds the disposable runtime through `Runtime::open_attempt`.
- **Finding.**
  - `Sets::collect` deletes expired staging orphans, finishes `delete_pending` sets and sweeps tombstoned sets' late objects before it checks `retention.enabled`. Retention off does not make a pass safe.
  - Every collection path reaches it on a disposable writer: the route `POST /v1/admin/cloud-backup/collect` through `Runtime::collect`, and a run's continuation when its policy has retention on (manual `run_now` and the scheduled `cycle`).
  - So a predecessor's late uploads, staging sets or pending deletions could be deleted, which breaks S6's zero-delete contract. A check of the caller's own profile cannot close this: any legacy server pointed at the target collects it.
  - `Runtime::open_with` clears `backup-state/staging`, so a disposable runtime opened on a retained directory would delete a predecessor's spool.
- **Decision.**
  - **The target's own records gate the collector.** `Sets::janitor` classifies the target before `Sets::collect` reads its catalog (which can create it) or changes anything:
    1. It reads the authority record. An unreadable or invalid record, an unknown `writer_profile` included, refuses with the authority's error: 503 `writer_authority_unavailable` or 502 `writer_authority_invalid` (ruling 1).
    2. A record that names a writer profile refuses with 409 `cloud_backup_collection_disabled`.
    3. Otherwise (no record, or an unmarked one) it lists `{prefix}writer-attempts/` once, for at most one name (`list_page(.., None, 1)`). Any object there refuses with 409 `cloud_backup_collection_disabled`, and the message names the managed writer history. A listing error refuses with the store's error: 503 `cloud_store_unavailable` or 502 `cloud_store_failed` (ruling 2).
    4. Only then does it return a `Janitor`, the positive legacy capability. It carries the record it read, whose head and base the pass protects as before.
  - **Every destructive helper takes the capability.** `write_catalog` (the retention decision), `delete_set` (condemnation), `finish_delete`, `sweep` and `mark` take `&Janitor`. Outside `cloud_backup` a `Janitor` cannot be built, because its field is private; inside it, only `Sets::janitor` builds one. So no destructive step runs on an unclassified target, whatever profile the calling server has.
  - **The runtime refuses first.** `Handle::refuse_collection` is the first statement of `Runtime::collect`, which the route calls. A disposable writer answers 409 `cloud_backup_collection_disabled` before it connects, so no collection is recorded or audited. `run_job` skips both the collection and the drill after a disposable writer's run, manual or scheduled, whatever its policy says. Validation already refuses a disposable policy with retention on or `drill_every` above 0; this is the runtime's own guard.
  - **A fresh attempt directory** (part 1). `Runtime::open_attempt(dir, &attempt)` opens a disposable writer's runtime on its attempt's own `backup-state` directory; `attempt` is the `AttemptIdentity` S2 hands to `WriterFence::disposable`. `open_attempt_with` also takes a connector, for tests.
    - The directory must be absent (it is created, owner-only) or empty.
    - Anything in it refuses startup with `writer_archive_state_not_fresh` and is kept: a disposable writer never clears or reuses retained backup state.
    - The shared tail of `Runtime::open_with` moved into `Runtime::load`. `open_with` still clears leftover staging for legacy runtimes.
    - Not wired yet: S2d builds the disposable runtime through it (ruling 4; CR-S3-6).
  - **Hook `before-backup-state-write`** (part 1; decision 22(d), routed by the coordinator).
    - `open_attempt` captures the attempt's barrier site, `attempt.barrier_site(None)` (tenant scope, nonce, epoch, no request id), in a field compiled only for tests and the `ha-fault-barriers` feature. Every other constructor leaves it `None`.
    - `Runtime::update` reaches the barrier after the fenced guard, the settle, the change and the encode, immediately before `write_atomic(&self.dir, STATE, &bytes)`.
    - Parked there, the writer holds the state lock, so only status reads wait. A legacy runtime reaches nothing.
  - **Uploads are unchanged.** Publication and archive uploads under authority still run, and late bytes stay charged debt.
  - **One namespace.** `cloud_backup::WRITER_ATTEMPTS` (`writer-attempts/`) names the managed history the probe lists. `first_head_name` now builds its name from it; the bytes are unchanged.
- **Legacy-visible change (ruling 1).**
  - On a target whose authority record cannot be read or is invalid, a collection pass is now refused as a whole, before the catalog, with the authority's error, and it changes nothing.
  - Before, the pass still finished `delete_pending` sets, removed stale staging sets and swept late objects, then reported `writer_authority_unavailable` as a failure inside a successful report.
  - The collect route now answers that error instead of 200, and a run's collection report records it.
  - `docs/HA-ACA.md` (the retention paragraph and the refusal codes) and the collect route's OpenAPI responses say so.
- **Legacy calls (ruling 2).** A legacy pass makes exactly the old writes and deletes, in the old order, and returns the same report. Its reads differ in two ways:
  - The authority record's Get moves from after the catalog's Get to directly after the owner marker's. The ruling puts the classification before `catalog()`, and one read serves both the classification and the head and base protection.
  - One List of `{prefix}writer-attempts/` follows it.
  - The ruling allowed exactly that one List. The moved Get is the same single read; it is named here for review.
- **Residual** (`dd009-s6-wiring.md` line 125 trust boundary: external privileged mutation).
  - If the authority record is deleted, or replaced without its profile, before the first `claim.json` exists under `writer-attempts/`, nothing marks the target as managed, and a legacy janitor collects it.
  - Every later state is covered: a marked record refuses, and any `writer-attempts/` object refuses beside a missing or unmarked record.
  - A version older than this slice ignores both markers. `docs/HA-ACA.md` says never to run collection on a managed prefix from one.
- **Deferred to B2 (ruling 3)**, after S2's slice C capacity-reservation API and before S6 E:
  - the retained attempt-owned snapshot spool, registered before the copy and charged to C's reservation;
  - the upload and work-registry hooks;
  - the metadata-only plan and fetch permits;
  - the mutants "TempDir retained only on success" and "segment/index upload missing from the work registry".
- **Scaffold for the red stage.**
  - Real: `WRITER_ATTEMPTS`, `collection_disabled`, the `Janitor` type, every helper's new parameter, and `Runtime::collect`'s call to `refuse_collection`.
  - Stubbed:
    - `Sets::janitor` returned `Janitor { authority: None }`, and the pass kept its old authority read and partial failure;
    - `refuse_collection` returned `Ok(())`;
    - `open_attempt_with` called `open_with`;
    - the run continuation had no guards.
- **Tests** (new unless marked).
  - `server::cloud_backup::tests::quarantine` (new `src/server/cloud_backup/tests/quarantine.rs`).
    - A spy store logs every call to either store.
    - The debris holds one set of each kind a pass changes: an interrupted retention decision's victim, a `delete_pending` set with its objects, a `tombstoned` set without its marker and with its objects, a marked tombstone with one late object, and a staging orphan past its grace period.
    - `a_managed_target_is_never_collected`: a `disposable-v1` record, retention off or on, with or without a catalog.
      - 409 `cloud_backup_collection_disabled`, whose message names `disposable`.
      - Both stores are byte-identical, and the only calls are the owner marker's and the authority record's Gets.
      - `Sets::janitor` refuses too.
    - `managed_writer_history_refuses_a_missing_or_unmarked_record`, ruling 2 cases (i) and (ii): a missing record beside a `claim.json`, and an unmarked re-created record beside a `first-head.json`. Each answers 409 naming `writer-attempts/` and touches nothing. The calls are the owner Get, the authority Get and the one List.
    - `an_unclassifiable_target_is_never_collected`:
      - the authority Get unknown (`Fault::Before`) or refused: 503 `writer_authority_unavailable`;
      - garbage bytes, or a `disposable-v2` profile: 502 `writer_authority_invalid`;
      - the history List unknown: 503 `cloud_store_unavailable`; refused: 502 `cloud_store_failed`;
      - each touches nothing and makes only Gets and the one List.
    - `a_legacy_target_collects_as_before_but_for_one_history_listing`, ruling 2 case (iii): no record or an unmarked one, and no history.
      - The report is golden: the victim resumed, the pending set deleted, the orphan deleted, and both tombstones swept.
      - Every write and delete equals the legacy pass's.
      - The calls equal the legacy log `LEGACY_CALLS`, transformed only as described above. Its 46 calls were captured from the red scaffold, whose pass adds no call.
  - `server::cloud_backup::tests` (changed).
    - `retention_protects_authority_head_and_base_and_fails_closed`: its first collect (the authority Get refused) now expects the refusal, with the orphan still staging, the catalog bytes unchanged and the victim published. Its second collect still deletes the orphan, now asserted.
    - The two direct `delete_set` tests (`retention_and_deletion_wait_for_reader_pin_objects`, `a_reader_pin_racing_a_deletion_withdraws`) take their `Janitor` from `Sets::janitor`.
  - `server::backup_policy::s3_tests`, the runtime:
    - `disposable_writer_never_collects`: a disposable writer with a staging orphan made collectable at once (grace 0, which also bypasses validation), and retention omitted, false or true. `Runtime::collect` and the route both answer 409. Both stores are byte-identical, `last_collection` is null and the orphan is kept.
    - `disposable_runs_never_collect_or_drill`: retention on, grace 0 and a drill every run. A disposable writer's manual and scheduled runs publish (`set_id` present) with `collection` and `drill` null, and no object is lost. A legacy run over the same debris collects the orphan.
    - `a_plain_writer_never_collects_a_managed_target`: a legacy runtime whose target record is `disposable-v1`. 409 from the target's marker, nothing touched, and `last_collection` records the refusal.
    - `disposable_runtime_opens_only_a_fresh_attempt_directory`: an absent directory is created (through `open_attempt`) and an empty one used. A staging download, a `state.json` or an `installation-id` each refuses with `writer_archive_state_not_fresh` and is kept byte for byte. Legacy `open_with` still clears staging.
    - `disposable_backup_state_write_pauses_before_the_state_file_is_replaced` (part 1):
      - armed at the attempt's site, an update parks before `state.json` exists, with the state lock held; released, the file holds the change;
      - an update too large to encode, an update of a fenced runtime, and a legacy runtime's update never pause (`never_pauses` disarms, and so releases, any arrival and fails).
    - `a_legacy_collection_keeps_its_report_status_and_audit_bytes`, decision 24(h)'s golden report and audit bytes, at the runtime:
      - a legacy runtime with an audit log collects a staging orphan;
      - its report, its `last_collection` status and its one audit line equal goldens captured on `d7060fe3` (before slice B), with only `unix_ms` and the orphan's random id masked;
      - it is a regression guard: it passes on `d7060fe3`, where the goldens came from, and after (g). The Sets-level legacy golden above covers the store calls.
- **Red** (`d7060fe3` plus the scaffold and tests, `-- server::cloud_backup::tests server::backup_policy::s3_tests`; the quarantine file was then `src/server/cloud_backup/quarantine_tests.rs`): `test result: FAILED. 68 passed; 9 failed; 0 ignored; 0 measured; 3105 filtered out`.
  - `a_managed_target_is_never_collected`, `quarantine_tests.rs:233`: ``called `Result::unwrap_err()` on an `Ok` value: Collection { decision: None, deleted: ["20231114T221320Z-0000000000000003"], orphans_deleted: ["20231114T221320Z-0000000000000006"], resumed: ["20231114T221320Z-0000000000000001"], skipped: [], swept: ["20231114T221320Z-0000000000000004", "20231114T221320Z-0000000000000005"] ..``. Every kind of debris went.
  - `managed_writer_history_refuses_a_missing_or_unmarked_record`, `:268`: the same `Ok` for the `claim.json` case.
  - `an_unclassifiable_target_is_never_collected`, `:345`: `Ok`, having deleted `…03` and `…06` and swept `…04` and `…05`, with `failures: [Failure { set_id: "", code: "writer_authority_unavailable", ..`.
  - `a_legacy_target_collects_as_before_but_for_one_history_listing`, `:461`: `recorded false`. Left (the old pass): owner Get, catalog Get, authority Get, then the sets. Right: owner Get, authority Get, the List, catalog Get.
  - `retention_protects_authority_head_and_base_and_fails_closed`, `cloud_backup.rs:3050`: `Ok` with `orphans_deleted: ["20231114T221320Z-2d6ff92b79974a04"]` and the `writer_authority_unavailable` failure.
  - `disposable_writer_never_collects`, `backup_policy_s3_tests.rs:1097`: `Ok` with `orphans_deleted: ["20261202T140938Z-732804caa1e4e825"]`.
  - `disposable_runs_never_collect_or_drill`, `:1174`: the manual run's `collection` deleted the orphan, and its `drill` ran.
  - `a_plain_writer_never_collects_a_managed_target`, `:1209`: `Ok` with `orphans_deleted: ["20261202T140938Z-1d65fe730abf3017"]`.
  - `disposable_runtime_opens_only_a_fresh_attempt_directory`, `:1254`: `staging/fetch-1/database.vlite: opened`.
  - Part 1, separately (`d7060fe3` plus part 1 without the `reach` in `Runtime::update`; the site was already captured): `disposable_backup_state_write_pauses_before_the_state_file_is_replaced`, `backup_policy_s3_tests.rs:1131`: ``called `Result::unwrap()` on an `Err` value: "ha_fault_barrier_not_arrived: the armed barrier was not reached"``. The fresh-directory test, already changed to pass the identity, passed in that run; its red is the one above.
- **Green.** Same selector: 77 passed, 0 failed. It stayed 77/0 after `cargo fmt` and after moving the quarantine tests to `cloud_backup/tests/quarantine.rs`; rustfmt resolved the first layout's `#[path]` inside the inline `mod tests` differently from rustc.
- **Mutations, collector and runtime** (`Mg`). Run on `3bf2e1bc` through `mutate-multi.ps1`, a variant of `mutate.ps1` that applies several exact, unique replacements, possibly in several files, and restores and re-checks every file. Selector `server::cloud_backup::tests server::backup_policy server::writer_fence`: 200 tests run, 4 ignored. All 19 are killed. The design-level mutants are the coordinator's slice B row and ruling 2.

  | ID | Exact mutation | Result | Failing tests |
  |---|---|---|---|
  | Mg1 | Slice B row "retention-only gate": `Sets::collect` classifies only when `retention.enabled` (otherwise a plain `Janitor` from `read_authority`), `Runtime::collect` loses `refuse_collection`, and the continuation's collection guard is `policy.retention_enabled` alone | 196 passed, 4 failed | `a_managed_target_is_never_collected`, `disposable_writer_never_collects`, `disposable_runs_never_collect_or_drill`, `a_plain_writer_never_collects_a_managed_target` |
  | Mg2 | Slice B row "skip the marker": the record's `writer_profile` check is `is_some_and(\|_\| false)`, so only the caller's own fence gates | 198 passed, 2 failed | `a_managed_target_is_never_collected`, `a_plain_writer_never_collects_a_managed_target` |
  | Mg3 | Slice B row "route gated but direct collector not": `Sets::collect` takes a plain `Janitor`, `Runtime::collect` loses its refusal, the route `collect` refuses instead, and the continuation's guard is dropped | 193 passed, 7 failed | `disposable_writer_never_collects` (the direct `Runtime::collect`), `disposable_runs_never_collect_or_drill`, `a_plain_writer_never_collects_a_managed_target`, and all four quarantine tests |
  | Mg4 | Slice B row "delete gated but DeletePending/mark allowed": the pass takes a plain `Janitor`, and only `delete_set` classifies | 195 passed, 5 failed | `a_plain_writer_never_collects_a_managed_target` and all four quarantine tests (the pending set finished, the tombstones swept and marked) |
  | Mg5 | Ruling 2 "skip the probe for an unmarked record": the listing runs only when the record is missing | 198 passed, 2 failed | `managed_writer_history_refuses_a_missing_or_unmarked_record`, `a_legacy_target_collects_as_before_but_for_one_history_listing` |
  | Mg6 | Ruling 2 "treat a List error as empty": `list_page(..).map_or(true, \|page\| page.names.is_empty())` | 199 passed, 1 failed | `an_unclassifiable_target_is_never_collected` |
  | Mg7 | The classification after `catalog()` (which can create it) | 196 passed, 4 failed | `a_managed_target_is_never_collected` (the catalog-less case created one), `managed_writer_history_..`, `a_legacy_target_..` (the call order), `a_plain_writer_..` |
  | Mg8 | Ruling 1 reverted: an unreadable record is legacy (`read_authority().ok().flatten()`) | 198 passed, 2 failed | `an_unclassifiable_target_is_never_collected`, `retention_protects_authority_head_and_base_and_fails_closed` |
  | Mg9 | The continuation's collection guard removed (`policy.retention_enabled`) | 199 passed, 1 failed | `disposable_runs_never_collect_or_drill` |
  | Mg10 | The continuation's drill guard removed | 199 passed, 1 failed | `disposable_runs_never_collect_or_drill` |
  | Mg11 | `Runtime::collect`'s `refuse_collection` removed: the target's marker still refuses, but a collection is recorded | 199 passed, 1 failed | `disposable_writer_never_collects` (`last_collection` not null) |
  | Mg12 | `open_attempt_with` removes the staging directory before its freshness check | 199 passed, 1 failed | `disposable_runtime_opens_only_a_fresh_attempt_directory` |
  | Mg13 | The freshness check removed (`if false && ..`) | 199 passed, 1 failed | `disposable_runtime_opens_only_a_fresh_attempt_directory` |
  | Mg14 | The probe lists `writer-attempts/` without the target prefix | 197 passed, 3 failed | `managed_writer_history_..`, `a_legacy_target_..`, `an_unclassifiable_target_..` |
  | Mg15 | `WRITER_ATTEMPTS` renamed `writer-attempt/`, for the probe and the first-head name together | 194 passed, 6 failed | `managed_writer_history_..`, `a_legacy_target_..`, `an_unclassifiable_target_..`, `first_head_name_is_the_attempt_namespace_of_its_epoch`, `disposable_first_head_is_published_before_the_latch_opens`, `disposable_first_head_is_the_first_cut_at_the_claims_base` |
  | Mg16 | The head and base protection dropped (`.take(0)`) | 199 passed, 1 failed | `retention_protects_authority_head_and_base_and_fails_closed` |
  | Mg17 | `refuse_collection` inverted: legacy runtimes refuse | 190 passed, 10 failed | `disposable_writer_never_collects`, `a_plain_writer_..`, and 8 legacy `backup_policy::tests` collection tests |
  | Mg18 | The probe removed (`if false && ..`) | 197 passed, 3 failed | `managed_writer_history_..`, `a_legacy_target_..`, `an_unclassifiable_target_..` |
  | Mg19 | The continuation's guard inverted (`&& disposable`) | 197 passed, 3 failed | `disposable_runs_never_collect_or_drill` (its legacy contrast run), `a_panic_after_publication_counts_the_published_run_once`, `retention_keeps_newest_and_pinned_sets` |

  - Not run, and why:
    - `writer_profile.is_some()` against `== Some(WriterProfile::DisposableV1)` is equivalent, because the enum has one variant.
    - Bounding the probe at 1 rather than more names is not observable through `Memory`, which lists everything either way.
    - The slice B row's "TempDir retained only on success" and "segment/index upload missing from the work registry" belong to B2 (ruling 3).
- **Mutations, part 1** (`Pa`). Run on `bfffc7e5`, selector `server::backup_policy` (69 tests run, 1 ignored). All 7 are killed by part 1's two tests.

  | ID | Exact mutation | Result | Failing test and message |
  |---|---|---|---|
  | Pa1 | The `reach` after `write_atomic` | 68 passed, 1 failed | `disposable_backup_state_write_..`: `state.json was replaced before the barrier` |
  | Pa2 | The `reach` before the fenced guard | 68 passed, 1 failed | the same test: `BeforeBackupStateWrite paused at Site { tenant: "runtime", attempt: "9b9b..9b", epoch: 1, request: None }` (the fenced update) |
  | Pa3 | The `reach` after the change, before the encode | 68 passed, 1 failed | the same test and message (the update too large to encode) |
  | Pa4 | `open_attempt` captures no site | 68 passed, 1 failed | the same test: `ha_fault_barrier_not_arrived` |
  | Pa5 | The site captured with a request id (`barrier_site(Some("state"))`) | 68 passed, 1 failed | the same test: `ha_fault_barrier_not_arrived` |
  | Pa6 | The freshness check removed | 68 passed, 1 failed | `disposable_runtime_opens_only_a_fresh_attempt_directory` |
  | Pa7 | Staging removed before the freshness check | 68 passed, 1 failed | `disposable_runtime_opens_only_a_fresh_attempt_directory` |
- **Validation.**
  - Part 1, at `bfffc7e5`:
    - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass.
    - `cargo check --locked --features server --lib` and `--features "server ha-fault-barriers" --lib` both finish with no warning.
    - `cargo test --locked --features server --lib --no-fail-fast`: 3166 passed, 0 failed, 10 ignored. That is `d7060fe3`'s 3164 plus the fresh-directory and backup-state tests.
    - `python tests/api_reference.py`: OK, 952 items, unchanged. `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged. `python tests/graph_build_boundary.py`: OK.
  - Part 2, at `260bd715` (this section's code commit; the commit after it only adds this block):
    - `cargo fmt --check` and the same clippy pass. Both `cargo check` builds finish with no warning.
    - Full lib: 3174 passed, 0 failed, 10 ignored. That is part 1's 3166 plus 8 new: the four quarantine tests, the three runtime collection tests and the runtime golden.
    - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 271 passed, 0 failed, 5 ignored.
    - `cargo test --locked --features server,mcp --test graph_surface_parity`: 7 passed, 0 failed, with the approved REG-008 entries for the collect route.
    - The three Python checks: unchanged (952 items; 69 method/actions across 58 paths; OK). The 409 is a documented response, not a new route or API item.
  - The runtime golden is a true regression guard: on `d7060fe3` (before slice B) with only the test and its helpers added, `a_legacy_collection_keeps_its_report_status_and_audit_bytes` passes (1 passed, 3174 filtered out).
  - `cloud_backup.rs`, the quarantine tests, `writer_first_head.rs`, `openapi.json` and `graph_surface_parity.rs` are byte-identical between `3bf2e1bc` and `260bd715` (`git diff --stat` is empty), so Mg1-Mg19 ran against the collector code that ships.

## Hook item 5: the harness's archive poll (coordinator decision 22(d), S2d routing)

- **Base.** `df3a8aeb`: slice (g) part 2 with its validation block.
- **Source.**
  - The coordinator's routing of two 22(d) hook placements in S3's files. Item 5 is `poll_ha_archive` in `backup_policy.rs` plus its poll in the `ops.rs` run loop:
    - the guards come before the consume, so a busy runtime leaves the trigger pending;
    - errors go through the existing archive error path;
    - nothing runs under the ops or database lock;
    - the run loop breaks only when something is due, so the poll must run on every wake (500 ms or less) while a control is active.
  - `dd009-s7-hook-core.md`, "Owner-applied wiring" item 5 (its unapplied snippet).
  - The coordinator approved this design: a spawned cycle like `start_claimed`, consecutive identical control errors recorded once, and an injected trigger in tests.
  - The other placement, `before-backup-state-write`, shipped in (g) part 1.
- **Decision.**
  - **The trigger source.** `ArchiveTrigger::consume(&Site) -> Result<bool, String>` takes the trigger pending at the attempt's site, once.
    - `barrier::control::Control` implements it with `consume_archive_trigger`.
    - Tests stand in for the control through `Runtime::with_trigger`, which is test-only. The process-wide control (`control::active()`) is set only by `control::start()` from `VLITE_HA_CONTROL`, which fails closed off Unix, so the test binary cannot bind one.
    - The trait, the stand-in and the dedupe field compile only for tests and the `ha-fault-barriers` feature.
  - **Who polls.** `Runtime::polls_ha_archive` holds only for a runtime with a barrier site (a disposable writer attempt's runtime, from `open_attempt`) and with a trigger (an active control or a stand-in). A legacy runtime, or any runtime without a control, never polls.
  - **The poll.** `Runtime::poll_ha_archive(self: &Arc<Self>, &Handle) -> bool` takes the runtime's active guard (`enter`) and its run slot (`try_busy`) before it consumes. So a closed or busy runtime leaves the trigger pending for a later poll.
    - Consumed: the poll hands the run slot (`Busy::hand_over`) and the active guard to `spawn_claimed(.., archive = true)`. That is the thread `start_claimed` uses for a scheduled archive checkpoint, factored out of it.
      - The cycle is the ordinary `archive_cycle`, with its own admission and fence checks, and it records its own outcome.
      - Before the first baseline it publishes that baseline (the position is unknown, so it snapshots), and the latch opens only on its confirmed receipt.
      - It holds the run slot until it ends.
    - Nothing pending: nothing happens.
    - A control error: the slot is released and `ha_control_failed` takes `archive_failed`. That is the archive cycle's own error arm, factored out of it: a counted archive run and failure, the archive's last error, the `cloud_backup_archive_failed` audit event and log line.
      - An error equal to the previous poll's is not recorded again, because a poisoned control fails every poll.
      - Any successful consume clears that memory.
  - **The ops worker.** After every `wait_timeout` wake, `run_loop` asks `ha_archive_poll(&inner)` for the cloud runtime and handle when the runtime polls. It never does so once the worker is stopped.
    - The inner loop breaks with the pair as a fourth element. The outer loop calls `poll_ha_archive` after the ops lock is released, beside `start_claimed`. The worker never holds the database lock there.
    - The wait is at most 500 ms, so with a control active the worker polls at least that often, due work or not.
    - Ordinary builds: `ha_archive_poll` is `None` and `poll_ha_archive` is a no-op. With no polling runtime, the loop is unchanged.
  - **Why a spawned cycle.** The worker never blocks on a long upload or on a cycle parked at a barrier (`before-head-cas`, `after-upload-before-response`, `after-first-head-before-ready`, `before-backup-state-write`). `Runtime::shutdown` waits for the cycle a bounded time, and `Ops::shutdown` joins only the worker.
  - **Refactors.** `start_claimed` keeps its claim handling and calls `spawn_claimed`; `archive_cycle`'s error arm calls `archive_failed`. Both are behavior-preserving.
- **For S2d and the harness.** Nothing to wire: `open_attempt` captures the site.
  - The control's `start` and the attempt's `announce_attempt` (hook core items 2 and 3) must run before the runtime polls. Otherwise each poll fails `attempt_mismatch`, recorded once.
  - An `archive-trigger` is consumed by the next poll (within 500 ms) of an idle runtime, and the control journals `archive_trigger_consumed`. A busy runtime keeps the trigger pending.
  - The outcome appears in `status.archive` (`GET /v1/admin/cloud-backup`, decision 12c) and at the authority.
- **Not covered in this binary.** The `Control` adapter and `trigger`'s `control::active()` arm run only with a real control, which only the S7 harness binds (A01, on Unix). A mutant that never consults the real control cannot be killed here.
- **Scaffold for the red stage.** Real: the trait and its `Control` adapter, the stand-in and dedupe fields, `with_trigger`, and the test-only `Ops::lock_free` (`Ops::stopped` came after green, with the worker test's stop check). Stubbed: `polls_ha_archive` and `poll_ha_archive` returned false, and `run_loop` was unchanged.
- **Tests** (new, `server::backup_policy::s3_tests`). A stand-in `Trigger` records every consume: its site and, through the test-only `Ops::lock_free` and `Ops::stopped`, whether the ops worker's lock and the database lock were free and whether the worker was already stopped. `attempt_runtime` builds the runtime S2d builds (`open_attempt`) on the env's stores, configured at the current time so nothing is due for a minute.
  - `disposable_archive_trigger_runs_one_real_archive_cycle`:
    - an idle poll consults the trigger and starts nothing;
    - a fired trigger is consumed once;
    - parked at `after-first-head-before-ready`, the triggered cycle holds the run slot (`cloud_backup_busy`), a poll does not consult the trigger, and the latch is closed;
    - released, the first baseline is at C0, the latch opens and one archive run is counted;
    - the next poll finds nothing; every consume was at the attempt's site;
    - an attempt runtime without a control does not poll, and a legacy runtime with a fired stand-in never consults it.
  - `a_busy_or_closed_runtime_leaves_the_archive_trigger_pending`: while the test holds the run slot, the trigger is not consulted and stays pending; a later poll consumes it and the cycle publishes; after `shutdown` a fired trigger is never consumed.
  - `a_control_error_takes_the_archive_error_path_once`:
    - a poisoned-control error counts one archive failure with code `ha_control_failed` and its message, and logs one `cloud_backup_archive_failed`; the run slot is free;
    - the same error again records nothing;
    - a different error records one more;
    - a successful poll then runs the still-pending trigger;
    - after it, a repeat of the last error is recorded again.
  - `the_ops_worker_polls_the_archive_trigger_on_every_wake_outside_its_locks`:
    - through the real worker (`configure_cloud`), with nothing due, at least three polls happen within 10 s;
    - no scheduled archive was claimed (`status.archive` is null);
    - a fired trigger is consumed by the worker and its cycle opens the latch;
    - every consume was at the attempt's site with both locks free;
    - stopped (`Ops::shutdown`) 100 ms after an idle poll, while it waits for the next wake, the worker polls no more. `Service::close` stops the worker before the archive runtime, so a late poll could otherwise start a cycle during shutdown. Ten repeated runs of the four tests all passed.
- **Red** (`df3a8aeb` plus the scaffold and tests; the four tests by name): `test result: FAILED. 0 passed; 4 failed`.
  - `disposable_archive_trigger_runs_one_real_archive_cycle`, `backup_policy_s3_tests.rs:1572`: `the trigger was not consumed`.
  - `a_busy_or_closed_runtime_leaves_the_archive_trigger_pending`, `:1620`: `a later poll did not consume it`.
  - `a_control_error_takes_the_archive_error_path_once`, `:1669`: `assertion left == right failed: null`, left `(0, 0)`, right `(1, 1)`. No failure was recorded or logged.
  - `the_ops_worker_polls_the_archive_trigger_on_every_wake_outside_its_locks`, `:1713`, after 10 s: `fewer than three idle polls`.
  - After green, the first test gained the parked-cycle and no-control checks; its red is shown again by `S0` below, which puts the scaffold's stubs back. The worker test gained its stop check after its scaffold failure point, which is unchanged.
- **Green.** The four tests: 4 passed, 0 failed (2.8 s with the final tests). Selectors `server::backup_policy server::ops server::cloud_backup server::writer_fence server::writer_authority`: 277 passed, 0 failed, 5 ignored.
- **Mutations** (`Mi`). Run through `mutate-multi.ps1` in two lanes (two worktrees with separate target directories), selector `server::backup_policy server::ops`: 80 tests run, 1 ignored. All 18 are killed.
  - The worker test gained its stop check after the first run, and `Mi13`, `Mi14`, `Mi15` and `Mi18` ran again on the final tests. The others ran on the earlier tests, whose assertions the final tests all keep.
  - `S0` puts the scaffold's runtime stubs back (`polls_ha_archive` false; `poll_ha_archive` returns false first) to show the red of the strengthened first test: 0 passed, 1 failed, `disposable_archive_trigger_runs_one_real_archive_cycle`: `the trigger was not consumed`.

  | ID | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|
  | Mi1 | The consume moved before the active and busy guards | 78 passed, 2 failed | `a_busy_or_closed_..`: `trigger.pending()` (consumed while busy, then lost); `disposable_archive_trigger_..`: four consumes, not three (the poll during the parked cycle consumed) |
  | Mi2 | No run slot taken: `let busy = Busy(&self.busy);` without the swap | 78 passed, 2 failed | `disposable_archive_trigger_..`: the slot was free while the cycle was parked (`expected an error`); `a_busy_or_closed_..`: `consumed while busy` |
  | Mi3 | No active guard: the count taken without the shutdown check | 79 passed, 1 failed | `a_busy_or_closed_..`: `consumed after shutdown` |
  | Mi4 | A consumed trigger starts no cycle | 76 passed, 4 failed | all four: `no archive cycle was started`, `ha_fault_barrier_not_arrived`, `the trigger never published the first baseline` |
  | Mi5 | The run slot released before the cycle runs (`drop(busy)` for `hand_over`) | 79 passed, 1 failed | `disposable_archive_trigger_..`: the slot was free while the cycle was parked (`expected an error`) |
  | Mi6 | A control error discarded | 79 passed, 1 failed | `a_control_error_..`: left `(0, 0)`, right `(1, 1)` |
  | Mi7 | Every control error recorded (`if true`) | 79 passed, 1 failed | `a_control_error_..`: `the repeated error was recorded`, left `(2, 2)` |
  | Mi8 | The last error kept across a successful consume | 79 passed, 1 failed | `a_control_error_..`: `the error after a success`, left `(2, 2)`, right `(3, 3)` |
  | Mi9 | Any error after any error taken as a repeat (`last.is_some()`) | 79 passed, 1 failed | `a_control_error_..`: left `(1, 1)`, right `(2, 2)` |
  | Mi10 | `polls_ha_archive` without the site check | 79 passed, 1 failed | `disposable_archive_trigger_..`: `!legacy.polls_ha_archive()` |
  | Mi11 | `polls_ha_archive` without the trigger check | 79 passed, 1 failed | `disposable_archive_trigger_..`: `!plain.polls_ha_archive()` |
  | Mi12 | The worker polls only when something is due | 79 passed, 1 failed | `the_ops_worker_..`: `fewer than three idle polls` |
  | Mi13 | The poll run inside the inner loop, under the ops lock | 79 passed, 1 failed | `the_ops_worker_..`: consumes with `ops_free: false` |
  | Mi14 | The poll run under the database lock (`with_database`) | 79 passed, 1 failed | `the_ops_worker_..`: consumes with `database_free: false` |
  | Mi15 | The trigger consumed at another site (request `poll`) | 78 passed, 2 failed | `disposable_archive_trigger_..` and `the_ops_worker_..`: consumes at `request: Some("poll")` |
  | Mi16 | The run slot kept after an idle poll | 78 passed, 2 failed | `disposable_archive_trigger_..`: `the trigger was not consumed`; `the_ops_worker_..`: `fewer than three idle polls` |
  | Mi17 | The run slot kept after a control error | 79 passed, 1 failed | `a_control_error_..`: `the run slot was kept: .. cloud_backup_busy` |
  | Mi18 | `ha_archive_poll` without its `stopped` check | first run: 80 passed (no test observed it); final tests: 79 passed, 1 failed | `the_ops_worker_..`: `a stopped worker polled` |

  - Not run: a mutant in the `Control` adapter or `trigger`'s `control::active()` arm (see "Not covered in this binary").
- **Validation**, at `175d6e5d`. This section's code commit is `4b818ac9`; `175d6e5d` adds only the OpenAPI edit below, and the commit after it only adds the validation blocks.
  - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass. Both `cargo check` builds (`--features server --lib`, `--features "server ha-fault-barriers" --lib`) finish with no warning.
  - Full lib: 3178 passed, 0 failed, 10 ignored. That is (g) part 2's 3174 plus the four poll tests.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 275 passed, 0 failed, 5 ignored (part 2's 271 plus the four).
  - `graph_surface_parity`: 7 passed, 0 failed. The three Python checks: unchanged (952 items; 69 method/actions across 58 paths; OK).
  - Clippy 1.100 first failed with `type_complexity` on the stand-in's `locks` field, `Option<(Weak<ops::Ops>, Weak<RwLock<Option<Database>>>)>`. It became `struct Locks { ops, database }`, folded into `4b818ac9`. That fixup changes only `backup_policy_s3_tests.rs` (`git diff --stat 5f9b6173 4b818ac9`), so `Mi1`-`Mi18`, which ran before it, mutated exactly the production code that ships. Before the fixup the same full-lib, legacy and parity counts passed.

## OpenAPI: the drill and restore refusal codes (REG-008; coordinator approval, 2026-12-02)

- **Change.** The 409 lists of `POST /v1/admin/cloud-backup/sets/{id}/drill` and `POST .../restore` now name `cloud_backup_drill_disabled` and `cloud_backup_restore_disabled`. A DD-009 disposable writer answers them (decision 12b and slice (c), `Handle::refuse_disposable`). `docs/HA-ACA.md` already lists both codes (slice (g)). No route, schema or API item changes.
- **REG-008.** Two more `APPROVED_OPENAPI_ADDITION_EDITS` entries in `tests/graph_surface_parity.rs`, each matching once in the approved cloud-backup additions.
  - Red, with the two entries removed: `reg008_served_openapi_matches_baseline_except_approved_additions` FAILED: `served /openapi.json differs from the baseline capture beyond the approved additions (first difference at line 76 after removing them)`. 6 passed, 1 failed.
  - Green: `cargo test --locked --features server,mcp --test graph_surface_parity`: 7 passed, 0 failed.
- **Validation.** Commit `175d6e5d`, validated with hook item 5 above (same run and counts). `openapi.json` is compiled into the lib (`include_str!`), so the full lib ran with it.

## (e) The archived position becomes unknown, and only a new confirmed snapshot recovers it (design 3.3 and 4.1-4.2; coordinator approval, 2026-12-02)

- **Base.** `e3099754`: HA `f99c4ad3` (batch 16, which carries (g) part 2) merged into `a37b97ce`, as the coordinator asked. The merge validated green before any (e) change: full lib 3224 passed, 0 failed, 10 ignored; legacy selectors 294/0/5; `graph_surface_parity` 7/0; the three Python checks unchanged.
- **Source.**
  - Design 3.3: "An unresolved head outcome, identity/hash inconsistency or inability to establish the required current position marks usable position unknown and refuses new writes." Recovery is only a new confirmed snapshot by the same live claimant, and periodic ownership recheck cannot clear it. A definite archive upload refusal keeps the confirmed position and consumes only the remaining budget.
  - The design's error table (3.4) names `writer_authority_unresolved` and `cloud_set_corrupt` as underlying causes of `writer_archive_position_unknown`.
  - Coordinator condition 5: periodic recheck, cached status or counters, or a late receipt never open or reopen the latch, and an unknown position refuses.
  - The coordinator approved the slice as proposed, plus a legacy wire pin for the `cloud_backup.rs` line, rows 10, 11 and 305, and these mutants: each unknown trigger removed, each keep case flipped to unknown, and the `Api`-variant line reverted.
- **Finding.** Through (d), only an indeterminate engine append, a diverged cut, an inconsistent receipt and a first-head conflict made the position unknown. The runtime's HA paths failed the run but kept the confirmed position when:
  - a head CAS outcome was unresolved, though the head may have landed;
  - a head CAS was confirmed but its receipt was never applied: the snapshot's selected-head check, a resolve error, or a refused confirmation such as an ownership read that fails;
  - the head named no intact archive before a checkpoint. Such a writer failed every checkpoint while its position stayed known, so `needs_snapshot` never took the snapshot that would recover it;
  - a lost CAS observed a head that had moved elsewhere.
  - Also, `publish_ha` answered `Authority(Unresolved)` both for an unresolved head CAS and for a set record whose commit it could not confirm, which never tries the CAS.
- **Decision.** Four triggers in the runtime (`backup_policy.rs`) make a disposable writer's archived position unknown. Each mark goes through `WriterFence::mark_archive_unknown` or `archive_head_moved`, which are no-ops for every other writer, and logs `writer_archive_position_unknown` with its reason when the position was known.
  - **U1, `head_unresolved`.** `AuthorityError::Unresolved` from `publish_ha` or `append_checkpoint_ha` (`Handle::head_outcome`): the CAS may have landed, and its readback could not show whether it did.
  - **U2, `receipt_unapplied`.** Once `publish_ha` or `append_checkpoint_ha` returned its confirmed CAS, any failure before the receipt is applied: for a snapshot, the selected-head check (`resolve_ha_baseline` and the set filter) or `confirm_snapshot`; for a checkpoint, `confirm_checkpoint`. The authority then names a head the fence has not confirmed.
  - **U3, `archive_head_unusable`.** Before a checkpoint, the head names no intact archive: `cloud_set_corrupt` from `resolve_ha_baseline` or `open_archive_ha`, or no head at all (`pitr_baseline_missing`; while the writer still owns the record, only an out-of-band rollback can do that). The next archive cycle then takes a snapshot. Since CR-S5-8 (batch 32), `cloud_set_corrupt` also covers a head whose Published record is over the metadata bound; see "CR-S5-8" at the end of this section.
  - **U4, `head_moved`.** A lost CAS (`HeadMoved`) whose observed head's sequence is not the archived position (`Admission::head_moved`). That includes the CAS's own head read back under another revision (row 11): a head that resembles the CAS is not its confirmation. The comparison is by sequence, because another set at the archived sequence archives exactly the same frames, so the budget (C - H, B_C - B_H) is unchanged.
  - **Kept.**
    - Definite failures before the CAS: an upload refusal (`cloud_store_failed`), a set record whose commit could not be confirmed, a manifest that cannot be read, a policy change, busy.
    - A lost CAS whose head is still at the archived sequence: a provisioning hold that rewrote the same record (`AuthorityStore::barrier`), or a `Fault::Before` write that the readback shows was not applied. Both answer `writer_rebase_required`, and the position and the remaining budget stay. If such a write lands later, it can only advance the head, which the next checkpoint cut detects (`archive_diverged`, slice (d)).
  - **`publish_ha`.** Its unconfirmed set-record commit now returns `ApiError::from(AuthorityError::Unresolved)` through the `Api` variant: the same 503 `writer_authority_unresolved` with the same message. So `Authority(Unresolved)` means exactly an unresolved head CAS. The bytes are pinned for a legacy HA writer.
  - **Recovery.** Only `confirm_snapshot` of a cut taken after the mark makes an unknown position known again, as in (c) and (d). It now logs `writer_archive_position_recovered` (design 3.4 asks for each transition into refusal and recovery to be logged). Rechecks, cached status and late receipts (a stale cut, slice (c)) never do.
  - Before the first baseline a mark changes nothing observable: data answers `writer_archive_not_ready` whatever the position, and the latch still needs this attempt's own confirmed receipt.
- **Scaffold for the red stage.** `backup_policy::tests::setup_ha` became `pub(super)`, for the legacy wire pin. Nothing else: the tests use existing APIs.
- **Tests** (new, `server::backup_policy::s3_tests`; each environment has its own attempt nonce, 0x42-0x4f, 0x56-0x59, 0x5b, 0x5d-0x5f, so its log events are its own).
  - `disposable_unresolved_head_refuses_writes_until_a_new_confirmed_snapshot` (design 4.2 row 305; U1), through the router, for a checkpoint and for a snapshot. After a baseline and one write:
    - the head CAS lands and its readback cannot be read: the run answers `writer_authority_unresolved`, which is also the run's recorded error; the store holds the new head;
    - the status is then overwritten to look healthy (`published` 99, no errors, the landed set as baseline and checkpoint), and the real periodic recheck loop (`recheck_for_measurement`) completes at least three successful checks; the fence is Serving;
    - a tenant `PUT` and `/ready` still answer 503 `writer_archive_position_unknown`, a tenant read answers 200, and nothing commits;
    - the owner's archive cycle takes a new snapshot at the current sequence, and the `PUT` is admitted (204);
    - the attempt's log holds exactly `writer_archive_position_unknown` (reason `head_unresolved`) and then `writer_archive_position_recovered`.
  - `disposable_unconfirmed_set_record_keeps_the_archived_position` (U1's precision): a snapshot whose set record commit and its resolving read both have unknown outcomes answers `writer_authority_unresolved`, the head is unchanged, the position stays known, a write is admitted, and no unknown event is logged.
  - `a_legacy_unconfirmed_set_record_answers_the_same_bytes` (the coordinator's wire pin), on the legacy HA fixture through the router: `POST /v1/admin/cloud-backup/run` answers 503 with exactly `{"error":{"code":"writer_authority_unresolved","message":"the writer authority update could not be confirmed"}}`, the status records the same code and message, and the authority record and ETag are unchanged.
  - `disposable_confirmed_head_without_its_receipt_makes_the_position_unknown` (U2). The first authority read after the CAS is refused: in a snapshot's selected-head check, in a snapshot's confirmation, and in a checkpoint's confirmation. Each run answers `writer_authority_unavailable`, with the new head landed. After a successful recheck the fence is Serving, yet the position is unknown, and only a new snapshot recovers it (reason `receipt_unapplied`).
  - `disposable_unusable_archived_head_makes_the_position_unknown` (U3):
    - a corrupt manifest at the head: `cloud_set_corrupt`, unknown, and the next cycle takes a new snapshot;
    - a head rolled back to `recovering` with no head under the same writer: `pitr_baseline_missing`, unknown, recovered the same way (reason `archive_head_unusable` both times);
    - a manifest read refused once: `cloud_store_failed`, the position stays known, and the next checkpoint extends the same set.
  - `disposable_lost_head_cas_keeps_the_position_only_at_an_unmoved_head` (U4 and its keep case; design 4.1 row 11 after the baseline), for a checkpoint and for a snapshot, on a 2-commit budget:
    - a hold during the CAS: `writer_rebase_required`, the head unchanged, the position known, one more write fits and the next is refused (`UnarchivedBudgetExceeded`);
    - the same writer's head moved to the next sequence during the CAS: `writer_rebase_required`, unknown (`head_moved`), recovered by a new snapshot;
    - the CAS's own head read back under another revision: `writer_rebase_required`, unknown (`head_moved`), recovered by a new snapshot.
  - `disposable_upload_refusal_keeps_the_position_and_the_remaining_budget` (design 4.2 row 306), for a checkpoint and for a snapshot, on a 3-commit budget: an object upload refused answers `cloud_store_failed` with the head unchanged; the position stays known; two more writes fit and the third is refused; the next checkpoint lands at C0+3 and releases exactly its cut, so the write fits again.
  - `disposable_unconfirmed_first_publications_never_open_the_latch` (design 4.1 rows 5, 6, 10 and 11, before any baseline). Each case answers its own error and keeps the latch closed (`writer_archive_not_ready`, `ready()` false), and the next run publishes a new set that opens it:
    - an object's readback differs: `cloud_object_mismatch` (row 5);
    - the manifest's readback differs: `cloud_set_corrupt` (row 6);
    - the head CAS is not applied: `writer_rebase_required` (row 10);
    - the head CAS lands and cannot be read back: `writer_authority_unresolved`, though the store holds the head (row 10);
    - the head reads back under another revision: `writer_rebase_required`, though the store holds a head that matches (row 11).
- **Red** (`e3099754` plus the scaffold and the eight tests, by name): `test result: FAILED. 4 passed; 4 failed`.
  - `disposable_unresolved_head_refuses_writes_until_a_new_confirmed_snapshot`, checkpoint leg: `assertion left == right failed: false`, left `(204, None)`, right `(503, Some("writer_archive_position_unknown"))`. The tenant `PUT` committed after the unresolved head. Everything before it held: the code, the landed head, the recorded cause and the rechecks.
  - `disposable_confirmed_head_without_its_receipt_makes_the_position_unknown`: `snapshot true, authority reads passed 0`, left `None`, right `Some("writer_archive_position_unknown")`.
  - `disposable_unusable_archived_head_makes_the_position_unknown`: `a corrupt manifest at the head`, left `None`, right `Some("writer_archive_position_unknown")`; the run had answered `cloud_set_corrupt`.
  - `disposable_lost_head_cas_keeps_the_position_only_at_an_unmoved_head`: `a moved head, snapshot false`, left `None`, right `Some("writer_archive_position_unknown")`; its hold leg had passed.
  - The four that pass are guards, not failing-first evidence: the unconfirmed set record keeps the position, the legacy bytes (the literal is the pre-change body), the upload refusal keeps the position, and no first publication opens the latch. The mutations below show what each pins.
  - One expectation was then corrected in the test itself: an admitted vector `PUT` answers 204, not 200 (the recovery leg's check).
- **Green.** The eight tests: 8 passed. Selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction server::ops server::group_commit`: 322 passed, 0 failed, 7 ignored.
- **Mutations** (`Me`). Run on `378e8bb0` through `mutate-multi.ps1` in two lanes (two worktrees with separate target directories), selector `server::backup_policy server::writer_fence server::cloud_backup`: 245 tests run, 5 ignored. All 15 are killed. The coordinator's set maps onto them: the four triggers removed (`Me1`-`Me3` for U1, `Me4` and `Me5` for U2, `Me6` and `Me7` for U3, `Me9` for U4); each keep case flipped to unknown (a definite refusal before the CAS: `Me8`, `Me11`, `Me12`; a conflict with H unchanged: `Me10`, `Me11`, `Me12`); and the `Api`-variant line reverted (`Me13`, and `Me14` for its legacy bytes). Test names are shortened to their distinctive part.

  | ID | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|
  | Me1 | `head_outcome`'s `Unresolved` arm marks nothing | 244 passed, 1 failed | `disposable_unresolved_head_..`, checkpoint leg: `false`, left `(204, None)`, right `(503, Some("writer_archive_position_unknown"))` |
  | Me2 | The snapshot path maps `publish_ha`'s error with `ha_error` alone (no `head_outcome`) | 243 passed, 2 failed | `disposable_unresolved_head_..`, snapshot leg (`true`), left `(204, None)`; `disposable_lost_head_cas_..`: `a moved head, snapshot true`, left `None`, right `Some("writer_archive_position_unknown")` |
  | Me3 | The checkpoint path maps `append_checkpoint_ha`'s error with `ha_error` alone | 243 passed, 2 failed | `disposable_unresolved_head_..` (`false`), left `(204, None)`; `disposable_lost_head_cas_..`: `a moved head, snapshot false`, left `None` |
  | Me4 | A snapshot's failure after its confirmed CAS marks nothing (`receipt_unapplied` removed) | 244 passed, 1 failed | `disposable_confirmed_head_without_..`: `snapshot true, authority reads passed 0`, left `None`, right `Some("writer_archive_position_unknown")` |
  | Me5 | A checkpoint's failed `confirm_checkpoint` marks nothing | 244 passed, 1 failed | `disposable_confirmed_head_without_..`: `snapshot false, authority reads passed 0`, left `None` |
  | Me6 | U3 never marks (`&& false`) | 244 passed, 1 failed | `disposable_unusable_archived_head_..`: `a corrupt manifest at the head`, left `None` |
  | Me7 | U3 marks `cloud_set_corrupt` only, not `pitr_baseline_missing` | 244 passed, 1 failed | `disposable_unusable_archived_head_..`: `a head rolled back`, left `None` |
  | Me8 | U3 marks on any error (`!error.code.is_empty()`) | 244 passed, 1 failed | `disposable_unusable_archived_head_..`: `an unreadable manifest: writer_archive_position_unknown ..`: a definite read refusal must keep the position |
  | Me9 | `Admission::head_moved` never marks (`false`) | 244 passed, 1 failed | `disposable_lost_head_cas_..`: `a moved head, snapshot false`, left `None` |
  | Me10 | `head_moved` sees every head as moved (`.is_some_and(\|_\| false)`) | 244 passed, 1 failed | `disposable_lost_head_cas_..`: `a hold: writer_archive_position_unknown ..` |
  | Me11 | The snapshot path marks unknown on every `publish_ha` error | 242 passed, 3 failed | `disposable_unconfirmed_set_record_..`: `an unconfirmed set record: writer_archive_position_unknown ..`; `disposable_upload_refusal_..`: `a refused upload: ..`; `disposable_lost_head_cas_..`: `a hold: ..` |
  | Me12 | The checkpoint path marks unknown on every `append_checkpoint_ha` error | 243 passed, 2 failed | `disposable_lost_head_cas_..`: `a hold: ..`; `disposable_upload_refusal_..`: `a refused upload: ..` |
  | Me13 | The `Api`-variant line reverted to `Err(AuthorityError::Unresolved.into())` | 244 passed, 1 failed | `disposable_unconfirmed_set_record_..`: `an unconfirmed set record: writer_archive_position_unknown ..` |
  | Me14 | The line answers `unresolved("the set record commit could not be confirmed")` (503 `cloud_store_unavailable`) | 243 passed, 2 failed | `a_legacy_unconfirmed_set_record_..`: left `{"error":{"code":"cloud_store_unavailable","message":"the set record commit could not be confirmed"}}`, right `{"error":{"code":"writer_authority_unresolved","message":"the writer authority update could not be confirmed"}}`; `disposable_unconfirmed_set_record_..`: left `"cloud_store_unavailable"` |
  | Me15 | No `writer_archive_position_recovered` event | 244 passed, 1 failed | `disposable_unresolved_head_..`: left `["writer_archive_position_unknown"]`, right `["writer_archive_position_unknown", "writer_archive_position_recovered"]` |

- **Validation**, at the merge `9e33be5c`: HA `617be8f1` (batch 18b) merged into the code commit `ec13aed7`, as the coordinator asked.
  - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass. Both `cargo check` builds (`--features server --lib`, `--features "server ha-fault-barriers" --lib`) finish with no warning.
  - Full lib: 3254 passed, 0 failed, 10 ignored. That is 3224 at `e3099754`, plus this slice's eight tests, plus the 22 tests that HA `617be8f1` brings.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 302 passed, 0 failed, 5 ignored (294 plus the eight).
  - `graph_surface_parity`: 7 passed, 0 failed. The three Python checks: unchanged (952 items; 69 method/actions across 58 paths; OK).
  - `ec13aed7` is `378e8bb0`, where the red, the green and the mutants ran, plus two test-only changes folded in after its first validation (`git diff --stat 378e8bb0 ec13aed7`: `backup_policy_s3_tests.rs` only), so the mutants ran on exactly the production code that ships:
    - clippy 1.100 rejected the case array of `disposable_unconfirmed_first_publications_..` (`type_complexity`); it now uses `type Inject = fn(&Env)`.
    - The first full lib, at `378e8bb0`, failed one test: (d)'s `disposable_first_head_receipt_after_a_transfer_never_opens_the_latch`, with `ha_fault_barrier_not_arrived` after the 10 s `BARRIER_WAIT`. That run took 293 s while two other builds shared the machine. The test passed in every other run (the green, the selectors and all 15 mutant runs), and nothing from its attempt was logged before the timeout. `BARRIER_WAIT` is now 60 s. Only a failing run waits that long: `never_pauses` uses it as a deadline, and every other use expects an arrival.
  - At `378e8bb0`, apart from that timeout: full lib 3231 passed, 1 failed, 10 ignored; legacy selectors 302/0/5; parity 7/0; the Python checks unchanged; `cargo fmt --check` passes; both `cargo check` builds finish with no warning.
- **Not in this slice.** Design rows 13 (a successor's baseline never continues the old index) and 14 (a disposable writer publishes only HA objects) go with (f), the legacy compatibility test.
- **CR-S5-8, checked by S3 (2026-12-04).** Batch 32's `7528c6a4` makes `Sets::resolve_ha_baseline` answer `cloud_set_corrupt` instead of `cloud_store_failed` (both 502) when the head's Published record is over the metadata bound (`StoreError::TooLarge`; `META_MAX` is 1 MiB). Other store errors keep their codes.
  - **Effect here.** There is no production change. `archive_once`'s U3 match (`backup_policy.rs:2081`) already lists `cloud_set_corrupt`. So such a head now makes the position unknown (`archive_head_unusable`), and the next cycle takes a new snapshot (`needs_snapshot`, `backup_policy.rs:1960-1965`).
    - Before, it answered `cloud_store_failed`, a kept failure. The position stayed known and every checkpoint failed, while the budget drained toward `writer_unarchived_budget_exceeded`, until a snapshot replaced the head.
    - The other caller, a snapshot's confirmation (`backup_policy.rs:2510`), marks `receipt_unapplied` on any error, so only its reported code changes.
  - **Why it is right.**
    - A record over the bound never decodes, so no successor or restore could resolve this head either. The archived position is gone, as for a corrupt manifest.
    - The recovery cannot loop. `publish_ha` reads its own Published record back under the same bound before its head CAS (`cloud_backup.rs:1484-1488`), so a head this writer sets never names an oversized record. A new set's record starts with no pins and no drill result.
    - A disposable writer runs no retention collection (`backup_policy.rs:2366`), so nothing in the cycle reads the old set again.
  - **Test.** `disposable_unusable_archived_head_makes_the_position_unknown` gains a case, with attempt nonce 0x50, which nothing else in the crate uses.
    - The head's `record.json` is overwritten with `META_MAX + 1` bytes, and the checkpoint answers `cloud_set_corrupt`. The position is unknown.
    - The next `archive_now` publishes a new set, with no index, while the old record still holds its `META_MAX + 1` bytes.
    - The position is known again, and the attempt's only unknown reason is `archive_head_unusable`.
  - **Red.** M1 is `7528c6a4`'s mapping reverted to `.map_err(ApiError::from)`, in an external worktree; the test was run by its full name.
    - Result: `panicked at src\server\backup_policy_s3_tests.rs:2178:5`, left `"cloud_store_failed"`, right `"cloud_set_corrupt"`; `0 passed; 1 failed; 3924 filtered out`.
    - That build shared the checkout's target directory. Cargo then took the checkout's older sources as fresh, and ran the mutant's binary as the checkout's first full lib: 3910 passed, 2 failed, 13 ignored. The two failures are this test and CR-S5-8's own `ha_baseline_resolution_rejects_oversized_published_record`, both answering `cloud_store_failed`. It counts as M1's full-lib run, not as green.
  - **Green**, on HA `a3e5861c` plus this case, rebuilt after touching the changed files (the log shows `Compiling vlite` from the checkout):
    - the test by its full name: 1 passed, 0 failed;
    - full lib with `--features server`: 3912 passed, 0 failed, 13 ignored, including this test and both CR-S5-8 tests;
    - `cargo fmt --check` passes;
    - Linux `cargo +1.100.0 fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` (rustc 1.100.0, clippy 0.1.100), on a mirror of this tree: fmt prints nothing, and clippy compiles vlite and reports no warning or error.

## (f) Legacy byte compatibility, a successor's own set and HA-only objects (design 4.1 rows 13-14, 4.2 row 312; coordinator condition 2)

- **Base.** `c71df6c1`: (e) as pushed, on the merge `9e33be5c` of HA `617be8f1`. Code commit `ecc7f621`: `d0e3be13`, where the legacy test and rows 13 and 14 ran green and through `Mf1`-`Mr4`, plus the `install_meter` test below, folded in (`git diff --stat d0e3be13 ecc7f621`: `archive_meter_tests.rs` only).
- **Source.**
  - Coordinator condition 2: the engine hook "is absent for legacy databases, proven by a byte-identical legacy regression test (wire bytes, authority I/O counts, readiness, persisted runtime)".
  - Design 4.2 row 312, `legacy_archive_and_admission_are_byte_compatible`: "Run old helpers without opt-in, with a bogus authority object to catch accidental consultation. Serialize policy without new settings; exercise initial-base skip, checkpoint and readiness." Expected: "Existing wire bytes, authority I/O counts, default readiness, persisted runtime/counter semantics and legacy `archive.json` unchanged." Section 5 item 6 adds: "No dual publication, even temporarily."
  - Design 4.1 row 13, `disposable_successor_baseline_never_continues_old_index`: "Publish/checkpoint E; restore exact frozen base through existing recovery fixture; claim E+1 with new attempt/runtime; call archive path before first head. Include same restored sequence as predecessor." Expected: "New set/manifest with E+1 and own writer; no old-set checkpoint/object modification; new head starts with `index_sha256=None`. Assert restored application records, lineage and sequence exactly, excluding predecessor's extra unarchived record."
  - Design 4.1 row 14, `disposable_publishes_only_ha_objects`: "Observe both Memory stores during initial baseline and later checkpoint; put a newer Published orphan in listing." Expected: "No legacy manifest publication and no `/archive.json` added/updated; only authority-selected HA head counts. Inspect manifest schema/authority, not just absence of one filename."
- **Tests.**
  - `legacy_archive_and_admission_are_byte_compatible`, in the new `backup_policy_legacy_tests.rs` (`server::backup_policy::legacy_tests`), with its golden transcript `backup_policy_legacy_tests.golden`. The file needs nothing of S3: it has its own fixture, so the base compiles it with only the `mod` line added. Two legacy profiles run one script through the real router (`configured_routes`, with an admin directory and the backup runtime) and the runtime:
    - **No authority.** Standalone, committing through group commit. Its target holds an invalid authority object, `vlite/prod/authority.json`, that any consultation would read.
    - **The legacy authority.** Serve mode writer with `WriterFence::new(..).with_target(..)` serving epoch 1, committing directly. After the script, a head CAS lands and its readback is refused (unresolved), and then come a write, `/ready`, a checkpoint and the status view.
    - **The script.** `/ready`; the status view; `PUT /v1/admin/cloud-backup` with a policy that has no `disposable_writer`; `archive_now` before any set (`pitr_baseline_missing`); `initial_base`, which publishes, and again, which skips; a tenant `PUT`, `GET` and search; `archive_now` (a checkpoint); `POST /v1/admin/cloud-backup/run` (a second set); a `PUT`; `archive_now`; the status view, the sets listing, `serve-status` and `/ready`.
    - **Recorded for each step.** The status, the `x-vlite-epoch` header and the body bytes. Also every object-store call in issue order with its write condition (`put(create)`, `put(match "N")`), through a recording `ObjectStore` around the two fakes. At the end, `state.json`, the runtime directory's files and every stored object: JSON objects in full, others by size, in normalized-name order.
    - **Normalized.** 13-digit Unix milliseconds and `*_ms` values become `<ms>`. Set ids become `<setN>`. 16-, 32-, 40- and 64-hex values become numbered placeholders, by first appearance. The temporary root becomes `<root>`. An empty body is written `(empty)`, so no line ends in a space. Set ids carry seconds and a random suffix, so the script waits for the next second before each later set, which keeps the listing order fixed.
    - **What the golden pins.**
      - Without an authority, `authority.json` is never read.
      - With the legacy authority, every tenant write reads it exactly twice and every read never, and each archive step issues the same reads and the same conditional writes (`put(match "N")`) as before.
      - `initial_base` skips with no store call.
      - The policy serializes without `disposable_writer`.
      - The manifests, set records, bundles and legacy `archive.json` are byte-identical up to the placeholders.
      - After an unresolved head, the legacy writer still serves (`PUT` 204, `/ready` 200), and its next checkpoint extends the set whose head landed, as before S3.
  - `install_meter_refuses_every_other_fence_and_installs_nothing` (`server::writer_fence::meter_tests`; condition 2's "absent for legacy databases" at the engine seam). A serving legacy writer authority and a disabled fence both refuse `install_meter` with `NOT_DISPOSABLE`, and the database then commits unmetered. A disposable fence's meter still installs on that database afterwards, and refuses the next frame (`ArchiveNotReady`), so the refused calls installed nothing. In production, `install_commit_meter` (crate-private) is reached only through `WriterFence::install_meter`, which S2's disposable startup alone calls.
  - `disposable_successor_baseline_never_continues_old_index` (row 13):
    - Epoch E archives a baseline at C0 and a checkpoint at C0+1, then commits record 99, which it never archives. The transfer freezes E's head (with its index) as epoch E+1's base.
    - E+1 restores that base with the calls writer startup's private `restore_base` makes: `pin`, `fetch_with`, `restore_ha_head`, `release`. The restored database has E's lineage and the head's sequence, records 1-4 and 10 equal to E's, and no record 99.
    - E+1 claims, builds a disposable fence and the meter on that database, and opens a fresh attempt runtime (`open_attempt_with`). Before any head it refuses data (`writer_archive_not_ready`), and it runs `archive_now`.
    - That cycle publishes a new set at E's head sequence: epoch E+1, its own writer in the HA manifest, `index_sha256` none. No object that existed before the cycle changes except `authority.json`, and every new object is under the new set or E+1's `writer-attempts` prefix. Only then is data admitted.
  - `disposable_publishes_only_ha_objects` (row 14):
    - After the baseline and one write, the next snapshot's head CAS is not applied (`writer_rebase_required`). That leaves a newer Published set the authority never selected: first in the listing, and then also recorded as the runtime's `last_set`.
    - A checkpoint after one more write still extends the authority's head set (C0+2), and adds no object under the orphan.
    - Every `manifest.json` in the data store decodes as an HA manifest (`vlite.cloud-backup-ha-manifest/1`, this epoch, scope and writer) and not as a legacy `Manifest`. There are exactly two (the baseline and the orphan), and no `archive.json` anywhere. The head's index decodes as an HA index for the head's set, not the legacy archive schema.
- **Red.** None of the three is failing-first evidence, and none can be.
  - The legacy test must pass at the pre-S3 base, because it is captured there.
    - At `68a4d5fc`, with only the `mod` line and the two new files (the scratch worktree `s3-gold-g`), two independent captures were identical (1541 lines each), and compare mode passes: `test result: ok. 1 passed`.
    - The same file, byte for byte, passes at `d0e3be13`, at `ecc7f621` and at the merge `d9f3fbbd`. So the S3 slices, and the HA batches merged since (through batch 20), change nothing that this script observes.
    - The first capture found a fixture error, not a product change: publication answered 500 because the configured admin directory did not exist on disk. The fixture now creates it.
  - Rows 13 and 14 guard behaviour that slices (c) and (d) built: the snapshot route for an unknown position or a transferred epoch, `resolve_ha_baseline` on the authority head, and HA-only publication. They use S3 APIs (`WriterFence::disposable`, `install_meter`), so they cannot compile at the base, and at the head they passed on their first run. The `install_meter` test likewise guards slice (c)'s refusal. The mutants below show what each pins.
- **Green.** At `d0e3be13`, the legacy test and rows 13 and 14: 3 passed, 0 failed. The `install_meter` test on top: 1 passed.
- **Mutations** (`Mf` legacy, `Mr` rows 13 and 14).
  - `Mf1`-`Mr4` ran on `d0e3be13` through `mutate-multi.ps1` in two lanes, selector `server::backup_policy::legacy_tests server::backup_policy::s3_tests server::writer_fence`: 103 tests run, 3 ignored. All 11 are killed. Within this selector, `Mf3`, `Mf5` and `Mf7` are caught only by the legacy golden, and `Mr4` only by row 13.
  - `Mf8` and `Mf9` ran on the `ecc7f621` tree, which is `d0e3be13` plus the `install_meter` test.
  - For the golden, the message names the first transcript line that differs, with the mutant's line on the left. Test names are shortened to their distinctive part.

  | ID | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|
  | Mf1 | A legacy fence (no admission) refuses data: `admit_mutation`'s `None => Ok(())` arm returns `Err(AuthorityError::Unavailable.into())` | 89 passed, 14 failed | `legacy_archive_and_admission_..`: line 552, `GET /ready -> 503 epoch 1` for `200`; 13 fence and wiring tests (e.g. `mutation_reads_authority_before_commit_and_before_ack`, `read_routes_do_not_read_authority_while_serving`) |
  | Mf2 | `ready()` needs a confirmed baseline from every fence (`is_some_and` for `is_none_or`) | 95 passed, 8 failed | `legacy_archive_and_admission_..`: line 556, `PUT /v1/admin/cloud-backup -> 502 epoch 1` for `200`; 7 fence and wiring tests |
  | Mf3 | A legacy fence always needs a snapshot (`needs_snapshot`'s `.unwrap_or(true)`) | 102 passed, 1 failed | `legacy_archive_and_admission_..` only: line 9, the first `archive_now` publishes a set instead of `error 409 pitr_baseline_missing` |
  | Mf4 | A legacy writer's `initial_base` never skips (`if handle.writer_fence.is_disposable() && ..`) | 100 passed, 3 failed | `legacy_archive_and_admission_..`: line 23, `initial_base again` reads `owner.json` and publishes; `disposable_initial_base_never_skips_..` and `disposable_first_head_barriers_pause_exactly_..` |
  | Mf5 | The policy serializes an absent budget (`#[serde(default)]` without `skip_serializing_if`) | 102 passed, 1 failed | `legacy_archive_and_admission_..` only: line 7, the configure response holds `"disposable_writer":null` |
  | Mf6 | Every publication cuts the ledger (`let cut = if true {`) | 98 passed, 5 failed | `legacy_archive_and_admission_..`: line 14, the first publication fails before its set record; 4 S3 tests, among them `a_legacy_collection_keeps_its_report_status_and_audit_bytes` |
  | Mf7 | A legacy publication silently reads the authority and ignores it (`let _ = self.read_authority();` first in `Sets::publish`) | 102 passed, 1 failed | `legacy_archive_and_admission_..` only: line 14, an extra `io meta get vlite/prod/authority.json` |
  | Mr1 | No snapshot route in `archive_cycle`: neither an unknown position nor a transferred epoch takes a snapshot (`if observed.is_some() && false {`) | 93 passed, 10 failed | `disposable_successor_..`: the successor's `archive_now` answers `pitr_baseline_missing`; 9 more S3 tests |
  | Mr2 | `archive_once` never takes the HA path (`authority().filter(\|_\| false)`) | 93 passed, 10 failed | `disposable_successor_..` and `disposable_publishes_only_..`: the checkpoint answers `cloud_set_corrupt` (`unsupported manifest schema`); `legacy_archive_and_admission_..`: line 572; 7 more S3 tests |
  | Mr3 | Dual publication: an HA checkpoint also writes the set's legacy `archive.json` | 101 passed, 2 failed | `disposable_publishes_only_..`: `vlite/prod/sets/<set>/archive.json`; `legacy_archive_and_admission_..`: line 634, `io data put(create) vlite/prod/sets/<set1>/archive.json` |
  | Mr4 | A snapshot's head carries its base's index (`index_sha256: observed.record.base..index_sha256`) | 102 passed, 1 failed | `disposable_successor_..` only: the successor's run answers `cloud_set_corrupt` (`an archived checkpoint object is missing`) |
  | Mf8 | `install_meter` without its guard installs the meter before it begins the ledger (selector `server::writer_fence`, 70 tests run, 3 ignored) | 69 passed, 1 failed | `install_meter_refuses_every_other_fence_..` only: the legacy call left a meter behind, so the disabled fence's call answers left `"internal_error: invalid query: a commit meter is already installed"`, right `"internal_error: not a DD-009 disposable writer"` |
  | Mf9 | `install_meter`'s guard removed, in the same order | 70 passed, 0 failed | Survives, and is equivalent: `begin_ledger` refuses a fence with no admission with the same `NOT_DISPOSABLE` before anything is installed. The guard is defence in depth. |

  - Not run: an engine mutant that installs a meter on a legacy database through the startup wiring, which is S2's file. Inside S3's scope, `Mf8` is that failure.
- **Validation**, at the merge `d9f3fbbd`: HA `d386fc1b` (batch 20) merged into the code commit `ecc7f621`, as the coordinator asked. The merge was clean; git auto-merged `writer_fence.rs`, where S2d's `before-local-flush` reach in `Meter::admit` lands.
  - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass. Both `cargo check` builds (`--features server --lib` and `--features "server ha-fault-barriers" --lib`) finish with no warning.
  - Full lib: 3272 passed, 0 failed, 10 ignored. That is 3258 at `ecc7f621` plus a net 14 tests that HA `d386fc1b` brings.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 312 passed, 0 failed, 5 ignored (306 plus a net 6 from HA).
  - `graph_surface_parity`: 7 passed, 0 failed. The three Python checks are unchanged (952 items; 69 method/actions across 58 paths; OK).
  - The four tests of this slice pass at the merge. The golden is unchanged, so nothing that batches 19 and 20 bring (K3's reader closure, S2d's fault sites, control hooks, injection seam and `open_attempt` wiring) is visible to the legacy script.
  - At `ecc7f621`, before the merge: fmt and clippy 1.100 pass, and both `cargo check` builds finish with no warning. Full lib 3258/0/10 (3254 at `9e33be5c`, plus this slice's four tests). Legacy selectors 306/0/5 (302 plus the four). Parity 7/0, and the Python checks unchanged.
  - At `d0e3be13`, where the three tests and `Mf1`-`Mr4` ran: full lib 3257/0/10; legacy selectors 305/0/5; parity 7/0; the Python checks unchanged.

## B2 ↔ C port (S6 slice B2; agreed with S2 for slice C)

- **Status.** Agreed, 2026-12-02. The coordinator's ruling starts B2 now against this port, so B2 does not wait for S2's queue. B2 implements it test-first against a fake port; the real port plugs in when C lands, and production wiring follows C. No production gate changes. The proposal (4aa22cb7) changed as follows:
  - **Coordinator rulings on the proposal.** (a) The interim port-less disposable runtime is accepted, with conditions (item 6). (b) The zero-delete spies are accepted, with one exact allowed replacement (item 5).
  - **S2's review.** S2 accepted, with amendments A1-A3 and conditions C1-C2, all taken. The coordinator accepted A1 and A2, and made both of the permit's space checks strict (item 3).
    - A1: the permit binds the pre-claim attempt (nonce and E), not `AttemptIdentity`. The restore precedes the claim, and only the claim carries the writer (24(a)).
    - A2: the check before the replay tests the plan's remaining peak.
    - A3: the permit also refuses a reservation with no inode.
    - C1: the permit shares the legacy download and replay code.
    - C2: the runbook gives both meanings of `writer_image_space_insufficient`.
  - **B2's own amendment.** The spool's reservation follows the ledger cut (item 1), so neither refusal strands the other.
  - **The C1″ review (2026-12-02).** S3 checked C1″ (`1cd33b88`, the capacity ledger) against this port. The coordinator's rulings on that review amend items 1 to 4 where marked: a materialized spool's full release (item 1), the upload journal (item 2), the restore reservation's release (item 3), and the release, ledger and runbook errors (item 4). Decision 31 amends 24(j) for item 1.
- **Source.**
  - Decision 24(d), (e) and (j), and the decision 24 addendum's B2 scope: the retained attempt-owned snapshot spool, the upload and work-registry hooks, and the metadata-only plan and fetch permits.
  - `dd009-s6-wiring.md`: section 3 (the snapshot staging, `fetch_with`/replay and HA upload rows), section 4.1 steps 4-6, and the slice B and C rows of section 6.
- **Where.**
  - A new file `src/server/cloud_backup/work.rs`, module `cloud_backup::work`, with `pub(in crate::server)` items. S3 owns it.
  - C implements the trait in its own files and mints `RestorePermit`.
  - It reuses S6 slice A's `image_quarantine::{Evidence, Unknown, Reservation}`, S2c's `cloud_backup::archive::RestorePlan` and S3's `writer_fence::attempt::{AttemptIdentity, AttemptNonce}`. Every other type below is new.

### The port

```rust
/// One attempt's work: C's capacity ledger on the attempt's private volume
/// and its durable work journal. Implemented by C, called by B2. Every
/// method blocks for a bounded time and fails closed.
pub(in crate::server) trait AttemptWork: Send + Sync {
    /// The attempt this port accounts for.
    fn attempt(&self) -> &AttemptIdentity;
    /// Local work, before the spool file exists: register it and reserve
    /// its peak on the attempt's volume.
    fn reserve_spool(&self, spool: &Spool) -> Evidence<Reservation>;
    /// After the copy: charge the spool, or keep its reservation charged.
    fn settle_spool(&self, spool: &Spool, reservation: &Reservation, outcome: SpoolOutcome)
        -> Evidence<()>;
    /// Shared work, before the first store write of one HA baseline or checkpoint.
    fn register_uploads(&self, batch: &UploadBatch) -> Evidence<UploadTicket>;
    /// After that step ends, whatever its outcome.
    fn settle_uploads(&self, ticket: &UploadTicket, settled: &Settlement) -> Evidence<()>;
}

pub(in crate::server) struct Spool {
    /// `snapshot-{32 lowercase hex}.vlite`: 16 fresh random bytes, the work id.
    pub name: String,
    /// `{backup-state}/staging/{name}`, the attempt's own runtime directory.
    pub path: PathBuf,
    /// The database length read under the write lock: exactly the bytes copied.
    pub source_bytes: u64,
}

pub(in crate::server) enum SpoolOutcome {
    /// Created, copied and synced, `bytes` long.
    Materialized { bytes: u64 },
    /// Not created, not completed, or of unknown outcome.
    Unsettled { reason: &'static str },
}

pub(in crate::server) struct UploadBatch {
    pub set_id: String,
    pub kind: UploadKind,
    /// Every data-store object the step can create.
    pub objects: Vec<UploadEntry>,
}
pub(in crate::server) enum UploadKind { Baseline, Checkpoint }
pub(in crate::server) struct UploadEntry {
    pub name: String, // the full object key
    pub role: &'static str,
    pub sha256: String,
    pub bytes: u64, // exact, so also the byte ceiling
}
pub(in crate::server) struct UploadTicket(pub String);
pub(in crate::server) struct Settlement {
    /// Objects whose exact bytes were read back.
    pub confirmed: Vec<String>,
    pub head: HeadOutcome,
}
pub(in crate::server) enum HeadOutcome { Advanced(HeadRef), NotAdvanced, Unknown }

/// C's committed restore reservation for one attempt's exact base. Minted
/// before the claim, so it binds the pre-claim attempt: its nonce and E.
pub(in crate::server) struct RestorePermit { /* private: attempt, epoch, base, plan, reservation, destination */ }
impl RestorePermit {
    /// Refuses `Unknown::Invalid` for an all-zero nonce, E = 0, a base that
    /// does not precede E, an empty reservation id, sample revision 0 or no
    /// inode; and `Unknown::Capacity` for a peak below the plan's exact peak, or past `u64`.
    pub(in crate::server) fn new(attempt: AttemptNonce, epoch: u64, base: HeadRef,
        plan: RestorePlan, reservation: Reservation, destination: PathBuf) -> Evidence<Self>;
}
impl Sets {
    /// The only disposable download and replay entrypoint. Consumes the permit.
    pub(in crate::server) fn restore_permitted(&self, permit: RestorePermit, pin_id: &str)
        -> Result<(Fetched, Option<Replayed>), ApiError>;
    /// This `Sets` publishes for the port's attempt: HA baselines and
    /// checkpoints register their uploads.
    pub(in crate::server) fn with_attempt_work(self, work: Arc<dyn AttemptWork>) -> Self;
}
impl Runtime {
    /// C installs the port on a disposable writer's runtime before it is shared.
    pub(super) fn with_attempt_work(self, work: Arc<dyn AttemptWork>) -> Self;
}
```

### Semantics (decision 24(d), (e) and (j))

1. **The retained snapshot spool (local work).** It applies to every disposable writer snapshot: the first head, an unknown position and a transferred epoch. Checkpoints spool nothing (their segment is in memory).
   - Under the database write lock, B2 reads the database length L and cuts the ledger. A successful cut changes nothing: `Admission::cut_snapshot` marks the position unknown only when it refuses. Then B2 draws a fresh name and calls `reserve_spool`, after the cut, before the file exists and before any byte is copied. So a refused cut leaves no reservation, and a refused reservation leaves no state.
   - C registers the spool as this attempt's work and reserves its peak by sample CAS on the volume ledger, durably, before it returns. C rounds L up to the volume's allocation and adds one inode. Decision 24(d)'s checked arithmetic applies, with equality admitted.
     - B2 calls it under the database write lock, so C's cross-process lock wait is bounded and refuses `Changed` (503).
     - C refuses a spool path outside this attempt's `backup-state/staging` with `Unknown::Invalid`.
   - B2 then refuses a reservation that does not bind: an empty id, sample revision 0, fewer than L bytes or no inode. Nothing is created.
   - Then `create_new` (owner-only), the copy and the sync, and `settle_spool(Materialized { bytes })`. C measures U by walking the volume, so the spool's allocated bytes are already charged there. C therefore releases the reservation's whole outstanding amount, and the C1″ ledger removes the record (C1″ review, ruling 1). That is the only release. `Unsettled` and an unwind release nothing.
   - A failure after the reservation (a name that exists, a copy or sync error) calls `settle_spool(Unsettled)`. The whole reservation stays charged, and whatever exists stays.
   - An unwind runs no settle. An unsettled reservation stays charged by C's default.
   - The spool is retained, and charged, on success, error and unwind, until decision 31(c) (below) reclaims it once a later confirmed snapshot supersedes it. Nothing else unlinks, renames, truncates or reuses it, and B2's spool owner has no deleting `Drop`. A name that already exists refuses through `create_new`, and nothing is overwritten.
     - **Decision 31 amends 24(j).**
       - (b) The S8 capacity-file generator budgets the retained spools and the work journal: C ≥ U₀ + the restore envelope + (S+1)·L + H + J, with H ≥ 2 MiB and S declared per scenario. J is the append-only work journal's bytes over the scenario's declared maximum attempt life. The coordinator added it on this plan's sizing point ("Decision 31(c)", item 6), and the PRD's decision 31(b) states it in byte form, J = n·ℓ + r·σ (the S8 plan's "F2d ruling 4's journal term", 2026-12-03).
       - (c) S3 owns it, and it comes before delivery, after C2 and B2's production wiring. The live attempt reclaims its own superseded spools, under these conditions:
         - only the live attempt, with its fence re-checked immediately before the unlink (review 9e5b16c8 F1 refined this: the fence re-check now precedes the file check, which is immediately before the unlink, so only local syscalls separate the fence from the unlink);
         - only its own `Materialized` spool files, under its own `backup-state/staging`;
         - only a spool whose set is Published with a confirmed head receipt (exact readback), and only once a later set of the same attempt is also Published and confirmed. The latest confirmed spool is always kept;
         - never an `Unsettled`, failed, unknown or unwound spool, an image root, an archive object, a ledger or journal entry, or another attempt's root. Dead attempts stay whole for S6;
         - a durable reclamation entry (the set, the spool, its bytes, and the superseding set with its receipt) is written before the unlink. Any doubt means retain.
       - The IO spies then allow exactly the journaled reclamations and nothing else, with a mutant for each condition. In steady state, U ≤ U₀ + L + the failed, unknown, unsettled and kept spools + J.
       - 31(c) is implemented against the fake port (see "Decision 31(c)", Implementation). Since batch 36 (HA `82bc8c28`), the binary installs S2's C2d part 2 port on a disposable writer's runtime (`DisposableWork`, built in `writer_authority/disposable.rs`), and the port-mandatory flip landed with it. So a disposable writer's live attempt reclaims its superseded spools in production. A legacy runtime has no port and still deletes nothing.
   - The legacy snapshot keeps its `NamedTempFile` byte for byte.
2. **Uploads (shared work).**
   - `register_uploads` runs before the first store write of one step, with every data-store object the step can create: its exact name, role, SHA-256 and bytes (the byte ceiling).
     - An HA baseline (`Sets::publish_ha`): its database and bundle objects and its manifest.
     - An HA checkpoint (`append_checkpoint_ha`): its segment, bundle and index objects.
     - Coordination-store records (the set record) and the authority head are protocol metadata, not uploads, and are not registered.
   - `settle_uploads` runs after the step ends, whatever its outcome: the objects read back exactly (`confirmed`), and the head outcome.
     - `Advanced` means the head CAS returned this head.
     - `Unknown` means only an unresolved head CAS.
     - `NotAdvanced` covers everything else, including a lost CAS and a set record that was never confirmed (no CAS was tried).
   - A registered object that is not confirmed is possibly-late debt, as is every object of a ticket that is never settled (an unwind). An old writer's late bytes never settle anything.
   - Registration belongs to the `Sets` that the runtime connects for its attempt. A `Sets` without a port (legacy, readers, recovery, tests) registers nothing and is unchanged.
   - The work journal is C2's, and it is separate from the capacity ledger, which refuses zero-byte charges (C1″ review, ruling 2).
     - C2 may compact only entries that are both confirmed and settled. Unconfirmed objects and unsettled tickets stay for the attempt's life.
     - A journal at its read bound refuses new registrations (503 `writer_attempt_work_unavailable`). It never drops one.
3. **The plan and fetch permits (restore).**
   - C's startup order (24(e), with G6):
     1. one observation;
     2. `Sets::restore_plan(&base)`, which reads metadata only (no pin, no payload);
     3. the nonce and the paths;
     4. the injection registration;
     5. the announcement and its continue gate;
     6. the plan's reservation on the ledger;
     7. `Attempt::allocate`;
     8. the empty `download/`;
     9. `RestorePermit::new`;
     10. `restore_permitted`.
   - C checks the restore envelope before it reserves: a peak of at least `plan.needed()`, and sizes within the capacity file's `restore_envelope`. So the permit's own capacity check is a backstop.
   - After a successful restore, and before serving, C releases the whole restore reservation, whose bytes are then in U. On failure it stays charged (C1″ review, ruling 4).
   - `RestorePermit::new` binds the pre-claim attempt (A1): its nonce and E, never `AttemptIdentity`, which needs the claim's writer. After the claim, C builds the `AttemptWork` port on the same ledger handle, and its `attempt().attempt` equals the permit's nonce. It refuses:
     - `Unknown::Invalid` for an all-zero nonce, E = 0, a base whose epoch is not below E, an empty reservation id, sample revision 0, or no inode (A3);
     - `Unknown::Capacity` for a reservation peak below the plan's exact peak, 2(D + S_seg) + B + 64 MiB (equality admitted), or for a plan whose exact peak exceeds `u64`, where `plan.needed()` saturates (review 852b99d6, below).
   - Before creating anything, `restore_permitted` checks:
     - the destination is an existing, real, empty directory;
     - the plan, re-derived from the base's metadata, equals the permit's exactly. The record must also name the base's manifest, and its database and bundle must have the plan's sizes;
     - the free space there is measurable and covers `plan.needed()`.
   - Then it downloads and replays to the exact head. Only a head with checkpoints replays. Before the replay extends the file, the free space must again be measurable and cover the plan's remaining peak (A2): `plan.needed()` less the bytes already allocated under the destination, saturating.
     - The legacy replay formula, `restore_space_needed(D + S, 0)` = 2(D + S) + M, would refuse a permit admitted at exact equality whenever the database is larger than the bundle: after the download the free space is 2(D + S) + B + M − D.
     - The replay is in place, so the plan already covers it.
   - Both checks are strict (the coordinator's condition). Neither reuses `check_restore_space`, which admits unmeasurable free space (the legacy skip). Unmeasurable or short space refuses 507 `writer_image_space_insufficient` before the effect.
   - It shares the legacy code (C1): the one download body of `fetch_with`, and the one `replay_checkpoints`, `apply_segments` and `seal`. The space check is their only parameter. So S2d's seams stay as they are and apply to it:
     - the download writer's inject seam, keyed by the download path (the permit's destination is the attempt's registered download);
     - `during-restore-replay`, once per checkpoint;
     - F5's local and engine write reports, when they land.
   - It never deletes, renames or truncates. On failure the bytes stay, for C to keep charged.
   - It consumes the permit, so reusing one does not compile.
   - The legacy `fetch`, `fetch_with` and `restore_ha_head` are unchanged.
4. **Errors**, using S6 slice A's `Unknown`.
   - **Before an effect**, every error refuses the effect, and nothing starts.
     - `Capacity` answers 507 `writer_image_space_insufficient`, S2's startup code (`dd009-s2-interface.md` sections 8 and 10). A running writer can now answer it as well. B2 adds its `docs/HA-ACA.md` row, which gives both meanings (C2): S2's startup refusal (before the intent, or quarantined at stage `intent`) and the running writer's. C adds no separate row.
     - Every other variant answers 503 `writer_attempt_work_unavailable`, a new code whose `docs/HA-ACA.md` row lands with B2. These are:
       - `Changed`, after C's bounded retry;
       - `Persistence`, for an ambiguous commit;
       - `Missing`, `Unreadable` and `Invalid`, where exclusivity or durability is unproven.
     - An ambiguous reservation or registration stays charged or open in C (24(e)). B2 never asks for a refund.
     - A port whose `attempt()` differs from the fence's attempt refuses with the same 503.
     - A capacity ledger write over C1's bound refuses `Invalid("capacity ledger full")`: 503 (C1″ review, ruling 6).
     - `Invalid("volume identity")`, `Invalid("capacity file mismatch")` and a full ledger or journal never clear on a retry. The operator restores the capacity file that admitted the outstanding charges, or replaces the volume or the replica. C2's runbook owns that path (ruling 7).
   - **After an effect**, a failed settle never changes the step's outcome, because the head may already have moved. B2 logs it (`writer_attempt_work_unsettled`), and the item stays charged or open, which is the safe default.
     - C2 never retries a release in-process. `Persistence` on a release leaves the record charged, and `Missing` on a full-release path is an error, never success. Both reach B2 as a failed settle (C1″ review, ruling 5).
   - **Permit refusals:**
     - a missing, symlinked or non-empty destination: 500 `internal_error`;
     - a plan that differs: 502 `cloud_set_corrupt`;
     - unmeasurable or short free space: 507 `writer_image_space_insufficient`;
     - everything else, as `fetch_with` answers.
5. **Zero-delete (24(j)), verified by IO spies at the real entrypoints** (`run_now`, the archive cycle's checkpoint and `restore_permitted`).
   - **The coordinator's rule (ruling (b)).** The only replacement allowed is the runtime's atomic write of exactly `{backup-state}/state.json`: a create-new temp in the same directory, then a rename over it. Any other rename, truncation or unlink refuses, including one of that temp. `state.json` is S3's current-attempt metadata, as `image.json` is S2's.
   - **An attempt runtime's state writes.** An attempt runtime (`Runtime::open_attempt`) writes its state without `NamedTempFile`, whose drop unlinks the temp after a failed write. It creates `.state.json.{32 hex}.tmp` (create-new, owner-only), writes and syncs it, renames it over `state.json`, and syncs the directory. A failure leaves the temp in place. A legacy runtime keeps `NamedTempFile`.
   - **An event spy, where the kernel reports events** (Linux inotify, on the attempt's `backup-state`, its `staging` and the restore destination). It refuses:
     - any unlink;
     - any rename other than a step-created temp onto `state.json` in `backup-state`;
     - any change to a file that existed before the step.
     Inotify cannot tell a truncation from a write on a file the step created, so the tree spy pins those files' final bytes.
   - **A tree spy, on every platform.** It records each entry's path, length, SHA-256 and identity before and after: the Unix device and inode, or the Windows volume serial and file index. Every earlier entry except `state.json` must keep its identity and bytes, and each spool must hold exactly the database's bytes. A file created and removed within the step is invisible to it, which is why the event spy runs where it can.
   - **Recording stores.** No Delete, and every data-store Put is a `Create` of a new name.
6. **Until C** (the coordinator's ruling (a)).
   - A disposable runtime with no port keeps its spools, retained but not charged, and registers no uploads. So S2's disposable tests and the binary keep working.
   - **Its disk exposure:** one retained spool, as large as the database, for every disposable snapshot (each scheduled or manual run, including the first baseline). Only two things bound it:
     - S2a's startup free-space check;
     - the fail-closed storage-full refusal. A copy that fills the volume fails the snapshot, and the partial spool stays.
   - **The port-mandatory flip** lands in the same batch as C's CR-S3-7 wiring, with a test that pins it. A port-less disposable snapshot then refuses 503 `writer_attempt_work_unavailable` before any effect: no spool file, no reservation and no Put. Implemented: see "The port-mandatory flip" at the end of the 31(c) sections.
   - The interim never reaches a release: the coordinator holds any HA fast-forward that would separate the flip from C.
7. **B2's tests and mutants** (planned; implemented in the next section, which covers every item below except the port-mandatory flip, which lands with C. Permit consumption is enforced by the type rather than by a test: `restore_permitted` takes the permit by value).
   - Tests:
     - the spool, retained and charged on success, error and unwind;
     - a refused or unbound reservation, which creates nothing;
     - registration before every data Put, exactly the objects written;
     - settlement and head outcomes;
     - permit refusals before any file, and permit consumption;
     - the permit's refusals of a zero nonce, E = 0, a base not below E, an unbound reservation, no inode and a short peak;
     - both permit space checks at exact equality (including a database larger than the bundle at the replay check), one byte short, and unmeasurable;
     - the IO spies;
     - the (f) legacy golden, unchanged;
     - with C, the port-mandatory flip.
   - Mutants:
     - the spool retained only on success (the slice B row's "TempDir retained only on success");
     - the reservation after the copy;
     - an error settling the spool as `Materialized`, which lets C release its reservation;
     - the segment or the index missing from the registry (the slice B row's mutant);
     - registration after the first Put;
     - the permit's plan check, emptiness check or fail-closed space check skipped;
     - unmeasurable free space admitted (`None`) at either permit check;
     - the legacy replay formula used at the replay check;
     - the permit accepting no inode or a zero nonce;
     - a failed settle failing a published step.

## S6 slice B2: the retained spool, upload registration, restore permits and zero-delete (the port above; coordinator rulings (a) and (b); S2's A1-A3 and C1-C2)

- **Base.** `5c8870da`, the agreed port (docs only), on (f)'s code `ecc7f621` and the merge `d9f3fbbd` (HA `d386fc1b`, batch 20). HA is not merged again: no merge has been asked for since (f).
- **Source.** The coordinator's B2 ruling: implement B2 test-first against a fake port:
  - the retained spool replaces the auto-unlinked `NamedTempFile` (`ops.rs` ~936-946, `backup_policy.rs` ~2126-2146), charged on success, error and unwind;
  - the work-registry hooks;
  - the fetch permits;
  - IO spies at the real entrypoints, proving no deletion, rename or reuse (24(j));
  - mutants;
  - legacy outputs byte-identical, so (f)'s golden must still pass.

  Then the port section as agreed: rulings (a) and (b), S2's A1-A3 and C1-C2, and the coordinator's strict-space condition. That condition asks for tests at exact equality for both checks, including a database larger than the bundle at the replay check, and the mutants "`None` admitted" and "the legacy replay formula at the replay check". Last, the registry check for the two codes.
- **Where.** This adds to the header's write scope:
  - two new files: `src/server/cloud_backup/work.rs` (`cloud_backup::work`) and `src/server/backup_policy_b2_tests.rs` (`backup_policy::b2_tests`);
  - `ops.rs`, `backup_policy.rs`, `writer_attempt.rs`, `archive_admission.rs` and `writer_fence.rs` (`WriterFence::attempt` only; `Meter::admit` is untouched);
  - `cloud_backup.rs` and `cloud_backup/archive.rs`, lent by decision 24(h), for C1's factoring and the two step hooks only;
  - `backup_policy_s3_tests.rs`, where six fixtures become `pub(super)` for the B2 tests;
  - two refusal-code rows in `docs/HA-ACA.md`.
- **What changed.**
  1. **The spool (item 1).**
     - Under the database write lock, and after the ledger cut, `Runtime::publish` takes a disposable writer's copy through `Runtime::spool`:
       1. `ops::prepare_snapshot`, the health check and sync;
       2. L, the database length after the sync;
       3. a fresh `Spool` under the attempt's `staging`;
       4. with a port, `reserve_spool`, then the binding check `Spool::check`;
       5. `ops::copy_retained`: create-new and owner-only, copy, then sync the file and its directory. A full volume is 507.
     - After the lock, `Spooling::settle` settles the reservation: `Materialized` only when the spool holds exactly L bytes, otherwise `Unsettled`. A failed settle is only logged.
     - The spool is staged as `Staged::Spool(path)`, which nothing removes (until decision 31(c)'s reclamation, below).
     - A legacy snapshot keeps `ops::snapshot`'s `NamedTempFile`. `ops::snapshot` is now `prepare_snapshot` plus `copy_database`, with the same effect.
  2. **Uploads (item 2).**
     - `Runtime::attach` gives the port to the `Sets` that `publish` and `archive_once` connect. It goes through `Runtime::attempt_work`, which:
       - returns the port only for a disposable fence;
       - answers 503 `writer_attempt_work_unavailable` when the port accounts for another attempt.
     - `Sets::publish_ha` and `Sets::append_checkpoint_ha` are now wrappers. Each runs its unchanged body (`publish_ha_step`, `append_checkpoint_ha_step`) with a `work::Step`, then settles the step whatever the outcome. The step:
       - registers every data-store object before its first store write (for a baseline, before its set record is created);
       - confirms each object after its upload and readback;
       - records the head just before the CAS.
     - A checkpoint's three uploads are now one loop, in the same order.
     - The settlement's head outcome:
       - `Unknown`: an unresolved authority answer after a recorded CAS;
       - `NotAdvanced`: every other failure, including an unconfirmed set record (503 `writer_authority_unresolved`, through the `Api` variant since (e), before any CAS).
  3. **Permits (item 3).**
     - `RestorePermit::new` and `Sets::restore_permitted` are as agreed.
     - C1, one shared body:
       - `fetch_with` is now `fetch_in(.., Space::Legacy)`, the one download body.
       - `restore_ha_head` and `replay_archive_ha` pass `Space::Legacy` to the one `replay_checkpoints`, whose space check is now `space.before_replay(..)`.
     - `Space::Legacy` is the previous code, character for character.
     - `Space::Permit` is strict (`work::strict`): an unmeasurable or short free space is 507.
     - Before the replay, a permit needs `plan.needed()` less `allocated_under(destination)` (A2). That is the space allocated to the files directly under the destination: on Unix the file system's blocks, elsewhere the file lengths.
  4. **Zero-delete (item 5).**
     - An attempt runtime (`open_attempt`, `open_attempt_with`) writes `state.json` and `installation_id` through `write_retained`:
       1. it creates `.{name}.{32 hex}.tmp`, new and owner-only;
       2. writes and syncs it;
       3. renames it over the name;
       4. syncs the directory.

       A failure leaves the temp in place.
     - A legacy runtime keeps `write_atomic`.
  5. **Until C (item 6).** A runtime has no port unless C installs one. So today a disposable runtime keeps its spools uncharged and registers nothing.
- **Tests.** 17, in `server::backup_policy::b2_tests`.
  - **The fixture.** `attempt(nonce, port)` is a disposable writer (`setup_disposable_as`). Its runtime is its attempt's own (`Runtime::open_attempt_with`, as S2d builds it), on spied stores. The port is one of three: none, the fake for this attempt, or the fake for another attempt of the same writer.
  - **One event log.** `Events` orders the fake's calls and the stores' writes together.

  | Test | What it pins (port item) |
  |---|---|
  | `b2_snapshot_spool_is_reserved_before_it_exists_and_retained` | The reservation sees no file. The spool is named `snapshot-{32 hex}.vlite` in the attempt's `staging`, holds the uploaded database's exact bytes, and settles `Materialized` before the registration and every write of the set. A second snapshot takes a new spool and leaves the first one's identity and bytes unchanged (1). |
  | `b2_a_refused_or_unbound_spool_reservation_creates_nothing` | `Capacity` gives 507 `writer_image_space_insufficient`. `Changed`, `Persistence`, `Missing`, `Unreadable`, `Invalid` and the four unbound reservations (empty id, revision 0, short bytes, no inode) give 503 `writer_attempt_work_unavailable`. Each creates no spool, settlement, registration or write, and the archived position stays known (1, 4). |
  | `b2_a_refused_cut_reserves_nothing` | A cut refused by a conflicting first-head receipt (`writer_archive_position_unknown`) reserves nothing (1, B2's ordering). |
  | `b2_spool_is_retained_when_the_run_fails` | A refused upload: the complete spool stays and settles `Materialized`, and the uploads settle `confirmed=0 head=not_advanced`. A copy that fills the volume: 507, `Unsettled`, no registration or write, and the partial spool and the earlier one stay (1). |
  | `b2_spool_is_retained_when_the_run_unwinds` | A panic in the spool's settlement settles nothing and keeps the spool. A panic in the store during an upload keeps both spools and leaves the registration unsettled (1, 2). |
  | `b2_an_existing_spool_name_refuses_and_is_not_overwritten` | A predecessor's file at the drawn name refuses through `create_new` and keeps its bytes. The reservation settles `Unsettled`, and nothing is registered or written (1). |
  | `b2_a_port_of_another_attempt_refuses_before_any_effect` | 503 `writer_attempt_work_unavailable`, with no port call, no write and no file (4). |
  | `b2_a_failed_settlement_changes_no_outcome` | Both settlements fail, and the run still publishes and opens the latch (4). |
  | `b2_a_port_less_disposable_runtime_retains_its_spools_uncharged` | Ruling (a): one retained spool per snapshot, each equal to its uploaded database, and no port event (6). |
  | `b2_baseline_registers_every_object_before_its_first_write` | The batch is exactly the data objects written (database, bundle and manifest), each with its role, SHA-256 and length. It is registered before every write of the set, the record included. It settles all confirmed, with the head the CAS advanced to (2). |
  | `b2_checkpoint_registers_its_uploads_before_its_first_write` | Exactly the segment, bundle and index objects, before the first data write; no spool; settled with the new head (2). |
  | `b2_upload_settlement_reports_the_head_outcome` | An unresolved CAS gives `Unknown`, for a baseline and for a checkpoint. A CAS the store refused, for a baseline and for a checkpoint, and an unconfirmed set record give `NotAdvanced`. Only objects read back are confirmed: a refused manifest confirms two, and a refused second checkpoint upload confirms only the segment (2). |
  | `b2_a_refused_registration_writes_nothing` | `Persistence` gives 503 and `Capacity` gives 507, with no write of a set and no settlement. The spool stays (2, 4). |
  | `b2_a_restore_permit_binds_the_attempt_and_covers_the_plan` | `Invalid` for an all-zero nonce, E = 0, a base at or after E, an empty id, revision 0 and no inode. `Capacity` for a peak one byte short. A peak of exactly `plan.needed()` is admitted (3; A1, A3). |
  | `b2_restore_permitted_refuses_before_creating_anything` | A missing, non-empty or (on Unix) symlinked destination gives 500, and each plan field changed by one gives 502 `cloud_set_corrupt`, with nothing created. A record and manifest swapped between the plan check and the download's reads (same content, another SHA-256) are refused by the download's own permit check, before it creates anything (3). |
  | `b2_restore_permitted_space_checks_are_strict_at_exact_equality` | On a head with checkpoints over a baseline larger than its bundle: before the download, one byte short or unmeasurable gives 507 and creates nothing. Before the replay, with the free space set once the download is done, one byte short or unmeasurable gives 507 and leaves the downloaded baseline unextended. Exact equality at both restores the exact head (3; A2 and the coordinator's condition). |
  | `b2_zero_delete_at_the_real_entrypoints` | At `run_now`, the archive cycle's checkpoint, a failed state write and `restore_permitted`: the tree spy everywhere, the inotify spy on Linux, and the recording stores. The failed state write keeps exactly one `.state.json.*.tmp` and the old `state.json`. No store delete, and every data `Put` is a `Create` (5). |

- **The IO spies** are those of the port section's item 5.
  - The tree spy records each file's identity: the Unix device and inode, or the Windows volume serial number and file index (`GetFileInformationByHandle`).
  - The inotify spy watches the attempt's `backup-state`, its `staging` and the restore destination, and refuses:
    - any `IN_DELETE`, `IN_DELETE_SELF` or `IN_MOVE_SELF`;
    - an `IN_MODIFY` of a file the step did not create;
    - any rename except a step-created `.state.json.*.tmp` onto `state.json` in `backup-state`.
- **Codes and registries.**
  - `docs/HA-ACA.md` has a row for each new code.
    - 503 `writer_attempt_work_unavailable`.
    - 507 `writer_image_space_insufficient`, with both meanings (C2): S2's startup refusal and the running writer's.
  - `NOT_FROM_PANEL_ROUTES` (`tests/admin_tools.test.cjs`) only scans `tenant_provisioning.rs`, `tenant_provisioning/admin.rs` and `control_state.rs`. Neither code is raised there: `work.rs` raises the 503, and S2's `writer_authority::image::space_error` the 507. So neither belongs in the set, whose own check refuses a code the scan does not find. No dashboard hint changes (no recapture).
  - `src/openapi.json`: `POST /v1/admin/cloud-backup/run` (and the archive cycle, which has no route) lists none of S3's 503 writer codes, so B2 adds none. Documenting the run route's writer refusals would be a REG-008 opt-in edit, which nobody has asked for.
- **Until C** (ruling (a); port section, item 6). The interim's disk exposure is one retained database-sized spool per disposable snapshot. S2a's startup free-space check bounds it, as does the fail-closed storage-full refusal, which `b2_spool_is_retained_when_the_run_fails` pins (507, and the partial spool stays). The port-mandatory flip, with its test, lands in the same batch as C's CR-S3-7 wiring.
- **Red.**
  - **The scaffold** compiles and keeps the old behaviour, and it was written before the tests.
    - It adds:
      - `work.rs`, with the port, its types, `Step`, `RestorePermit`, `Space` and the fake;
      - `Sets.work` and `Runtime.work` (`with_attempt_work`);
      - `ops::copy_retained`, unused;
      - the accessors `AttemptNonce::is_zero`, `Admission::identity` and `WriterFence::attempt`;
      - the six fixtures made `pub(super)`.
    - Nothing calls the port or `Step`. `RestorePermit::new` admits every input. Both `Space` variants run the legacy check. `restore_permitted` is `fetch_with`, then `restore_ha_head`. The runtime still copies into a `NamedTempFile` and writes its state with `write_atomic`.
    - From the scaffold to the final code, in changed lines: `backup_policy.rs` 210, `work.rs` 151, `cloud_backup.rs` 93, `cloud_backup/archive.rs` 85, `ops.rs` 4 (formatting only) and `docs/HA-ACA.md` 2.
  - **Windows, the first revision of the tests:** 1 passed, 16 failed.
  - **Linux, the final revision.** This is the scaffold tree with the final test file: 1 passed, 16 failed, each at a behavioural assertion. These are the first failures:
    - **The spool tests.**
      - `one spool expected: []`: no spool exists.
      - `unwrap_err()` on an `Ok` publication: a refused or unbound reservation, an existing name and another attempt's port did not refuse.
      - `the settlement did not unwind`.
      - `left: 0` for the number of `settle_spool` calls.
      - `one retained spool per snapshot` (`left: []`).
    - **The upload tests.**
      - `one batch expected: []`, or no batch to settle (`Option::unwrap()` on `None`).
      - `unwrap_err()` on an `Ok` publication: a refused registration did not refuse.
    - **The permits.**
      - `b2_a_restore_permit_..`: `an all-zero nonce`, admitted.
      - `b2_restore_permitted_refuses_..`: the non-empty destination restored.
      - `.._space_checks_..`: a download one byte short restored.
    - **`b2_zero_delete_..`:** `left: 0` for the spool count. Its tree spy runs first and passed on the scaffold: the scaffold's temp copy is created and removed within the run, so neither tree holds it.
  - **Not failing-first, so not counted:**
    - `b2_a_refused_cut_reserves_nothing` passes on the scaffold, which never reserves. It pins the order instead: only this test kills MB14 (the spool before the cut).
    - The missing-destination case of `b2_restore_permitted_refuses_..` held on the scaffold, whose download cannot create a file there. The test fails at its non-empty case.
    - The legacy pin added to `admission_failures_never_reach_the_cloud` holds before and after B2: a failed legacy state write leaves no temp. It was added when ML2 survived, and it now kills ML2.
  - **Test changes after the red.**
    - The first green run failed four tests, all through test defects, each after that test's red failure point:
      - the first run's `owner.json` put was taken for a set write;
      - `first_write` matched the registration event;
      - one test lacked an `events.take()` after its setup;
      - an internal error's message is sanitized, so the test now checks the error's code.
    - Mutation testing then added cases inside tests that already fail earlier on the scaffold:
      - a refused head CAS, for a baseline and for a checkpoint (MU12);
      - a refused manifest (MU10);
      - a refused second checkpoint upload (MU8);
      - a record and manifest swapped after the plan check (MR13).

      The Linux red above ran with all of them.
- **Green.** With the final tests: 17 passed, 0 failed on Windows (the tree spy), and 17 passed, 0 failed on Linux (also the inotify spy).
- **Mutations.**
  - Each mutation is one exact, unique text replacement, or two for MU1. They ran on this commit's B2 code, over `5c8870da`.
  - Two lanes ran them:
    - Windows ran `mutate-multi.ps1`.
    - Linux ran `mutate.py` in WSL (Ubuntu 24.04, stable 1.99.1). It is a port of `mutate-multi.ps1` that journals each mutation, so an interrupted run restores the files when it restarts.
    - MX1 and MX2 ran in both.
  - The selector is `server::backup_policy::b2_tests` (17 tests) unless a row says otherwise.
  - 61 mutants: 58 killed and 3 equivalent (MR2, MU14, MR14). Only the Linux event spy kills MX1 and MX2, by design.

  | ID | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|
  | MB1 | `Spooling::settle` removes the spool after a failed copy (`if copied.is_err() { let _ = std::fs::remove_file(&spool.path); }`): the slice B row's "retained only on success" | Windows: 15 passed, 2 failed | `b2_spool_is_retained_when_the_run_fails`: `the partial spool stays`; `b2_an_existing_spool_name_..`: the predecessor's file is removed |
  | MB2 | A disposable snapshot copies into the legacy, auto-unlinked temp (`Copied::Temp(ops::snapshot(db, &self.staging())?.1)` for `Copied::Spool(..)`) | Windows: 8 passed, 9 failed | Nine: `b2_snapshot_spool_..`, `b2_a_refused_or_unbound_..`, `b2_spool_is_retained_when_the_run_fails` and `.._when_the_run_unwinds`, `b2_an_existing_spool_name_..`, `b2_a_failed_settlement_..`, `b2_a_port_less_..`, `b2_a_refused_registration_..` and `b2_zero_delete_..` |
  | MB3 | The copy before the reservation (`ops::copy_retained` moved above `reserve_spool`) | Windows: 14 passed, 3 failed | `b2_snapshot_spool_..` (the spool exists at its reservation); `b2_a_refused_or_unbound_..` (a refused reservation leaves a spool); `b2_an_existing_spool_name_..`: `Some(Materialized { bytes: 296 })` |
  | MB4 | No binding check (`spool.check(&reservation)?;` removed) | Windows: 16 passed, 1 failed | `b2_a_refused_or_unbound_..`: an unbound reservation publishes |
  | MB5 | `Spool::check` admits no inode | Windows: 16 passed, 1 failed | The same test, its `NoInode` case |
  | MB6 | `Spool::check` admits a reservation of fewer than L bytes (the database length) | Windows: 16 passed, 1 failed | The same test, `ShortBytes` |
  | MB6b | `Spool::check` admits an empty id | Windows: 16 passed, 1 failed | The same test, `EmptyId` |
  | MB6c | `Spool::check` admits sample revision 0 | Windows: 16 passed, 1 failed | The same test, `ZeroRevision` |
  | MB7 | A failed copy settles `Materialized { bytes: spool.source_bytes }`, which would let C release the reservation | Windows: 15 passed, 2 failed | `b2_spool_is_retained_when_the_run_fails` and `b2_an_existing_spool_name_..`: `Some(Materialized { bytes: 296 })` for `Unsettled` |
  | MB8 | A failed spool settle fails the run (`settle_spool(..).map_err(..)?`) | Windows: 16 passed, 1 failed | `b2_a_failed_settlement_..`: 503 `writer_attempt_work_unavailable` |
  | MB9 | A failed uploads settle panics (`.expect(..)`) | Windows: 16 passed, 1 failed | `b2_a_failed_settlement_..`: `the uploads settle: Persistence` |
  | MB10 | Another attempt's port is used (`if false && *work.attempt() != attempt`) | Windows: 16 passed, 1 failed | `b2_a_port_of_another_attempt_..`: the run publishes |
  | MB11 | The spool is created with `File::create`, which truncates | Windows: 16 passed, 1 failed | `b2_an_existing_spool_name_..`: the run overwrites the predecessor and publishes |
  | MB12 | An attempt runtime's state writes use `write_atomic` (`NamedTempFile`) | Windows: 16 passed, 1 failed | `b2_zero_delete_..`: `the failed write's temp is kept` (none is) |
  | MB13 | `write_retained` removes its temp when the write fails | Windows: 16 passed, 1 failed | The same |
  | MB14 | The spool reserved and copied before `cut_snapshot` (the two blocks swapped in `publish`) | Windows: 16 passed, 1 failed | `b2_a_refused_cut_reserves_nothing` only: a refused cut reserved a spool |
  | MX1 | The spool is copied into a `NamedTempFile` in `staging`, then persisted onto its name | Windows: 17 passed, survives; Linux: 16 passed, 1 failed | Linux, `b2_zero_delete_..`: `run_now: Event { dir: "…/backup-state/staging", name: ".tmp136N22", mask: 64, .. } renames a file other than a new state temp`. Only the event spy sees it. |
  | MX2 | `write_retained` also rewrites `state.json` in place after its rename | Windows: 17 passed, survives; Linux: 16 passed, 1 failed | Linux, `b2_zero_delete_..`: `run_now: Event { dir: "…/backup-state", name: "state.json", mask: 2, .. } changes a file the step did not create`. Only the event spy sees it. |
  | MU1 | A baseline creates its set record before it registers | Linux: 14 passed, 3 failed | `b2_baseline_registers_..`: `meta put create vlite/prod/sets/<set>/record.json precedes the registration`; `b2_a_refused_registration_..` (the record is written); `b2_snapshot_spool_..` (the order) |
  | MU3 | A checkpoint registers after its three uploads | Linux: 15 passed, 2 failed | `b2_checkpoint_registers_..` (the order); `b2_upload_settlement_..` (nothing is confirmed) |
  | MU4 | The checkpoint's batch omits its segment (the slice B row's mutant) | Linux: 15 passed, 2 failed | `b2_checkpoint_registers_..`: `exactly the objects written`; `b2_upload_settlement_..` |
  | MU5 | The checkpoint's batch omits its index (the slice B row's mutant) | Linux: 16 passed, 1 failed | `b2_checkpoint_registers_..` |
  | MU6 | The baseline's batch omits its database (`.skip(1)`) | Linux: 16 passed, 1 failed | `b2_baseline_registers_..` |
  | MU7 | The baseline's batch omits its manifest (`.filter(\|_\| false)`) | Linux: 16 passed, 1 failed | `b2_baseline_registers_..` |
  | MU8 | A checkpoint confirms each object before its upload | Linux: 16 passed, 1 failed | `b2_upload_settlement_..`: `a refused second checkpoint upload`, two confirmed for one |
  | MU9 | A baseline confirms each object before its upload | Linux: 16 passed, 1 failed | `b2_spool_is_retained_when_the_run_fails`: `confirmed=1` for `confirmed=0` |
  | MU10 | The manifest is confirmed before it is written | Linux: 16 passed, 1 failed | `b2_upload_settlement_..`: `a refused baseline manifest`, `(NotAdvanced, 3)` for `(NotAdvanced, 2)` |
  | MU11 | The baseline's head is not recorded before its CAS | Linux: 15 passed, 2 failed | `b2_baseline_registers_..`: `Unknown` for `Advanced(..)`; `b2_upload_settlement_..` |
  | MU11b | The checkpoint's head is not recorded before its CAS | Linux: 15 passed, 2 failed | `b2_checkpoint_registers_..`; `b2_upload_settlement_..` |
  | MU12 | A step that fails after its CAS settles `Unknown` (`Ended::Unresolved \| Ended::Failed`) | Linux: 16 passed, 1 failed | `b2_upload_settlement_..`: `a refused baseline CAS`, `(Unknown, 3)` for `(NotAdvanced, 3)` |
  | MU13 | An unresolved CAS settles `NotAdvanced` | Linux: 16 passed, 1 failed | `b2_upload_settlement_..`: `(NotAdvanced, 3)` for `(Unknown, 3)` |
  | MU14 | An unresolved answer without a recorded CAS settles `Unknown` (`(Ended::Unresolved, _)`) | Linux: 17 passed, survives | Equivalent. Only the head CAS answers `Authority(Unresolved)`, and `head_cas` precedes it: `verify_writer` only reads, and since (e) an unconfirmed set record answers through the `Api` variant. The `Some(_)` guard is defence in depth. |
  | MU15 | A refused registration is ignored (`.ok()`) | Linux: 16 passed, 1 failed | `b2_a_refused_registration_..`: the run publishes |
  | MU16 | A checkpoint's unresolved CAS settles as failed (its `Unresolved` arm removed) | Linux: 16 passed, 1 failed | `b2_upload_settlement_..`: `(NotAdvanced, 3)` for `(Unknown, 3)` |
  | MU17 | A baseline's unresolved CAS settles as failed | Linux: 16 passed, 1 failed | The same |
  | MR1 | The permit admits an all-zero nonce | Windows: 16 passed, 1 failed | `b2_a_restore_permit_..`: `an all-zero nonce` |
  | MR2 | The permit admits E = 0 (`epoch == 0` removed) | Windows: 17 passed, survives | Equivalent: with E = 0, `base.epoch >= epoch` holds for every base. |
  | MR3 | The permit admits a base at E (`>` for `>=`) | Windows: 16 passed, 1 failed | `a base at E` |
  | MR4 | The permit admits any base (the base clause removed) | Windows: 16 passed, 1 failed | `a base at E` |
  | MR5 | The permit admits no inode | Windows: 16 passed, 1 failed | `no inode` |
  | MR6 | The permit admits an empty id | Windows: 16 passed, 1 failed | `an empty id` |
  | MR7 | The permit admits sample revision 0 | Windows: 16 passed, 1 failed | `sample revision 0` |
  | MR8 | The permit admits a peak one byte short (`< plan.needed() - 1`) | Windows: 16 passed, 1 failed | `None` for `Some(Capacity)` |
  | MR9 | The permit refuses a peak of exactly `plan.needed()` (`<=`) | Windows: 16 passed, 1 failed | The equal peak is refused |
  | MR10 | No emptiness check | Windows: 16 passed, 1 failed | `b2_restore_permitted_refuses_..`: the non-empty destination restores |
  | MR11 | The destination is read through `metadata`, which follows links | Linux: 16 passed, 1 failed | `b2_restore_permitted_refuses_..`: the symlinked destination restores (Unix only) |
  | MR12 | No plan re-derivation | Linux: 16 passed, 1 failed | `b2_restore_permitted_refuses_..`: a plan with one more segment byte restores |
  | MR13 | No permit check in the download (`if false {`) | Linux: 16 passed, 1 failed | `b2_restore_permitted_refuses_..`: the swapped record downloads, and then `the HA head does not name a published baseline` |
  | MR14 | The download's check keeps only its manifest clause | Linux: 17 passed, survives | Equivalent: `decode_record` refuses a record of another set, and a record that names the base's manifest SHA-256 names the manifest the plan was derived from, with its sizes. |
  | MR14b | The download's check drops its manifest clause | Linux: 16 passed, 1 failed | The swapped record, as for MR13 |
  | MR15 | The download check reuses `check_restore_space` (the coordinator's "`None` admitted") | Linux: 16 passed, 1 failed | `b2_restore_permitted_space_checks_..`: `download short`, `restore_insufficient_space` for `writer_image_space_insufficient` |
  | MR15b | The download check treats unmeasurable space as unlimited (`free_bytes(dir).or(Some(u64::MAX))`), with the same code | Windows: 16 passed, 1 failed | The same test: `download unmeasurable` created the database |
  | MR16 | The replay check reuses `check_restore_space` | Linux: 16 passed, 1 failed | `replay short`, `restore_insufficient_space` |
  | MR16b | The replay check treats unmeasurable space as unlimited | Windows: 16 passed, 1 failed | `replay unmeasurable` restores |
  | MR17 | The legacy replay formula at the replay check (`restore_space_needed(D + S, 0)`) | Linux: 16 passed, 1 failed | The exact case: `the permitted restore needs 67151928 free bytes and 67133196 are free` |
  | MR18 | The replay check ignores what the download allocated (`plan.needed()`) | Linux: 16 passed, 1 failed | The exact case: 67153676 needed, 67133196 free |
  | MR19 | `strict` admits one byte short | Linux: 16 passed, 1 failed | `download short` restores |
  | MR20 | `strict` refuses equality | Linux: 16 passed, 1 failed | `replay short`: the download is refused at equality, so no baseline was downloaded |
  | ML1 | A legacy runtime takes the spool path (`if cut.is_none()`); selector `server::backup_policy::legacy_tests` | Windows: 0 passed, 1 failed | `legacy_archive_and_admission_..`: transcript line 138, `runtime file staging/snapshot-<h32-1>.vlite` for `runtime file state.json` |
  | ML2 | A legacy runtime writes its state through `write_retained` (`open_with` loads with `retain` true); selector `server::backup_policy` | Windows: 105 passed, survived; with the new legacy pin, 104 passed, 1 failed | `admission_failures_never_reach_the_cloud`: `[".state.json.0780e3aa….tmp"]` |
  | ML3 | `Space::Legacy`'s download check made strict; selector `server::cloud_recovery server::backup_policy::legacy_tests` | Windows: 9 passed, 26 failed | 26 legacy restores refuse 507 `writer_image_space_insufficient`: Windows cannot measure free space, and the legacy check skips that |

- **Validation**, at the commit: `5c8870da` plus B2. HA is not merged again.
  - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass. Both `cargo check` builds (`--features server --lib` and `--features "server ha-fault-barriers" --lib`) finish with no warning.
  - Full lib: 3289 passed, 0 failed, 10 ignored. That is 3272 at `d9f3fbbd` plus the 17 B2 tests. It includes:
    - (f)'s golden, unchanged;
    - S2's disposable tests (`server::writer_authority::disposable`), whose port-less snapshots now keep their spools.
  - Legacy selectors `server::writer_authority server::writer_fence server::backup_policy server::cloud_backup server::compaction`: 329 passed, 0 failed, 5 ignored (312 plus the 17).
  - `graph_surface_parity`: 7 passed, 0 failed.
  - `python tests/api_reference.py`: OK, 952 items, unchanged; every new item is crate-private. `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged. `python tests/graph_build_boundary.py`: OK.
  - `node tests/admin_tools.test.cjs` passes.
  - On Linux (WSL, stable 1.99.1), the B2 selector passes, 17 tests with the inotify spy.
- **Follow-ups.**
  - With C (CR-S3-7):
    - C implements `AttemptWork` and does the production wiring.
    - The port-mandatory flip lands with its test (item 6).
    - S2's disposable tests then install a port. The fake is `cloud_backup::work::fake`.
  - Until C wires them, nothing outside the tests reaches `RestorePermit`, `Space::Permit` or `restore_permitted`. They carry `#[cfg_attr(not(test), allow(dead_code))]` until then.
  - `restore_permitted` takes S2d's seams through the shared bodies (C1): the inject seam, `during-restore-replay` and, since the merge below, F5's local and engine write reports.
  - Decision 31(c), S3's own, after C2 and the B2 wiring: the live attempt reclaims its own superseded spools (port item 1). It is journaled before each unlink, and the IO spies change from zero deletes to exactly the journaled reclamations. Done against the fake port: see "Decision 31(c)", Implementation.
- **Merge of HA `700a5a96`** (`ab4af157`, for batch 27, at the coordinator's request). B2 (`b0e15282`) and HA's S2d F5 (batch 25) both changed the restore bodies.
  - There was one conflict, in `replay_checkpoints` (`cloud_backup/archive.rs`), and both sides are kept:
    - B2's `space.before_replay(..)`, where `Space::Legacy` is the previous `check_restore_space` call;
    - F5's `note_engine_write` on the follower's open.
  - The rest auto-merged in place:
    - F5's `create`, `LocalWrites`, `into_inner` and `sync_all` reports now sit in `fetch_in`, which the legacy fetch and `restore_permitted` share;
    - its extend (`apply_segments`) and close (`seal`) reports are unchanged;
    - `docs/HA-ACA.md` keeps one row per code.

    So every local download and replay write of a permitted restore still feeds `image::LocalFull`.
  - **Validation at `ab4af157`** (Windows, stable 1.99.1; clippy 1.100):
    - `cargo fmt --check` passes, and so does clippy with `-D warnings`. Both `cargo check` builds finish with no warning.
    - **Full lib (`server`):** 3361 passed, 0 failed, 10 ignored. The first run had 3359 passed and 2 failed: two `server::gateway_mode` tests answered 504 instead of 200 or 503 while the host was loaded (`dashboard_users_keep_their_role_and_never_reach_admin_routes`, `stale_missing_or_invalid_reader_epoch_falls_back_to_writer`). Both passed 3 of 3 alone on the same binary, and then in the rerun. Neither B2 nor the merge touches gateway code.
    - Within it: B2 17 of 17, and (f)'s golden passes.
    - **Full lib (`server ha-fault-barriers`):** 3398 passed, 0 failed, 10 ignored.
    - **The coordinator's selector** (`--features "server ha-fault-barriers" --lib -- server::writer_authority::disposable server::cloud_backup`), with S2's F5 tests: 131 passed, 0 failed, 1 ignored.
    - **Legacy selectors:** 334 passed, 0 failed, 5 ignored.
    - `graph_surface_parity`: 7 passed, 0 failed.
    - `python tests/api_reference.py`: 952 items, unchanged. `python tests/admin_route_coverage.py`: 69 method/actions across 58 paths, unchanged. `python tests/graph_build_boundary.py`: OK.
    - `node tests/admin_tools.test.cjs`: passes.
    - **Linux** (WSL, Ubuntu 24.04, stable 1.99.1, a `git archive` of `ab4af157`), selector `server::writer_authority::disposable server::cloud_backup server::backup_policy::b2_tests server::backup_policy::legacy_tests`:
      - with `server ha-fault-barriers`: 152 passed, 0 failed, 1 ignored. These include the three `flow::gate` tests (`an_attempt_occupied_at_the_continue_gate_is_refused_and_kept`, `a_download_write_injection_armed_at_the_continue_gate_is_consumed` and `a_replay_write_injection_armed_at_the_continue_gate_is_consumed`), S2's C1 tests (`only_a_typed_local_full_write_is_space_insufficient`, `a_store_error_that_only_mentions_a_full_volume_is_not_space_insufficient`, `storage_full_on_a_download_or_replay_write_quarantines_at_intent` and `the_replay_barrier_is_reached_once_per_archived_checkpoint`), B2's 17 tests and (f)'s golden;
      - with `server`: 150 passed, 0 failed, 1 ignored, again with B2's 17 tests and the golden.

### Review 852b99d6: the permit's exact peak (2026-12-03)

Pool review 852b99d6 of S2's C2d part 1 (report `reports/852b99d63ce14b00aa2608d0da0d6e2a/fa8c9ae9c341407ea342212cf798dae1.md`, commit `a75cd023`) tested a pre-existing gap in this slice's permit. S2 and the coordinator routed it to S3 as low-priority hardening.

- **Finding.** `RestorePermit::new` compared the reserved peak with `RestorePlan::needed`, which saturates. A direct call with D = `u64::MAX`, S_seg = 1, B = 0 and a reserved peak of `u64::MAX` was admitted, although the exact peak, 2(D + S_seg) + B + 64 MiB = 36893488147486212096, exceeds `u64`. Production was already guarded earlier: S2's `CapacityFile::restore_peak` proves the same sum with checked arithmetic before any nonce or reservation, and that guard stays. So this is defense in depth.
- **Change** (`cloud_backup/work.rs`). The permit computes the plan's exact peak with checked arithmetic (`exact_peak`: D + S_seg, doubled, plus B, plus the margin). It refuses `Unknown::Capacity` when that sum overflows or exceeds the reserved peak; equality is still admitted. A permit's plan therefore never saturates, so the later space checks of `Space::Permit`, which use `needed()`, see the exact value. `RestorePlan::needed` is unchanged.
- **New test, `b2_a_restore_permit_refuses_a_peak_beyond_u64`** (`backup_policy_b2_tests.rs`). It is the review's `review_restore_permit_rejects_an_overflowing_peak`, adapted to B2's permit tests; it needs no fixture.
  - A plan whose exact peak is exactly `u64::MAX` (D = (`u64::MAX` - margin - 1) / 2, S_seg 0, B 1) is admitted with a reserved peak of `u64::MAX`, and refused `Capacity` with one byte less.
  - Five plans overflow, one at each step of the sum: the review's probe (D + S_seg), 2(D + S_seg), the bundle, the margin one byte past `u64::MAX`, and the margin with S_seg counted twice. For each, `needed()` saturates to `u64::MAX`, and the permit refuses `Capacity` with a reserved peak of `u64::MAX`.
- **Red** on Windows, on the unchanged permit, selector `server::backup_policy::b2_tests::b2_a_restore_permit`: `test result: FAILED. 1 passed; 1 failed`. `b2_a_restore_permit_refuses_a_peak_beyond_u64`: `overflow at D + S_seg (the review's probe)`, `left: None`, `right: Some(Capacity)`.
  - **Not failing-first:** the exact-`u64::MAX` admission and its one-byte-short refusal held before the change; the test failed at its first overflow.
- **Green.** Selector `server::backup_policy::b2_tests::b2_a_restore_permit server::backup_policy::b2_tests::b2_restore`: 4 passed, 0 failed on Windows.
- **Mutations**, on Linux (WSL, stable 1.99.1), through `mutate.py` in its own mirror and target dir; it restores every file and re-checks its SHA-256. Selector `server::backup_policy::b2_tests::b2_a_restore_permit` (2 tests). Both are killed.

  | ID | Condition | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|---|
  | P-a | The review's ask: the saturating compare restored | The `exact_peak` match became `if reservation.peak.additional_bytes < plan.needed() { return Err(Unknown::Capacity); }` | 1 passed, 1 failed | `b2_a_restore_permit_refuses_a_peak_beyond_u64`: `overflow at D + S_seg (the review's probe)`, `left: None` |
  | P-b | The exact peak counts S_seg once | `checked_add(plan.segments)` moved after `checked_mul(2)` | 0 passed, 2 failed | `b2_a_restore_permit_binds_the_attempt_and_covers_the_plan`: the one-byte-short peak admitted (`left: None`); `b2_a_restore_permit_refuses_a_peak_beyond_u64`: `overflow at the margin, with S_seg counted twice`, `left: None` |

  - P-b shows that the exact peak is pinned to `needed()` wherever neither overflows: B2's equality and one-byte-short cases fail as soon as the two formulas differ.
- **Validation**, on this branch with HA `8c422bb1` (batch 35) merged, `64310be2`:
  - `cargo fmt --check` passes on Windows. On Linux, `cargo +1.100.0 fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` exit 0.
  - Full lib with `--features server`: 3656 passed, 0 failed, 10 ignored. With `--features "server ha-fault-barriers"`: 3704 passed, 0 failed, 10 ignored. Both include B2's permit tests, (f)'s legacy golden and the legacy selectors of design section 5.
  - `python tests/api_reference.py`: OK, 952 items, unchanged; nothing public changed.
  - S3's rows on Linux: 13 of 13 (`dd009-s7-harness.md`, evidence ledger, run 7).

## S7 rows: A01, A02 and B04-B09 (coordinator row split, 2026-12-02)

- **Design:** `dd009-s7-harness.md`, section "S7 rows (S3)": each row's steps, exact oracles and watched effects, the mutants with the step each must fail, the requests to S7a, and the points for a ruling. **Status (2026-12-04):** A01 (in its full form), A02 and B04 to B09 are implemented in `tests/ha_disposable_writer_admission.rs` and green on Linux, with their mutants killed; that section's status and its evidence ledger are current. B04 to B09's S6 (D6) portions are **INCOMPLETE**: no row asserts them, and that section's "D6: the S6 portions" labels each. Every B starts through S7a's `start_successor` (request 13). A01's step 4 probes beside its pending run (request 7), and B07 to B09 read A's database through request 9's `attempt_copy`. The rest of this section is the record of 2026-12-02, before any row code existed.
- **B04 needs a re-freeze.** The scenario table expects B04's A to bind after the transfer and fail its first archive. A disposable start installs its archive policy, which checks ownership, inside `configure_then_bind`, before the listener binds. So a transfer during the pre-bind park refuses the start: 503 `writer_authority_unavailable`, with no listener. The design pins that, and adds a post-bind test at `@2`, where the table's outcome does occur. **Ruled since:** the coordinator re-froze B04 to both oracles (its ruling on `b14ee0a8`, point 1), and section 2 of `dd009-s7-harness.md` now states them in B04's cell.
- **S7a's answers (2026-12-02).** S7a accepted all 14 requests:
  - Three are amended: request 1 becomes `Fixture::bootstrap`; 9 gives a scratch database copy only after its writer has exited; and in 11 the policy has no installation field.
  - Request 7 comes last, and A01 runs a fallback until then.
  - H1 is empty (seed-publish's `{"mode":"empty"}`). So the rows read an ID nothing writes (404 `not_found` once admitted) instead of seed vectors, and need no seeding writer.
- **Base:** S7a `0865fd44`, merged as `5a4bf2a2`, cleanly. Windows validation of the merge:
  - `cargo fmt --check` passes, and so does clippy 1.100 with `-D warnings`. Both `cargo check` builds finish with no warning.
  - Full lib: 3365 passed, 0 failed, 10 ignored with `server`; 3403 passed, 0 failed, 10 ignored with `server ha-fault-barriers`. B2 17 of 17, and (f)'s golden passes.
  - `graph_surface_parity`: 7 passed, 0 failed. `api_reference.py`: 952 items. `admin_route_coverage.py`: 69 method/actions across 58 paths. `graph_build_boundary.py`, `ci_workflows.py` and `node tests/admin_tools.test.cjs` pass.
  - The section added to `dd009-s7-harness.md` keeps its row IDs: `s8-scenarios.test.ps1` passes its 565 checks on pwsh and on Windows PowerShell 5.1.
  - Not run here: S7a's target, which is Unix-only. The merged `tests/` tree is exactly S7a's: S3 has changed no file under `tests/` since HA `700a5a96`, the merge base.

## Admission evidence: the producer behind E5's `AdmissionPort` (approved; implemented)

**Status: approved and implemented.** The coordinator approved `302a6ef0` with the rulings in item 10. `d3706456` and `6c8d898b` implement it, merged in batch 34 (`2ac5f44f`), and [`dd009-s3-admission-evidence.md`](dd009-s3-admission-evidence.md) is their record. Coordinator ruling: this came before 31(c), because E7 needs it.

E5 froze `AdmissionPort::admitted(&self, startup: &contract::StartupBinding) -> Result<contract::ReceiptRef, PortError>` as the suffix's step 5: "positive admission for this claim, not an unauthenticated 200 or authority `Serving`" (`dd009-s5-prefix.md`, slice E0, E5). The D9 planning report (`17569a8b`, the AdmissionPort row) found no producer:
- a first-head object proves only a past publication;
- HTTP 200 and authority `Serving` are not enough;
- structured events count only under an approved contract.

This section is that contract.

1. **Why the existing objects are not enough.** `WriterFence::confirm_snapshot` publishes `first-head.json` (its step 2) before the ownership revalidation that opens the latch (its step 3, `verify_then`).
   - A fence between the two leaves a first head whose latch never opened; S7 row B05 pins this.
   - S2's `claim.json` comes before both.
   - Only the critical section that opens the latch knows that it opened.
2. **The record.**
   - **Name:** `{prefix}writer-attempts/v1/e-{E:020}/admission.json`, beside `claim.json` and `first-head.json`, in the authority's coordination store (`AuthorityStore::objects()`, where the first head goes).
     - Collection already refuses any target holding objects under `writer-attempts/` (`cloud_backup.rs`, `Sets::janitor`, which `Sets::collect` runs first).
     - Every name in that namespace is fixed per leaf (`image::coordination_name`), and nothing lists it strictly. So the new leaf needs no other change.
   - **Encoding:** schema `vlite.writer-admission/1`, as `FirstHead` does it: compact JSON in field order, one canonical encoding, at most 64 KiB, no timestamp. The decoder is strict: unknown fields, invalid values and non-canonical bytes refuse.

     | Field | Value | What it binds |
     |---|---|---|
     | `schema` | `vlite.writer-admission/1` | |
     | `epoch` | E, the claim's epoch: the transfer's E+1 | the epoch |
     | `installation_id`, `scope_id`, `lineage` | the attempt identity's (`AttemptIdentity`) | the tenant: `scope_id` is the barrier site's `tenant`. The writer never learns the control plane's tenant name, so the adapter checks these against the authority. |
     | `writer_id` | 32 lowercase hex | the claim's writer |
     | `attempt_nonce` | 32 lowercase hex, not all zero | S2's startup nonce |
     | `claim_receipt_sha256` | SHA-256 of `claim.json`'s exact bytes (`ClaimLinkage`, CR-S4-1a I-4) | the claim receipt's bytes. Its ETag is bound by the verifier's re-read (item 5), because S2 hands the writer the digest, not the ETag. |
     | `first_head_sha256` | SHA-256 of `first-head.json`'s exact bytes, kept when the first head is confirmed | the first-head receipt |
     | `opened_head` | the `HeadRef` of the baseline whose confirmation opened the latch | the latch-open order |
     | `opened_revision`, `opened_etag` | the authority revision and ETag that the opening revalidation read | the latch-open order |
   - **The order the record states.** The claim, then the first head, then the opening baseline, then the revalidation read that opened the latch, then the record.
     - The opening baseline can be later than the first head: the first accepted receipt fixes the first-head bytes, and a later baseline opens the latch if the first confirmation failed (`check_snapshot`).
     - So `opened_head` is of epoch E, with no index, and its sequence is at or after the first head's.
3. **The producer: `confirm_snapshot`, open then record.**
   1. Unchanged: check the receipt, publish the first head, revalidate ownership.
   2. In the critical section that opens the latch (`verify_then`'s closure, when `Admission::confirm_snapshot` returns `Ok(true)`), build the record from:
      - the attempt identity and `ClaimLinkage`;
      - the confirmed first head's digest;
      - the receipt's head;
      - the revalidation's `Observed`.

      The record is built only if that revalidation read the head the receipt names. Otherwise the writer logs `writer_admission_unrecordable` with `head_moved` and builds nothing. The latch opens as it does today, and the suffix stays Pending. One writer moves its own head and holds the run slot, so this is defensive. Once built, the bytes are fixed for the attempt.
   3. With the gate released, publish create-only, confirmed by an exact-bytes readback, as `first_head::publish` does. The same bytes already at the name confirm it; other bytes are a conflict. The writer logs `writer_admission_published`, `writer_admission_unpublished` (reason `failed` or `unresolved`) or `writer_admission_conflict`.
   4. `confirm_snapshot` returns, and the run answers, exactly as today, whatever the record's outcome.
   - So the record exists only after this attempt's latch opened. The latch never waits for the record.
   - A legacy writer, or a disposable one whose latch never opens, writes nothing; (f)'s golden pins the legacy bytes.
4. **When the record write fails or is lost, the latch stays open and the suffix stays Pending.**
   - **Failed or unresolved.** The bytes stay pending, and every retry writes exactly them; the readback settles an unknown outcome. Retries happen:
     - at every later snapshot or checkpoint confirmation;
     - from the archive runtime's loop, at most every 30 s (`RETRY_MS`), outside the ops, database and gate locks.

     They happen only while the gate serves: a fenced, draining or stopped writer stops retrying. Concurrent publishes write the same bytes, and the state leaves pending only once, so a late failure never undoes a confirmation.
   - **Conflict.** Final and never retried. The writer keeps serving, because its data path is fenced by the authority, not by this record. `admitted` then answers `Pending(Invalid)` for this attempt for good, and an operator decides.
   - **Lost after confirmation.** The writer never republishes a confirmed record. `admitted` answers `Pending(Missing)`. If an operator re-creates the object, it has another revision, which step 10's re-resolution compares, so the result is Changed.
   - **Why not record, then open** (the latch closed until the record is confirmed):
     - A record written before the opening cannot prove the opening: a fence, a drain or an uncertain commit between the two leaves a record of an opening that never happened.
     - Open-then-record makes the record's existence imply the opening, and its absence imply nothing.
     - The cost is a window in which the latch is open and the record is not yet readable. The suffix waits (`Pending`), and nothing routes to the successor before step 7.
5. **What `admitted` verifies.** It is read-only and fresh on every call. Unchanged state returns the identical `ReceiptRef`, as step 10's re-resolution requires. The checks run in this order, and the first failure answers:

   | # | Check | Failure | `PortError` |
   |---|---|---|---|
   | 1 | `startup.first_head` is present. Both locators are this prefix's names for `startup.epoch` (`claim.json`, `first-head.json`). | step 5 ran before step 4, or a foreign locator | `Pending(Invalid)` |
   | 2 | A fresh authority read (`Sets::read_authority`) | a store error; no record | `Pending(Unreadable)`; `Pending(Missing)` |
   | 3 | Its epoch against `startup.epoch` | greater: the successor was superseded; smaller: a rollback | `Refused`, 409 `writer_fenced`; `Pending(Invalid)` |
   | 4 | Same epoch: profile `disposable-v1`, and its writer is `startup.writer` | either differs | `Pending(Invalid)` |
   | 5 | Same epoch: phase `Serving`, with a head of epoch E | not yet, or moved | `Pending(Changed)` |
   | 6 | Re-read `claim.json` and `first-head.json`: SHA-256 and ETag equal to `startup.claim` and `startup.first_head` | a store error; absent; other bytes or ETag | `Pending(Unreadable)`; `Pending(Missing)`; `Pending(Changed)` |
   | 7 | Read `admission.json`, at most 64 KiB | absent; a store error; too large, undecodable or not canonical | `Pending(Missing)`; `Pending(Unreadable)`; `Pending(Invalid)` |
   | 8 | The record binds this startup. The epoch, writer and nonce are `startup`'s. `claim_receipt_sha256` is `startup.claim.digest`, and `first_head_sha256` is `startup.first_head.digest`. The installation, scope and lineage are the authority's. `opened_head` is of epoch E, with no index, at or after the first head's sequence. | any differs | `Pending(Invalid)` |
   | ok | | | `ReceiptRef { locator: the record's name, digest: SHA-256 of its exact bytes, revision: its ETag }` |

   - **Freshness.** A current authority read at the same claim is required on every call (rows 2 to 5): a record alone proves only that the latch once opened. So `AdmissionConfirmed` means that this claim's latch opened, and that this claim still held the authority, Serving, when it was checked. Step 10 re-runs the same checks, so a successor superseded after step 5 never completes.
   - **Not checked:** whether the writer admits writes right now. A full budget, an unknown archive position, a drain or a crash refuse writes while the claim still holds. Those are not lifecycle facts. K3's serving readback (step 8) observes the writer itself.
   - **Trust,** as for K1: the record, the claim and the first head are in the authority's coordination store, written create-only by the claim holder, and linked by exact SHA-256s to a fresh authority read. There is no new key, store, dependency or error code.
   - Admission has no effect, so nothing is `Unresolved`.
6. **Races.**
   - **A fence between the opening and the record write.** Either the write goes ahead (the record is true: the latch did open under the claim), or a retry finds the gate fenced and stops. Either way `admitted` reads the moved authority first (row 3) and refuses. A fence after `admitted` succeeds is caught at step 10.
   - **A duplicate or late record.** The name is per epoch and create-only, and S2's claim compare-and-swap allows one claim per epoch.
     - A record from another attempt or epoch fails row 8.
     - The same attempt's retry writes the same bytes, which its readback confirms.
     - A stale attempt at an older epoch writes under its own epoch's name, which this startup never reads.
   - **Identity reuse.**
     - A writer ID or nonce reused at another epoch is under another name and binds another claim digest.
     - An authority re-created under the same prefix leaves an old record that binds an old claim digest (row 8).
     - A re-created `claim.json` changes the re-read (row 6).
   - **A crash between the opening and the record** leaves no record. This attempt's suffix stays `Pending(Missing)`, and S6 classifies the dead attempt.
7. **The adapter.** E5's trait comment names S3 for `AdmissionPort`. S3's new file implements it, constructed with the coordination `Sets`, the archive target bytes, T's record (`landed.record()`) and the route-binding generation.
   - `first_head`, per E5's step 4, runs K1's `enrollment::verify` with `Expect { lifecycle: Some(T's record), route_binding_generation }`.
     - It compares K1's binding with `startup.claim` (name, SHA-256 and ETag), the epoch, the writer and the nonce, and returns the startup with `first_head` set to `first-head.json`'s name, SHA-256 and ETag.
     - The authority is classified first, as in rows 2 and 3. Then K1's `reader_enrollment_stale` maps to `Pending(Changed)`, and its other refusals to `Pending(Invalid)`.
   - `admitted` follows item 5.
   - Until E5's `driver.rs` exists, the two functions stand alone: they return E1's `contract` types, with an error type that maps one to one onto `PortError::{Pending, Refused}`.
8. **Tests, failing first.** The producer's tests run in-process on the fake store, and the verifier's on a fake `Sets`.
   - **Producer:**
     - `the_admission_record_follows_the_latch_opening`: red at HEAD, where there is no record. After the opening, `admission.json` holds exactly the record's bytes and fields. `writer_first_head_published`, then `writer_archive_baseline_confirmed`, then `writer_admission_published`.
     - `no_admission_record_while_the_latch_is_closed`: the revalidation fails after the first head, or the receipt is refused. `first-head.json` exists and `admission.json` does not. This one passes at HEAD, so it is a pin, not failing first.
     - `a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes`: the write is refused once, then unresolved once. Writes are admitted, and the next confirmation publishes identical bytes.
     - `a_conflicting_admission_record_is_final`: no later write to the name.
     - `a_later_baseline_opening_records_its_own_head`.
     - `the_admission_record_names_the_opening_revalidation`: a benign authority rewrite between the head compare-and-swap and the revalidation. The record carries the revalidation's revision and ETag, not the compare-and-swap's.
     - `a_moved_head_at_the_opening_builds_no_record`.
     - `the_admission_record_is_written_with_the_gate_released`: a store hook admits a read from another thread during the write.
     - `a_fenced_writer_stops_retrying_its_admission_record`.
     - `the_runtime_loop_retries_a_pending_admission_record`: at most once per `RETRY_MS`, on an injected clock.
     - A legacy fence never writes the name, and (f)'s golden is unchanged.
   - **Verifier:**
     - `admitted_returns_the_records_exact_receipt`: called twice, the same `ReceiptRef`.
     - `admitted_refuses_a_record_that_binds_another_startup`: one case per row-8 field.
     - `admitted_reads_a_missing_unreadable_or_malformed_record_as_pending`.
     - `admitted_rereads_the_claim_and_first_head`: other bytes, or the same bytes under another ETag.
     - `admitted_requires_the_claim_to_hold_the_authority_now`: one case per row 2 to 5.
     - `admitted_needs_the_first_head_observed`.
     - `a_published_admission_record_verifies_against_its_startup`, end to end. A real disposable fence opens its latch on the fake store, and the startup is built as E5's steps 3 and 4 do. `admitted` returns the record's receipt. After a `prepare_transfer` it answers `Refused`.
     - The adapter's `first_head`: matching, a changed claim, and a superseded authority.
   - **Rows:** done in `dd009-s7-harness.md` ("S7 rows (S3)"). A01 step 5 asserts that E=2's `admission.json` follows the confirmation and binds the claim's and the first head's exact bytes, H_A and the authority the opening read. Both B05 tests assert that E=2 has none. Mutants A01-o and B05-e kill them.
   - **Mutants, each killed by the test named:**

     | Mutant | Killed by |
     |---|---|
     | built at the first-head publication, before the revalidation | `no_admission_record_while_the_latch_is_closed` |
     | published while holding the gate | `the_admission_record_is_written_with_the_gate_released` |
     | a failed record closes the latch | `a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes` |
     | a retry rebuilds the bytes | the same test, and `a_later_baseline_opening_records_its_own_head` |
     | a conflict retried | `a_conflicting_admission_record_is_final` |
     | the compare-and-swap's observation recorded instead of the revalidation's | `the_admission_record_names_the_opening_revalidation` |
     | no head-equality check | `a_moved_head_at_the_opening_builds_no_record` |
     | a fenced writer retries | `a_fenced_writer_stops_retrying_its_admission_record` |
     | the runtime retry removed | `the_runtime_loop_retries_a_pending_admission_record` |
     | `admitted` skips the authority read | `admitted_requires_the_claim_to_hold_the_authority_now` |
     | a superseded epoch answers Pending | the same test |
     | the claim and first-head re-read skipped | `admitted_rereads_the_claim_and_first_head` |
     | each row-8 comparison removed, one mutant per field | `admitted_refuses_a_record_that_binds_another_startup` |
     | a non-canonical record accepted | `admitted_reads_a_missing_unreadable_or_malformed_record_as_pending` |
     | the claim's ETag returned as the revision | `admitted_returns_the_records_exact_receipt` |
     | a missing `first_head` accepted | `admitted_needs_the_first_head_observed` |
9. **Write scopes, all S3's.**
   - New: `src/server/writer_admission.rs` (the record, its name, codec and publication, the verifier and the adapter) and `src/server/writer_admission_tests.rs`. They are declared in `writer_fence.rs` with `#[path]`, as `first_head` is.
   - `archive_admission.rs`: the record's state (built at the opening, then pending, published, conflict or unrecordable), the first head's kept digest, and a log field.
   - `writer_fence.rs`: `confirm_snapshot`, a retry in `confirm_checkpoint`, and `retry_admission_record`.
   - `backup_policy.rs` and `ops.rs`: the runtime loop's retry.
   - No `Cargo.toml` change, no dependency, no error code and no API change.
   - **CR-S3-8** (owner: E5 or E7): the production `SuffixPorts` constructs S3's adapter as its `Admission`, with the four inputs in item 7.
10. **Rulings** (coordinator, approving `302a6ef0`: open, then record; create-only with an exact readback; the latch never waits; `admitted` fresh on every call, in the 8-step order; no error-code or API change). CR-S3-8 is accepted: S5 wires the adapter in the production `SuffixPorts` (E7).
    - **A superseded successor (row 3) answers `Refused` with 409 `writer_fenced`.** A greater epoch means this transfer's successor is fenced, and E5's frozen rule is that fences refuse. `Pending(Changed)` would hold custody for a writer that can never be admitted again. The mutant that answers Pending is killed by `admitted_requires_the_claim_to_hold_the_authority_now` (`dd009-s3-admission-evidence.md`, "Mutation evidence").
    - **Retry outcomes go to logs only.** There is no status or API change.
    - **No new decision-22 barrier site in this delivery.** In-process tests cover the window between the latch opening and the record:
      - a fence between the two: `a_fenced_writer_stops_retrying_its_admission_record`, `admitted_requires_the_claim_to_hold_the_authority_now`, and the end-to-end `a_published_admission_record_verifies_against_its_startup`, which is refused after `prepare_transfer`;
      - a crash before the record leaves none, and `admitted` answers `Pending(Missing)` (`admitted_reads_a_missing_unreadable_or_malformed_record_as_pending`). Only the live attempt holds the record's bytes, in memory, so nothing republishes them after a crash, and a settled record is never written again (`a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes`, whose removed record stays absent, and `a_conflicting_admission_record_is_final`);
      - duplicate or late records: `a_late_failure_cannot_undo_a_confirmed_record`, `a_conflicting_admission_record_is_final` and `admitted_refuses_a_record_that_binds_another_startup`.
    - **Named coverage gap RS7-admission-window.** No S7 process row covers that window: it would need the decision-22 site `after-latch-open-before-admission-record`, which this delivery does not add. The S7 rows cover each side of it: A01 finds the record after a real opening, and B05 finds none when the latch never opens (item 8, "Rows"). `dd009-s7-harness.md` lists the gap under "Residuals".

## Decision 31(c): the live attempt reclaims its own superseded spools (implemented against the fake port)

**Status (2026-12-03): implemented and tested against B2's fake port; see "Implementation" at the end of this section.** S2 accepted the port method for C2, with amendments that S2 revised the same day (item 2): the journal rotates by segment, so its bound never limits an attempt's life, and the half-bound watermark is withdrawn. Decision 31 amends 24(j): before delivery, the live attempt reclaims its own superseded snapshot spools. S3 owns it. The coordinator's queue put it after the admission-evidence design and before the port-mandatory flip, against the fake port. It runs in production since batch 36 (HA `82bc8c28`), where S2's C2d part 2 installs the port and the flip landed with it. The coordinator accepted this design (`497de678`, `271a1109`) with S2's revised journal; item 6 records that ruling and the journal term J it led to.

1. **What may be reclaimed.** Each condition is the coordinator's; the mutant that removes it is in item 7.
   - Only by the live attempt's own runtime, and only from its in-memory spool record (item 3). Nothing scans a directory. A new attempt starts with an empty record and a fresh `backup-state` (`Runtime::open_attempt` refuses retained state), so it never reaches a dead attempt's spools. Dead attempts stay whole for S6.
   - Only a spool whose `settle_spool(Materialized)` returned `Ok`, at exactly `{staging}/{name}` under this runtime's own `backup-state`. A `Materialized` settle that the port refused leaves the reservation charged (port item 4), so that spool is kept.
   - Only a spool whose set was published and confirmed, in `Runtime::publish`'s HA branch: its head CAS returned, `resolve_ha_baseline` read back the head naming the set, and `confirm_snapshot` returned `Ok`. That needs the receipt to match the head exactly (`Admission::accept_snapshot`) and a fresh ownership read.
   - Only once a later set of the same attempt is also published and confirmed. The latest confirmed spool is always kept.
   - Never an `Unsettled` spool, a failed or unknown publication's spool (`Pending`, an unresolved CAS, a receipt that was not applied), an unwound cycle's spool, or a spool whose reclamation was ever refused. Never an image root, an archive object, a ledger or journal entry, or anything outside the record.
   - Checkpoints spool nothing and supersede nothing: a confirmed checkpoint reclaims no spool.
   - A runtime without a port (the interim, legacy, readers, tests) reclaims nothing: it has no journal to write first.
2. **The port method. S2 accepted it for C2 on 2026-12-02, with the amendments below as S2 revised them that day. The fallback of a separate `reclaimed/` file is dropped.**

   ```rust
   pub(in crate::server) struct Reclamation {
       pub spool: String,    // the spool's work id, `snapshot-{32 hex}.vlite`
       pub path: PathBuf,    // `{backup-state}/staging/{spool}`
       pub bytes: u64,       // its `Materialized` length
       pub set_id: String,   // the set it materialized
       pub head: HeadRef,    // that set's confirmed head, from its own receipt
       pub superseded_by: Superseding,
   }
   /// The superseding set and its receipt (`admission::SnapshotReceipt`).
   pub(in crate::server) struct Superseding {
       pub set_id: String,
       pub head: HeadRef,    // `observed.record.head`
       pub revision: String, // `observed.record.revision`
       pub etag: String,     // `observed.etag`
   }
   trait AttemptWork {
       // ... the existing methods ...
       /// Durably journals the intent to reclaim one superseded spool,
       /// before its unlink. Every refusal means the spool is retained.
       fn reclaim_spool(&self, reclamation: &Reclamation) -> Evidence<()>;
   }
   ```

   - The entry is in C2's work journal, beside the spool's registration from `reserve_spool`, so one journal explains every registered spool.
   - **Cross-check (S2's amendment 1).** Before journaling, `reclaim_spool` refuses with `Unknown::Invalid` (503) unless the journal holds, for this attempt:
     - the spool's `reserve_spool` registration;
     - a `Materialized` settle of exactly `bytes`;
     - no reclaim entry since that registration. This is C2's open state, not the name's lifetime (review 9e5b16c8 F2): a reclaim entry closes the registration, and a later registration of the same name opens it again, to be reclaimed once. S3 relies on nothing stronger, because its identity check binds each reclamation to the file it recorded.

     It also recomputes `path` from the spool ID under this attempt's `backup-state/staging`, and refuses a mismatch. S3's own checks stay. An error still means the spool is retained, never retried.
   - **The journal (S2's amendment 2, revised).**
     - **Layout.** `work/journal-<k:020>.log` is append-only: one checksummed JSON line per entry, synced per append. Each segment and summary is created create-new, then its directory is synced.
     - **Bound.** N is 4096 entries per segment, which also bounds one segment's read: about 1.2 MiB, at about 300 B per entry.
     - **Rotation.** At N, the next call first writes a create-new `work/summary-<k+1:020>.json` holding the open state, then starts `journal-<k+1>.log`. The open state is every registered spool not yet settled or reclaimed, every `Materialized` spool not yet reclaimed, and every upload ticket not yet settled.
     - **Reading.** Readers, such as S6's inventory and the cross-check after a reopen, read the newest valid summary and the segments after it. A torn final line counts as not written: its call never returned `Ok`.
     - **Nothing is replaced or deleted.** An append is not a replacement, so the only files ever replaced stay `state.json`, `image.json` and `capacity-v1/ledger.json`. Old segments stay, unread.
     - **Ruling 2's 503** applies to a summary whose open state exceeds its own bound of 4096 items. The open state is bounded by the disposable budget and the uploads in flight, not by the attempt's age.
   - **The watermark (amendment 3) is withdrawn.** A reclaim entry closes a spool, so it shrinks the open state. `reclaim_spool` refuses only on the cross-check or a failed journal write.
   - No refund and no ledger change. The spool's reservation was released in full at `Materialized` (ruling 1), and U, measured by walking the volume, falls when the file goes.
3. **The record.** The runtime keeps, in memory, one entry per spool it created: its `Spool`, its settle outcome, its set, that set's confirmed head and receipt, and the file's identity and length.
   - The identity is read from the open handle in `ops::copy_retained`, after its sync: device and inode on Unix; volume serial and file index on Windows, through `GetFileInformationByHandle`. That is how `tenant_provisioning/seed.rs`'s `facts` reads them. S3 keeps its own copy in a new file, because `seed.rs` is the integrator's. Where no identity can be read, the spool is kept.
   - An entry becomes confirmed only once `confirm_snapshot` returns `Ok` in the same cycle. A spool refused once stays kept for the attempt's life.
4. **When and in what order.** Once `confirm_snapshot` returns `Ok` for set n, the cycle thread reclaims each earlier confirmed entry, oldest first. This happens in `Runtime::publish`'s HA branch, after `confirmed` is `Ok` and before the run answers. At that point the thread still holds the run slot, but neither the database lock nor the state lock.
   1. Build its `Reclamation`, superseded by set n.
   2. `reclaim_spool`. Any error keeps this spool and stops this cycle's reclamations.
   3. Re-check the fence: `WriterFence::archive_authorized`. A refusal keeps the spool and stops.
   4. Check the file without following links, immediately before the unlink: a regular file at the entry's path, with the recorded identity and exactly `bytes`. Any difference keeps it. Review 9e5b16c8 F1 put this check after the fence re-check: no remote I/O may sit between the check and the unlink, or a spool renamed aside and replaced during the fence's authority read gets the replacement deleted.
   5. `remove_file`, then sync the staging directory. An error keeps the entry, marked kept.
   6. Drop the entry, and log `writer_spool_reclaimed` (spool, set, bytes, superseding set).

   Any refusal logs `writer_spool_retained` with its reason (`journal`, `fence`, `identity` or `unlink`). A reclamation never changes the cycle's outcome or its HTTP answer, as a failed settle never does (port item 4).
5. **Residuals.**
   - The fence check and the unlink are not atomic. A transfer between them lets a just-fenced attempt unlink one spool that a later confirmed set of its own had already superseded. It is the same class as the final-check residual (B02), and the journal entry precedes the unlink. Since review 9e5b16c8 F1, only local syscalls separate them: the identity check's no-follow open and `fstat`, then the unlink.
   - **The namespace assumption (review 9e5b16c8 F1).** The attempt's directories are private to its single writer process: the writer creates `backup-state` (when absent) and `staging` itself, 0700 under its own uid (`cloud_backup::create_private_subdir`), inside the image root, whose group and other bits S2 refuses. A concurrent mutator with the writer's uid is out of scope. The remaining local window, between the identity check's `fstat` and `remove_file`, is a documented residual: a same-uid rename in that window could still delete a replacement. No Windows handle-bound delete is needed, because production is Linux.
   - A crash after the journal entry leaves the file present or absent. S6's inventory reads it as S2 states:
     - an intent with the file present is retained, and the walk still counts it in U;
     - an intent with the file absent is reclaimed;
     - a missing file with no intent is an anomaly, and refused.

     A crash during the append leaves a torn final line, which counts as not written. Its call never returned `Ok`, so S3 unlinked nothing. The next attempt never touches any of these.
6. **Steady state.**
   - After any run of confirmed snapshots, the attempt's spools in `staging` are exactly the latest confirmed one, plus every failed, unknown, unsettled or kept spool. So U ≤ U₀ + L + the failed, unknown, unsettled and kept spools + J, as decision 31 states.
   - During a cycle, before its confirmation, the new spool and the latest confirmed one coexist. That is 2L, which 31(b)'s (S+1)·L covers for S ≥ 1. Decision 31(b)'s sizing still budgets the worst case.
   - **The journal grows (sizing point; ruled, see this bullet's end).** Rotation means the journal's entry bound never limits an attempt's life. But nothing reclaims the journal (24(j)), and its bytes count in U through the walk.
     - Each snapshot adds 5 entries: its spool's registration and settle, its uploads' registration and settle, and one reclaim. Each checkpoint adds 2. At about 300 B per entry, that is about 1.5 KB per snapshot and 600 B per checkpoint.
     - On the schedule alone, at the policy's shortest intervals (snapshots every 300 s, checkpoints every 60 s), that is at most 4,320 entries, about 1.3 MB, a day, plus about one rotation summary. Manual runs and retries add to it.
     - So U ≤ U₀ + L + the failed, unknown, unsettled and kept spools + J, where J is the journal's bytes, which grow with the attempt's age.
     - 31(b)'s fixed headroom H ≥ 2 MiB covers about a day and a half of J at those intervals. S2's runbook capacity note gives the rate.
     - **Ruled.**
       - Accepting this design (`497de678`, `271a1109`) with S2's revised journal, the coordinator closed this item's earlier form, in which the journal's entry bound N limited an attempt's archive life. With rotation, decision 31's steady state holds for a long-lived writer, and no attempt rollover is needed.
       - On J's bytes, the coordinator ruled that 31(b) gets a journal term: nothing reclaims the journal and its bytes count in U, so a runbook note alone is not enough. The budget is C ≥ U₀ + E + (S+1)·L + H + J, so H no longer has to absorb J.
       - That ruling stated J in C2's maximum entry and summary bytes (B_e and B_s), not the 300 B average above. The PRD's decision 31(b) now states it in byte form, J = n·ℓ + r·σ over the scenario's declared maximum attempt life, from the entry counts above, and that form supersedes it. The S8 plan cites it as F2d ruling 4's journal term (2026-12-03).
       - Exceeding the budget fails closed with 507. Operators size C for the writer's planned life or plan a transfer, which starts on a fresh volume. Nothing compacts or deletes the journal (24(j) unchanged). On ACA, decision 33 allows at most one completed failover per tenant, so there the remedy is sizing.
       - The S8 generator charges J, and `docs/HA-ACA.md`'s `writer_image_space_insufficient` row sizes for it.
7. **Tests, failing first, and one mutant per condition.**
   - Tests:
     - three confirmed snapshots: after the second, the first spool is gone; after the third, the second is gone; the third stays. The fake port journals exactly the first two, each before its unlink;
     - a failed publication, an unknown outcome, an unsettled copy, a `Materialized` settle that the port refused, and an unwound cycle each keep their spool through later confirmed sets;
     - a later publication whose confirmation fails supersedes nothing;
     - a journal refusal, an identity mismatch, a fence refusal and an unlink error each keep the spool, are never retried, and leave the cycle's outcome unchanged;
     - the fake port mirrors C2's cross-check (the registration, the exact `Materialized` bytes, no earlier entry, the recomputed path), and each of its refusals, and a failed journal write, keeps the spool;
     - a planted file in `staging` that the runtime did not create, and a checkpoint, reclaim nothing;
     - a port-less runtime, and (f)'s legacy golden, are unchanged;
     - the steady-state bound.
   - The IO spies change from zero deletes to exactly the journaled reclamations: an unlink is allowed only at a path the fake port journaled, after that entry. The `state.json` replacement rule is unchanged.
   - Mutants, each killed by a named test:
     - no fence re-check;
     - the fence checked before the journal entry, or the file checked before the fence's remote read (review 9e5b16c8 F1);
     - reclaiming from a directory scan rather than the record;
     - an `Unsettled` spool reclaimed;
     - a spool whose `Materialized` settle was refused reclaimed;
     - a failed publication's spool reclaimed;
     - an unconfirmed set's spool reclaimed;
     - a spool superseded by an unconfirmed set reclaimed;
     - the latest confirmed spool reclaimed;
     - the unlink before the journal entry;
     - an unlink after a journal refusal;
     - an unlink after an identity mismatch;
     - a refused reclamation retried at the next cycle;
     - a checkpoint confirmation that reclaims;
     - a port-less runtime that reclaims;
     - a failed reclamation that fails the cycle.
8. **Docs.** `docs/HA-ACA.md` gains the two events with the implementation. There is no new error code.

### Implementation (2026-12-03, against B2's fake port)

- **Base.** `302a6ef0` (the admission-evidence design), on the merge `0beb8ba0` of HA `ab294867` (batch 26b). HA is not merged again.
- **Where.** All S3's files:
  - new `src/server/backup_policy_reclaim.rs` (`backup_policy::reclaim`): the file identity (`FileId`, read from an open handle as `tenant_provisioning::seed`'s `facts` reads it), the no-follow open, the record (`Spools`) and the reclamation;
  - new `src/server/backup_policy_reclaim_tests.rs` (`backup_policy::reclaim_tests`): the 12 tests below;
  - `cloud_backup/work.rs`: `Reclamation`; `Superseding`, with `Superseding::of` (the receipt in the observation a head CAS returned); the required trait method `reclaim_spool`; and the fake's journal with C2's cross-check;
  - `backup_policy.rs`: `Spooling::settle` also returns the spool to record, `Runtime.spools` holds the record, and `publish`'s HA branch hands each confirmed snapshot to `Spools::confirmed`, after its confirmation and before the run answers;
  - `ops.rs`: `copy_retained` returns the spool's length and its identity, read from the handle that wrote it, after its sync;
  - `backup_policy_b2_tests.rs`: the fixtures are `pub(super)`, the spies gain `retained_except` and `inotify::check_except`, and `b2_snapshot_spool_..`'s second snapshot now reclaims the first;
  - `docs/HA-ACA.md`: a paragraph after the retention paragraph (the rule and the two events), and one sentence in the 507 row.
- **What the implementation settled.** Items 1 to 6 are implemented as written, with these refinements.
  1. **One slot.** Each confirmed snapshot supersedes the recorded spool, so the record holds at most one spool, the latest, and a cycle reclaims at most one. Item 4's "oldest first" and "stops this cycle's reclamations" never apply.
  2. **A confirmed snapshot whose own spool cannot be recorded** (its `Materialized` settle was refused, or its identity could not be read) still supersedes the recorded spool. The slot is then empty, and its own spool is kept for the attempt's life.
  3. **An entry carries the port that settled it** (`reclaim::Settled`). Only a runtime with a port can record a spool, by construction, and the reclamation journals through that same port.
  4. **The order** (item 4): the journal, then the fence, then the file check, then the unlink and the directory sync. Until review 9e5b16c8 F1 the file check came before the fence (see that section below). The first refusal keeps the spool. The slot already holds the new latest by then, so a refused spool is never offered again. A panic in the port propagates, as B2's do; the slot's lock is never held across the port call.
  5. **The logs.** `writer_spool_reclaimed` (info: the spool, its set, its bytes and the superseding set) and `writer_spool_retained` (warn: the same, with `reason` `journal`, `identity`, `fence` or `unlink`, and a `detail`).
  6. **The trait method is required.** C2 must implement `reclaim_spool`, with S2's cross-check, or the merge does not compile. A refusing default would hide an omission and let the spools pile up. The fake is the only implementer today.
- **Tests.** 12 new in `server::backup_policy::reclaim_tests`, each with its own attempt nonce (0x70 to 0x84), and one changed B2 test.
  - `reclaim_keeps_only_the_latest_confirmed_spool`: three confirmed snapshots. After the second the first is gone, and after the third the second; the third stays. The fake journaled exactly the first two:
    - each with its own set and head, and the superseding set's receipt (set, head, revision and ETag, read back from the authority);
    - each while its file was still there;
    - the first after its superseding set's uploads settled.
  - `reclaim_keeps_every_spool_whose_set_was_not_confirmed`: run 1 confirms, a middle run is not confirmed, and run 3 confirms. The middle run reclaims nothing, and run 3 reclaims run 1's spool only. Five middle runs:
    - a refused upload;
    - an unresolved head CAS (`writer_authority_unresolved`);
    - a copy that fills the volume (unsettled);
    - a store panic during the upload (unwound);
    - a head CAS whose confirmation read is refused (`writer_authority_unavailable`: the receipt is not applied).
  - `reclaim_keeps_a_spool_whose_materialized_settle_was_refused`: its confirmed set still supersedes the spool before it. It is never journaled; the next confirmed spool is.
  - `reclaim_keeps_a_spool_without_an_identity`: the same shape, with its identity unreadable (`reclaim::NO_IDENTITY`).
  - `reclaim_a_journal_refusal_keeps_the_spool_for_good`: the cycle answers its set, and the latch stays open. The spool is offered once and never again; the next spool is reclaimed.
  - `reclaim_a_cross_check_refusal_keeps_the_spool`: the fake refuses, as C2 does, an unregistered spool, another path, other bytes and an earlier reclaim entry (since review 9e5b16c8 F2, the case is named "a closed registration"). Each keeps the spool, and the cycle answers its set.
  - `reclaim_an_identity_mismatch_keeps_the_file`: between the journal entry and the check, the spool is replaced by another file with the same bytes, grown by one byte, or (Unix) replaced by a link to it. Nothing is unlinked.
  - `reclaim_rechecks_the_fence_after_the_journal_entry` (named `reclaim_rechecks_the_fence_immediately_before_the_unlink` until review 9e5b16c8 F1): the authority moves to a prepared transfer while the port journals. The recheck fences the writer, nothing is unlinked, and the cycle still answers its confirmed set.
  - `reclaim_an_unlink_error_keeps_the_spool_for_good`: never offered again; the next spool is reclaimed.
  - `reclaim_a_checkpoint_and_a_planted_file_reclaim_nothing`: a file planted in `staging` under a spool's name, and a checkpoint, reclaim nothing. The next snapshot reclaims only the spool before it.
  - `reclaim_the_io_spies_see_exactly_the_journaled_reclamations`: across a superseding snapshot, the tree spy and (Linux) the event spy see exactly one removal, the journaled spool, and nothing else.
  - `reclaim_steady_state_keeps_the_latest_and_the_unconfirmed`: six cycles, with a refused upload and a full volume among them. After each confirmed cycle, `staging` holds exactly the latest confirmed spool and the unconfirmed ones; three reclamations.
  - Changed: `b2_snapshot_spool_is_reserved_before_it_exists_and_retained`. Its second snapshot now reclaims the first, journaled first, under `retained_except`.
  - Pins, unchanged:
    - `b2_a_port_less_disposable_runtime_retains_its_spools_uncharged`: no port, no record, and both spools stay;
    - (f)'s legacy golden;
    - `b2_zero_delete_at_the_real_entrypoints`, whose zero-delete rule still holds, because none of its steps confirms a second snapshot.
- **Red.** The scaffold: the port method, its types and the fake's journal; a `reclaim` module with only the test hooks; and `ops.rs` and `backup_policy.rs` as at `302a6ef0`, plus the two module lines. Nothing reclaims.
  - **Windows** (selector `reclaim_tests` and `b2_tests`): `test result: FAILED. 16 passed; 13 failed`. The 13 are the 12 new tests and `b2_snapshot_spool_..`, each at a reclamation assertion. For example:
    - `the first spool is reclaimed`, with two spools left;
    - `left: []` for the journal;
    - `one reclamation, journaled before its unlink: []`.

    The steady-state test first failed on a test defect, a write before the first baseline (`ArchiveNotReady`). Fixed, it failed red at `cycle 1`: two spools for one.
  - **Linux** (WSL, stable 1.99.1; the selector also runs `legacy_tests`), with the final tests: `test result: FAILED. 17 passed; 13 failed`, the same 13.
  - **Not failing-first:** none. Each of the 12 fails on the scaffold.
  - **Test change after the red:** the identity test's last count included its own renamed spool (`Attempt::spools` lists every `snapshot-*` name). It now checks the two spools by name.
- **Green.** Selector `server::backup_policy::reclaim_tests server::backup_policy::b2_tests server::backup_policy::legacy_tests`: on Windows 30 passed, 0 failed; on Linux 30 passed, 0 failed, with the inotify spy and the link case.
- **Mutations** (`MC`).
  - Each mutation is one exact, unique text replacement, or three in one file for MC13. They ran on this section's code, before its commit, through `mutate.py` in WSL (Ubuntu 24.04, stable 1.99.1). It journals each mutation and restores every file. After the batch, the six changed source files matched the Windows worktree byte for byte (SHA-256).
  - One lane suffices. Linux runs every test, including the inotify spy and the link case, so it also sees MC12c and MC18, which only it can observe.
  - Selector `server::backup_policy::reclaim_tests server::backup_policy::b2_tests` (29 tests).
  - 19 mutants, all killed. The second column maps them onto item 7's list. Two of item 7's mutants cannot be written as code; they are pinned instead (after the table).

  | ID | Item 7 | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|---|
  | MC1 | No fence re-check | The `fence.archive_authorized()` check before the unlink removed | 28 passed, 1 failed | `reclaim_rechecks_the_fence_..`: the earlier spool is gone, one spool left of the two kept |
  | MC2 | The fence checked before the journal entry | The fence check moved before `reclaim_spool` and the file check | 28 passed, 1 failed | The same: the transfer lands while the port journals, after the check |
  | MC3 | A directory scan | After the record's reclamation, every other `snapshot-*` file in `staging` is removed | 19 passed, 10 failed | Ten, among them `reclaim_a_checkpoint_and_a_planted_file_..`, where the planted `snapshot-abab…ab.vlite` is removed, and the journal, cross-check, identity, unlink, fence and steady-state tests |
  | MC5 | A refused `Materialized` settle reclaimed | `Ok(()) \| Err(_)` in `Spooling::settle`'s settle match | 28 passed, 1 failed | `reclaim_keeps_a_spool_whose_materialized_settle_was_refused`: `B is not recorded`, and B is journaled |
  | MC6 | A failed publication's spool reclaimed | The spool recorded at its settle, before its publication, superseding the recorded spool with the authority's current head as the receipt | 17 passed, 12 failed | `b2_snapshot_spool_..` and every reclaim test but the identity test; for example `reclaim_a_journal_refusal_..`, `left: 0`, `right: 1` |
  | MC7 | An unconfirmed set's spool reclaimed | `Spools::confirmed` called before the confirmation's `?` in `publish` | 28 passed, 1 failed | `reclaim_keeps_every_spool_whose_set_was_not_confirmed`, its receipt-not-applied case: `an unconfirmed set supersedes nothing` |
  | MC8 | A spool superseded by an unconfirmed set reclaimed | Before the confirmation's `?`, the recorded spool reclaimed, superseded by this cycle's receipt | 28 passed, 1 failed | The same case and message |
  | MC9 | The latest confirmed spool reclaimed | After the earlier spool, the slot's new latest reclaimed too | 15 passed, 14 failed | Fourteen, among them `b2_zero_delete_..` (`left: 0`, `right: 1`), `b2_snapshot_spool_..` (`the spool is retained, as uploaded`) and the steady-state test (`cycle 0`, no spool left) |
  | MC10 | The unlink before the journal entry | `unlink` moved before `reclaim_spool` | 21 passed, 8 failed | Eight, among them `b2_snapshot_spool_..`: `the spool is journaled before its unlink` (the fake's `present` flag) |
  | MC11 | An unlink after a journal refusal | `reclaim_spool`'s error ignored (`.ok()`) | 27 passed, 2 failed | `reclaim_a_journal_refusal_..`: the refused spool is gone; `reclaim_a_cross_check_refusal_..`: `an unregistered spool: the spool stays` |
  | MC12 | An unlink after an identity mismatch | The file check (`unchanged`) removed | 28 passed, 1 failed | `reclaim_an_identity_mismatch_keeps_the_file`: `another file with the same bytes: the file at the spool's path is kept` |
  | MC12b | The same | The length check removed (`if false && meta.len() != bytes`) | 28 passed, 1 failed | The same test: `one more byte: ..` |
  | MC12c | The same | The file opened with `File::open`, which follows links | 28 passed, 1 failed | The same test: `a link to the spool: ..` (Unix only) |
  | MC12d | The same | The identity comparison removed | 28 passed, 1 failed | The same test: `another file with the same bytes: ..` |
  | MC13 | A refused reclamation retried at the next cycle | `reclaim` returns whether it reclaimed, and a refused spool goes back into the slot | 27 passed, 2 failed | `reclaim_a_journal_refusal_..` (`never offered again`, `left: 1`, `right: 0`) and `reclaim_an_unlink_error_..` (`never offered again`) |
  | MC14 | A checkpoint confirmation that reclaims | After `confirm_checkpoint`, the recorded spool reclaimed, superseded by the authority's current head | 27 passed, 2 failed | `b2_zero_delete_..`: `checkpoint: staging/snapshot-… was removed, replaced or changed`; `reclaim_a_checkpoint_and_a_planted_file_..`: its journal |
  | MC16 | A failed reclamation that fails the cycle | A refusal panics (`Err((reason, detail)) => panic!(..)`) | 24 passed, 5 failed | The five refusal tests, each with its reason: `journal: Persistence`, `journal: Invalid("reclaim of an unregistered spool")`, `identity: another file`, `fence: writer_authority_unavailable`, `unlink: permission denied` |
  | MC17 | The IO spies | After the unlink, `backup-state/installation-id` removed too | 27 passed, 2 failed | `b2_snapshot_spool_..` and `reclaim_the_io_spies_..`: `installation-id was removed, replaced or changed` |
  | MC18 | The IO spies | After the unlink, `installation-id` renamed away and back | 28 passed, 1 failed | `reclaim_the_io_spies_..` only, through the event spy: `Event { dir: "…/backup-state", name: "installation-id", mask: 64, .. } renames a file other than a new state temp` |

  - Not written as code:
    - **"An `Unsettled` spool reclaimed."** An `Unsettled` settle happens only when the copy failed, and then `Spooling::settle` returns the copy's error. The cycle fails at `staged.settle()?`, before any confirmation, and there is no `Retained` (length and identity) to record. Recording one would need a fabricated identity, which MC12d's check refuses. The full-volume case of `reclaim_keeps_every_spool_whose_set_was_not_confirmed` and the steady-state test pin it.
    - **"A port-less runtime that reclaims."** A record (`reclaim::Settled`) holds the port that settled it, and a port-less runtime has none, so it records nothing by construction. `b2_a_port_less_disposable_runtime_retains_its_spools_uncharged` pins it.
    - The regular-file check in `unchanged` is defence in depth and has no mutant. The no-follow open, the length and the identity already refuse anything else at that path, so no mutant of it alone could be killed.
- **Validation**, on the mutants' tree: `302a6ef0` plus 31(c). HA is not merged again.
  - `cargo fmt --check` and `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` pass. Both `cargo check` builds (`--features server --lib` and `--features "server ha-fault-barriers" --lib`) finish with no warning.
  - Full lib with `--features server`: 3399 passed, 0 failed, 10 ignored. That is 3387 at `0beb8ba0` plus the 12 new tests. With `--features "server ha-fault-barriers"`: 3437 passed, 0 failed, 10 ignored (3425 plus the 12). Both include:
    - (f)'s golden and B2's 17;
    - S2's disposable tests;
    - C1″'s 22 `writer_authority::image::capacity` tests;
    - the legacy selectors of design section 5.
  - `graph_surface_parity`: 7 passed, 0 failed.
  - `python tests/api_reference.py`: OK, 952 items, unchanged; every new item is crate-private. `python tests/admin_route_coverage.py`: PASS, 69 method/actions across 58 paths, unchanged. `python tests/graph_build_boundary.py` and `python tests/ci_workflows.py`: OK.
  - `node tests/admin_tools.test.cjs` passes. `qualify-disposable-writer.test.ps1`: 2148 checks passed. `s8-scenarios.test.ps1`: 565 checks passed.
  - On Linux (WSL, stable 1.99.1), the green selector passes: 30 tests, with the inotify spy and the link case.

### Review 9e5b16c8: F1 and F2 (2026-12-03)

Pool review 9e5b16c8 of 31(c) at HA `d38a57d3` (report `reports/9e5b16c89bc1400eac28f9af488c631a/68adcae664dd4d548b19876456272ee3.md`, commit `de503e21`) found two defects, both reproduced. Coordinator ruling: both land in the same batch as, or before, S2's C2d part 2 and the port-mandatory flip. Base: this branch with HA `ee1d9ac7` (batch 33) merged.

- **F1 (medium): the file check did not bind the unlink.** The order was the journal, the file check, the fence, then the unlink. The fence's re-check reads the authority, which is remote I/O. A spool renamed aside and replaced during that read had already passed the file check, so the unlink deleted the replacement.
  - **Change.** `reclaim` now runs the journal, the fence, the file check, then the unlink (item 4, steps 2 to 5). No remote I/O sits between the file check and the unlink. Only local syscalls (the no-follow open, `fstat`, the unlink) now separate the fence from the unlink: the accepted residual of item 5, which now also states the namespace assumption.
  - **New test, `reclaim_checks_the_identity_after_the_fence_read`** (nonce 0x85). The fake port's `on_reclaim` arms a one-shot hook on the fence's authority `Get`. The hook renames the spool aside (`.moved`) and writes a sentinel of the same length at its path. Afterwards:
    - the sentinel survives with its bytes;
    - the moved spool keeps its length;
    - the process log holds exactly one outcome for the spool, `writer_spool_retained` with reason `identity` and detail `another file`;
    - the fence still serves, and the cycle answers its confirmed set.
  - **Renamed.** `reclaim_rechecks_the_fence_immediately_before_the_unlink` is now `reclaim_rechecks_the_fence_after_the_journal_entry` (step 3). The identity test's doc now names step 4. `docs/HA-ACA.md`'s 31(c) paragraph states the new order and lists the reasons in it.
- **F2 (low): the fake was stronger than C2's journal.** The fake refused any name it had ever reclaimed. C2's journal (`writer_authority/image/journal.rs`, `check_transition` and `apply`) keeps open state only, so a name reclaimed once can be registered, settled and reclaimed again.
  - **Change.** The port doc (`cloud_backup/work.rs`, `reclaim_spool`) and the fake now state and model open state:
    - only the name's latest registration can be open;
    - a reclaim closes one registration;
    - a later registration opens the name again.

    The fake's refusal is `reclaim of a closed registration`. S3 relies on nothing stronger, because its file check binds each reclamation to the file it recorded. S2 adds the journal-side test.
  - **New test, `reclaim_the_port_journals_once_per_registration`** (nonce 0x86). After a confirmed snapshot reclaims spool A, a second reclaim of A is refused. A new registration of A is refused while it is only reserved. Once it settles `Materialized`, it is reclaimed once, then refused again with `reclaim of a closed registration`. The journal holds A twice.
  - **Renamed.** The cross-check test's "an earlier reclaim entry" case is now named "a closed registration". It still refuses.
- **Red** on Windows. The scaffold is both tests, the renames and the docs, on the pre-review `reclaim` and fake. Selector `server::backup_policy::reclaim_tests::`: `test result: FAILED. 12 passed; 2 failed`.
  - `reclaim_checks_the_identity_after_the_fence_read`: `the sentinel at the spool's path survives`, `left: Err(NotFound)`, `right: Ok(true)`. The old order deleted the replacement.
  - `reclaim_the_port_journals_once_per_registration`: `a new registration opens the name again`, `left: Err(Invalid("reclaim journaled before"))`, `right: Ok(())`.
  - **Not failing-first:** none of the two.
  - **Test change after the red.** The reserved-only refusal (`the open registration is the new one, not yet materialized`) was added after the first green, to kill MR8. It passes on the pre-review fake too, whose lifetime check refuses.
- **Green.** Selector `server::backup_policy::reclaim_tests server::backup_policy::b2_tests server::backup_policy::legacy_tests`: 32 passed, 0 failed on Windows, before and after that test change.
- **Mutations (MR).** One exact, unique text replacement each, run on the Windows lane by `mutate-multi.ps1`, which restores every file and re-checks its SHA-256. Selector `server::backup_policy::reclaim_tests server::backup_policy::b2_tests` (31 tests). 8 mutants, all killed.

  | ID | Condition | Exact mutation | Result | Failing tests and message |
  |---|---|---|---|---|
  | MR1 | F1: the file check before the fence's remote read | The pre-review order: the `unchanged` check moved before `fence.archive_authorized()` | 30 passed, 1 failed | `reclaim_checks_the_identity_after_the_fence_read`: `the sentinel at the spool's path survives`, `left: Err(NotFound)` |
  | MR2 | The fence checked before the journal entry | `fence.archive_authorized()` moved before `reclaim_spool` | 29 passed, 2 failed | `reclaim_rechecks_the_fence_after_the_journal_entry`: one spool kept of the two; the identity test's hook, which now fires after the unlink, finds no spool to rename (`NotFound`) |
  | MR3 | No fence re-check | The `fence.archive_authorized()` check removed | 29 passed, 2 failed | The same two, with the same messages |
  | MR4 | No file check | The `unchanged` check removed | 29 passed, 2 failed | `reclaim_checks_the_identity_after_the_fence_read` (`left: Err(NotFound)`) and `reclaim_an_identity_mismatch_keeps_the_file` (`another file with the same bytes: the file at the spool's path is kept`) |
  | MR5 | The unlink before the file check | `unlink` moved before `unchanged` | 29 passed, 2 failed | The same two, with the same messages |
  | MR6 | F2: the fake's lifetime check | `if closed >= registered` became `if closed > 0` | 30 passed, 1 failed | `reclaim_the_port_journals_once_per_registration`: `a new registration opens the name again`, `left: Err(Invalid("reclaim of a closed registration"))` |
  | MR7 | F2: a closed registration reclaimed again | `if closed >= registered` became `if closed > registered` | 29 passed, 2 failed | `reclaim_the_port_journals_once_per_registration` (`its registration is closed`) and `reclaim_a_cross_check_refusal_keeps_the_spool` (`a closed registration: refused`, `left: 2`, `right: 1`) |
  | MR8 | F2: the name's first registration checked, not its open one | `registrations.last()` became `registrations.first()` | 30 passed, 1 failed | `reclaim_the_port_journals_once_per_registration`: `the open registration is the new one, not yet materialized` |

  - MR1 is the mutant the review asked for: the pre-review order itself.
  - The local check-to-unlink window (item 5's residual) has no mutant. It is not a code path; no in-process test can rename between `fstat` and `remove_file`.
- **Validation**, on this branch with HA `ee1d9ac7` merged:
  - `cargo fmt --check` passes, and so does `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`.
  - Full lib with `--features server`: 3607 passed, 0 failed, 10 ignored. With `--features "server ha-fault-barriers"`: 3647 passed, 0 failed, 10 ignored. Both include (f)'s legacy golden, B2's tests and the legacy selectors of design section 5.
  - `python tests/api_reference.py`: OK, 952 items, unchanged; nothing public changed.
  - On Linux (WSL, stable 1.99.1), the green selector passes: 32 passed, 0 failed, with the inotify spy and the link case.

### The port-mandatory flip (port section, item 6; CR-S3-7 item 4), 2026-12-03

**Status: landed in batch 36 (HA `82bc8c28`): `9544bfc8` merged it with S2's C2d part 2, which installs the port (CR-S3-7 items 1 and 2).** It was implemented on `mahpate-ha-s3-flip`, built on `e2ccfce8`, and the coordinator held any HA fast-forward that would separate the two (item 6). S2 took installer option B, so no signature here changes: `admin.rs` opens the runtime with `Runtime::open_attempt(dir, work.attempt())`, then installs the port with `with_attempt_work(work)`, before the runtime is shared.

- **The change** is in `backup_policy.rs` only.
  - `Runtime::attempt_work`: a runtime on a disposable writer's fence (one with an attempt) that has no port now refuses 503 `writer_attempt_work_unavailable`, as one whose port accounts for another attempt already did. A legacy runtime (no attempt) still answers `None`, and the attempt is checked before the port, so it never refuses.
  - `Runtime::spool` always reserves through the port; without one it refuses with the same code. `attach` refuses first, so this second refusal is defence in depth (MF4).
  - `Spooling.charge` is no longer an `Option`: every spool has its reservation, and `Spooling::settle` always settles it.
- **Effect.** Every archive step of a port-less disposable runtime refuses before any effect: the manual run, the scheduled cycle, the archive trigger and the worker's first baseline. There is no spool, no reservation, no store write and no head; only the runtime's own `state.json` status records the failure. The data latch stays closed. A legacy runtime is unchanged.
- **Tests.**
  - `b2_a_port_less_disposable_runtime_retains_its_spools_uncharged` (ruling (a)'s interim) is replaced by `b2_a_port_less_disposable_runtime_refuses_before_any_effect`. The run and the worker's `initial_base` both refuse 503 `writer_attempt_work_unavailable`. The tree spy sees no new file and only `state.json` replaced. Both stores' listings and the authority record are unchanged, and there is no event (no port call, no store write). A write afterwards is refused `ArchiveNotReady`: the latch stays closed.
  - Fixtures that publish now get their own attempt's fake port: `b2_tests::restorable` (`Port::None` to `Port::Own`) and the disposable runtimes of `s3_tests` (`fake_port`, built from the fence's attempt). No assertion changed.
  - 31(c)'s pin "a port-less runtime that reclaims" moves to the new test: a port-less runtime now takes no spool at all.
- **Red** on `e2ccfce8`, with the test changes but without the `backup_policy.rs` change: `b2_a_port_less_disposable_runtime_refuses_before_any_effect` fails at `backup_policy_b2_tests.rs:961`, ``called `Result::unwrap_err()` on an `Ok` value``: the port-less run published a set. `0 passed; 1 failed`. The first red, on `2da2c120`, failed the same way.
- **Green.** `server::backup_policy`: 119 passed, 0 failed, 1 ignored.
- **Mutations (MF).** One exact, unique text replacement each, run on `e2ccfce8` plus the flip by `mutate-multi.ps1` (Windows lane), which restores the file and re-checks its SHA-256. Selector `server::backup_policy` (119 tests, 1 ignored). The same four ran with the same outcomes on the first base, `2da2c120`.

  | ID | Mutation | Result | Failing tests and message |
  |---|---|---|---|
  | MF1 | The interim: a port-less disposable runtime answers `None` and goes on, as before the flip | 118 passed, 1 failed | `b2_a_port_less_disposable_runtime_refuses_before_any_effect` |
  | MF2 | `attach` swallows the port refusal (`.ok().flatten()`), so it surfaces only at the spool, after the owner's Put | 117 passed, 2 failed | `b2_a_port_of_another_attempt_refuses_before_any_effect` and the flip test |
  | MF3 | The port checked before the attempt, so a legacy runtime (no attempt, no port) refuses | 78 passed, 41 failed | Every legacy and plain-writer archive test, among them (f)'s golden `legacy_archive_and_admission_are_byte_compatible` (`transcript line 12`, `left: "initial_base again"`) |
  | MF4 | The spool's own refusal made `unreachable!` | 119 passed: survives | Equivalent: `attach` refuses a port-less runtime first, so the spool's refusal is defence in depth that no caller reaches |
- **Validation**, on `e2ccfce8` plus the flip:
  - `cargo fmt --check` passes, and so does `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`.
  - Full lib with `--features server`: 3607 passed, 0 failed, 10 ignored, the same count as `e2ccfce8` (one test replaced by another). It includes (f)'s legacy golden and the legacy selectors of design section 5.
  - `python tests/api_reference.py`: OK, 952 items, unchanged.
- **Not green alone, by design: it lands with S2's part 2.**
  - Full lib with `--features "server ha-fault-barriers"`: 3640 passed, 7 failed, 10 ignored. The seven are S2's, in `server::writer_authority::disposable::tests::flow`, and each fails on 503 `writer_attempt_work_unavailable`: they open a disposable runtime without a port (the flow fixture, `writer_authority/disposable/tests.rs`). S2's part 2 installs a port there.
    - `a_group_committed_transfer_after_the_commit_check_leaves_the_outcome_unknown`
    - `a_group_committed_write_reaches_its_request_barriers_in_order`
    - `a_selected_write_reaches_its_request_barriers_in_order`
    - `a_transfer_after_the_commit_check_leaves_the_outcome_unknown`
    - `a_transfer_after_the_final_check_is_the_permitted_residual`
    - `the_first_head_worker_runs_beside_the_served_router`
    - `the_pre_bind_claim_barrier_parks_before_any_service_and_the_worker_passes_unarmed`
  - Not run here: the real binary's disposable writer has no port until S2's part 2 installs one in `admin.rs`. On this branch alone, it therefore refuses every archive step, its latch never opens, and the S7 Azurite targets fail (`ha_disposable_writer_azurite` and `ha_disposable_writer_admission`). They run in the ha-azurite job of the batch that carries both.

## E7 lane A: S3's admission adapter under E5's driver (decision 34)

**Status (2026-12-04): implemented on `mahpate-ha-s3-lane-a` (`4833d0ac`).** This is decision 34, from pool report `d63743b7` (section 4.3). The branch is the E7 lane base for S and V (`ebfcdf8d`: lane base `7faa55f1` with S2's C2c), with CR-A-1 merged (`4cf4fd2a`, `Landed::over`; S5 adopted it in `6d95ad81`). It changes one file, `src/server/failover_suffix/admission_adapter_tests.rs`, which item 0 registers; the file's scaffold test is replaced. Nothing changes in `writer_admission.rs`, in B2 or in startup.

- **What the tests compose.**
  - **A real world.** `cloud_recovery::tests::setup_ha_profiled(DisposableV1)` gives a disposable-v1 archive serving at E with head H. T moves its authority to E+1 over that store (`Landed::over`). The successor B claims E+1 and republishes H's objects as its first set at E+1, as `enrollment::tests::setup_strict_ha` does. B writes S2's canonical claim receipt, which binds T's revision, ETag and base. B's fence (`WriterFence::disposable`, whose `ClaimLinkage` binds generation 0) then confirms that set as its first head: its latch opens, and its admission record is published.
  - **S's result.** E5's `StartupPort` returns the canonical `claim.json` as a `StartupBinding` with no first head. Since S round 3 (`mahpate-ha-s3-lane-s-r3`, on `05667773`), it is packet S's real `StartupAdapter`, over B's canonical claim, B's registered attempt history (`LocalClaimHistory`, until producer 1's ledger is wired) and the trusted target and context. Until then, packet S's adapter was `unwired()` at `ebfcdf8d`, so the tests read the binding from `claim.json` themselves; test 1 still checks S's result against that independent read.
  - **The construction.** Lane I's `ProductionPorts` has no constructor until item 8, so `World::admission_port` stands in for it: `Adapter::new(sets, target, landed.record().clone(), 0)`. The route binding generation is the trusted profile's. It is 0, because a disposable writer refuses any memory-bindings file at startup (decision 27), so its claim binds generation 0. It is never L (`landed.lifecycle_generation()`, 1 here) and never a route generation A.
- **Tests** (5; selector `server::failover::operations::phase_two::lifecycle::suffix::admission_adapter_tests`). The adapter's own checks (its codec, each refused field and each pending category) stay in `writer_admission_tests` and are not repeated.
  1. `the_production_port_composes_ss_claim_with_its_first_head_and_record`: S's claim, then K1's first head over T's record, then the admission record's exact receipt (its name, the SHA-256 of its bytes and its ETag). S's claim is carried unchanged, and the receipt's revision is neither the first head's ETag nor the claim's (A4).
  2. `the_route_binding_generation_is_the_profiles_never_l_or_a`: built with L's generation or a route generation (8), the port refuses B's first head as Pending `Invalid` `first-head`, so no admission is ever read. Built with the profile's, it passes (A2).
  3. `missing_changed_or_unreadable_admission_makes_no_route_call`: under E5's driver, the run stops at admission when the record is missing, unreadable (a refused Get) or malformed, or binds another startup (its nonce) or an earlier opened head. It then makes no closure binding (the step after admission), no route call and no `AdmissionConfirmed`. Unbroken, the same run journals the record's exact receipt and reaches the closure binding once (A1).
  4. `admission_may_lag_a_latch_that_is_already_open`: the record's first publication fails, so B's latch is open (`admit_mutation` passes) with no record, and the run stops at admission. Once `retry_admission_record` publishes it, a rerun confirms it.
  5. `a_rerun_rereads_admission_and_never_trusts_its_event`: after a run has journaled `AdmissionConfirmed`, the record is rewritten with the same bytes (a new ETag), then removed. Each rerun stops at admission, and the journal keeps its one event (A3).
- **Not failing-first.** The adapter, the driver and the fence are unchanged, so every assertion holds on its first run: 5 passed. The red evidence is by mutation.
- **Mutations (A1-A4).** One exact, unique text replacement each, run by `mutate-multi.ps1` (Windows lane), which restores each file and re-checks its SHA-256. The selector is lane A's tests and the adapter's own (`server::writer_fence::admission_record::tests`, 22 tests); for the driver mutants, E5's driver tests too (`...suffix::driver::tests`, 23). All 9 are killed.

  | ID | Mutation | Result | Lane A's failing tests | Other failing tests |
  |---|---|---|---|---|
  | A1a | `admitted` returns the first head's receipt without reading the record | 16 passed, 11 failed | 4: all but the generation test | 7 of the adapter's |
  | A1b | A missing or unreadable record falls back to the first head's receipt | 24 passed, 3 failed | tests 3 and 4 | `admitted_reads_a_missing_unreadable_or_malformed_record_as_pending` |
  | A1c | The driver takes the first head as admission and never asks | 31 passed, 19 failed | tests 3, 4 and 5 | 16 of E5's driver tests |
  | A2a | The construction binds the route generation A (8) | 22 passed, 5 failed | all 5 | none |
  | A2l | The construction binds L's generation (1) | 22 passed, 5 failed | all 5 | none |
  | A2k | K1 ignores the route binding generation (`enrollment.rs`) | 26 passed, 1 failed | test 2 | none in this selector |
  | A3 | The driver uses its journaled `AdmissionConfirmed` when there is one | 49 passed, 1 failed | test 5 | none: E5's 23 driver tests pass |
  | A4f | The receipt carries the first head's ETag | 22 passed, 5 failed | tests 1, 3, 4 and 5 | `admitted_returns_the_records_exact_receipt` |
  | A4c | The receipt carries the claim's ETag | 22 passed, 5 failed | tests 1, 3, 4 and 5 | `admitted_returns_the_records_exact_receipt` |

  - Only lane A's rerun test catches A3. E5's own driver tests cover a rerun's completion (`completion_rereads_every_dependency_instead_of_trusting_events`), not the drive path's admission step.
  - A2a and A2l mutate only the stand-in, because lane I's item 8 owns the production construction. Test 2 is the oracle for item 8; the coordinator passed it to S5.
  - A1a and A1b ran with an earlier, equivalent form of one assertion in test 5 (`[exact.clone()]`), and A1c's build may have read either form. A2a onward ran with the final form, `std::slice::from_ref(&exact)`, which clippy 1.100.0's `cloned_ref_to_slice_refs` requires.
- **Validation**, on the final tree (`4833d0ac`, whose test file's blob is the linted bytes):
  - `cargo fmt --check` passes. On Linux, `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` passes (449 s); its first run failed only on that `cloned_ref_to_slice_refs`.
  - Full lib with `--features server` (Windows): 3683 passed, 0 failed, 10 ignored.
  - `python tests/api_reference.py`: OK, 952 items, unchanged. The file adds no public API.
- **When S lands: done in S round 3.** `World::startup` is packet S's `StartupAdapter` over the same claim; the five assertions stay, and S round 3 adds two fence probes (`dd009-e7-s.md`, "Round 3"):
  6. `a_later_transfer_fences_s_and_a_alike`: with B's claim present and the authority at E+2, S, A and `run_suffix` all refuse `writer_fenced`, with no closure binding, route call or admission event.
  7. `a_fence_dominates_missing_or_invalid_claim_evidence`: with B's claim absent, its claim request absent or its claim malformed under E+2, A and S both refuse `writer_fenced` (S-3, found by this composition).

## Change requests

Raised by this slice series for files outside its write scope. Each names its owner, the exact change, and the S3 test that proves the S3 side.

- **CR-S3-1 (owner: `writer_authority.rs`, `src/bin/vlite-server.rs`). Startup wiring of a `disposable-v1` writer.**
  1. After S2's one-shot claim (`dd009-s2-interface.md` section 9 step 8), build `writer_fence::attempt::AttemptIdentity` from `PreparedImage` (section 6 table) and call `writer_fence::admission::bind(Some(identity), Some(&policy))`. Refuse startup on its error, before any data path exists. A legacy start calls `bind(None, policy)`, which must return `Profile::Legacy`, and keeps `WriterFence::new`.
  2. For `Profile::Disposable { identity, budget }`, build the fence with `WriterFence::disposable(store, claim, identity, linkage, budget)` instead of `WriterFence::new(..).with_target(..)` (the target comes from the identity). `linkage` is `writer_fence::attempt::ClaimLinkage`: the SHA-256 of the exact `claim.json` bytes (CR-S4-1a I-1) and the claim-time `Bindings::binding_generation()`, always 0 for a disposable writer because it refuses any memory-bindings file at startup (decision 27; slice (d) part 2). Then make the same `Claiming`, `Recovering`, `Serving` transitions as today (decision 9: ownership serves at the claim; the latch keeps data closed).
  3. Once the restored database is open, and before the handle serves, call `fence.install_meter(&mut database)` (slice c). It begins the ledger at the database's sequence C0 and installs the engine meter. Do not also call `begin_ledger`: the ledger begins once, so the second call refuses. It must run before the runtime's first publication (`Service::initialize_archive_base`): without the ledger a disposable cut fails closed with 503 `writer_archive_position_unknown` (slice d).
  4. Never call `confirm_snapshot` from startup. The latch opens only through the runtime's first confirmed baseline (slice d). The barrier `after-claim-before-first-head` is the first statement of `Runtime::initial_base` (slice d).
  5. Coordinator decision 22(e): run `Service::initialize_archive_base` on a worker started after the data listener binds, not awaited before `serve` as `vlite-server.rs:1303` does today. It needs archive authorization only, never the data latch (slice d).
  - S3 side: `disposable_claim_authorizes_archive_but_not_data`, `disposable_router_serves_no_data_before_its_first_baseline`, `disposable_recheck_fences_a_transfer_before_the_first_head`, and slice (d)'s `disposable_no_data_before_the_runtimes_confirmed_first_head` and `disposable_first_head_barriers_pause_exactly_on_the_first_head_path`.
- **CR-S3-2 (resolved by coordinator decision 12; implemented in slice (b2) inside `WriterFence::admit`, no integrator change). Archive-control admin routes on a disposable writer.**
  - Decision 12a admits exactly `POST /v1/admin/cloud-backup/run` on ownership alone. Decision 12b exempts no drill: a disposable policy needs `drill_every` 0, and the manual drill route is refused in slice (c).
  - Original request: every non-read route is a data mutation for `WriterFence::admit`. So on a disposable writer, an operator cannot force a snapshot (`POST /v1/admin/cloud-backup/run`, routed in `backup_policy.rs:2285`) while the latch is closed, the position is unknown or the budget is exhausted, which is exactly when an archive is wanted. The scheduled archive cycle is not an HTTP request, so it still runs and recovers the latch and the budget without the operator.
  - Original proposal: admit `POST /v1/admin/cloud-backup/run` (and `.../sets/{id}/drill`, which never touches the live database) with ownership only (`archive_authorized`) on disposable fences. Keep `restore`, `pins`, `configure` and `collect` as they are (collection is refused for disposable writers in slice (g)). Legacy is unchanged. The classification can live in `WriterFence::admit`, inside the S3 scope, once the coordinator accepts it. The drill half was declined (decision 12b).
- **CR-S3-3 (owner, S2: `src/bin/vlite-server.rs`, `writer_authority.rs`). A `disposable-v1` writer never has `VLITE_ADMIN_DIR`.**
  - Several data-path subsystems are not gated one by one by S3, because each needs the admin directory. They are webhooks (change-feed readers), managed compaction and its scheduler, local scheduled backups and drills, admin restores and select, tenant deployments, and dashboard sign-in state.
  - Today a disposable writer cannot have that directory. `--archive-policy-file` together with `VLITE_ADMIN_DIR` is refused (`vlite-server.rs:687`), and `bind` refuses an enrolled attempt without a policy. The S2 interface freeze does not state this, though, so a later startup path could take the policy from the admin directory's runtime state instead.
  - Request: state in `dd009-s2-interface.md` that a `disposable-v1` start requires `--archive-policy-file` and refuses `VLITE_ADMIN_DIR` (`invalid_arguments`). Pin it with a CLI test next to the existing `--archive-policy-file` refusal.
  - S3 side: `disposable_router_refuses_every_data_class_before_its_baseline` (the routes of those subsystems are latched in any case), and the meter, which refuses any frame they would commit.
- **CR-S3-4 (integrator: `src/server.rs`). Engine refusals and the compaction successor. Done in S3 at the coordinator's direction (2026-12-02), at these two `server.rs` sites only; part 2 refuses and does not reinstall the meter. See the CR-S3-4 section above.**
  1. `impl From<Error> for ApiError`: before the final `error => internal(error)` arm, map `crate::commit_refusal(&error)` to `ApiError::from(refusal)`, exactly as `writer_fence::admission::engine_error` does. Without it, a frame the meter refuses after its request was admitted answers 500 `internal` instead of its 503 (`writer_unarchived_budget_exceeded`, `writer_archive_position_unknown`, or `writer_authority_unavailable` for `WriterClosed`). That is the queued or grouped race the meter exists for. Nothing is appended either way. Test to add with the change: a router-level version of `disposable_group_and_queued_writes_cannot_oversubscribe` that asserts the 503 on the refused requests.
  2. `Service::successor` (`server.rs:674`) clones the fence onto a new database without the meter. A disposable writer cannot reach it today (managed compaction needs the admin directory, CR-S3-3). Still, the successor must refuse a disposable fence (`writer_fence.is_disposable()`) until compaction is designed for it; alternatively it can call `install_meter` on the new database and mark the archived position unknown. Test to add: `successor` of a disposable service refuses, or the successor's first frame is metered.
- **CR-S3-5 (owner: `cloud_backup/archive.rs`; lent to S3 for slices (d) and (g) by decision 24(h), so S3 can make it if the coordinator wants it). The checkpoint receipt should be the exact CAS observation.**
  - `Sets::append_checkpoint_ha` discards the `Observed` that `advance_head` returns, unlike `Sets::publish_ha`. So slice (d) checks a checkpoint receipt against the authority record that `confirm_checkpoint`'s ownership revalidation reads.
  - That is not a safety gap. The read is at least as recent as the CAS, and a head moved since then fails closed: the position becomes unknown and the next cycle snapshots.
  - Request: return `(HaCheckpoint, Observed)`, or add a variant that does, and compare the receipt with that observation as `confirm_snapshot` does.
  - Callers: `backup_policy.rs`, `cloud_recovery.rs:1108` (not S3's) and the tests in `cloud_backup/archive.rs`.
- **CR-S3-6 (owner, S2d: `writer_authority.rs`, `src/bin/vlite-server.rs`, and S2c2's claim publication). Slice (g) wiring (ruling 4).**
  1. Build a `disposable-v1` writer's archive runtime with `backup_policy::Runtime::open_attempt(dir, &attempt)` on this attempt's own `backup-state` directory (`dd009-s2-interface.md` section 4), never with `Runtime::open`. `attempt` is the same `AttemptIdentity` handed to `WriterFence::disposable`; the runtime takes its `before-backup-state-write` site from it. It refuses startup with `writer_archive_state_not_fresh` when the directory holds anything, and never clears it. A legacy start keeps `Runtime::open`. Available since part 1, `bfffc7e5`.
  2. Publish `claim.json` under the namespace the collector probes: `{prefix}{cloud_backup::WRITER_ATTEMPTS}v1/e-{E:020}/claim.json` in the coordination store, beside `writer_fence::first_head::first_head_name`. Build the name from that constant rather than a literal, so the probe and the publication cannot drift. HA `63197e0f` has no claim publication yet.
  - S3 side: `disposable_runtime_opens_only_a_fresh_attempt_directory`, `disposable_backup_state_write_pauses_before_the_state_file_is_replaced` and `managed_writer_history_refuses_a_missing_or_unmarked_record` (its `claim.json` case).
- **CR-S3-7 (owner, S2 slice C: `writer_authority.rs`, `writer_authority/image*`, `src/server/admin.rs`, `src/bin/vlite-server.rs`). Wire the B2 ↔ C port** (see the port section above).
  1. Implement `cloud_backup::work::AttemptWork` for one attempt on the private-volume ledger and the work journal: process-safe serialization, sample CAS, durable before returning. An ambiguous outcome stays charged or open, and unproven exclusivity is an error (24(e)).
  2. Install it on every disposable writer's runtime with `Runtime::with_attempt_work`, right after `Runtime::open_attempt` (`admin.rs:444`), before the runtime is shared.
  3. In `restore_base`'s disposable path, follow the order in the port section, item 3: reserve the plan's peak before `Attempt::allocate`, then mint `RestorePermit::new(nonce, E, base, plan, reservation, download/)` for the empty `download/`, and call `Sets::restore_permitted` instead of `fetch_with` and `restore_ha_head`. Keep the operation pin and its release around it, and map its 507 as today's startup refusal.
  4. In the same batch, S3 flips a port-less disposable snapshot to refuse (port section, item 6). S2's disposable tests then install a port; B2's test fake (`cloud_backup::work::fake`) is available for that. Done: see "The port-mandatory flip".
  - S3 side: B2's tests, listed in the port section, item 7.
- **CR-S3-8 (owner: E5 or E7, the production `SuffixPorts`). Construct S3's `AdmissionPort` adapter** (see "Admission evidence" above, items 7 and 9).
  1. Make it the production `SuffixPorts::Admission`, constructed with the four inputs it needs: the coordination `Sets`, the archive target bytes, T's record (`landed.record()`) and the route binding generation. Decision 34 fixes that generation's source: the trusted plan or profile, 0 for a disposable-v1 writer, never L and never a route generation A. Lane A's `the_route_binding_generation_is_the_profiles_never_l_or_a` is its oracle (section "E7 lane A").
  2. Map its error type one to one onto `PortError::{Pending, Refused}`, unless E5's `driver.rs` exists when S3 implements it, in which case the adapter returns `PortError` itself.
  - S3 side: the producer and verifier tests in that section's item 8, including the end-to-end `a_published_admission_record_verifies_against_its_startup`.
  - **Status: accepted** (coordinator, approving `302a6ef0`). S5 wires the adapter in the production `SuffixPorts` (E7).
- **CR-S3-9 (owner: the coordinator, the PRD). Decision 31(c)'s order, after review 9e5b16c8 F1.**
  - `design-tenant-provisioning.prd.md`, decision 31(c)'s first condition, reads "Only the live attempt, with its fence re-checked immediately before the unlink." Since F1, the file check is what runs immediately before the unlink; the fence re-check precedes it, and only local syscalls separate the two.
  - Proposed text: "Only the live attempt, with its fence re-checked after the journal entry, and the file checked immediately before the unlink, with no remote I/O between that check and the unlink. The attempt's directories are private to its single writer process (0700, its uid); the local check-to-unlink window is a documented residual."
  - S3 side: `reclaim_checks_the_identity_after_the_fence_read` and `reclaim_rechecks_the_fence_after_the_journal_entry` (section "Review 9e5b16c8: F1 and F2").
