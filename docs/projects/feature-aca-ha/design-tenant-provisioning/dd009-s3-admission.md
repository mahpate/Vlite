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
- **Write scope.** `src/server/writer_fence.rs`, `writer_fence_wiring_tests.rs`, `backup_policy.rs`, `group_commit.rs`, `ops.rs`, `src/lib.rs` (the commit-admission hook and its tests only), the new `src/server/archive_admission.rs` and `writer_attempt.rs` (declared from `writer_fence.rs` as `writer_fence::admission` and `writer_fence::attempt`), the new `src/server/backup_policy_s3_tests.rs` (declared from `backup_policy.rs`), and this file. No S2, S5, integrator, `Cargo.*`, `.github`, `deploy` or PRD file is edited; needed changes there are change requests (CR-S3-n) at the end.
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

## Change requests

Raised by this slice series for files outside its write scope. Each names its owner, the exact change, and the S3 test that proves the S3 side.

- **CR-S3-1 (owner: `writer_authority.rs`, `src/bin/vlite-server.rs`). Startup wiring of a `disposable-v1` writer.**
  1. After S2's one-shot claim (`dd009-s2-interface.md` section 9 step 8), build `writer_fence::attempt::AttemptIdentity` from `PreparedImage` (section 6 table) and call `writer_fence::admission::bind(Some(identity), Some(&policy))`. Refuse startup on its error, before any data path exists. A legacy start calls `bind(None, policy)`, which must return `Profile::Legacy`, and keeps `WriterFence::new`.
  2. For `Profile::Disposable { identity, budget }`, build the fence with `WriterFence::disposable(store, claim, identity, budget)` instead of `WriterFence::new(..).with_target(..)` (the target comes from the identity). Then make the same `Claiming`, `Recovering`, `Serving` transitions as today (decision 9: ownership serves at the claim; the latch keeps data closed).
  3. Once the restored database is open, call `fence.begin_ledger(database.sequence)`. From slice (c) this becomes `fence.install_meter(&mut database)`, which also installs the engine meter.
  4. Never call `confirm_snapshot` from startup. The latch opens only through the runtime's first confirmed baseline (slice d), after the barrier `after-claim-before-first-head`.
  - S3 side: `disposable_claim_authorizes_archive_but_not_data`, `disposable_router_serves_no_data_before_its_first_baseline` and `disposable_recheck_fences_a_transfer_before_the_first_head`.
- **CR-S3-2 (resolved by coordinator decision 12; implemented in slice (b2) inside `WriterFence::admit`, no integrator change). Archive-control admin routes on a disposable writer.**
  - Decision 12a admits exactly `POST /v1/admin/cloud-backup/run` on ownership alone. Decision 12b exempts no drill: a disposable policy needs `drill_every` 0, and the manual drill route is refused in slice (c).
  - Original request: every non-read route is a data mutation for `WriterFence::admit`. So on a disposable writer, an operator cannot force a snapshot (`POST /v1/admin/cloud-backup/run`, routed in `backup_policy.rs:2285`) while the latch is closed, the position is unknown or the budget is exhausted, which is exactly when an archive is wanted. The scheduled archive cycle is not an HTTP request, so it still runs and recovers the latch and the budget without the operator.
  - Original proposal: admit `POST /v1/admin/cloud-backup/run` (and `.../sets/{id}/drill`, which never touches the live database) with ownership only (`archive_authorized`) on disposable fences. Keep `restore`, `pins`, `configure` and `collect` as they are (collection is refused for disposable writers in slice (g)). Legacy is unchanged. The classification can live in `WriterFence::admit`, inside the S3 scope, once the coordinator accepts it. The drill half was declined (decision 12b).