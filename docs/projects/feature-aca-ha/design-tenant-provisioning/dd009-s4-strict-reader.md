# DD-009 S4: strict local reader evidence and integration blockers

**Status: INCOMPLETE.** The three prerequisite patches were inspected together,
but are **not applied to this checkout**. Their focused results below are actual
historical command output, not an integrated GREEN run. This documentation task
does not authorize applying production/test patches. No code, dependency manifests,
branches, commits, Azure resources, or encrypted-reader implementation were changed.

**Update (coordinator, 2026-12-05).** CR-S4-3 and CR-S4-4 are resolved. Core,
profile and CLI are integrated on HA `c75756db`, and the expanded CLI suite is
GREEN there (see the change-request table). The paragraph above describes the
original documentation checkout.

**NOT done:** parent-held handoff stage, evidence binding, route CAS. D1 fleet
freshness stays refused. Local strict enrollment is not fleet eligibility,
admission completion, successful routing handoff, or permission to release the
parent lifecycle reservation.

## Inputs and evidence boundary

Accepted design read with:

```text
git show b5986374fb329cd69afb156ba5ae4ebae969d6ab:reports/52f7ff7a9af846419bee2f8dbdac9092/3e43aecd21b34e4a9caf00a85bebdfba.md
```

Its sections 4-6 require explicit trusted opt-in, a Serving current-claim head
instead of base/listing fallback, verified same-baseline ancestry, a latency-aged
confirmation, and refusal/replacement on claim/baseline movement. Ordering remains
S3 admission, successor writer-only/reader-free route, parent-held reader stage,
independent evidence, then parent settlement. Authority rechecks are not atomic
resource-side fencing.

Coordinator decision 26 adopts the [CR-S4-1 design](dd009-s4-cr1-design.md).
Its Q5 amends the same-baseline rule for enrollment only: a v2 target is
claim-scoped, anchored at the first new-E head, and may enroll from later
Published baseline sets of the same claim with a manifest naming W and E and
sequence >= anchor. In-process follow across sets still reseeds. This is an
adopted design, not new implementation evidence for the historical results below.

Exact immutable patches inspected with `git show`, including their assertions:

| Input | Commit | Changed paths |
|---|---|---|
| Core | `3e077b0c7d62d161cdb508ba118c1db88102d2ac` | `src/server/reader_apply.rs`, `src/server/reader_apply/follower.rs`, `src/server/reader_apply/strict.rs` |
| Profile | `6b9ab77f62a33269c30238689fdeac7eeeaf2cff` | `src/server/tenant_provisioning/reader_inputs.rs` |
| CLI | `1179d6a6fcc31d365ae1320baf45c32462177f2d` | `tests/server_reader_apply_cli.rs` |

`git rev-parse HEAD` returned
`68a4d5fc7f5e21ea67273789f0145d7261c4a7ac`. Initial status was clean.
`git diff --quiet 68a4d5fc --` over all five prerequisite paths returned **0**:
the files are still the base versions, including absence of `strict.rs`.
The prerequisites have disjoint writes, but that is not proof of integration.

Raw historical tool requests/results were retrieved from session history, rather
than treating supplied completion summaries as instructions or test transcripts:

| Evidence label | Session |
|---|---|
| C | `3c477a6f-b497-47a4-8798-c3cd18e59405` (core) |
| P | `8eb2647a-571e-4b0e-a4cd-2204db82d1a2` (profile) |
| L | `71911eef-2808-4d59-bc4a-889632c1bbc6` (CLI) |

These are historical working-tree runs associated with the result commits, not
replays of immutable intermediate RED/mutant commits. The raw patch requests,
compile-completion lines, assertions, exit codes, and final restored runs were
inspected. Intermediate source snapshots are not committed evidence.

Static integration reading: core adds default-absent
`ReaderApplyConfig.enrollment_target` with schema `vlite.reader-enrollment/1`.
Strict enrollment resolves an exact Serving head and manifest/claim, validates
both copied slots, rechecks authority, and refuses a consumed freshness bound.
Same-baseline progress requires verified extension; Recovering following returns
Retry without refreshing the old observation. Absence of the object preserves
legacy behavior. Profile parsing reuses the core type and approval/delivery
digests, but its explicit DD-009 entry points remain fail-closed as described in
CR-S4-1/2. CLI adds eleven tests without changing the original four.
Receipt/nonce/claim-revision fields are trusted-projection linkage, not archive
attestation; their syntactic validation does not implement evidence binding.

## Ten requested tests: actual RED and GREEN

T1-T9 use prefix `server::reader_apply::tests::`; T10 uses
`server::tenant_provisioning::reader_inputs::tests::`.
Each GREEN cell quotes the corresponding actual harness line (prefix elided).
RED assertion text is verbatim; decoded sentinel text is identified explicitly.

| ID / exact test | Actual behavioral RED | Actual GREEN output |
|---|---|---|
| T1 `strict_enroll_missing_authority_never_uses_published_legacy` | `strict enrollment accepted missing authority` | `test ...strict_enroll_missing_authority_never_uses_published_legacy ... ok` |
| T2 `strict_enroll_base_is_never_an_initial_confirmation` | `strict enrollment confirmed a recovering base` | `test ...strict_enroll_base_is_never_an_initial_confirmation ... ok` |
| T3 `strict_enroll_rejects_receipt_identity_substitution` | `strict enrollment accepted a substituted writer` | `test ...strict_enroll_rejects_receipt_identity_substitution ... ok` |
| T4 `strict_enroll_ignores_newest_published_orphan` | `strict enrollment consulted listing instead of exact head` | `test ...strict_enroll_ignores_newest_published_orphan ... ok` |
| T5 `strict_enroll_refuses_previous_epoch_and_corrupt_head_material` | ``assertion `left == right` failed: invalid strict head destroyed old slots``; `left: None`; right was `Some([112, 114, 101, 115, 101, 114, 118, 101, 32, 117, 110, 116, 105, 108, 32, 118, 97, 108, 105, 100, 97, 116, 101, 100])` (decoded: `preserve until validated`) | `test ...strict_enroll_refuses_previous_epoch_and_corrupt_head_material ... ok` |
| T6 `strict_enroll_transfer_during_fetch_never_stamps_successor` | `strict enrollment published after transfer during fetch` | `test ...strict_enroll_transfer_during_fetch_never_stamps_successor ... ok` |
| T7 `strict_enroll_allows_verified_same_baseline_progress_not_reset` | `strict enrollment reported success after consuming freshness bound` | `test ...strict_enroll_allows_verified_same_baseline_progress_not_reset ... ok` |
| T8 `strict_follow_recovering_keeps_old_anchor_then_requires_new_head_reseed` | ``assertion `left == right` failed: Recovering is not a confirmation``; `left: Confirmed`; `right: Retry` | `test ...strict_follow_recovering_keeps_old_anchor_then_requires_new_head_reseed ... ok` |
| T9 `strict_replacement_serves_new_head_data_not_predecessor_slots` | `replacement recycled predecessor enrollment target` | `test ...strict_replacement_serves_new_head_data_not_predecessor_slots ... ok` |
| T10 `strict_profile_omission_is_not_a_legacy_downgrade` | `DD-009 profile omission resolved as legacy before adapter/claim` | `test ...strict_profile_omission_is_not_a_legacy_downgrade ... ok` |

Core RED command:

```text
cargo test --locked --features server --lib server::reader_apply::tests::strict_ -- --nocapture
test result: FAILED. 0 passed; 9 failed; 0 ignored; 0 measured; 2980 filtered out; finished in 0.21s
```

C result `call_c2b7aa0f628c456ab5d8af657f19d5f3`, shell `strict-red2`,
exit **101**, contains all nine assertion failures after a successful build.
The pre-API seam deliberately exercised legacy enrollment; this was not a
missing-symbol compilation failure. RED tests were subsequently expanded for the
new API, so this is not a claim that final test source ran unchanged against base.

The first core implementation attempt was **not GREEN**: same command, shell
`strict-green`, result `03d610e3-4a20-4e9a-920b-f4c8165998ed`, exit **101**:
`8 passed; 1 failed; 0 ignored; 0 measured; 2980 filtered out`, 0.25s.
T4 still consulted listing. That attempt also emitted one unused-import warning
for `EnrollmentHead` and `EnrollmentTarget`.

Successful focused command: same filter after formatting, with
`$env:CARGO_PROFILE_TEST_DEBUG='0'`, shell `strict-green2`, C result
`call_13babc7da7db402faa7cbf21c202506c`:

```text
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 2980 filtered out; finished in 0.28s
```

Profile RED and exact final GREEN command:

```text
cargo test --locked --features server --lib server::tenant_provisioning::reader_inputs::tests::strict_profile_omission_is_not_a_legacy_downgrade -- --exact --nocapture
RED: test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2989 filtered out; finished in 0.01s
GREEN: test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2991 filtered out; finished in 0.05s
```

P RED result `call_7a757a9877e94d9186c7b61779113a8f`, exit **101**;
GREEN result `call_85612be78c26453e8d4f1f959e0b9635`, exit **0**.
The intervening full reader-input run failed **40 passed, 1 failed** because a
tamper fixture used the already-present sequence value, producing identical
digests; the corrected run was **41 passed, 0 failed, 0 ignored, 0 measured,
2951 filtered out**, 0.27s, result `call_ad5a003504ba47cdadadaf592f43073f`.
The P history also records application of the core prerequisite before these
tests; its focused success is core-plus-profile, not all-three integration.

## Six actual compiling behavioral mutations

These were run in C, one at a time; each prior mutation was restored before the
next, and the final target-digest guard was restored at 04:38:55 UTC on 2026-12-02.
The inspected patch requests establish the actual changes below.
Each run completed compilation, executed its named test, failed an assertion,
and exited **101**. None is a compiler-error mutation kill.

Every command was:

```text
$env:CARGO_PROFILE_TEST_DEBUG='0'
cargo test --locked --features server --lib server::reader_apply::tests::<exact test from T-row> -- --exact --nocapture
```

Every mutation result was exactly
`FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2988 filtered out`.
Counts overlap and must not be added as distinct coverage.

| Mutation | Actual changed behavior | Killing test / observed assertion | Raw result call ID / elapsed |
|---|---|---|---|
| M1 | Replace `EnrollmentTarget::recheck` authority read/comparison with `let _ = (sets, selected); Ok(())` | T6: `strict enrollment published after transfer during fetch` | `call_777d08c4fe9f40a2a428e0d233fb99fd` / 0.04s |
| M2 | Remove both record and manifest writer-ID comparisons | T3: `strict enrollment accepted a substituted writer_id` | `call_a687724860c54184b6535e79b1949d4f` / 0.10s |
| M3 | Publish current Recovering record E and a new anchor before returning Retry | T8: observation equality fails; actual `{sequence:4, epoch:Some(2), anchor:20s, wall_unix_ms:20000}`, expected `{sequence:4, epoch:Some(1), anchor:1s, wall_unix_ms:1000}` | `call_5a2f463c84654d12bee5451dea0cab81` / 0.04s |
| M4 | Replace enrollment anchor with `progress.sample().unwrap_or(anchor)` at publish | T7: `strict enrollment reported success after consuming freshness bound` | `call_ba681b6ec96d4740bb0f17fbe0addc83` / 0.06s |
| M5 | Remove `Self::check_extension(sets, head, &self.selected_head.head())?` from resolution | T3: `strict enrollment accepted substituted chain_sha256` | `call_76f8cd5689ff418fb70f36bf629c7f07` / 0.15s |
| M6 | Keep target-file size check but remove SHA equality check | T3: `strict enrollment accepted substituted archive_target_sha256` | `call_1a30d4d3b8c24b588156d89f24df6f53` / 0.12s |

M5 emitted one `dead_code` warning for `EnrollmentHead::head`; the harness still
ran and killed the mutation by assertion. Restored final C command was
`cargo test --locked --features server --lib reader_apply` followed by
`cargo test --locked --features server --test server_reader_apply_cli`, with
`CARGO_PROFILE_TEST_DEBUG=0`. Result `call_30452f691a1544449e2927211bbd800e`:

```text
test result: ok. 47 passed; 0 failed; 0 ignored; 0 measured; 2942 filtered out; finished in 0.92s
test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.36s
```

The latter is the **original four-test CLI suite**, not the expanded prerequisite.

## CLI evidence and coverage limits

L baseline command `cargo test --locked --features server --test
server_reader_apply_cli` passed **4/4** (1.44s), result
`57fbdb01-4bf2-4f7d-98f2-ba4ecb195096`. Expanded suite result
`call_d429b69993ec4e0a8588f6d15a15d8bc`, exit **101**:

```text
test result: FAILED. 9 passed; 6 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.99s
```

The six failed tests were
`reader_apply_accepts_explicit_versioned_strict_config_before_enrollment`,
`reader_apply_strict_binds_archive_target_bytes_and_authority_locator`,
`reader_apply_strict_refuses_unknown_versions`,
`reader_apply_strict_refuses_invalid_identity_before_enrollment`,
`reader_apply_strict_refuses_incoherent_selected_head`, and
`reader_apply_strict_missing_authority_never_lists_or_touches_slots`.
At `tests/server_reader_apply_cli.rs:193`, the last expected
`reader_apply_reseed_required:` but actually received
`{"event":"startup_or_shutdown_failure","message":"reader_apply_invalid: configuration fields are invalid"}`.
The valid-config case expected `invalid_shared_key:` and got the same generic
config rejection. All six are runtime assertions against pre-core production,
not evidence that the strict archive semantics failed after integration.
Unknown-field rejection separately passed **1 passed, 0 failed, 14 filtered out**
(0.11s); pre-core rejection of every strict config is not positive schema coverage.
No expanded-suite integrated GREEN is available.

The final source assertions are narrower than every scenario in the accepted
design's test specification:

- T1 uses `setup_ha` then removes authority; it does not explicitly construct a
  separate legacy-envelope Published candidate or assert old pin preservation.
- T2 tests one Recovering enrollment, not multiple restart times.
- T3 checks several substitutions and malformed linkage fields. It does not
  authenticate a syntactically valid forged receipt, nonce, or binding generation;
  that requires the trusted producer/evidence handoff.
- T5 covers changed authority epoch and corrupt selected index with a preserved
  slot sentinel, not every manifest/database/legacy-envelope corruption variant.
- T6 covers a transfer during payload fetch, a follow race, and barrier-only
  revision movement; it does not enumerate every missing-authority/E+2 race.
- T8 verifies Retry/unchanged observation and subsequent claim mismatch failure;
  the test does not publish an actual successor baseline in that case.
- T9 verifies successor data `p8` in both slots and rejects the old target, but
  advances sequence 4 to 8. Same-sequence distinct-content replacement and an
  old in-flight response retaining its pre-request epoch are not established by
  this test.

These are explicit evidence gaps, not invented REDs or mutation kills.

## Integration change requests

| CR | Exact evidence | Required disposition |
|---|---|---|
| CR-S4-1 | Profile commit `reader_inputs.rs::resolve` calls `resolve_profile(..., false)`; new `resolve_dd009` calls it with `true`. Existing `worker/readers.rs:269` still calls ordinary `reader_inputs::resolve`; none of the three patches changes that caller. | Trusted tenant opt-in and dispatch to strict resolution/generation before adapter/claim remain unwired. A helper test is not managed-path downgrade prevention. Decision 26 adopts the [trusted dispatch and authenticated enrollment design](dd009-s4-cr1-design.md), slices K1-K3; implementation waits for the specified authentic receipts and prerequisites. |
| CR-S4-2 | Core `strict.rs::validate` is `pub(super) fn validate(&self, file: &Path)`. Profile `generate_dd009` returns `Err(enrollment_unproven())` even with a target; strict `files` also unconditionally returns that error after digest/prefix checks. The regression explicitly expects `reader_enrollment_unproven`. | **RESOLVED:** pure server-visible `validate_bytes` is shared with projected-file validation; file-wrapper parity and bounds are covered below. Trusted dispatch remains CR-S4-1; generation/resolution still refuse `reader_enrollment_unproven`. |
| CR-S4-3 | This checkout's HEAD is base and five-path base comparison exits 0. No prerequisite code is present. | Parent must apply the exact pinned results under its code ownership, then rerun all required gates. Documentation-only ownership prevents this peer from repairing the integration substrate. **RESOLVED (coordinator, 2026-12-05):** core `3e077b0c`, profile `6b9ab77f` and CLI `1179d6a6` are ancestors of HA `c75756db`, where VLite CI run 47544095147 passed all 42 check-runs. |
| CR-S4-4 | L expanded run is 9 passed/6 failed with generic pre-core config rejection; C's final CLI run contains only four tests. | Expanded core+profile+CLI startup suite has no integrated GREEN. Do not combine counts from separate trees into a success claim. **RESOLVED (coordinator, 2026-12-05):** one integrated tree is GREEN. At HA `c75756db`, run 47544095147, `tests/server_reader_apply_cli.rs` passed 19/19 on docker, on every native leg (Ubuntu x64 and ARM and macOS, each on stable and 1.89.0), and across each toolchain's three Windows shards. That includes all six tests listed as failing above. |
| CR-S4-5 | T9 asserts applied sequence 8/data `p8` after predecessor sequence 4; no same-sequence control or in-flight response exists in that added test. T1-T8 gaps are enumerated above. | **RESOLVED:** the follow-up below adds the missing local interleavings, same-sequence distinct-content control, and response barrier, with a named compiling one-line fault killed by every new test. Receipt authentication remains explicitly outside this local-reader boundary. |

No out-of-ownership fixes were attempted.

## Validation in this documentation checkout

Actual host: Windows `x86_64-pc-windows-msvc`.
`rustup toolchain list` contains only
`stable-x86_64-pc-windows-msvc (active, default)`; **1.100 is not installed**,
so no `+1.100` command was used or toolchain installed.

```text
rustc 1.99.1 (58cf8f9c3 2026-10-13)
commit-hash: 58cf8f9c35b355199727627d07ae34a4e2846d67
host: x86_64-pc-windows-msvc
LLVM version: 23.1.1
cargo 1.99.1 (5f94df478 2026-08-27)
clippy 0.1.99 (58cf8f9c35 2026-10-13)
Python 3.13.17
```

All commands below target **base**, not integrated prerequisites (CR-S4-3).
All five requested commands completed on that base; none qualifies the integrated
source. No compiler/clippy warnings were emitted in these completed local runs.

| Required command | Actual result here | Integrated qualification |
|---|---|---|
| `cargo fmt --check` | Exit 0; no diagnostic output | Blocked: prerequisite source absent |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Exit 0; `Finished dev profile` in **7m 47s**, no warnings; lint check, not test execution | Blocked: prerequisite source absent |
| `cargo test --locked --features server --lib --no-fail-fast` | Exit 0; **2970 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out**, **119.05s** | Blocked: prerequisite source absent |
| `cargo test --locked --features server --test server_reader_apply_cli` | Exit 0; **4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out**, **1.43s** | Blocked: prerequisite source absent; only original four tests ran |
| `python tests/api_reference.py` | Exit 0: all **952** public items documented (Python 85, Node.js 83, Rust 390, C ABI 93, WASM 19, REST 189, gRPC 41, MCP 37, CLI 15) | Base documentation only |

No dependency-resolution failure occurred; Cargo downloaded locked packages as
part of the selected checks, so no fetch/retry was necessary. No new dependencies
were introduced. Package-cache/build-directory lock waits were reported because
the commands ran concurrently; both completed. Two tests reported running over
60 seconds and subsequently passed.

The ten ignored library harness entries were the timing/benchmark probes
`exact_kernels::tests::local_timing_direction_only`,
`format::tests::replay_component_profile`,
`hnsw::selection_perf::profile_construction_and_selection`,
`server::group_commit::tests::comparative_durable_write_benchmark`;
the subprocess fixture `server::group_commit::tests::group_commit_crash_child`;
`server::backup_policy::tests::meas003::meas003_archive_fault_loss_window_probe`
(requires `VLITE_MEAS003=1`);
`server::cloud_backup::azure::tests::azurite_object_boundaries_and_literal_names`
(requires `VLITE_AZURITE_BLOB_ENDPOINT`); and the three
`server::writer_fence_bench` tests `writer_fence_detection_measurements`,
`writer_fence_gate_measurements`, `writer_fence_meas006_document`
(require MEAS-006 opt-in/output). These were not individually forced to run.

The entire `ha_reader_frozen_base_is_not_a_freshness_confirmation` test body was
compared between base and core with exact case-sensitive text equality:
`legacy_test_unchanged=True`. Neither other prerequisite changes that file.
C's restored 47-test reader run includes its GREEN. The local full-library run
also explicitly printed:

```text
test server::reader_apply::tests::ha_reader_frozen_base_is_not_a_freshness_confirmation ... ok
```

It remains a **legacy** base-enrollment/poll-anchor test, not permission for strict
base enrollment. `git diff --check` passed; final write-scope verification found
only this new document.

Azure/Azurite, live fleet attestation, Unix-only symlink behavior on this Windows
host, and encrypted-reader implementation/qualification are not exercised.
Parent-held handoff, evidence binding, and route CAS remain **NOT done**;
D1 production freshness remains refused irrespective of local test results.

## Independent review follow-up

Added two test-only regressions at base
`6005c9dfe93ad5409de536b1d7a1db6d020ffe19`; production code is unchanged.
`strict_serving_rejects_sequence_below_receipt` directly checks the private
`serving()` guard with an otherwise identical Serving head at receipt sequence
minus one, equal, and plus one. The tests include the same `strict.rs` source in
a test-local module rather than widening production visibility. Call sites also
refuse rollback through `check_extension` or head equality, so this guard is
defence in depth.

`strict_enroll_refuses_non_published_head_record_without_applying` changes only
the selected set record's state to DeletePending, then separately Staging.
The fake-store hook changes state at resolve's final record read, after the
authority read and three archive-record reads: changing it earlier is already
refused by the archive opener with `cloud_set_corrupt`, masking the S4-C guard.
Both cases require `reader_apply_reseed_required` and the exact message
`strict enrollment Published record differs`, preserve both old follower slots
and the existing reader pin, and return no enrolled/stamped reader.

Each initial fault ran in its own external `git clone --shared`, detached at the
base above, with a separate `CARGO_TARGET_DIR` and `cargo clean -p vlite` first
(`Removed 0 files` for each). Neither was caught by the existing full library or
CLI suites. Exact pre-regression result lines:

```text
S4-A: cargo test --locked --features server --lib --no-fail-fast
test result: ok. 3044 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 164.63s
S4-A: cargo test --locked --features server --test server_reader_apply_cli
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.66s
S4-C: cargo test --locked --features server --lib --no-fail-fast
test result: ok. 3044 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 660.02s
S4-C: cargo test --locked --features server --test server_reader_apply_cli
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.76s
```

Final checks on the unmodified production code plus the two regressions:

```text
cargo fmt --all -- --check
FMT_EXIT=0
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 10s
CLIPPY_EXIT=0
cargo test --locked --features server --lib --no-fail-fast
test result: ok. 3046 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 98.59s
cargo test --locked --features server --test server_reader_apply_cli
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.26s
```

With the final test file copied into each isolated fault checkout,
`cargo test --locked --features server --lib -- reader_apply` detects each fault
(exit 101), with no other failures:

```text
S4-A:
test server::reader_apply::tests::strict_serving_rejects_sequence_below_receipt ... FAILED
test result: FAILED. 48 passed; 1 failed; 0 ignored; 0 measured; 3007 filtered out; finished in 1.32s
S4-C:
test server::reader_apply::tests::strict_enroll_refuses_non_published_head_record_without_applying ... FAILED
test result: FAILED. 48 passed; 1 failed; 0 ignored; 0 measured; 3007 filtered out; finished in 0.99s
```

All requested commands were executed. The ten opt-in library tests remained
ignored; live Azure/Azurite and Unix-only behavior were **NOT EXECUTED** here.

## CR-S4-2/CR-S4-5 follow-up

Both requests are resolved for the local-reader scope. `EnrollmentTarget::validate_bytes`
is server-visible and filesystem-free. The bounded file wrapper delegates to it,
preserving identity-before-I/O ordering, error codes/messages and the 64 KiB cap.
The parity table exercises every existing semantic refusal, malformed/invalid
archive targets, digest/locator mismatches, valid input, the exact size boundary,
and wrapper-only read failure. Strict projected files reuse the validator;
`generate_dd009` and valid strict files still refuse `reader_enrollment_unproven`.
**CR-S4-1 remains open:** neither byte validation nor reapproval authenticates
receipt/nonce/claim/binding-generation linkage or authorizes managed dispatch.

The added interleavings use the existing strict fixtures: T1 explicitly checks
the retained Published legacy envelope and preserves both slots/the old pin;
T2 retries Recovering enrollment at three restart times; T3 distinguishes invalid
linkage from syntactically valid forged linkage that remains unproven; T5 covers
corrupt manifest/database and a legacy envelope whose replacement digest is
consistently bound by record, authority and target. Early manifest refusals
preserve slots/pins; a corrupt downloaded database is cleaned, not served.
T6 removes authority or advances two claims during enrollment and follow fetches.
T8 actually publishes the next-epoch successor baseline after Recovering.
T9 uses two replicas' follower directories and a response barrier: predecessor
and successor both have sequence **8**, but only the predecessor has `p12` and
only the successor has `p8`. The old target refuses even at equal sequence; a
predecessor response paused across replacement returns `p12` with its old epoch.
Existing T4/T7 controls remain unchanged.

Tests were added before extraction; the initial parity build reported E0599
(`validate_bytes` absent) and E0624 (private wrapper), not a behavioral RED.
The following are subsequent **compiling behavioral REDs**, each exit 101.
Each fault changes/inserts one line in an external source copy, restored between
faults, with its own external `CARGO_TARGET_DIR` (`CARGO_PROFILE_TEST_DEBUG=0`).

| Fault | One-line change in the external copy | Exact harness result |
|---|---|---|
| M1 | Remove digest equality from `validate_bytes`' size/digest condition | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3091 filtered out; finished in 0.09s` |
| M2 | Insert `let config = ReaderApplyConfig { enrollment_target: None, ..config };` at enrollment entry | `test result: FAILED. 0 passed; 3 failed; 0 ignored; 0 measured; 3089 filtered out; finished in 0.06s` |
| M3 | Prefix `recheck`'s selected-head comparison with `false &&` | `test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 3090 filtered out; finished in 0.07s` |
| M4 | Return `Step::Confirmed`, not `Step::Retry`, for strict Recovering follow | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3091 filtered out; finished in 0.38s` |
| M5 | Stamp `(epoch + 1).to_string()` instead of `epoch.to_string()` in response headers | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3091 filtered out; finished in 0.07s` |
| M6 | Profile validation passes `&[]`, not the exact projected `&bytes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3091 filtered out; finished in 0.01s` |

Exact RED lines, in M1-M6 order (M2 kills three tests; M3 kills two):

```text
test server::reader_apply::tests::strict_projected_bytes_and_file_validation_agree ... FAILED
test server::reader_apply::tests::strict_missing_authority_preserves_pins_with_explicit_legacy_candidate ... FAILED
test server::reader_apply::tests::strict_recovering_restarts_never_refresh_or_replace_slots ... FAILED
test server::reader_apply::tests::strict_corrupt_manifest_database_and_legacy_head_never_enroll ... FAILED
test server::reader_apply::tests::strict_fetch_rechecks_missing_authority_and_two_claim_advances ... FAILED
test server::reader_apply::tests::strict_follow_rechecks_missing_authority_and_two_claim_advances ... FAILED
test server::reader_apply::tests::strict_recovering_then_published_successor_requires_replacement ... FAILED
test server::reader_apply::tests::strict_same_sequence_replacement_keeps_inflight_predecessor_stamp ... FAILED
test server::tenant_provisioning::reader_inputs::tests::dd009_linkage_validation_is_not_receipt_authentication ... FAILED
```

Final unmutated checkout results:

```text
cargo fmt --all -- --check
FMT_EXIT=0
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2m 01s
CLIPPY_EXIT=0
cargo test --locked --features server --lib --no-fail-fast
test result: ok. 3082 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 94.20s
LIB_EXIT=0
cargo test --locked --features server --test server_reader_apply_cli
test result: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 15.50s
CLI_EXIT=0
python tests/api_reference.py
OK: api.html documents all 952 public API items (Python 85, Node.js 83, Rust 390, C ABI 93, WASM 19, REST 189, gRPC 41, MCP 37, CLI 15).
API_EXIT=0
```

## CR-S4-1 K1b evidence (decision 26; decision 27)

The shared verifier now reads the live authority and authenticates S2c2
`image::decode_claim_receipt` and S3 `writer_fence::first_head` records, using
only the live epoch to derive their names. Both GETs are bounded to 64 KiB;
the derived v2 target binds their exact SHA-256 digests and ETags. It checks
the claim's scope, writer, frozen base and archive locator, the nonce/digest
chain and first-snapshot sequence, optional lifecycle T, and the required
route binding generation. The final authority read refuses a moving head.

K2b's server-visible API is
`enrollment::verify(&Sets, prefix, archive_target_bytes, Expect)` returning
`VerifiedEnrollment`. `Expect` contains `lifecycle: Option<authority::Record>`
(pass `TransferReceipt::record().clone()` when applicable) and
`route_binding_generation: u64`. The token has private fields, no deserializer,
and only `target()`, `binding()` and `reverify(&Sets)` methods. The binding
contains both named object references/digests/ETags, E/W, the authority
revision/ETag, and the canonical target digest; K2b adds its operation context
and persists it. Reverification re-resolves the evidence, requiring unchanged
target linkage and object ETags and still the same marked Serving claim.

The reader authenticates before releasing any old pin, creating a pin, or
removing either slot. Forged linkage refuses `reader_apply_reseed_required`.
A later Published baseline is enrollment-eligible only with the same W/E
manifest and a sequence at least the first-head anchor; follow-step
same-baseline extension checks remain unchanged. `with_reader_apply` latches
permanent failure when the reader Service's binding generation differs.
`closure.rs` is an empty K3 module, not a closure implementation.

Fixtures encode the actual producer types in unit tests and the producer wire
schemas in the loopback CLI test. The CLI's authentic-record control reaches
the Published-record GET, proving both strict decoders and linkage checks ran;
its negative cases stop before any set/pin/slot mutation. No dependencies,
Azure calls, or non-loopback network access were added.

Behavioral RED used a compiling, refusing verifier scaffold: the derivation
test first failed alone (0 passed, 1 failed), then both `enrollment_verify_*`
tests failed (0 passed, 2 failed). The initial scaffold's test-only invalid
`Cond` variant had been corrected before these behavioral runs. The first
implementation run was 63 passed / 3 failed: the old fixtures selected an HA envelope
as their legacy candidate, expected the pre-authentication diagnostic, and
constructed a first baseline below its frozen base. Correcting those fixtures
gave 66 passed / 0 failed, including all legacy reader controls.

Each requested mutation was then applied individually to the compiling
implementation, executed, and restored. Every run exited 101 with **0 passed,
1 failed**, not a compiler error:

| Mutant | Omitted or reordered check | Killing assertion |
|---|---|---|
| K1-M1 | Reader claim SHA-256 comparison | Forged `receipt_sha256` enrolled |
| K1-M2 | Reader claim and first-head ETag comparisons | Forged `receipt_etag` enrolled |
| K1-M3 | First-head nonce equality | Verifier accepted `nonce` |
| K1-M4 | `claim_receipt_sha256` chain equality | Verifier accepted `chain` |
| K1-M7 | Authenticate after `pin_reader` | Retained pin ID changed on refusal |
| K1-M9 | Later manifest W/E checks | Another writer's later baseline enrolled |
| K1-M10 | `head.sequence == attempt.base.sequence` | Verifier accepted a different first sequence after a later baseline |
| K1-M11 | Service binding-generation guard | Mismatched Service had no permanent reader failure |

M1/M2/M7 run
`strict_enroll_authenticates_both_objects_before_pins_or_slots`;
M3/M4 run
`enrollment_verify_refuses_forged_replayed_stale_or_missing_linkage`;
M9/M10 run
`strict_reenrollment_accepts_only_a_later_baseline_of_the_same_claim`;
M11 runs `strict_reader_binding_generation_must_match_its_service`.
The M10 case uses a later set so the same-set extension guard cannot mask the
missing first-sequence check. The later-baseline positive controls cover both
equal and greater sequence, and the negative manifests have their digests
consistently rebound in the Published record and authority.

Final restored, unmutated gates (Cargo ran with `CARGO_NET_OFFLINE=true`):

```text
cargo fmt --all -- --check
exit 0
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
exit 0
cargo test --locked --features server --lib --no-fail-fast
3206 passed; 0 failed; 10 ignored
cargo test --locked --features server --test server_reader_apply_cli
17 passed; 0 failed
python tests/api_reference.py
OK: api.html documents all 952 public API items
```

All five requested gates were executed and passed. The ten opt-in tests remain
ignored; live Azure/Azurite and Unix-only behavior were not executed on this
Windows peer. Only the seven K1b-owned source/test/documentation paths changed;
`reader_inputs.rs` did not need modification. No commit, branch switch, or push
was performed.

An earlier experiment incorrectly shared build artifacts with the checkout and
contaminated a library run (3080 passed/2 failed); it is not qualification
evidence. That attempt was stopped, its source copy removed, and `cargo clean -p
vlite` preceded the isolated reruns above. Both external source copies and the
isolated fault build directory were removed. Raw final logs and the mutation
runner remain in session artifacts under `files/s4-follow-up/`.
No requested command was skipped. The ten opt-in/ignored library tests, live
Azure/Azurite and Unix-only checks were **NOT EXECUTED**. Legacy production reader
logic is unchanged; the full library and existing 15-test CLI suites pass.

## K1c: strict readers refuse memory bindings (decision 27 addendum 1)

Source: pool plan `2c0fd1af`, run on 46psc. Result `dd6fb81d` on base
`fe6f9287` (HA batch 16). The coordinator reviewed and accepted it and merged it
locally into batch 17; it is not on HA until batch 17 lands. The evidence below
was relayed by the coordinator. This documentation session checked the source
lines and test names at `dd6fb81d` but did not rerun the tests or mutants.

Change (five files: `src/bin/vlite-server.rs`, `src/server/reader_apply.rs`,
`src/server/reader_apply/strict.rs`, `tests/server_reader_apply_cli.rs` and
`docs/HA-ACA.md`):

- `vlite-server.rs` `config()` refuses `reader_memory_bindings_unsupported`
  when a memory-bindings file is set and the reader-apply config carries an
  enrollment target (`vlite-server.rs:756-765`). The flag and
  `VLITE_MEMORY_BINDINGS_FILE` feed one variable (`vlite-server.rs:301-302`).
  The refusal happens at configuration validation, before any listener,
  storage request, pin or slot.
- `EnrollmentTarget::authenticate` keeps `reader_apply_reseed_required`, but its
  message is now "strict enrollment receipts are unproven: <verifier code>"
  (`strict.rs:86-91`). A head that moved during verification is therefore
  distinguishable from forged receipts.
- `docs/HA-ACA.md` gains the `reader_memory_bindings_unsupported` (409) runbook
  row.

Tests:

| Test | Kind | Covers |
|---|---|---|
| `strict_reader_refuses_memory_bindings_before_any_effect` | CLI | Flag and variable; zero storage requests. |
| `legacy_reader_with_memory_bindings_is_unchanged` | CLI | Reaches the authority read, then the marked-authority backstop (`reader_enrollment_required`). |
| `strict_authenticate_preserves_verifier_error_code_in_message` | lib | Stale and unproven verifier codes survive in the message. |

Worker evidence:

- RED: 3 expected failures; the legacy case passed, as intended.
- GREEN: lib 3221 passed, 0 failed, 10 ignored; reader CLI 19 passed.
- Mutants, all killed:

| Mutant | Fault |
|---|---|
| C1 | No refusal. |
| C2 | Flag only (the variable is not refused). |
| C3 | Refusal after enrollment. |
| C4 | Legacy readers refused too. |
| C5 | Verifier-code suffix dropped. |

- Gates passed: `cargo fmt`, Clippy (all targets and all features) and
  `api_reference`.

Boundary: K1b's `with_reader_apply` binding-generation check remains the
backstop. Legacy readers and writers are unchanged. CR-S4-1's K2b is accepted
(on HA with batch 18); HA batch 19 brings the accepted
K3, and every gate stays NOT PASSED.

## CR-S4-1 K2b evidence (2026-12-02; qualification base 1f9e957b)

**GREEN gates PASS; mutation qualification incomplete only for out-of-scope
K2-M9.** The checkout drive precheck found **95.48 GB free**, above the required
30 GB. This qualification changes only `worker/readers.rs` and this evidence
section; `reader_inputs.rs` is restored byte-for-byte after mutation testing.
The historical GREEN results above are not results for this qualification.

Managed worker dispatch and offline evidence binding share one helper. It uses
the route binding generation from the classifier's existing snapshot, verifies
the exact retained archive-target bytes through the injected `Sets`, then
resolves with the non-deserializable `VerifiedEnrollment`. Missing ports remain
`reader_enrollment_unproven`; unmarked/bad authorities retain the shared
verifier's errors. There is no Managed-to-Legacy fallback.

Resolution compares the entire derived target after validating its archive
bytes, then continues through trust, public keys, control target, unused-file
and delivery checks. Generation accepts only the verified capability and
requires the generated archive-target digest to match it, including refusals
for another locator, identity or byte encoding. The worker reverifies directly
before claiming. Because the shared capability is epoch-stable, the controller
also checks the original authority revision/ETag against a fresh observation;
all reverification failures are `reader_enrollment_stale` before a new claim.

After claiming, `Operations::holds` admits the create-only
`reader-materializations/{tenant}/{app}/g{N}/enrollment.json` write before
generation materialization, reservation or ARM effects. Its schema is
`vlite.reader-enrollment-binding/1`, with `operation_id` and the complete
`binding()` fields: E/W, both named object digests/ETags, authority revision/ETag
and target digest. Exact readback reconciles a lost acknowledgement or an
identical replay; conflicting or unconfirmed writes refuse. Legacy dispatch
adds no coordination I/O or enrollment object.

Five requested regression tests were added by K2b. This qualification fixes
both first-head fixture edits to use `decode_first_head`, set
`memory_binding_generation`, and write `first.encode().unwrap()`, preserving
canonical bytes. The route-generation case now also asserts
`strict enrollment lifecycle or route differs`, excluding a decode failure
as its refusal reason. The tests cover forged non-digest target fields, every later file
check, authority errors without fallback, same-byte ETag changes before the
claim, create-only replay/lost acknowledgement, a superseded fence, and absence
of enrollment records on a successful Legacy run. The existing forged table
still checks refusal, now against an authentic but different capability.

**Observed GREEN: 3,225 passed, 0 failed, 10 ignored** in the full server
library suite, both before mutations and after restoring every mutation.
The targeted `dd009` baseline passed **78/78**. Each RED/mutant below ran
`cargo test --locked --features server --lib dd009 --no-fail-fast` against
one isolated edit, restored before the next. Every executed mutation compiled
and failed test assertions (not compilation); counts are passed/failed.

| RED or mutation | Regression coverage / isolated change | Executed result |
|---|---|---|
| R1: Managed ignores coordination port | Stale-before-claim, enrollment record and profile-disagreement tests | RED: 75/3 |
| R2: `files()` refuses after equality | Positive resolution, later-file checks, stale-before-claim and enrollment record tests | RED: 74/4 |
| R3: `generate_dd009` always refuses | Positive generation/resolution and later-file-check tests | RED: 76/2 |
| K2-M5: early `files()` success | Later-file-check test | KILLED: 77/1 |
| K2-M6: equality on archive, claim and first-head digests only | Derived-target-only forged-field table | KILLED: 77/1 |
| K2-M7: omit capability reverify, retain authority check | Stale-before-claim test | KILLED: 77/1 |
| K2-M7b: retain reverify, omit authority ETag/revision check | Stale-before-claim test | KILLED: 77/1 |
| K2-M8: `record_enrollment` without `ops.holds` | Superseded-fence enrollment absence assertion | KILLED: 77/1 |
| K2-M9: `enrollment::verify` accepts unmarked authority | Profile-disagreement test passes in GREEN; exact mutation is outside the three-path write allowlist (`src/server/reader_apply/enrollment.rs`) | NOT EXECUTED; not claimed killed |
| K2a-M1: twin DisposableV1 classified Legacy | Managed dispatch, binding, stale-before-claim, enrollment record and profile-disagreement tests | KILLED: 73/5 |

No test exposed a production behavioral defect. Clippy exposed K2b's
`startable` return-type complexity warning; a local `Startable` tuple alias
fixes the warning without changing behavior. No production logic changed.

| Gate | This change's result |
|---|---|
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | PASS |
| `cargo test --locked --features server --lib --no-fail-fast` | PASS: 3,225 passed, 0 failed, 10 ignored |
| `python tests/api_reference.py` | PASS: all 952 public API items |
| `git diff --check` | PASS |

The ten ignored library tests, live Azure/Azurite and Unix-only checks were
NOT EXECUTED. Exact K2-M9 remains blocked by the write allowlist, not disk.
Cargo ran with `CARGO_NET_OFFLINE=true`; no dependency changes, installation,
network/Azure access, commit, push or branch switch occurred. Production still
uses `Evidence::none()`. A production provider must independently authenticate
and open a read-capable `Sets` for the store-bound archive account, archive and
coordination containers, and prefix, never a profile-selected credential or
locator. It must support authority, immutable receipts, Published records and
HA-manifest reads, pass that port to `Binding::for_reader`, and retain it through
`Evidence::collect`. Existing authenticated pin-scope and fleet-observation
providers and their qualification are still required; this injection point
does not supply or qualify them.
