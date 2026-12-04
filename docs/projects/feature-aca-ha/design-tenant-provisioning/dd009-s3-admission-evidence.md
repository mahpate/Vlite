# DD-009 S3 admission evidence

## Result and integration requirement

Implemented the canonical admission record, open-then-record producer, immutable
create-only publication/readback, final conflict state, bounded runtime retries,
fresh verifier, and E5 `AdmissionPort` adapter. No production constructor/caller,
process barrier, dependency, error code, or status/API field was added.

**Integration is not green:** one existing first-head test still asserts that
`first-head.json` is the *only* attempt object. The new, required `admission.json`
makes that assertion obsolete. It is outside this brief's permitted
`writer_fence.rs` editing regions and was deliberately left unchanged. See
"Needed from S3" below. All 22 new tests pass; all 26 semantic mutants compiled
and were killed with exit 101 and a failing test result, not compilation errors.

**Resolved by S3 (2026-12-03):** that test now expects both attempt objects, and
the full lib is green with both feature sets on Windows. Batch 34's CI ran the
all-features suite green on Linux. See "Needed from S3", Resolution.

The adapter implements the actual E5 trait at
`server::failover::operations::phase_two::lifecycle::suffix::driver::AdmissionPort`.
There is no `server::failover_suffix` module in this checkout. Its constructor
takes `Sets`, archive target bytes, T's authority record and route generation;
E7 still owns the production construction site.

## Implementation and coverage

- The opening critical section fixes the record only on `Ok(true)`, using the
  revalidation observation, not the head CAS's observation. A moved head marks
  evidence unrecordable and logs `head_moved` without reclosing the data latch.
- The confirmed first-head digest is retained independently of subsequent
  baselines. Publication occurs after `verify_then` releases the gate. Failed
  and unresolved writes retain identical pending bytes; conflict is final.
  Published evidence is never recreated after deletion. Late failure cannot
  undo a successful concurrent settlement.
- Later successful snapshot/checkpoint confirmations retry pending evidence.
  The new module owns the 30,000 ms pacing constant, documented equal to the
  archive runtime's `RETRY_MS`. The ops loop polls outside the ops/database
  locks, including ordinary builds without fault controls. The fallback respects
  shutdown. Terminal or uncertain gates do not retry.
- `backup_policy.rs` adds only a new `Runtime` impl/method beside
  `poll_ha_archive`, because `Handle::writer_fence` is private there. No runtime
  state, archive pipeline, spool state, module declaration or status changed.
  The `ops.rs` change is one contiguous `run_loop` hunk.
- The verifier checks the locators first, then freshly reads authority, classifies
  superseded epochs as 409 `writer_fenced`, rereads both prerequisite receipts
  with digest and ETag checks, strictly decodes admission, and binds every row-8
  field. It returns admission's own exact digest and ETag. It has no effects and
  never returns `Unresolved`.
- First-head observation runs K1 with the lifecycle and route generation,
  checks the startup claim's name/digest/ETag, writer, epoch and nonce, and
  returns the exact first-head reference. Its K1 observation helper covers
  matching, changed-claim and superseded cases; the trait additionally checks
  the supplied landed record against its construction-time lifecycle.

All new tests are in `writer_admission_tests.rs`: the design's producer cases
and legacy pin, eight verifier/adapter cases, and additional field/event,
checkpoint-retry and late-settlement checks. The runtime case injects clock
values for the pacing boundary and then ages the pending attempt to exercise
the actual ops worker, with an ops-lock probe during publication. The end-to-end
case uses real canonical S2/K1 claim evidence, opens a real disposable fence on
the fake store, observes first head through K1, verifies the published record,
then verifies refusal after `prepare_transfer`. A01/B05 assertions remain with
their S3 owner.

## Behavioral red

Before implementing the producer, only the module declarations and the first
test were added. The test compiled and failed because the latch opened without
an admission object:

```text
cargo test --locked --features server --lib -- the_admission_record_follows_the_latch_opening
the opened latch must publish admission evidence
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3488 filtered out; finished in 0.00s
exit 101
```

The other regression tests were added during implementation; a separate
preimplementation behavioral red was not recorded for each of them.

## Required checks actually run

Windows, `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, locked dependencies. Build
outputs and command logs were outside the checkout. Final command results:

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | Passed |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | 0 | Passed |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | 0 | Passed |
| `cargo test --locked --features server --lib -- server::writer_fence server::backup_policy server::failover_suffix` | 101 | 196 passed, 1 failed, 4 ignored, 3309 filtered out |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::writer_fence` | 101 | 91 passed, 1 failed, 3 ignored, 3454 filtered out |
| `cargo test --locked --features server --lib` | 101 | 3499 passed, 1 failed, 10 ignored, 0 filtered out |

Every failing command above has the same sole failing test:
`server::writer_fence::tests::disposable_first_head_is_published_before_the_latch_opens`.
The observed assertion is `[admission.json, first-head.json]` versus
`[first-head.json]`; all the existing test's preceding publication-order and
exact-first-head-byte assertions pass.

Additional actual checks:

| Command / case | Result |
|---|---|
| `cargo test --locked --features server --lib -- admission_record` on the isolated pristine final source | 22 passed, 0 failed, 0 ignored, 3488 filtered out |
| `cargo test --locked --features server --lib -- the_ops_worker_polls_the_archive_trigger_on_every_wake_outside_its_locks admission_record` | 23 passed, 0 failed, 0 ignored, 3487 filtered out |
| `cargo test --locked --features server --lib -- server::failover::operations::phase_two::lifecycle::suffix` | 21 passed, 0 failed, 0 ignored, 3489 filtered out |
| Existing `legacy_archive_and_admission_are_byte_compatible` golden, in full lib | Passed, unchanged |
| `git diff --check` | Passed |

No required command was omitted. Existing ignored tests were not forced to run.
The explicit actual-path suffix check compensates for the brief's nonexistent
`server::failover_suffix` filter.

## Mutation evidence

Each mutation ran in a temporary source copy **outside** the checkout. The
pristine source was restored between cases. Each test was selected by its full
`server::writer_fence::admission_record::tests::` name with `--exact`, using:

```text
cargo test --locked --features server --lib -- <full-test-name> --exact
```

Every row below compiled, ran exactly one test and exited 101. The common
observed result prefix is:

```text
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3509 filtered out;
```

The last column quotes that result line's remaining suffix; together they are
the exact observed result line. Test names in the table are relative to the
full test-module prefix above.

The record epoch, opened-head epoch and snapshot-index restrictions are
deliberately enforced both by the strict codec and by row 8. Their semantic
mutants disable the corresponding duplicate codec guard as specified in the
diff column; deleting only one redundant guard would not remove that field's
validation. No such weakening exists in the collected source.

| Mutant | Diff applied only in temporary source | Killing test | Observed result-line suffix |
|---|---|---|---|
| Built before revalidation | Build from `receipt.observed` and publish immediately before `verify_then` | `no_admission_record_while_the_latch_is_closed` | `finished in 0.00s` |
| Published with gate held | Hold `inner.gate` around `admission_record::publish`, then release before settlement | `the_admission_record_is_written_with_the_gate_released` | `finished in 2.02s` |
| Failed record closes latch | Transition to `Fenced` on admission publication error | `a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes` | `finished in 0.00s` |
| Retry rebuilds bytes | Decode pending bytes and rebuild `opened_etag` using an incrementing counter on every retry | `a_failed_admission_record_keeps_the_latch_open_and_retries_its_bytes` | `finished in 0.01s` |
| Conflict retried | Leave state pending instead of setting `Conflict` | `a_conflicting_admission_record_is_final` | `finished in 0.00s` |
| CAS observation recorded | Pass `&receipt.observed` instead of opening `observed` to record construction | `the_admission_record_names_the_opening_revalidation` | `finished in 0.00s` |
| No opening head equality | Remove `observed.record.head.as_ref() != head` | `a_moved_head_at_the_opening_builds_no_record` | `finished in 0.00s` |
| Fenced writer retries | Remove `gate.state != State::Serving` from retry eligibility | `a_fenced_writer_stops_retrying_its_admission_record` | `finished in 0.00s` |
| Runtime retry removed | Delete `runtime.poll_admission_record(&handle)` | `the_runtime_loop_retries_a_pending_admission_record` | `finished in 5.02s` |
| Admission skips fresh authority | Substitute construction-time lifecycle for `self.authority(startup)` in `admitted` | `admitted_requires_the_claim_to_hold_the_authority_now` | `finished in 0.00s` |
| Superseded epoch Pending | Replace `PortError::Refused(writer_fenced)` with `Pending(Changed)` | `admitted_requires_the_claim_to_hold_the_authority_now` | `finished in 0.01s` |
| Prerequisite reread comparison skipped | Replace digest/ETag mismatch condition with `false` | `admitted_rereads_the_claim_and_first_head` | `finished in 0.00s` |
| Row 8: record epoch | Replace record/startup epoch comparison with `false`; validate synthetic first-head against opened-head epoch, not record epoch | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: writer | Replace writer comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: nonce | Replace nonce comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: claim digest | Replace claim-digest comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: first-head digest | Replace first-head-digest comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: installation | Replace installation comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: scope | Replace scope comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: lineage | Replace lineage comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: opened-head epoch | Replace opened-head/startup epoch comparison with `false`; validate synthetic first-head against opened-head epoch | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: opened-head index | Replace index comparison with `false`; strip the index only in the codec's synthetic validation head | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Row 8: opened-head sequence | Replace sequence comparison with `false` | `admitted_refuses_a_record_that_binds_another_startup` | `finished in 0.01s` |
| Noncanonical accepted | Replace canonical re-encoding comparison with `false` | `admitted_reads_a_missing_unreadable_or_malformed_record_as_pending` | `finished in 0.00s` |
| Claim ETag returned | Return `startup.claim.revision` instead of admission blob's ETag | `admitted_returns_the_records_exact_receipt` | `finished in 0.00s` |
| Missing first head accepted | Synthesize first-head reference from the store instead of refusing absent startup evidence | `admitted_needs_the_first_head_observed` | `finished in 0.00s` |

The initial mutation snapshot preceded only the final ops shutdown fallback
guard and elimination of a duplicate first-head authority precheck. Neither
changes the other mutated logic. The runtime-retry removal was rerun against
the final guarded ops loop (the 5.02s result above). A fresh rebuild of all
22 admission tests against the pristine final source in the temporary copy
passed immediately before that final isolated mutation; that final mutant's
source was then restored too.

Local raw logs/diffs and machine-readable results were retained outside the
checkout under `%TEMP%\vlite-admission-mutants-4mhyo4xo`; required-check logs are
`%TEMP%\vlite-admission-*-final.log`. Build output used external target
directories. No commit, push or branch switch was performed.

## Needed from S3

- Update the old object-inventory assertion in
  `src/server/writer_fence.rs:2214`,
  `disposable_first_head_is_published_before_the_latch_opens`, to allow the
  newly required sibling `admission.json` (or scope that inventory to
  first-head receipts). The assertion currently expects `attempts == [&name]`.
  This is the only remaining full-lib failure. It is not a request for
  `pub(super)` visibility; no additional fixture visibility was needed.
- The A01/B05 row assertions remain explicitly outside this task, as agreed.

### Resolution (S3, 2026-12-03)

- **The change.** Test-only, in `src/server/writer_fence.rs`:
  `disposable_first_head_is_published_before_the_latch_opens` now expects the
  attempt's objects to be exactly `[admission.json, first-head.json]` (the
  fake's names are sorted). A later baseline rewrites neither object, so both
  keep their exact bytes. Its doc comment names the admission record. No
  production code changed.
- **Red** (d3706456, selector the test's full name):
  `panicked at src\server\writer_fence.rs:2214:9` with
  `left: ["test/writer-attempts/v1/e-00000000000000000001/admission.json", "test/writer-attempts/v1/e-00000000000000000001/first-head.json"]`
  and `right: ["test/writer-attempts/v1/e-00000000000000000001/first-head.json"]`;
  `0 passed; 1 failed`.
- **Green.**
  - `server::writer_fence::`: 63 passed, 0 failed.
  - `cargo fmt --check`: passes.
  - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: exit 0.
  - Full lib with `--features server`: 3500 passed, 0 failed, 10 ignored.
  - Full lib with `--features "server ha-fault-barriers"`: 3539 passed, 0 failed, 10 ignored.
  - `python tests/api_reference.py`: OK, 952 items, unchanged.
  - Linux, from CI (recorded after landing, because the worker had no WSL):
    batch 34's run 47201303233 at 58f63004, which contains d3706456 and
    6c8d898b. Its step "Test full feature suite with Nextest on Linux and
    macOS" (`cargo nextest run --locked --workspace --all-targets
    --all-features`) passed in all four Linux jobs: ubuntu-latest and
    ubuntu-24.04-arm, each on stable and 1.89.0. Both stable job logs
    (144633005639 on x86-64, 144633082072 on arm64) read `6388 tests run:
    6388 passed`, 104 skipped. In each, all 22
    `server::writer_fence::admission_record::tests` pass, as do all 63
    `server::writer_fence::` tests, including this one. The 1.89.0 logs were
    not inspected.
- **Mutants.** None new: the change is test-only. The 26 producer mutants above
  stand, and this test is now one of their observers.
- **Review of the producer diff** (S3, the design's author): no findings. The
  `ops.rs` poll runs after `wait_timeout` (at most 500 ms), so it cannot spin.
  A legacy runtime returns early from both polls, with no I/O. The record is
  fixed under the ownership-verified opening read and published outside the
  gate.
