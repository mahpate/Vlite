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
- **Write scope.** `src/server/writer_fence.rs`, `writer_fence_wiring_tests.rs`, `backup_policy.rs`, `group_commit.rs`, `ops.rs`, `src/lib.rs` (the commit-admission hook and its tests only), the new `src/server/archive_admission.rs`, `writer_attempt.rs` and `archive_meter_tests.rs` (declared from `writer_fence.rs` as `writer_fence::admission`, `writer_fence::attempt` and the test-only `writer_fence::meter_tests`), the new `src/server/backup_policy_s3_tests.rs` (declared from `backup_policy.rs`), and this file. The coordinator added two `src/server.rs` sites for CR-S3-4 only: the last arm of `From<Error> for ApiError` and the first statement of `Service::successor`. No other S2, S5, integrator, `Cargo.*`, `.github`, `deploy` or PRD file is edited; needed changes there are change requests (CR-S3-n) at the end.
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
  5. Legacy is byte-for-byte unchanged. Here: legacy fences take the old branches, and the existing suites pass. The full regression test comes in slice (f).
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

## Change requests

Raised by this slice series for files outside its write scope. Each names its owner, the exact change, and the S3 test that proves the S3 side.

- **CR-S3-1 (owner: `writer_authority.rs`, `src/bin/vlite-server.rs`). Startup wiring of a `disposable-v1` writer.**
  1. After S2's one-shot claim (`dd009-s2-interface.md` section 9 step 8), build `writer_fence::attempt::AttemptIdentity` from `PreparedImage` (section 6 table) and call `writer_fence::admission::bind(Some(identity), Some(&policy))`. Refuse startup on its error, before any data path exists. A legacy start calls `bind(None, policy)`, which must return `Profile::Legacy`, and keeps `WriterFence::new`.
  2. For `Profile::Disposable { identity, budget }`, build the fence with `WriterFence::disposable(store, claim, identity, budget)` instead of `WriterFence::new(..).with_target(..)` (the target comes from the identity). Then make the same `Claiming`, `Recovering`, `Serving` transitions as today (decision 9: ownership serves at the claim; the latch keeps data closed).
  3. Once the restored database is open, and before the handle serves, call `fence.install_meter(&mut database)` (slice c). It begins the ledger at the database's sequence C0 and installs the engine meter. Do not also call `begin_ledger`: the ledger begins once, so the second call refuses.
  4. Never call `confirm_snapshot` from startup. The latch opens only through the runtime's first confirmed baseline (slice d), after the barrier `after-claim-before-first-head`.
  - S3 side: `disposable_claim_authorizes_archive_but_not_data`, `disposable_router_serves_no_data_before_its_first_baseline` and `disposable_recheck_fences_a_transfer_before_the_first_head`.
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