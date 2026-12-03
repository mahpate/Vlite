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

## Legacy (unapproved) contract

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

For the legacy path, the only remote writes are the authority, archive owner and the ordinary HA
set protocol. No guard is changed, no control-state object is written, no
route or operation journal is touched, and no listener or worker is started.

## WP-B1: explicit ABSENT origin

The optional, seed-only CLI pair is `--tenant-id <32 lowercase hex>
--approve-no-readers absent-v1`. Both are required together; no profile,
empty inventory, desired count, environment default or existing seed
implies approval. Admission validates the pair before connecting and the
disposable policy before any write. The ordinary engine configuration and
engine `/1` receipt are unchanged, as are legacy publication `/1` bytes.

Approved records are strict, fixed-order compact JSON without a newline,
bounded to 64 KiB, with duplicate/unknown fields and noncanonical bytes
refused. The engine receipt is the exception: its exact original bytes,
including LF, are copied unchanged. There are five create-only objects at
`{A}seed-origins/v1/{tenant}/`, in this order:

1. `approval-request.json` (`vlite.seed-absent-request/1`): tenant,
   installation, scope, seed, database-configuration digest, connected
   locator, exact target-file SHA-256, explicit Approval.
2. `seed-receipt.json`: the verified original engine receipt.
3. `seed-intent.json` (`vlite.seed-absent-intent/1`): the request's bindings,
   actual generated lineage, database digest, and exact request/receipt refs.
4. `seed-publish-receipt.json` (`vlite.tenant-seed-publish-receipt/2`):
   the original five publication fields, tenant/installation/scope/seed/
   lineage/target bindings, explicit Approval and the finalized intent ref.
   The local publication receipt contains these exact same canonical bytes.
5. `no-readers-authorization.json`
   (`vlite.seed-no-readers-authorization/1`): origin bindings, explicit
   Approval, database-configuration digest and refs to all four prerequisites.

Approval is exactly
`{"schema":"vlite.seed-no-readers-approval/1","mode":"absent"}`.
The locator's ordered fields are `account`, `container`,
`coordination_container` (effective container), `prefix`, and `endpoint`
(explicit null when absent). References are `name`, `sha256`, `etag`, with
verbatim nonempty readback ETags. Full derived names, not suffixes, bind the
acyclic request/receipt -> intent -> publication -> authorization graph.
The named Rust wire structs and independent byte/hash fixtures pin the
complete field order.

With no request, every local seed/publication artifact, authority and other
origin object must be absent. Approval is never retrofitted. Request
readback precedes seeding; exact engine-receipt retention and intent
readback precede authority creation/claim. A new intent requires exclusive
authority creation; an already-finalized identical intent permits ordinary
verified recovery. Every evidence write uses Create and exact bounded
readback even on success, conflict or unknown acknowledgement. Missing or
transient readback is pending, unequal existing bytes refuse, and no object
is replaced or deleted. Existing approved local receipts require exact
bytes, unlike legacy parsed-equality recovery.

| Interruption | Approved rerun |
|---|---|
| Before request | No approved origin; fresh preflight is required. |
| Request, before/during seed | Exact request resumes; torn artifacts remain refused. |
| Seed, before intent | Verify the existing seed, retain its exact receipt and finalize intent. |
| Intent, before authority/claim | Resume normal authority admission; never adopt a pre-intent authority. |
| Claimed, no head | Refuse; only managed headless transfer can clear the claim. |
| Head, before local/remote receipt | Verify the unextended seed baseline, without another claim/publication. |
| Receipt, before authorization | Retain only the identical chain, then finalize authorization. |
| Authorization, before stdout | Re-read/reverify all evidence; no second claim/publication. |

Historical verification uses `Sets::open_archive_ha_at` on the receipt's
exact initial head, checks Published/manifest metadata, writer/epoch,
installation/scope/lineage, V5 dimensions/configuration, zero live records
and the one seed database digest, with no index. It does not confuse the
historical seed writer with the current successor. All five retained
sources are read again before success. Missing genesis evidence after the
current head ceases to be the recoverable seed baseline is not reconstructed.
These bounded double reads detect observed changes; they do not prove an
atomic snapshot or historical IAM exclusion.

The reusable verifier returns a private `VerifiedSeedAbsent` proof. Its
per-call API additionally reverifies current K1, matches stable target and
claim/nonce/binding generation, requires the exact retained authorization
ref and ABSENT-only reader-policy digest, and rejects reader memberships.
That policy digest is SHA-256 of canonical Approval, **not** SeedConfig or
inventory revision. The archive digest hashes exact consistent target-file
bytes; it is **not** K1/K3's claim-specific `target_sha256`. WP-B4 must use
the current verified K1 binding for the latter.

`ResolvedSeedOrigin` has one production constructor, scoped to tenant
provisioning, and no production caller in WP-B1. WP-B4 must supply the
authentic held Transfer intent/live slot and its target bytes. Missing
trusted provenance remains `Unsupported::TenantProvenance`; wire fields
cannot construct a capability. This implements C1 only, enables no readers,
does not qualify IAM history or C2-C6, and leaves gates **NOT PASSED**.

### Prefix-listing prerequisite

Before adding the subtree, existing list/list_page sites were inspected in
cloud_backup, reader_apply, writer_authority and tenant_provisioning.
Archive listing and data collection enumerate `A/sets/` (or a particular
set); reader-pin enumeration uses `A/reader-pins/`; janitor history uses
`A/writer-attempts/`. Reader follower/startup consumers use that same Sets
listing. WP-B3's generic strict scan is called on those child pin roots and
the operation store's `/reader-materializations/`, `/archive-targets/` and
`/operations/` roots, never all of A. Operation pagination and target
generation classification also use those operation-store child roots.
Writer-authority list implementations are test-store forwarding methods.
None classifies unknown `A/seed-origins/` objects as sets or corrupt state.
`b1_archive_listing_ignores_seed_origins_subtree` pins set/tombstone and
reader-pin isolation. The new legacy preflight deliberately checks only
`A/seed-origins/v1/` to prevent approval downgrade.

### Amendment 1 target binding

The seed command alone reads bounded target bytes before unchanged
`WriterAuthority::connect`, reads them again afterwards, and requires exact
byte equality plus parsed `Target` equality with its private retained
target. Missing, unreadable, oversized, unparseable or inconsistent inputs
refuse with connect's existing consistency error before effects.
`bind_target` independently tests all refusal cases and the exact digest.
No WriterAuthority field, constructor, connect implementation or literal
was changed. Residual: connect's internal bytes are not visible; a
semantically equal but byte-different rewrite restored during connect
hashes the restored bytes. Those bytes describe exactly the connected
Target (`deny_unknown_fields`). This supersedes the design's no-third-read
handoff.

## WP-B1 implementation evidence

This section is this work's evidence; the older S5 evidence below is not
reused as a WP-B1 pass. No real tenant, live Azure validation, gate passage,
reader enablement, C4 qualification or WP-B4 integration is claimed.

The initial compiling refusal stub returned
`Unsupported(TenantProvenance)` from approved publication. Command:
`cargo test --locked --features server --lib --
server::tenant_provisioning::seed::no_readers_authorization::tests`.
Result: **2 passed, 1 assertion failure**, 3615 filtered out.
`b1_explicit_absent_genesis_retains_exact_chain` failed on the stub's
refusal; the approval-validation and prefix-isolation tests passed.
This is behavioral red, not a compile failure. Process deviation: only
these initial three tests preceded implementation; the rest of the matrix
was added while implementing, not all before implementation.
As a later oracle qualification (not retroactive red-first evidence), the
then-existing `b1_` matrix was run in a fresh external copy with the
original refusal body restored: **8 passed, 15 assertion failures**, 3614
filtered out. All failures were behavioral, including genesis, ordering,
anti-retrofit, crash, foreign-binding, graph, historical-publication,
live-K1, configuration, source-reentry and local-file fixtures. The full
failure names and output are in the mutation directory's `red-oracle.log`.

All Cargo target directories were outside the checkout:
`%TEMP%\vlite-dd009-wpb1-target` and
`%TEMP%\vlite-dd009-wpb1-fast-target`. The latter used
`CARGO_PROFILE_TEST_DEBUG=0` to reduce Windows link output. Logs are
`%TEMP%\dd009-wpb1-{targeted,full,barriers,clippy,origin}.log`.
The later isolated stub qualification used
`%TEMP%\vlite-dd009-wpb1-red-target`.

| Command | Observed result |
|---|---|
| `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority server::reader_apply::closure` | 350 passed, 0 failed |
| `cargo test --locked --features server --lib` | 3627 passed, 0 failed, 10 existing ignored |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::tenant_provisioning server::writer_authority` | 1007 passed, 0 failed |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed |
| `python tests/api_reference.py` | Passed, 952 documented API items; no site row or binary usage change required |

Unix-only symlink coverage is `#[cfg(unix)]`: it cannot run on this Windows
worker; CI's Linux jobs run it. WP-B4's bridge test and M24 are not
applicable here. The successor fixture uses actual claim/first-head
receipts and K1 revalidation; it exercises distinct archive/current-target
hash domains, policy-digest substitution, stale live claims and reader
memberships without supplying any production Transfer provenance.

The isolated mutation run uses `%TEMP%\dd009-wpb1-mutants-kqunaktc`,
with per-mutant patches/logs and `results.json`. Each mutant starts from
a fresh source copy outside the checkout; the shared external build path
is reused only for incremental compiler artifacts. The command per
mutant is `cargo test --locked --features server --lib -- b1_`.
Only a compiled test assertion failure counts as killed; compile failures
and lint failures do not.

**23 compiled variants killed, no survivors or invalid runs.** Each row
lists one observed assertion failure (several variants killed more tests).
All names below have the `b1_` prefix; CLI denotes the writer-authority
test module, otherwise the seed-authorization test module.

| Mutant | Executed change | Killing test |
|---|---|---|
| M01 | Default omitted pair to approval | CLI `b1_cli_approval_pair_is_explicit_versioned_and_seed_only` |
| M02 | Accept `absent-v2` | `b1_cli_approval_pair_is_explicit_versioned_and_seed_only` |
| M03 | Skip existing-database preflight | `b1_no_retroactive_approval_on_existing_artifacts_or_authority` |
| M04 | Seed before request readback | `b1_request_precedes_seed_and_intent_precedes_authority` |
| M05 | Create authority before intent readback | `b1_request_precedes_seed_and_intent_precedes_authority` |
| M06 | Adopt conflict without readback | `b1_create_only_adopts_only_exact_readback` |
| M07 | Invent a ref on missing readback | `b1_unknown_without_readback_never_advances` |
| M08 | Use Match instead of Create | `b1_create_only_adopts_only_exact_readback` |
| M09 | Return acknowledgement ETag | `b1_create_only_adopts_only_exact_readback` |
| M10 | Omit tenant comparison | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M11 | Omit lineage comparisons | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M12 | Ignore coordination container/prefix/endpoint | `b1_foreign_tenant_lineage_identity_and_target_refuse` |
| M13 | Accept the authorization suffix under a foreign root | `b1_tampered_refs_and_foreign_paths_refuse` |
| M14 | Skip reference hash and ETag checks | `b1_tampered_refs_and_foreign_paths_refuse` |
| M15 | Return a proof from authorization without prerequisites | `b1_missing_intent_receipt_request_and_schema_refuse` |
| M16 | Accept extra fields and noncanonical input | `b1_new_records_have_independent_canonical_goldens` |
| M17 | Strip the engine receipt LF before retention/hash | `b1_new_records_have_independent_canonical_goldens` |
| M18 | Skip historical HA authentication | `b1_historical_publication_is_authenticated_not_just_json` |
| M19 | Confuse current claim hash with stable archive hash (boundary variation; see below) | `b1_live_k1_target_hash_is_not_seed_archive_hash` |
| M20 | Skip the plan's policy-configuration comparison | `b1_live_k1_target_hash_is_not_seed_archive_hash` |
| M21 | Skip closing source reads | `b1_source_change_on_reentry_is_not_cached_success` |
| M22 | Skip size and empty-ETag checks | `b1_limits_nonregular_files_and_store_failures_refuse` |
| M23 | Attempt another claim on head recovery | `b1_crash_matrix_preserves_artifacts_and_one_claim` |
| M24 | WP-B4 drain/holds bridge | Not applicable: WP-B4 ownership |

M19 qualification: WP-B1 returns `VerifiedSeedAbsent`, which has no
`target_sha256` output; WP-B1 does not construct `AuthorizedAbsent`. The
design's exact erroneous-return mutant belongs to WP-B4's projection and
was **not** executed here. The compiled WP-B1 variation substitutes
`verified.binding().target_sha256` for the stable archive digest comparison;
the real successor test fails, proving the domains are not interchangeable.
Structurally, WP-B1 cannot emit the wrong K3 target field because it emits
no such field. WP-B4 must still test its actual AuthorizedAbsent projection
and M24; this is not evidence that that future adapter is correct.

The mutation snapshot preceded final error-family mapping checks and
additional forged-publication/target-byte assertions. No origin verifier
or evidence-persistence predicate changed afterwards; the final full,
targeted, barrier, formatting and clippy checks above cover the resulting
source. No mutation instrumentation remains in production.

## Original S5 facade: test-first evidence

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

## Original S5 facade: mutants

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

## Original S5 facade: validation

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
