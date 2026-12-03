# DD-009 seed-publish review fixes B1-B3

## Changes and scope

- **B1:** kept the `Serving`/head/no-base recovery branch first, then swapped
  only the base/head and writer refusal checks. A live successor with a base
  now refuses `seed_publish_base_present`; a claimed, headless, base-free
  record still refuses `seed_publish_claimed`. Updated only the admission-order
  sentence in `dd009-seed-publish.md`.
- **B2:** recovery requires the database object's digest to equal the verified
  seed digest, no head index, the seed digest as the head chain, and the
  manifest's commit count as the head sequence. The seed-private
  `matches_seed_baseline` helper groups these four metadata-binding checks.
  Recovery still resolves authenticated metadata without downloading payloads.
- **B3:** changed only the bounded Published-record read inside
  `Sets::resolve_ha_baseline`: `TooLarge` becomes `cloud_set_corrupt`, which
  the existing facade translation makes `seed_publish_receipt_mismatch`.
  Every other store error retains `ApiError::from`.

No dependencies, error codes, external APIs, existing tests, authority
validation, runbook, backup-policy code, or other publication functions were
changed. All tests below were appended to `bootstrap_tests.rs`.

## Behavioral red before the fixes

Ran `cargo test --locked --features "server ha-fault-barriers" --lib --
bootstrap_tests` against unchanged production code after adding the integration
regressions. Exit **101**:

```text
test result: FAILED. 26 passed; 5 failed; 0 ignored; 0 measured; 3564 filtered out; finished in 0.08s
```

| Report fixture | Observed failure before the fix |
|---|---|
| `live_successor_with_base_refuses_base_present_not_abandoned_seed_claim` | Actual `seed_publish_claimed`, expected `seed_publish_base_present`. |
| `recovery_rejects_a_different_valid_empty_baseline` | Unexpected `Ok(PublishReceipt)` naming the replacement, valid empty baseline at sequence 2. |
| `oversized_published_record_is_receipt_mismatch` | Actual `cloud_store_failed`, expected `seed_publish_receipt_mismatch`, for exactly 1,048,577 bytes. |

The real extended-head regression also unexpectedly returned a receipt. The
fifth failure was the initial non-Serving/head companion's impossible
expectation; see **Needed outside scope**. It is not credited as a product
defect or mutation kill. An earlier test-development compile error (missing
`Some` around the log segment lineage) was fixed before this behavioral run;
it is not red evidence.

## Regression coverage

| Concern | Appended tests and assertions |
|---|---|
| B1 precedence | The live-successor fixture uses real publication, transfer, and successor claim; refusal preserves the authority. `claimed_headless_base_free_record_still_refuses_claimed` preserves the abandoned claim and writes no receipt. |
| Invalid non-Serving/head state | `claimed_non_serving_head_is_rejected_before_facade_admission` records the actual authority invariant, preserves the bytes, and expects `writer_authority_invalid`. |
| Exact seed database | The different-valid-empty-baseline fixture copies the seed, inserts/deletes a record, and uses real `publish_ha` with a correctly bound bundle. The resolver accepts it, but the facade refuses and creates no receipt. |
| Unextended head | `recovery_rejects_an_extended_head_of_the_same_seed_database` uses real `append_checkpoint_ha`; its index resolves successfully, its baseline database digest is still the seed digest, and facade recovery refuses without a receipt. |
| Position/chain | `recovery_rejects_a_head_sequence_different_from_manifest_commits` and `recovery_rejects_a_head_chain_different_from_the_seed_digest` refuse and leave the receipt absent. |
| Independent metadata constraints | `seed_baseline_binding_rejects_another_database_object_digest`, `seed_baseline_binding_rejects_an_index`, `seed_baseline_binding_rejects_another_chain_digest`, and `seed_baseline_binding_rejects_another_sequence` start with a resolved authentic seed baseline and change one binding field at the seed-private helper boundary. |
| Legitimate recovery | `same_head_missing_receipt_recovery_is_byte_identical_and_metadata_only` compares the original and reconstructed file bytes, rejects all remote PUTs and payload-object GETs through existing fake fault hooks, and still succeeds. |
| Size/decoding | The oversized fixture and `undecodable_published_record_is_receipt_mismatch` preserve the invalid Published bytes and create no receipt. |
| Store availability | `published_record_store_failures_are_not_receipt_mismatches` injects `Fault::Refuse` (`StoreError::Failed`) and `Fault::Before` (`StoreError::Unknown`) on the exact Published-record GET. Results remain `cloud_store_failed` and `cloud_store_unavailable`. |
| Static prediction row 1 | `recovery_refuses_a_same_seed_head_advance_between_authority_observations` publishes another valid, identical-seed baseline and uses `hook_nth(1, ...)` to advance from the first observed authority to that newer head just before the resolver's authority read. Refuses without a receipt. |
| Static prediction row 2 | `concurrent_matching_authority_creation_is_read_back_and_published` injects a real matching create at the first authority PUT and succeeds. `concurrent_foreign_authority_creation_is_read_back_and_refused` injects a foreign scope, refuses `authority_identity_mismatch`, and preserves the foreign unclaimed authority. |

The helper-boundary tests deliberately isolate constraints that overlap with
each other and the archive resolver. In particular,
`open_archive_ha_at` already validates baseline sequence and chain when there
is no index. Removing one new facade constraint can therefore remain
integration-equivalent while the other checks are present. The helper tests
verify each seed-binding obligation independently; they are not claims that
every single-check mutant is reachable through a valid resolved archive.

## Required checks

Executed on Windows with `rustc 1.99.1 (58cf8f9c3 2026-10-13)` and
`cargo 1.99.1 (5f94df478 2026-08-27)`. `CARGO_TARGET_DIR` points outside the
checkout; `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`.
Exact command results and test counts:

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Exit 0; no formatting differences. |
| `cargo clippy --locked --features server --lib --tests -- -D warnings` | Exit 0; no warnings. |
| `cargo clippy --locked --features "server ha-fault-barriers" --lib --tests -- -D warnings` | Exit 0; no warnings. |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- seed bootstrap_tests server::cloud_backup` | Exit 0; **292 passed, 0 failed, 1 ignored, 0 measured, 3306 filtered out**, 29.11s. Includes all 35 facade tests. |
| `cargo test --locked --features server --test server_cli` | Exit 0; **33 passed, 0 failed, 0 ignored, 0 measured, 0 filtered out**, 63.59s. |
| `cargo test --locked --features server --lib` | Exit 0; **3550 passed, 0 failed, 10 ignored, 0 measured, 0 filtered out**, 77.89s. |

The full library run also prints four subprocess test summaries, each
`1 passed; 0 failed; 0 ignored; 0 measured; 3559 filtered out`; these are
child executions, not four additional top-level passes. Both
`crash_after_claim_requires_headless_transfer_then_resumes_at_next_epoch` and
`dd009_a_stopped_seed_publish_is_cleared_by_a_headless_transfer_and_published_again`
passed in the required selected run.

All six required commands actually ran and passed. The selected run's ignored
test is `server::cloud_backup::azure::tests::azurite_object_boundaries_and_literal_names`,
which requires `VLITE_AZURITE_BLOB_ENDPOINT`; no task-owned emulator was supplied.
The full suite's ten existing ignored tests were not forced with `--ignored`.
This does not claim their execution.

## Mutation evidence

Each mutation is applied independently to an exported temporary source copy
outside the checkout. Both production files are restored from the pristine
fixed text before each mutant and in final cleanup. Dependencies/build output
also remain outside the checkout. Commands use:

```text
cargo test --locked --features "server ha-fault-barriers" --lib -- --exact server::tenant_provisioning::seed::bootstrap_tests::<test>
```

Only compiled test executions with exit 101 and `test result: FAILED` count as
kills; source-replacement failures and compile errors do not.

| Mutant | Diff from pristine fixed source | Killing test | Observed result line (exit 101 in every row) |
|---|---|---|---|
| M1 | Restore writer-before-base/head refusal order. | `live_successor_with_base_refuses_base_present_not_abandoned_seed_claim` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M2 | Replace the helper's database-object digest equality expression with `true`. | `seed_baseline_binding_rejects_another_database_object_digest` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.02s` |
| M3 | Remove `&& head.index_sha256.is_none()` from the helper. | `seed_baseline_binding_rejects_an_index` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M4 | Remove `&& head.chain_sha256 == seed.database_digest` from the helper. | `seed_baseline_binding_rejects_another_chain_digest` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M5 | Remove `&& head.sequence == manifest.database.commits` from the helper. | `seed_baseline_binding_rejects_another_sequence` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M6 | Replace the Published read's `TooLarge => corrupt(...)` arm with `TooLarge => ApiError::from(StoreError::TooLarge)`. | `oversized_published_record_is_receipt_mismatch` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M7 | Replace the Published read's whole `map_err` match with `map_err(\|_\| corrupt("all store errors misclassified"))`. | `published_record_store_failures_are_not_receipt_mismatches` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| M8 | Remove `record != &expected.record` from `recover`. | `recovery_refuses_a_same_seed_head_advance_between_authority_observations` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.02s` |
| M9 | Replace the concurrent-create `Exists` readback with immediate `Err(AuthorityError::Exists.into())`. | `concurrent_matching_authority_creation_is_read_back_and_published` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |
| SEED-M2 | Remove the `writer_id.is_some()` refusal, retaining the new precedence. | `claimed_headless_base_free_record_still_refuses_claimed` | `test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 3598 filtered out; finished in 0.01s` |

**10/10 compiled mutants killed; no compile errors counted.** M1 returned
`seed_publish_claimed` instead of `seed_publish_base_present`. M2-M5 accepted
the individually altered metadata binding. M6 returned `cloud_store_failed`
instead of mismatch. M7 returned mismatch instead of `cloud_store_failed`.
M8 incorrectly returned a receipt for the advanced same-seed head. M9 returned
`writer_authority_exists` instead of completing the concurrent-create
readback. SEED-M2 returned `writer_authority_invalid` instead of
`seed_publish_claimed`.

The temporary source files were verified text-identical to the pristine
checkout after the final restoration. Complete command and mutant logs were
written outside the checkout under the task-owned
`vlite-dd009-review-27457a35` temporary artifact directory.

## Non-seed callers and findings outside scope

`backup_policy.rs` has two `resolve_ha_baseline` callers, at lines 2020 and
2458. Both now receive `cloud_set_corrupt` for this oversized Published-record
read (subject to the existing writer-fence error override). The archive-open
caller's existing `cloud_set_corrupt`/`pitr_baseline_missing` handling at
lines 2030-2035 marks the archive `archive_head_unusable`.

There is a distinction from the brief's blanket description of both callers:
the post-publication receipt-confirmation caller's existing error handler at
lines 2486-2491 marks `receipt_unapplied`, not `archive_head_unusable`.
Neither caller was changed.

The current `open_archive_ha_at` manifest read at
`src/server/cloud_backup/archive.rs:477-481` already uses `missing_object`.
That helper at lines 1378-1383 maps `TooLarge` to `cloud_set_corrupt`, so the
reported analogous manifest-size misclassification is **not present** at this
base. Its Published-record read at line 462 also uses that helper. Neither
function was changed.

## Needed outside scope

The requested B1 companion "claimed, head, no base, not Serving returns
`seed_publish_base_present`" cannot reach facade admission at this base.
`Phase` has only `Recovering` and `Serving`
(`src/server/authority.rs:46-49`), and `Record::validate` permits `Recovering`
only with no head (lines 120-130). `AuthorityStore::read` validates the record
before returning it. Injecting the requested bytes using the existing fake
therefore returns `writer_authority_invalid` before either refusal check.
Changing authority validation or adding a facade-only bypass is outside scope;
the appended companion explicitly documents/tests this invariant instead.

Both static race predictions were injectable with existing fake hooks and
needed no product changes. Static prediction row 3 (filesystem sync ordering)
remains out of scope. These are deterministic in-memory fault/race tests, not
Azurite, live Azure/ACA, real multi-process crashes, or power-loss durability
qualification. No such external qualification was run.
