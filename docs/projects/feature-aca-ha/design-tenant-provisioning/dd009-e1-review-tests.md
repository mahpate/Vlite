# DD-009 E1 review F2-F6 regression evidence

Base: `8cf5c9d71605b6f11d42648dd27896c33efc9d0d` (batch 30).
This change adds 12 tests in `e1_review_tests.rs` and appends exactly the
requested two-line module declaration to `journal_tests.rs`. No product code,
dependency manifests, or other existing tests changed.

## Coverage

| Finding | Regression |
| --- | --- |
| F2 text | `review_text_limit_is_literal_2048_bytes`: 1024 two-byte UTF-8 characters are accepted; adding one ASCII byte is rejected. Encode, decode, and append use the literal 2048/2049 pair. |
| F2 references | `review_reference_limit_is_literal_128_entries`: literal 128/129 pairs for Pending rounds, reasons, evidence, unresolved actions, and round dependencies; also completion rounds/quarantines, with unique volumes and matched vector lengths preserved. All fixtures remain below 65536 encoded bytes. |
| F2 bytes | `review_byte_limit_is_literal_65536_bytes`: valid structured events encode to exactly 65536/65537 bytes, without violating text/reference bounds. Both codec directions and journal append are covered; trailing JSON whitespace also cannot bypass decode's byte bound. |
| F2 history | `review_event_limit_is_literal_256_entries`: seed a valid 255-event chain, append the distinct 256th event, reject the distinct 257th event, then inject a valid 257th payload/index to check the reader's independent history refusal. Each seeded payload is encoded and decoded. |
| F3 | `review_legacy_suffix_roundtrip_is_byte_exact`: the literal 193-byte E0 golden has SHA-256 `bfab26636c55620d63373a8b95a5c5764e53242951e8f5b34e55aa7fb5c3138e` and round-trips as bytes. Literal expected suffixes cover a first event reference, a first completion digest, and both optional fields together. |
| F4 | `review_ambiguous_retry_requires_exact_resulting_generation`: retain P, claim A, append an event, then retry A/P; require `actuator_fence_stale` and unchanged journal bytes. |
| F5 readback | `review_claim_captures_cancellation_at_readback`: request cancellation inside the claim's journal-Put hook, then require a cancelled grant and `operation_cancelled` from `suffix_holds`. |
| F5 route | `review_cancelled_route_observation_remains_appendable`: append/read back the exact route event and reference under captured cancellation. |
| F5 classification | `review_cancelled_owner_appends_all_nine_settling_variants_and_refuses_acting`: append/read back all nine allowed variants; separately codec-validate and refuse all four acting variants, holds, and close. The control object remains unchanged. |
| F6 | `review_close_requires_exact_digest_readback`, `review_close_requires_present_digest_readback`, and `review_close_requires_readable_readback`: install the read hook inside the close-Put hook, verify that the CAS committed closed/owner/fence/original digest, then substitute a different valid digest, omit the digest, or inject a read refusal. Close must fail in each case. |

Rejected boundary/acting appends check every stored object's name and bytes
before/after and arm a Put hook that detects even an attempted write. Fixtures
reuse the existing `Lab`, real prefix-to-T/landed setup, `Memory`, and fault
hooks through the parent test module. The 255-event seed bypasses append only
to avoid quadratic setup; acceptance of event 256 uses the real append path.

## Executed checks

Windows, Cargo 1.99.1 and rustc 1.99.1. All build output and test temporary
files were redirected outside the checkout to this task's private session
artifact directory (`files\e1-review`), using `CARGO_TARGET_DIR`, `TEMP`, and
`TMP`; builds used two jobs and `CARGO_PROFILE_DEV_DEBUG=0`. Cached dependencies
were sufficient; no dependency installation or manifest change was needed.

| Command | Observed result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed, exit 0. |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Passed, exit 0. |
| `cargo test --locked --features server --lib -- e1_review` | `test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 3494 filtered out; finished in 0.36s` |
| `cargo test --locked --features server --lib -- server::failover_suffix` | `test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3506 filtered out; finished in 0.00s` |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::suffix_journal server::failover::operations::phase_two::lifecycle::suffix` | `test result: ok. 45 passed; 0 failed; 0 ignored; 0 measured; 3461 filtered out; finished in 2.58s` |
| `cargo test --locked --features server --lib` | `test result: ok. 3496 passed; 0 failed; 10 ignored; 0 measured; 0 filtered out; finished in 84.28s` |
| `git diff --check` | Passed, exit 0. |

The required `server::failover_suffix` selector was actually executed, but
matches no Rust module: the physical files are compiled under
`tenant_provisioning::suffix_journal` and
`failover::operations::phase_two::lifecycle::suffix`. The additional two-filter
command exercises those actual modules, including all 12 new tests. The full
library run also includes them.

## Mutation campaign

All 13 requested mutants were applied individually to an external
`git archive HEAD` copy containing the two test-file changes. Before each
mutation both production files were restored from saved original bytes; the
live checkout's product files were never edited. Each command was
`cargo test --locked --features server --lib -- <killing-test>` in that copy.
Every row exited 101 with the named test's `... FAILED` line and an actual
runtime assertion failure, not a compilation failure. No mutant survived.

| Mutation | Killing test | Observed `test result` line |
| --- | --- | --- |
| `MAX_TEXT`: 2048 -> 2049 | `review_text_limit_is_literal_2048_bytes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| `MAX_TEXT`: 2048 -> 2047 | `review_text_limit_is_literal_2048_bytes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| `MAX_REFERENCES`: 128 -> 129 | `review_reference_limit_is_literal_128_entries` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.04s` |
| `MAX_REFERENCES`: 128 -> 127 | `review_reference_limit_is_literal_128_entries` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| `MAX_EVENT_BYTES`: 65536 -> 65537 | `review_byte_limit_is_literal_65536_bytes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.05s` |
| `MAX_EVENT_BYTES`: 65536 -> 65535 | `review_byte_limit_is_literal_65536_bytes` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.03s` |
| `MAX_EVENTS`: 256 -> 257 | `review_event_limit_is_literal_256_entries` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.41s` |
| `MAX_EVENTS`: 256 -> 255 | `review_event_limit_is_literal_256_entries` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.16s` |
| Move persisted `schema` after `phase_two_id` | `review_legacy_suffix_roundtrip_is_byte_exact` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.00s` |
| Delete ambiguous-claim `&& journal.generation == generation` | `review_ambiguous_retry_requires_exact_resulting_generation` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| Capture initial-slot cancellation instead of final readback | `review_claim_captures_cancellation_at_readback` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| Classify `RouteObserved` as excluded/acting | `review_cancelled_route_observation_remains_appendable` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |
| Delete close's final completion-digest comparison | `review_close_requires_exact_digest_readback` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3505 filtered out; finished in 0.02s` |

The external unmutated baseline passed all 12 regressions before mutation:
`test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 3494 filtered out; finished in 0.36s`.
After restoring both production files, recompilation and the same selector
passed again:
`test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 3494 filtered out; finished in 0.35s`.
Restored SHA-256 values match the checkout originals:

| File | SHA-256 |
| --- | --- |
| `contract.rs` | `27db25e5469d22030e6449667e4a9aa6a12490a43ffb9d95c5999110a526f722` |
| `journal.rs` | `ec8d6475e5cf540ea31f9f0cbb0f11b27339b7e0bf031341a7453eed96c55654` |

The external source copy, source archive, build directory, and runtime
temporary directory were removed after verification. Per-command logs and
the machine-readable mutation results remain in the private session artifact
directory, not the repository.

## Needed outside scope

No product changes were needed. No requested check was blocked or skipped.
The full library's 10 pre-existing ignored tests were not enabled with
`--ignored`; this is unit/fake-store regression evidence, not Azurite,
resource-side fencing, durability, or production qualification. F1's
interleaved-append retry contract is outside this F2-F6 tests-only task.
