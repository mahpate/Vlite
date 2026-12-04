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

Installation ID (batch 45, S7a finding 1): `--installation-id` must be 16
lowercase hexadecimal characters, the archive runtime's format; any other is
refused (`invalid_arguments`) before the target is read or anything is
approved, seeded or written.

Approved local effects use the private real directory
`S' = {staging}/{seed_id}.seed-absent-v1-{d}/`, where `d` is the first
32 lowercase hex characters of SHA-256 of the canonical approval-request
bytes retained as `approval-request.json`:

```text
S'/{seed_id}.vlite
S'/{seed_id}.seed-receipt.json
S'/{seed_id}.seed-publish-receipt.json
```

The unchanged engine receives `S'` as its staging directory, as do
publication/recovery and the local `/2` writer. Approved publication never
adopts, reads or writes the legacy top-level artifacts; pristine admission
checks only their absence. Harnesses must consume the CLI's stdout receipt
or the receipt inside `S'`, not the top-level local publication receipt.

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

With no request, all three legacy local paths and `S'` must be absent.
The shared pristine check also requires a missing authority, no archive
owner, no sets or tombstones, empty `reader-pins/` and `writer-attempts/`
roots, and no object under `seed-origins/v1/` except this tenant's exact
request. Lost authority does not make an archive with prior history fresh.
Unknown/unreadable observations are pending, never absence; any observed
history refuses `LegacyOrigin` before writing the request.

After exact durable request readback, every invocation checks ownership:
an existing real `S'` directory permits resume; a regular file, symlink or
other non-directory is preserved and refused. If `S'` is absent, repeat
the entire pristine check **after** the request, then `create_dir(S')`
and sync the parent staging directory before seeding. A racing
`AlreadyExists` is accepted only after `symlink_metadata` confirms a real
directory. A request alone never establishes ownership of a seed effect.

Approval is never retrofitted. Request readback and directory ownership
precede seeding; exact engine-receipt retention and intent
readback precede authority creation/claim. A new intent requires exclusive
authority creation; an already-finalized identical intent permits ordinary
verified recovery. Every evidence write uses Create and exact bounded
readback even on success, conflict or unknown acknowledgement. Missing or
transient readback is pending, unequal existing bytes refuse, and no object
is replaced or deleted. Existing approved local receipts require exact
bytes, unlike legacy parsed-equality recovery.

This closes both F1 schedules. A legacy seed created between fresh
preflight and request retention leaves a request but no `S'`; both the
first call and every retry fail post-request pristine without changing
legacy bytes or writing intent/authority/authorization. A legacy seed
created after that pristine check has a different lineage from the seed
inside `S'`; a racing legacy authority/publication therefore fails identity
admission instead of being adopted. No reordering of the old shared-path
checks alone could prevent the engine's create-or-adopt behavior.

Before any effect, target bytes must fit the bound and the configuration
must equal the verifier's unencrypted, exact `{"mode":"empty"}`
reconstruction. Before either `/2` receipt or authorization is written,
the recovered publication's engine-receipt digest must equal the retained
engine reference; `/2` is built from that retained reference's SHA-256.
Semantically equal but byte-different engine receipts cannot leave a
permanently conflicting approved chain. Oversized local engine receipts
report `Capacity`. Authority create unavailability/unresolved readback is
pending readback, authority read unavailability is pending unreadable,
and API status 503/502 maps to pending/store rather than a permanent
publication refusal.

| Interruption | Approved rerun |
|---|---|
| Before request | No approved origin; fresh preflight is required. |
| Request, before `S'` | Exact request alone cannot resume effects: post-request pristine, create real `S'`, sync parent. Ambiguous legacy/history states remain refused on every retry. |
| `S'`, before/during seed | Resume only inside the real directory; torn artifacts remain refused. If the authority is missing, R2's history predicate runs again before it is created (N5). |
| Seed, before intent | Verify the seed inside `S'`, retain its exact receipt and finalize intent. |
| Intent, before authority/claim | Resume normal authority admission; never adopt a pre-intent authority. If the authority is missing, R2's history predicate runs again before it is created (N5). |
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
Any object there, including an orphan approval request from a refused
approved attempt, permanently blocks legacy publication **and recovery**
on that prefix. This is intentional no-downgrade behavior. The protocol is
create-only and has no in-product cleanup; do not delete evidence to
recover legacy admission.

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

## WP-B1 owner-review fix evidence (F1, R2-R6)

This follow-up changes only the seed facade/verifier, its tests, the R6
re-export placement, and these two seed-publication documents. The verifier
API, wire/hash domains, unchanged engine and legacy `/1` bytes are frozen.
F2 is owned by S2 and is not changed here. Gates remain **NOT PASSED**.

### Red before implementation

Before production changes, added T-F1a-d, T-R2, T-R3 and T-R5 to the
existing authorization tests. T-F1a contains the review's
`review_racing_legacy_seed_must_not_be_adopted_on_retry` verbatim; its
companion checks preservation, absent intent/authority/authorization, and
loader `MissingAuthorization`. The test-only loader handles missing
authority so the verbatim reproduction can inspect that refusal.

With `CARGO_TARGET_DIR=Q:\copilot-peer\targets\dd009-wpb1-fix`,
`CARGO_PROFILE_TEST_DEBUG=0` and `CARGO_NET_OFFLINE=true`, ran:

```text
cargo test --locked --features server --lib -- server::tenant_provisioning::seed::no_readers_authorization::tests::fix_ server::tenant_provisioning::seed::no_readers_authorization::tests::review_racing_legacy_seed_must_not_be_adopted_on_retry --nocapture
```

Result: **1 passed, 10 assertion failures, 3687 filtered out**, exit 101.
The one pass is R4's parameterized exact-code test, which deliberately
already passes on the base. Failing test suffixes in that same module:

```text
review_racing_legacy_seed_must_not_be_adopted_on_retry
fix_f1a_refused_race_preserves_legacy_bytes_and_no_authorization
fix_f1b_late_legacy_seed_and_authority_are_never_adopted
fix_f1c_private_post_seed_recovery
fix_f1d_private_regular_file_is_preserved
fix_r2_prior_archive_history_refuses_before_request
fix_r3_authority_create_unknown_is_pending_and_retryable
fix_r3_unreadable_authority_and_status_mapping
fix_r5_changed_engine_receipt_refuses_before_publication_receipts
fix_r5_target_bound_and_reconstructed_config_precede_effects
```

Observed F1 output: `first invocation = Err(Refused(LegacyOrigin))`,
`retry succeeded = true`, `genesis verifier accepted = true`, followed by
the expected-`LegacyOrigin` assertion failure. R3 create returned
`Refused(LegacyOrigin)` instead of `Pending(Readback)`; its read returned
`Refused(Store)` instead of `Pending(Unreadable)`. R5 observed the local
publication receipt and/or remote effects when none was allowed.
An earlier broad `fix_` selector incidentally included unrelated suffix/
prefix tests (**66 passed, 10 failed**); its F1b failure was an unwrap on
the missing private receipt. An explicit private-directory assertion was
added and the focused run above confirmed assertion-only red before the
production fix. Red records the first failing case of each parameterized
test, not independent red execution of every parameter.

### Green checks

All Cargo commands below used the external target and offline/debug
environment above. No dependency manifest changed or dependency was
installed. Commands include the quiet test-harness switch actually used.

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Passed |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::seed --quiet` | 164 passed, 0 failed, 3536 filtered out |
| `cargo test --locked --features server --lib --no-fail-fast -- --quiet` | 3690 passed, 0 failed, 10 ignored |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed |
| `python tests\api_reference.py` | Passed: 952 public API items |
| `python tests\release_docs.py` | Passed: 15 pages/READMEs, release 0.7.12 |
| `python tests\agent_docs.py` | Passed |
| `python tests\content_budget.py` | Passed: all 10 budgets |
| `git diff --check` | Passed |

The final tests cover late legacy seeding with/without an authority,
private receipt retention/recovery for Before/After faults, regular-file
ownership refusal before/after request, owner/set/tombstone/pin/attempt/
foreign-origin history, unknown pristine sources in metadata and data
stores, exact per-call comparison codes, pre-effect config/target checks,
changed receipt bytes and oversized local engine receipts. Historical
archive API errors with status 502 now assert `Store`, as required by R3;
explicit historical identity/content predicates still refuse `Publication`.
T-F1b injects at the last post-request pristine listing, after all local
and authority observations and immediately before namespace creation/
seeding; it captures the legacy bytes in the hook and checks them after
the invocation. No production test hook is added. An initial Clippy run
caught an identical-branch test fault selector after the pristine read
order changed; it was simplified, then all-feature Clippy and the final
164-test seed suite passed. The full-library run preceded these test-only
strengthenings; no production code changed after that full pass.

### Deviations and remaining qualification

No commits were made: the peer's explicit no-commit instruction overrides
the brief's tests-only and fix commit steps. Red and green were run in that
order in this checkout.

The peer is restricted to this checkout and the seven allowed repository
paths. Consequently no isolated mutation copies were created outside the
checkout, and no MF1, R2, R3, R4 or R5 mutants were executed. R4 is covered
by the exact-code parameterized test but is **not yet mutant-qualified**.
No new mutation kills or equivalence claims are asserted. The coordinator
must execute MF1-1..4; deletion of each of R4's 15 comparisons, each R2
pristine check, each R3 mapping and each R5 pre-write check in isolated
copies. M01-M23 were deliberately not rerun (assigned to the follow-up).
The older mutation table above is historical, not evidence on this fix.

This Windows worker compiles out `#[cfg(unix)]` cases, including the new
T-F1d private-directory symlink case; the coordinator must run them on
Linux. No live Azure/network qualification or WP-B4 integration was run.

## WP-B1: S2 owner review of the CLI (`072828ee`, `a1670a92`)

S2 reviewed the CLI half on `3387d833`: `seed_publication.rs`, its tests, and
the `server_cli` usage test. The facade and verifier are unchanged.

- Review 28357fb0 F2: an approved publication refuses every target refusal
  that `connect` returns (code `invalid_target`) with exactly Amendment 1's
  `invalid_target: the authority target could not be read consistently`.
  Credential and store refusals keep their own codes, and `connect` and the
  unapproved publication are unchanged. The test uses the real connector.
- Approval refusals name the flag and the form it needs, never the value
  given: `--tenant-id must be 32 lowercase hexadecimal characters`,
  `--approve-no-readers must be absent-v1`, and `--tenant-id and
  --approve-no-readers are required together`. All are `invalid_arguments`,
  with the usage.
- Command-level tests of the binding and the approved path:
  - the exact target-file bytes are what the request's
    `archive_target_sha256` hashes;
  - the receipt is `/2` with the pair and `/1` without, and no
    seed-origins object is written without the pair;
  - a target rewritten, removed, or swapped and restored around the
    connection refuses, and nothing is written.

  The seed-only, missing-value and repeated-flag cases now assert their exact
  refusals.
- `a1670a92`: S2's binary test
  `authority_usage_lists_exactly_the_flags_each_verb_accepts` now lists the
  approval pair. It failed on `61eb9eee` and `3387d833`: pool lanes run
  library tests only.
- N4 needs no CLI change. A refusal leaves the staging directory empty, with
  no `<seed-id>.seed-absent-v1/`.

Evidence:
- Mutants W1-W11 (Windows, single edits in isolated copies, each rebuilt):
  all killed.
- Linux lane on `072828ee`:
  - fmt and clippy (all features): 0;
  - library: 3777/0/10;
  - writer authority and tenant provisioning with barriers: 1079/0;
  - authority CLI: 7;
  - `writer_authority_azurite` seed publication: 1/0;
  - api_reference: 952.
- `a1670a92`: `server_cli` 36/0, and 38/0 with barriers; clippy (all features) 0.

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

## R3T: per-site local-I/O mapping coverage

Added eleven site-keyed, one-shot local-I/O fault points in
`seed/no_readers_authorization.rs`. The thread-local state, arming guard and
race preparation callback are all `#[cfg(test)]`. The `local_io!` macro expands
to the original call alone in non-test builds; the existing call-site error
mappings remain unchanged. An armed filesystem boundary produces an actual
`std::io::ErrorKind::PermissionDenied` result and converts it with the same
`staging_unavailable()` or `failed()` constructor as the real helper. The
engine boundary returns the engine's own `failed()` 503. These are deterministic
mapping tests, not evidence that a particular operating-system syscall failed.

Only one site can be armed on a test thread. Matching consumes the fault once;
the guard clears state during unwinding and otherwise asserts consumption.
The raced-receipt test creates a competitor after the absence check so the
real `create_new` reaches its `AlreadyExists` branch before the read fault.
No sleeps, process-wide environment switches or dependencies were added.

Eleven new entry-point tests assert the exact `Pending(Unreadable)` result,
no downstream remote writes, successful retry after consumption, and byte
preservation where artifacts already exist. Remote snapshots include bytes
and etags from both stores. For the fresh directory-sync and post-engine-read
failures, only the required approval request may exist: neither authority nor
intent/publication/authorization is created. The twelfth test directly pins
`authority_read_error(AuthorityError::Unresolved)`.

### Mutant qualification: NOT RUN

The peer's controlling instruction restricts work to this checkout and forbids
commits. The brief instead requires each mutant in its own copy **outside**
the checkout, with a private target directory. No external copy was created,
no in-place substitute was represented as equivalent isolation, and no commit
was made. Therefore **0 mutants executed, 0 confirmed kills, 12 unverified**.
The following are named candidate killers, not observed mutant results.
The earlier campaign's survivors are not relabeled killed based on inspection.

| Exact prior survivor | New candidate killer | Result |
|---|---|---|
| R3-read-Unresolved | `authority_read_error_unresolved_is_pending` | NOT RUN |
| R3-seed | `approved_seed_database_io_503_remains_pending` | NOT RUN |
| R3-pristine-local-status | `pristine_unsearchable_staging_is_pending` | NOT RUN |
| R3-own-staging-sync-status | `private_directory_sync_503_is_pending` | NOT RUN |
| R3-write-local-present-status | `local_receipt_metadata_503_is_pending` | NOT RUN |
| R3-write-local-sync-status | `local_publication_directory_sync_503_is_pending` | NOT RUN |
| R3-write-local-existing-read-status | `existing_local_receipt_open_503_is_pending` | NOT RUN |
| R3-write-local-race-read-status | `raced_local_receipt_open_503_is_pending` | NOT RUN |
| R3-write-local-readback-status | `new_local_receipt_readback_503_is_pending` | NOT RUN |
| R3-seed-path-present-status | `private_seed_receipt_metadata_503_is_pending` | NOT RUN |
| R3-seed-preflight-read-status | `private_seed_receipt_precheck_open_503_is_pending` | NOT RUN |
| R3-seed-read-status | `retained_engine_receipt_open_503_is_pending` | NOT RUN |

For a permitted future isolated campaign, use the report's exact single-site
edits, restoring original bytes between runs, and require `Compiling vlite`
before accepting each result. The command per table row is
`cargo test --locked --features server --lib -- server::tenant_provisioning::seed::no_readers_authorization::tests::<candidate-killer>`.
The eleven entry-point tests assert with the message
`local-I/O 503 must remain Pending(Unreadable)`; the helper test uses
`Unresolved authority read must remain Pending(Unreadable)`.
The mutations should instead produce their former `Refused(Store)` or
`Refused(ReceiptBinding)` classifications; the helper mutation should produce
`Refused(Store)`. Those are static expectations, not captured failures.

### Executed Windows validation

The initial default-profile seed build failed with
`rustc-LLVM ERROR: IO failure on output stream: no space on device`;
**0 tests executed** in that attempt. After cleaning this checkout's generated
target artifacts, the commands succeeded with
`CARGO_PROFILE_TEST_DEBUG=0`, `CARGO_PROFILE_TEST_INCREMENTAL=false`,
`CARGO_PROFILE_DEV_DEBUG=0`, `CARGO_PROFILE_DEV_INCREMENTAL=false`, and
`CARGO_BUILD_JOBS=2`. These affect build footprint, not test selection.

| Command | Observed result |
|---|---|
| `cargo fmt --all -- --check` | Passed, exit 0 |
| `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed, exit 0; no warnings |
| `cargo test --locked --features server --lib -- tenant_provisioning::seed` | 176 passed, 0 failed, 0 ignored, 0 measured, 3539 filtered |
| `cargo test --locked --features server --lib --no-fail-fast` | 3705 passed, 0 failed, 10 ignored, 0 measured, 0 filtered |
| `python tests/api_reference.py` | Passed; all 952 public API items documented |
| `git diff --check` | Passed, exit 0 |

The seed selector includes all twelve new tests. **NOT RUN:** Linux
real-permission fixtures (optional fixtures were not added), the Unix
directory-sync syscall failure path, the existing Unix-only symlink fixtures,
and M13-M23. Synthetic directory-sync faults passing on Windows do not qualify
the Unix syscall path. The full library's ten ignored tests remain ignored.
The required twelve-mutant rerun remains incomplete for the isolation reason
above. **Gates stay NOT PASSED.**

### R3T mutant campaign (coordinator record)

Pool campaign 87f96e52 (report `reports/87f96e52ccf94016a2bea72ca2749000/b47683d1ff0d47878222163f597a8a3c.md` at 74333693) ran on this code, in one external copy, restoring and hash-checking A between mutants. Selector: `cargo test --locked --features server --lib -- server::tenant_provisioning::seed`. The pristine baseline was 176 passed.

| Mutants | Outcome |
|---|---|
| The 11 R3 call-site reversions (S at `PristinePresent`, `OwnStagingSync`, `LocalPresent`, `LocalSync`; R at `LocalExistingRead`, `LocalRaceRead`, `LocalReadback`, `SeedPresent`, `SeedPreflightRead`, `Seed`, `SeedRead`) | **11/11 killed.** Each failed 1 test with an assertion failure, Cargo exit 101 after `Compiling vlite`. |
| R3-read-Unresolved (`Unavailable \| Unresolved` → `Unavailable`) | **Killed** by the direct helper test. Production `AuthorityStore::read()` still cannot return `Unresolved`, so this is pinned at the helper. |
| H1 hook control (`local_fault::check` never fires) | **Killed.** |

Coordinator verification of this code:
- `cargo fmt --check` and clippy 1.100.0 (`--workspace --all-targets --all-features -D warnings`) are clean.
- `server::tenant_provisioning::seed server::writer_authority::seed_publication`: 182 passed on `server` and 182 passed on `server ha-fault-barriers`.

**Residual WPB1-R3 is closed on Windows.** The Unix directory-sync sites are pinned by the same hooks; real `cfg(unix)` failures still run only in CI's Linux jobs. M13-M23 remain NOT RUN (decision 37). Gates stay NOT PASSED.

## N5: authority recreation and request-keyed staging

The S' layout above supersedes the older unkeyed path references in this
document's historical evidence. Derive `d` once from SHA-256 of the exact
canonical `request_bytes` passed to `retain`, taking its first 32 lowercase
hex characters. Pass it through fresh admission and directory ownership.
Different requests, including the same tenant/seed/staging with a different
archive target, cannot resume each other's S'. Pristine local admission
also rejects and preserves the old `{staging}/{seed_id}.seed-absent-v1`
path. Existing real-directory ownership, symlink refusal, parent sync and
staging rebinding are unchanged.

Pristine admission is split into local paths, the R2 history predicate and
the seed-origins "only this request" predicate, retaining the original
local/authority/history/origins read order. The history predicate requires
no owner, sets or tombstones and empty bounded one-entry listings of both
`reader-pins/` and `writer-attempts/`, with no continuation marker.
Immediately before a new intent's `create_profiled`, require that predicate
again. On an existing-intent resume, read the authority before `publish_seed`;
if Missing, require the same predicate before permitting recreation.
Present authority admission/recovery is unchanged; read errors still use
`authority_read_error`. History observations preserve their R3/R3T mappings.

This tightens the crash table's `S', before/during seed` and `Intent, before
authority/claim` rows: an owned directory or finalized intent does not make
lost-authority history pristine. Observed history refuses
`Refused(LegacyOrigin)` before any authority creation, genesis upload or
local/remote `/2` receipt write. Retaining the intent itself can precede
this refusal. Empty-history crashes in either window still resume.
No wire struct, canonical receipt bytes, stdout schema, dependency or
`local_fault` hook changed.

### Red, coverage and checks

Six initial `n5_` tests were added before production edits. With
`CARGO_PROFILE_TEST_DEBUG=0`, `CARGO_PROFILE_TEST_INCREMENTAL=false` and
`CARGO_BUILD_JOBS=2`, ran:

```text
cargo test --locked --features server --lib -- server::tenant_provisioning::seed::no_readers_authorization::tests::n5_ --nocapture
```

Result: **1 passed, 5 assertion failures**, 3768 filtered, exit 101.
Both authority-create windows incorrectly admitted owner history; lost
authority after publication reached `Conflict` instead of `LegacyOrigin`;
the digest-path assertion failed; an existing unkeyed directory was adopted
on the request-present retry. The empty-history recovery test already passed.
After implementation, strengthened the cross-request test with successful
independent-directory creation after history removal, an actually different
archive account, and added the seventh test for retryable authority/history
read failures. These strengthenings are green coverage, not red-first claims.

The final seven tests cover all five history sources in both create windows,
both empty-history recoveries, lost authority after a completed genesis,
unchanged remote bytes/ETags and local receipt on refusal, exact request-hash
path derivation, a second request's post-request pristine check, preservation
of unkeyed directory contents before/after request, and unchanged unknown-read
mapping/retry for authority, owner, both set stores, pins and attempts.

Commands below ran in this checkout on Windows. Cargo used the test settings
above; Clippy additionally used `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_PROFILE_DEV_INCREMENTAL=false`. Build artifacts stayed in the checkout's
ignored `target` directory. No dependency installation was needed.

| Command | Observed result |
|---|---|
| `rustfmt --edition 2024 src\server\tenant_provisioning\seed\no_readers_authorization.rs` | Passed; formatted only the allowed module and its tests |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets --all-features -- -D warnings` | Passed, exit 0 |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority::seed_publication` | Initial green: 188 passed, 0 failed |
| `cargo test --locked --features server --lib -- server::tenant_provisioning::seed server::writer_authority::seed_publication --quiet` | 189 passed, 0 failed, 3586 filtered; repeated after restoring all mutants |
| `cargo test --locked --features "server ha-fault-barriers" --lib -- server::tenant_provisioning::seed server::writer_authority::seed_publication --quiet` | 189 passed, 0 failed, 3643 filtered; repeated after restoring all mutants |
| `cargo test --locked --features server --test server_cli -- --quiet` | 35 passed, 0 failed |
| `python tests\api_reference.py` | Passed: all 952 public API items documented |
| `git diff --check` | Passed |

### Seven behavioral mutant kills

The controlling peer instruction permits work only inside this checkout.
Instead of external scratch copies, each mutant was applied sequentially
only to the allowed production file, compiled and tested, then restored
before the next mutation. No concurrent build ran during a mutation.
After each restoration, `Get-FileHash
src\server\tenant_provisioning\seed\no_readers_authorization.rs -Algorithm SHA256`
matched the pre-campaign production SHA-256:
`d0bfca0b38a06ff21a9904f268e8ecd8f2e3fca5176c89df0fd365e2bfcb475d`.
All seven restores were verified; no mutation instrumentation remains.

Each row ran this command with the table's full test-name suffix:

```text
cargo test --locked --features server --lib -- server::tenant_provisioning::seed::no_readers_authorization::tests::<test-name> --quiet
```

Every run printed `Compiling vlite`, executed one test, failed an assertion
and exited 101: **7 compiled behavioral kills, 0 survivors, 0 invalid runs**.
N5a-3 reached the sets fixture after correctly refusing the owner; N5a-4
reached the writer-attempt fixture after refusing the other four histories.
The N5b-1/2 killing assertion precedes the later archive-account fixture
strengthening and was not changed by it.

| Mutant | Applied change | Test-name | Observed assertion |
|---|---|---|---|
| N5a-1 | Drop history predicate on missing-authority resume | `n5_resume_rechecks_all_history_before_authority` | Success instead of `LegacyOrigin` |
| N5a-2 | Drop history predicate before new-intent create | `n5_new_intent_rechecks_all_history_before_authority` | Success instead of `LegacyOrigin` |
| N5a-3 | History predicate checks owner only | `n5_resume_rechecks_all_history_before_authority` | Success instead of `LegacyOrigin` |
| N5a-4 | Skip `writer-attempts/` | `n5_resume_rechecks_all_history_before_authority` | Success instead of `LegacyOrigin` |
| N5b-1 | Restore unkeyed S' | `n5_request_digest_keys_staging_and_other_target_rechecks_pristine` | Canonical-request-keyed directory missing |
| N5b-2 | Use tenant instead of request digest | `n5_request_digest_keys_staging_and_other_target_rechecks_pristine` | Canonical-request-keyed directory missing |
| N5b-3 | Drop old unkeyed path from pristine | `n5_legacy_unkeyed_directory_is_preserved_and_refused` | Success instead of `LegacyOrigin` |

**NOT RUN:** Unix-only symlink fixtures/real directory-sync syscall failures
(this worker is Windows), live Azure qualification, the full library suite,
and older non-N5 mutation campaigns. No commit, push or branch switch was
performed. **Gates stay NOT PASSED.**

### Reviews and residuals

S3's first-pass owner review accepted N5 with no High, Medium or Low finding,
re-running the seed and seed_publication selector (189 passed, with and
without `ha-fault-barriers`), `server_cli` (35) and its own mutants N5a-1 and
N5b-2 (both killed). S5's final check approved it for landing.

- **RN5-1 (accepted, no code change).** `publish_seed`'s own authority create
  has no history predicate. It is reached only after the guarded resume read,
  or if the authority is deleted externally *and* new history appears inside
  the window between a passing predicate and `publish_seed`'s read.
- **RN5-2 (outside N5; PRD owner's backlog).** The legacy unapproved flow still
  creates a missing authority without R2, by its contract (Legacy step 2).
  `legacy_preflight` refuses any prefix that holds a seed-origin object, so no
  managed DD-009 target reaches it. Changing it would change the legacy
  contract.
- **Upgrade note.** An approved publication started before N5 cannot resume
  after it: its unkeyed `S'` refuses with `LegacyOrigin` and is preserved
  (`n5_legacy_unkeyed_directory_is_preserved_and_refused`). This fails closed,
  and is acceptable because no production installation exists. An S8
  environment holding such a run must use a fresh prefix.