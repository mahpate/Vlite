# DD-009 S5 23(c): seed-publish facade

Implements decision 23.3(b), behaviours 1-5 and its five crash rows, in
`src/server/tenant_provisioning/seed/bootstrap.rs`. Tests use the existing
in-memory object stores. This is the offline facade, not CLI activation or
the managed transfer end-to-end (S5 owns that integration).

## Binding coordinator rulings

- **R1: no writer-ID input.** Use `AuthorityStore::claim` unchanged.
  Its unknown-result path already requires exact-byte readback; a mismatch is
  `Lost`. The facade maps only `Lost` to `seed_publish_claimed`; other
  authority errors propagate. The receipt records the returned
  `claim.writer_id`, not a caller-selected identity. `authority.rs` is unchanged.
- **R2: the ordinary baseline protocol.** As in
  `backup_policy.rs:2189-2243`, run `maintenance::verify` and `inspect_detail`
  on the verified seed file. Build `Upload::file(ROLE_DATABASE)` and require
  its SHA-256 to equal the seed receipt's database digest. Capture the
  default, empty in-memory `AdminState` and `Dispatcher` through
  `recovery_bundle::capture` (which certifies the configuration). Bundle it
  with the admitted `PolicyCapture`, `memory: None`, and
  `Upload::bytes(ROLE_BUNDLE)`. Use `Manifest::new`, `new_set_id`, and an
  `HaManifest` whose identity carries the claim's writer/epoch and the
  claimed record's scope/lineage. `verify_writer` authorizes publication.
  Encrypted `SeedConfig` is refused with `seed::unsupported` before any
  local or remote write.

## Contract

`Publish` takes built `AuthorityStore`, `Sets`, `Guards`, an admitted
`PolicyCapture`, installation, scope, an existing staging directory, the
32-lowercase-hex seed ID, and `SeedConfig`. It has no connection, CLI parsing,
writer-ID, control-state or server-listener responsibility.

1. Run `seed::seed`, which verifies rather than overwrites existing artifacts.
2. Read the authority; if absent, create it create-only with the seed's lineage
   and `DisposableV1`. A concurrent creation is read and validated too.
   Existing installation, scope, lineage and marker must all match.
   `Serving` with a head and no base takes receipt recovery. Otherwise refuse
   a base as `seed_publish_base_present` first (seed review B1: a writer
   claimed over a base is a transfer's successor, not a stopped seed
   publication), then a writer as `seed_publish_claimed`, then a head as
   `seed_publish_base_present`; only empty `Recovering`, at any epoch,
   proceeds.
3. Check `Guards::check_write_enable`, then make one claim.
4. Build the baseline, confirm the archive owner, and use `Sets::publish_ha`.
   Read the exact head back through `resolve_ha_baseline`.
5. Write `<seed-id>.seed-publish-receipt.json` create-only and sync the file
   and staging directory. Its schema is
   `vlite.tenant-seed-publish-receipt/1`; fields are `seed_receipt_digest`,
   `writer_id`, `epoch`, and the complete `HeadRef` as `head`.

`seed_receipt_digest` hashes the exact on-disk seed-receipt bytes, including
their newline; that seed receipt binds the lineage and database digest.
There is deliberately no claim revision. An existing publication receipt
must parse strictly and equal the recovered receipt. Torn, oversized,
non-regular or differently bound receipts are preserved and refused.

Receipt recovery validates the Published set, manifest hash chain, writer,
epoch, seed scope and lineage, format 5, seed dimensions and zero live
records. Seed review B2 adds the seed itself: the manifest's one database
object is the verified seed's digest, and the head is that object's
unextended baseline. The facade requires no index; for an unindexed head the
archive already requires its chain digest to be that object's and its
sequence the database's commits. A changed authority during head readback is
refused too. Invalid head/manifest metadata becomes
`seed_publish_receipt_mismatch`, and so does a Published record beyond its
metadata bound (seed review B3: `resolve_ha_baseline`'s first read of the
record reports it only as 502 `cloud_store_failed`, "the cloud object is
larger than expected", which the facade maps; CR-S5-8 asks
`resolve_ha_baseline` for `cloud_set_corrupt` instead, as the archive's own
reads already report an oversized record or manifest). Unavailable stores
retain their existing errors. Recovery never claims or republishes.

The only remote writes are the authority, archive owner and the ordinary HA
set protocol. No guard is changed, no control-state object is written, no
route or operation journal is touched, and no listener or worker is started.

## Test-first evidence

First added the facade signature with `Err(failed())` and 11 in-memory tests,
then ran:

```text
cargo test --locked --features server --lib server::tenant_provisioning::seed::bootstrap_tests

running 11 tests
test server::tenant_provisioning::seed::bootstrap_tests::happy_path_binds_seed_identity_head_and_create_only_receipt ... FAILED
test server::tenant_provisioning::seed::bootstrap_tests::crash_during_seed_never_creates_authority ... FAILED
test server::tenant_provisioning::seed::bootstrap_tests::guard_is_checked_before_claim_and_enabled_guard_is_not_modified ... FAILED

called `Result::unwrap()` on an `Err` value: ApiError { status: 503, code: "seed_failed", message: "the seed could not be written; any partial artifact is preserved and refused on retry", details: None }

assertion `left == right` failed
  left: "seed_failed"
 right: "lifecycle_write_disabled"

test result: FAILED. 0 passed; 11 failed; 0 ignored; 0 measured; 3278 filtered out; finished in 0.06s
error: test failed, to rerun pass `--lib`
```

The implementation turned these green. Additional cases cover exact
unknown-claim readback and propagated errors; valid-but-wrong receipts;
separate writer, epoch and lineage recovery refusals; foreign scope and
wrong database summaries; and the captured empty recovery bundle.

| Crash row | In-memory evidence |
|---|---|
| During seed | A partial database is preserved; `seed_artifact_unverified`; no authority or remote object exists. |
| After seed, around record creation | Both a verified seed with no record and one with an already-created matching record resume. |
| After record, before claim | The precreated unclaimed record resumes and publishes at E=1. |
| After claim, before head | Rerun refuses `seed_publish_claimed` without changing the observation; `prepare_transfer` clears the claim at T, then rerun succeeds at E=2 without a base. |
| After head, before receipt | Remove the publication receipt; rerun reconstructs it. Subsequent reruns also succeed with authority puts faulted, retaining the exact authority ETag and remote object names. |

Happy-path assertions cover lineage, marker, E=1 `Serving`, head, receipt
binding, database digest, and the certified empty bundle with the admitted
policy and no memory bindings. A hook changes the seed to another valid,
same-lineage, zero-live-record database after seed verification; the upload
digest check refuses it before any archive data is written.

## Mutants

Nine semantic mutants were enabled individually in a temporary instrumented
facade, one selected test per invocation of the same cargo selector above.
All nine ran tests and exited 101 (one failing test each), not compilation
failures. Instrumentation and its environment-variable selector were removed
before final validation; no mutation hook remains.

| Mutant | Killing test / observed failure |
|---|---|
| Admit another authority lineage | `foreign_identity_lineage_and_legacy_marker_are_refused`: got `writer_authority_invalid`, expected `authority_identity_mismatch`. The lower publication layer still refuses, but the required pre-claim admission refusal is lost. |
| Admit an existing base | `base_is_never_bootstrapped_even_without_a_writer`: got `seed_publish_receipt_mismatch`, expected `seed_publish_base_present`; the mutant has already claimed/published instead of refusing admission. |
| Create a record before seeding | `crash_during_seed_never_creates_authority`: authority is no longer `Missing` after the partial seed refusal. |
| Skip `check_write_enable` | `guard_is_checked_before_claim_and_enabled_guard_is_not_modified`: unexpected successful `PublishReceipt` under a held guard. |
| Recover another writer | `recovery_refuses_another_writer`: unexpected successful receipt naming `ffffffffffffffffffffffffffffffff`. |
| Recover another epoch | `recovery_refuses_another_epoch`: unexpected successful receipt despite a manifest at E+1. |
| Recover another lineage | `recovery_refuses_another_lineage`: unexpected successful receipt from the foreign-lineage manifest. |
| Make a second claim on rerun | `crash_after_head_recovers_receipt_and_successful_rerun_never_claims`: rerun returns `writer_authority_invalid` instead of reconstructing the receipt. |
| Admit an upload digest different from the seed receipt | `upload_digest_is_rechecked_against_verified_seed_before_publication`: unexpected successful receipt, with head sequence 2. |

For the three recovery mutants, bypassing only a duplicate facade predicate
would be equivalent: `resolve_ha_baseline` also checks the identity.
The temporary mutants therefore used `open_archive_ha_at` on resolver
failure and omitted the corresponding facade predicate (both lineage
predicates for lineage). The epoch mutant additionally read using the
manifest's E+1 head epoch. This exercises genuinely accepting a foreign
writer/E/lineage without changing the shared authority or archive modules.
The fixtures update the manifest hash, Published record and authority head
hash together, so a stale hash alone cannot kill these mutants.

## Validation

Logs are outside the checkout, under the process temporary directory:
`dd009-seed-publish-red.log`, `dd009-seed-publish-green.log`,
`dd009-seed-mutant-<name>.log`, `dd009-seed-publish-clippy.log`, and
`dd009-seed-publish-lib.log`.

- `cargo fmt --check`: passed.
- `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings`:
  passed, including non-test targets.
- `cargo test --features server --lib`: passed, **3285 passed, 0 failed,
  10 ignored**, including all **17** seed-publish tests.

These are the final results after restoring the uninstrumented implementation.
All three requested checks ran; none was blocked. The suite's ten existing
ignored cases were not enabled. Managed transfer end-to-end remains S5's
separate integration check, not a result claimed by this facade.
No commit, push or branch switch is performed by this peer.

## S2 integration snippets (not wired here)

S2 owns argument parsing, target/policy admission and the CLI wrapper. Add
`authority seed-publish` beside `init|show`, using the existing authority and
archive target/key flags, installation/scope, staging directory, seed ID and
dimensions. Do **not** accept `--lineage` or a writer-ID flag: both are outputs
of the protocol. Encrypted publication remains unsupported.

The parent `tenant_provisioning` module can adapt the private seed types,
without widening the existing `SeedConfig` API. After S2 has built the stores,
admitted the policy and parsed the inputs, the call is:

```rust,ignore
let config = seed::SeedConfig::new(
    dimensions,
    seed::Encryption::None,
    br#"{"mode":"empty"}"#,
)?;
let receipt = seed::bootstrap::seed_publish(&seed::bootstrap::Publish {
    authority: &authority,
    sets: &sets,
    guards: &guards,
    policy: &admitted_policy_capture,
    installation: &installation,
    scope: &scope,
    staging: &staging,
    seed_id: &seed_id,
    config: &config,
})?;
serde_json::to_value(receipt).map_err(internal)
```

The wrapper returns the serialized receipt, maps `ApiError` through the
existing CLI error convention, and exits without startup or binding. Do not
add control-state writes, enable a guard here, or clear a claim on failure.

### Runbook lines for the integrating owner

| Code | Explanation and recovery |
|---|---|
| `seed_publish_claimed` | A writer holds the seed authority with no recovery base and no committed seed head. Preserve artifacts; use the managed headless transfer to clear the claim at T, then rerun seed-publish at E+1. Never clear or replace the writer directly. |
| `seed_publish_base_present` | The authority has a recovery base (whether or not a successor writer claimed it) or is not an empty bootstrap target. Preserve it; use the ordinary restore/transfer path, not seed-publish. |
| `seed_publish_receipt_mismatch` | The head, manifest or receipt does not bind this seed. Preserve all artifacts, investigate the identity/receipt mismatch, and do not claim, replace the receipt or choose a newer listed set. |
| `authority_identity_mismatch` | Installation, scope, seed lineage or disposable marker differs. Verify the target and staging inputs; never reset the authority to make them match. |
| `transfer_target_not_managed` | The transfer target lacks the managed disposable profile. Use the existing legacy path or correct the target; never relabel an existing authority. This code belongs to S5's transfer integration. |

Also retain the existing seed-artifact, unsupported-configuration, lifecycle
guard and store-error guidance. A partial seed needs a fresh staging
directory or seed ID, hence a new lineage; it must not be overwritten.

### `NOT_FROM_PANEL_ROUTES` lines for the integrating owner

In `tests/admin_tools.test.cjs`, add these entries to the existing set when
integrating the facade:

```javascript
"seed_publish_claimed",
"seed_publish_base_present",
"seed_publish_receipt_mismatch",
```

Add `"transfer_target_not_managed"` with S5's transfer implementation, not
before the code is raised. `authority_identity_mismatch` is already exempt.
These are CLI/facade-only refusals; no deployment panel route raises them.
The runbook, CLI and JavaScript files are intentionally outside this peer's
write scope, so their changes are supplied here as integration snippets.
