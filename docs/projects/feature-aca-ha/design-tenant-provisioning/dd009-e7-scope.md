# DD-009 E7: lane scope and frozen interfaces (item 0)

Decision 34 adopts the E7 design (pool `d63743b7`, report `81399d40:reports/d63743b70af54e6fb28b90532fc22137/ed5b4164893249a5ac585eac5cddc88c.md`, "the design" below):
- packets R, S, A, B, K, V, G and I;
- the exclusive ownership of its section 4.1;
- the sequence of its section 7;
- the ACA-first minimum (6.1) and its non-results (6.2);
- D9 as a typed qualification (section 5), with the coordinator's rulings 5 and 6 below.

Decision 35 (the C4 predicate and evidence contract) amends 34(d) and finalizes the D9 wire. Its source is pool `879c99a7`'s merged report, `0194c335:reports/879c99a72a8344ca92d0c1997174c889/915b18e2a2624108a82b6514ef7fabf2.md` ("report 879c99a7" below). Section 4 gives what it changes here.

Item 0 is lane I's preceding registration patch: the commit that adds this file on `mahpate-ha-s5-prefix`. Every lane starts from it.

**What item 0 changes.** It declares every new module of section 4.1 with narrow visibility. Each declared module is a compiling scaffold:
- every port method returns `Refused`, `Pending`, `Unavailable`, `Unknown` or `Unsupported`, never success;
- every frozen cross-lane signature exists as a refusing stub in its owner's file.

**What item 0 does not change.** There is no behavior change.
- Production still injects `transfer::Unqualified`: `transfer.rs`, `admin.rs`, `worker.rs` and `suffix_seal.rs` are untouched.
- Nothing outside tests constructs an adapter.
- No S2, S3 or WP-B1 file is edited.

**Base.** The S5 prefix at `07a6e04e` (E5 F1, the composition test and the epoch check), merged with landed HA `58f63004` (batch 34). Batch 34 carries:
- batch 33;
- S3's `6c8d898b`, whose `writer_fence::admission_record::Adapter` is packet A's port;
- the S8 guard's re-derivation for `work`'s suffix-runner argument.

## 1. Rules for every lane

1. **Exclusive scope.** A lane edits only its files and hunks in section 2.
   - Any other change is a change request to the file's owner. For the facade, provisioning, transfer, admin and seal files, that owner is I.
   - A lane's test children are declared from its own file; item 0 already declares each one.
2. **Frozen signatures** (section 3) are the cross-lane contract.
   - The owning lane implements the body.
   - Changing a signature needs a change request to I. I updates the call sites and this file; no lane changes one unilaterally.
   - A scaffold's `unwired()` constructor is the owning lane's to replace with the constructor its tests need.
3. **No production construction before G qualifies (D9).**
   - Only lane I's `production.rs` and `suffix_context.rs` build production adapters, and only from a `VerifiedSuffixQualification`.
   - No flag, environment variable, configuration, default or fixture constructor creates or waives qualification.
4. **Red-first.**
   - Write a compiling test of the unsafe behavior, and record its behavioral red. A compile error is not red.
   - Implement, then run the targeted green.
   - Run each mutant the design names for the packet, each killed by a behavioral assertion: R1-R8, S1-S5, A1-A4, B1-B10, K1-K10, V1-V12, G1-G4, I1-I7.
   - Record the exact patch text, the failing-test lists and the selectors.
5. **Resource fencing (D2).** Each acting effect is fenced at its own resource's compare-and-swap. A journal ownership read alone fences nothing.
   - The interleaving tests hook a real backend after the final owner check and before the store commit (design section 7, step 2).
   - A fake that reruns a memory owner check is not D2 evidence.
6. **The E7 entry requirements bind every adapter** (`dd009-s5-prefix.md`, "Slice E0"):
   - per-grant single-flight, enforced;
   - the E5 driver review's obligations 1-5;
   - a resumer journals T read-first.
7. **Gates before a lane's result is reviewed:**
   - `cargo fmt --check`;
   - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`;
   - `cargo test --locked --features server --lib --no-fail-fast`;
   - `--test server_guard_differential`, if guard behavior changes;
   - before any change to `tenant_provisioning/{admin,worker,archive_target,transfer}.rs` or `worker/readers.rs`, `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`. If it fails, tell the CI child (the S8 owner) which premise moved; never edit the guard.
8. **Selectors.** The facade's children run under `server::failover::operations::phase_two::lifecycle::suffix`, not `server::failover_suffix` (which matches nothing). The other roots are:
   - `server::control_state::suffix`;
   - `server::reader_apply::closure::production`;
   - `server::image_quarantine::production`;
   - `server::tenant_provisioning::no_reader_sources`.
9. **Never:** a new dependency, an Azure call, a release, tag or production action, a positive old-volume closure, or a fabricated acceptance to finish a test.

## 2. Lanes: exclusive files and hunks

The pool implements R, S, K, B, V and G on item 0. I reviews each lane as owner before it lands. S2 also reviews S and V. S3 does A after its mandatory-port flip.

| Lane (accountable) | Exclusive new files | Exclusive hunks in existing files |
|---|---|---|
| **I** (S5, final integrator) | `failover_suffix/production.rs`, `failover_suffix/production_tests.rs`, `failover_suffix/reservation_context.rs`, `tenant_provisioning/suffix_context.rs`, `tenant_provisioning/no_readers_seam.rs` (the B→K seam), `tenant_provisioning/campaign_binding.rs` (amendment 2's verb), `tenant_provisioning/trusted_invocation.rs` and `trusted_invocation_tests.rs` (amendment 3) | Item 0's declarations in `failover_suffix.rs`, `failover_phase_two.rs` and `tenant_provisioning.rs`. In `failover_phase_two.rs` (S5's own file): the journal-only claim check the resolver shares with the driver (section 7). In `failover_lifecycle.rs` (S5's own file): `canonical_store`, which `store_id` and the store scopes share (amendment 2). In `tenant_provisioning/transfer.rs`: the invocation context, the resource takeover barrier, requalification and resume. In `admin.rs`: the D9 acceptance CLI verb (decision 35(f)), the `campaign-binding` verb (amendment 2), the `transfer-stage` verb and `work`'s suffix flags (amendment 3), and replacing the CLI's `Unqualified` only after verified construction, keeping every other refusal. `suffix_seal.rs` and `suffix_seal_tests.rs`: only a demonstrated D2 gap. `admin/tests/transfer_verbs.rs` (and its `transfer_composition.rs` child): the E7 end-to-end tests. |
| **R** (S5) | `control_state_suffix.rs`, `tenant_provisioning/guard_suffix.rs`, `failover_suffix/route_adapter.rs`, `failover_suffix/route_adapter_tests.rs` | In `control_state.rs`, beyond item 0's declaration: the optional transfer provenance and resource-fence state, the E4 and reservation atomic linkage, the takeover and history accessor, the conditional-write integration, and focused inline tests. In `tenant_provisioning/guard.rs`, beyond the declaration: the fence-aware handoff helper and version envelope, with no change to the generic guard's semantics. |
| **S** (S2 C) | `failover_suffix/startup_adapter.rs`, `failover_suffix/startup_adapter_tests.rs` | None. No edit to S2's in-flight C2c, C2d or startup files; a missing producer accessor is S2's serialized follow-up. |
| **A** (S3 B2) | `failover_suffix/admission_adapter_tests.rs` | None. S3's `Adapter` is the port, with no duplicate and no `writer_admission.rs` change. Its route binding generation comes from the trusted plan and profile, never L or A. |
| **K** (CR-S4-1) | `reader_apply/closure/production.rs`, `reader_apply/closure/production_tests.rs`, `failover_suffix/closure_adapter.rs` | In `reader_apply/closure.rs`, beyond item 0's declaration: only narrow exports for verified construction and takeover. The K3 algorithms and the v1 and v2 encodings stay intact. |
| **B** (S5, WP-B4) | `tenant_provisioning/no_reader_sources.rs`, `tenant_provisioning/no_reader_sources_tests.rs` | One hunk in I's `no_readers_seam.rs`: `VerifiedNoReaders::new`, once WP-B1 is in its base (section 3). Otherwise none: its child `impl Operations` reaches provisioning's private helpers. It verifies decision 35's C4 packets on every producer call. It consumes WP-B1 and never edits `seed/bootstrap.rs`, `seed/bootstrap_tests.rs`, `seed.rs` or `SeedPublication`, which are WP-B1's until it lands. R owns the route provenance. |
| **V** (S2/S6) | `image_quarantine/production.rs`, `image_quarantine/production_tests.rs` | In `image_quarantine/records.rs`: resource-head owner and fence retirement, and the exact readback API. No inventory schema change concurrent with S2's D7. |
| **G** (S5) | `failover_suffix/qualification.rs`, `failover_suffix/qualification_tests.rs` | None. G's record API (the key, the create-only publication and the exact read-back) lives in its own file; I's CLI verb calls it. |

Outside the Rust lanes:
- The CI child (S8) owns the plan change (decision 35(h)): it drops w1, adds the evidence container and the drv-step job set, sets the storage-account properties, and threads `-AttestExclusiveResourceGroup` through.
- The CI child also produces the C4 foundation and live packets (GET-only ARM collection) and the D9 candidate, and runs I's CLI verb in the D9-produce drv step.
- E8/S7 own the evidence inventories after the adapter contracts.

## 3. Frozen signatures

All items are `pub(in crate::server)` unless noted. Every stub below refuses until its lane implements it.

**R** (`control_state_suffix.rs`; `route_adapter.rs`):

```rust
impl Objects {
    fn no_reader_route_history(&self, tenant: &str, operation_id: &str, lifecycle_generation: u64)
        -> no_readers::Result<no_readers::RouteHistory>;          // Unsupported
}
pub(super) struct RouteAdapter;   impl RoutePort for RouteAdapter     // Refused(qualification_missing)
pub(super) struct HandoffAdapter; impl HandoffPort for HandoffAdapter // Refused(qualification_missing)
```

- **Amended (item 8 D3, section 16; S3's review L4):** R's `PlanDigest` is `Arc<dyn Fn(&RoutePlan) -> Result<String, PortError> + Send + Sync>`. Its error is E5's: evidence that is pending or changed keeps the suffix Pending, and only `Refused` refuses. D2's `ApiError` made such a read a 503 refusal.

**S** (`startup_adapter.rs`): `pub(super) struct StartupAdapter; impl StartupPort for StartupAdapter`, which returns `Refused(qualification_missing)`.

**A** (S3's, unchanged): `writer_fence::admission_record::Adapter: AdmissionPort`, built by `Adapter::new(sets: cloud::Sets, archive_target_bytes: Vec<u8>, lifecycle: authority::Record, route_binding_generation: u64)`.

**K** (`reader_apply/closure/production.rs`; `closure_adapter.rs`):

```rust
struct Backend;                                   // impl ClosurePort, ClosureIndex: Unavailable
impl Backend {
    fn verified(sets: &cloud::Sets, verified: &VerifiedEnrollment, binding: &Binding) -> Result<Backend>;
    fn take_over(&self, owner: &Owner) -> Result<()>;
}
pub(super) struct ClosureAdapter; impl ClosureReplayPort for ClosureAdapter // Refused
```

Amendment 3 ratifies round 1's shapes, `Backend<'a>` (it borrows K1's proof) and `ClosureAdapter::verified(sets, VerifiedEnrollment, &Binding)`, and adds `Backend::with_absent` for the ABSENT plan (section 4).

**B** (`no_reader_sources.rs`):

```rust
struct NoReaderSources<'a>;                       // impl no_readers::Sources: the trait's refusals
const C4_FOUNDATION_SCHEMA: &str = "vlite.s8-c4-foundation/1";
const C4_LIVE_SCHEMA: &str = "vlite.s8-c4-live/1";
const C4_PREDICATE: &str = "no-legitimate-unretained-reader/1";
enum C4Stage { SeedPreflight { seed_intent, seed_receipt }, SuffixLive(Box<SuffixLiveStage>) } // decision 36(e) Stage
struct SuffixLiveStage { operation_id, attempt_id, fence, reservation }  // decision 36(e); B re-checks custody and reads R's history itself
enum C4Expected<'a> { SeedPreflight { coordination: &'a dyn ObjectStore }, SuffixLive { sources: &'a NoReaderSources<'a> } }
struct VerifiedCampaignC4;                        // opaque, per call: foundation_digest(), binding_digest(),
                                                  // live_digest(), seed_authorization(), stage()
impl Operations {
    fn no_reader_sources<'a>(&'a self, objects: &'a Objects, intent: &'a Intent, owned: &'a SuffixOwned)
        -> no_readers::Result<NoReaderSources<'a>>;                // Unsupported
    fn no_reader_domain<'a>(&'a self, coordination: &'a dyn ObjectStore, intent: &Intent)
        -> no_readers::Result<no_readers::Domain<'a>>;             // Unsupported
    fn verify_campaign_c4(&self, evidence: &dyn ObjectStore, binding: &CampaignBinding,
        foundation: &ArtifactRef, live: &ArtifactRef, expected: C4Expected<'_>)
        -> no_readers::Result<VerifiedCampaignC4>;                 // Unsupported
}
```

- B derives the expected stage itself, never from a packet:
  - from WP-B1's seed-origin chain in the coordination store, for the seed preflight;
  - from its own live sources for the suffix-owned transfer, for a suffix call.
- `VerifiedCampaignC4::for_test` exists only under `cfg(test)`.
- **The B→K seam** is frozen (an item-0 amendment). The new file `tenant_provisioning/no_readers_seam.rs` is I's.

```rust
struct VerifiedNoReaders;          // opaque, per call: no serde, Clone or Default
impl VerifiedNoReaders {
    fn authorization(&self) -> &closure::ObjectRef;  // WP-B1's final authorization, as observed
    fn configuration_sha256(&self) -> &str;          // SHA-256 of WP-B1's canonical Approval
    fn c4(&self) -> &VerifiedCampaignC4;             // this call's suffix-live C4
}
trait NoReadersAuthorizer: Send + Sync {
    fn authorize(&self, bytes: &[u8], verified: &VerifiedEnrollment, plan: &closure::Plan)
        -> Result<VerifiedNoReaders, ClosureError>;
}
```

  - **K** adds `Backend::with_no_readers(self, authorizer: Arc<dyn NoReadersAuthorizer>) -> Backend` in its own file. Its `ClosurePort::verify_no_readers_authorization(bytes, verified, plan)`:
    1. Without an authorizer, it stays `Unavailable`.
    2. It requires the plan's authority to be `NoReadersAuthorization(expected)`; anything else is `Invalid`.
    3. It calls `authorize` on every call and never caches.
    4. It requires `proof.authorization() == expected`: name, SHA-256 and ETag. Otherwise `Changed`.
    5. It returns `AuthorizedAbsent { target_sha256: verified.binding().target_sha256, configuration_sha256: proof.configuration_sha256() }`. The target hash always comes from K1, never from the seed archive (WP-B1's two hash domains). Nothing is derived from `desired == 0`.
  - **B**, once WP-B1 is in its base, adds exactly one hunk to I's file: `pub(in crate::server::tenant_provisioning) fn VerifiedNoReaders::new(seed: VerifiedSeedAbsent, c4: VerifiedCampaignC4) -> Self`. It takes `seed.reference()` and `seed.configuration_sha256()`, and consumes both proofs. Its only caller is B's authorizer, which on every call:
    - runs WP-B1's `verify_no_readers_authorization(origin, RetainedAuthorization { name, bytes, etag, expected }, verified, plan)`. Here `expected` is the plan's authority object, and `origin` is a `ResolvedSeedOrigin` built from the held Transfer's trusted context, never from wire fields;
    - runs `Operations::verify_campaign_c4(.., C4Expected::SuffixLive { sources })`, and requires the C4 proof's `seed_authorization().raw_sha256` to equal the authorization's SHA-256;
    - maps WP-B1's and C4's errors: `Pending(Changed)` → `Changed`; other `Pending` and `Unsupported` → `Unavailable`; `Refused` → `Invalid`.
  - B owns its authorizer and its factory. Amendment 3 freezes the factory as `Operations::no_readers_authorizer(&self, campaign: NoReadersCampaign) -> Arc<dyn NoReadersAuthorizer>`, with `no_reader_roster`, and changes `C4Expected::SeedPreflight` to `{ invocation: &TrustedInvocation }` (section 4).
  - `VerifiedNoReaders::for_test` and `VerifiedCampaignC4::for_test` exist only under `cfg(test)`, so K can test its projection with a fake authorizer before WP-B1 is in its base.

**V** (`image_quarantine/production.rs`):
- `ClassificationAdapter: ClassificationPort` (`Refused`);
- `pub(super) RoundSources: AttemptInventory + AuthorityView + ProtectionView + ProcessWitness` (`Unknown::Missing`).

**G** (`qualification.rs`): the D9 wire is frozen (decision 35(f)); section 4 lists its types.

```rust
struct D9Candidate { schema, binding, writer_profile, authority_branch, archive_target, archive_target_digest,
    capacity, s7, prerequisites: [Prerequisite; 3], wp_b1, c4, acceptor_policy, valid_from_unix_ms, expires_unix_ms }
struct D9Acceptance { schema, candidate, candidate_digest, acceptor, accepted_at_unix_ms, verifier_protocol,
    publication_verification }
struct AuthenticatedAcceptor { principal: Principal, authentication_kind: String } // not deserializable
struct Invocation<'a> { binding: &'a CampaignBinding }  // from trusted context, never the request or record
trait LiveBindings {                                     // provisional
    fn runtime(&self) -> Result<Runtime, ApiError>;
    fn capacity_file(&self) -> Result<Vec<u8>, ApiError>;
    fn artifact(&self, artifact: &ArtifactRef) -> Result<Vec<u8>, ApiError>;
    fn now_unix_ms(&self) -> Result<u64, ApiError>;
}
struct VerifiedSuffixQualification;               // opaque: no serde, Clone or Default
impl VerifiedSuffixQualification { fn measurement_profile(&self) -> &str; }
fn acceptance_key(binding: &CampaignBinding) -> Result<String, ApiError>;
fn publish_acceptance(store: &dyn ObjectStore, operation_root: &str, candidate: &D9Candidate,
    acceptor: &AuthenticatedAcceptor, c4: &VerifiedCampaignC4, live: &dyn LiveBindings)
    -> Result<D9Acceptance, ApiError>;
fn read_acceptance(store: &dyn ObjectStore, operation_root: &str, binding: &CampaignBinding)
    -> Result<D9Acceptance, ApiError>;
fn verify(acceptance: &D9Acceptance, invocation: &Invocation<'_>, c4: &VerifiedCampaignC4,
    live: &dyn LiveBindings) -> Result<VerifiedSuffixQualification, ApiError>;
```

- Every function refuses `qualification_missing`.
- Frozen: the wire, the opaque `VerifiedSuffixQualification` and its `measurement_profile()` (the verified capacity file's `measurement_profile_id`, which lane I binds into E5's `IdentityContext`), and the four functions' names, inputs and results.
- Provisional: `LiveBindings`, which G finalizes and lane I implements.
- **Amended 2026-12-04 (CR-I8-3, coordinator ruling):** `VerifiedSuffixQualification::for_test(measurement_profile)` exists only under `#[cfg(test)]`, never behind a feature, with `pub(in crate::server)` visibility, for lane I's composition tests. It mirrors `VerifiedCampaignC4::for_test` (`dd009-e7-g.md`). Production constructs one only through `verify`, and at least one composition test still goes through G's real `verify` and refuses (section 13).
- **Amended (item 8, section 16):** `VerifiedSuffixQualification` keeps the verified capacity file's measurement (`CapacityFile::measurement`: its `measurement_profile_id`, and its raw SHA-256 as `capacity_profile_digest`). `measurement() -> &MeasurementProfile` returns it, `measurement_profile()` reads its ID, and `for_test(measurement: MeasurementProfile)` replaces `for_test(measurement_profile)`.

**I** (`reservation_context.rs`, a phase-two child; `suffix_context.rs`; `production.rs`):

```rust
struct SuffixReservation;                         // reservation_id(), generation(): history, never a grant
fn resolve_suffix_reservation(journal: (Arc<dyn ObjectStore>, String), phase_two_id: &str,
    expected_target: &TargetBinding, exact_landed_digest: &str) -> Result<SuffixReservation, ApiError>;
impl Operations {
    fn suffix_context(&self, intent: &Intent, landed: &TransferLanded, reservation: &SuffixReservation,
        qualification: &VerifiedSuffixQualification) -> Result<IdentityContext, ApiError>;
}
pub(super) struct QualifiedSuffixRunner;          // new(qualification, claim, invocation, intent, control); impl transfer::SuffixRunner
pub(super) struct ProductionPorts;                // impl SuffixPorts, one adapter per port above
fn run(ops: &Operations, owned: &SuffixOwned, landed: &TransferLanded, context: &IdentityContext,
    qualification: &VerifiedSuffixQualification) -> Result<SuffixResult, ApiError>;
```

Each of I's stubs refuses `qualification_missing`. `QualifiedSuffixRunner` lives in `suffix_context.rs`, so `transfer::SuffixRunner` stays `pub(super)`.
- **Amended (item 8: amendment 3 note 4, section 11; the composition slice, section 13):** `QualifiedSuffixRunner::new(qualification, claim, invocation, intent, control)` replaces `new(VerifiedSuffixQualification)`. The runner keeps the invocation G verified, claims the stage B's C4 verified, and works on the control target that invocation was connected with.
- **Amended (CR-I8-2, section 14):** `QualifiedSuffixRunner::new(qualification, claim, invocation, route, intent, control)` and `StagedSuffix::qualify(ops, objects, operation, invocation, route, control, c4)`. The run's successor route is read and decoded once (`--successor-route-file`), checked before the staged claim and again once claimed, and kept by the runner.
- **Amended (item 8, section 16):** the run is `fn run(ops: &Operations, claimed: &ClaimedInvocation, context: &IdentityContext, startup: &image_quarantine::Context, qualification: &VerifiedSuffixQualification, route: &control_state::Route) -> Result<SuffixResult, ApiError>`. It takes the held transfer, T and the grant from `claimed`, and the frozen successor route from the runner. `startup` is `suffix_context::startup_context(intent, landed, qualification) -> Result<image_quarantine::Context, ApiError>`, the context `context` binds by digest. `ProductionPorts<'a>` borrows the claimed invocation. Lane I's views gain `Held::shared_objects() -> Arc<Objects>` and `NoReadersCampaign::no_readers_authorization() -> Result<closure::ObjectRef, ClosureError>`, whose error D3 makes E5's `PortError` (next bullet).
- **Amended (item 8 D3, section 16; S3's review L5):** `NoReadersCampaign::no_readers_authorization() -> Result<closure::ObjectRef, PortError>`. B's refusals become K's Pending: `Invalid` when refused or unsupported, `Changed`, or `Unreadable`.
- `transfer.rs` is no longer untouched: `SuffixRunner` gains `staged()` (section 11); `run` takes T and the grant shared (`&Arc<TransferLanded>`, `&Arc<SuffixOwned>`); and `resumable` refuses with a staged runner's `ready()` refusal (section 13).

## 4. D9 and C4 (rulings 5 and 6, as decision 35 amends them)

**Ruling 5:**
- (a) The acceptance is a typed, versioned, create-only record in the operations store.
  - It is written only through an authenticated admin verb and read back.
  - No flag, environment variable, configuration, default or fixture constructor creates or waives it.
- (b) It binds one coherent scope:
  - the installation, scope, lineage and tenant;
  - the authority store and prefix, and the archive target's digest;
  - the domain: only `s8-campaign` with the exact resource group ID;
  - the binary's SHA-256 and platform;
  - the capacity file's SHA-256, `measurement_sha256` and the approved capacity record's digest;
  - the S7 evidence: commit, CI run and job IDs, counts, and the digest of a retained immutable object holding its bytes;
  - the ABSENT K3 branch: WP-B1's approval digest and the C4 evidence digest;
  - the acceptor principal.
- (c) G re-verifies every live-checkable binding on each invocation, before the claim: the running binary, the scope and target, the successor's capacity profile through S2's evidence, and the C4 evidence. A mismatch, or anything unreadable, refuses before any claim or effect.
  - **Amended 2026-12-04 (CR-I8-1, coordinator ruling):** "before any claim or effect" means before any claim or fencing effect.
    - B's pre-claim C4 check is `C4Expected::StagedSuffix` (lane B round 4). It verifies SuffixLive's stage, scope and reservation against the trusted `--suffix-attempt`, `--suffix-fence` and the landed Transfer, without a held grant.
    - Its create-only C4 consumption record, written only after every check passes, is the only permitted pre-claim write. It fences nothing, and a refused check writes nothing.
    - If G refuses after a staged C4, the record stays. A retry with the same stage adopts it, and a different stage refuses (AB3).
    - After the staged claim, B's per-call `SuffixLive` verification adopts the record by exact readback.
    - `work`'s order is: `TrustedInvocation::connect`; B's staged C4; G's `verify`; the staged non-adopting claim with its fence pre-check; `claimed`; the runner. Every refusal before the claim leaves the previous suffix owner unfenced.
      - **Amended 2026-12-04** (ruling (a) on S3's B4 review F1, and the slices 3-4 review's finding 1, both in section 13). The order is now:
        1. `TrustedInvocation::connect`;
        2. the held-transfer checks, so a run that cannot act consumes no C4 invocation;
        3. B's staged C4;
        4. the stage check: the stage B verified must be this run's (`stage_claim`);
        5. G's `verify`;
        6. the staged non-adopting claim, which also refuses a cancelled transfer (ruling (b));
        7. `claimed`, in the runner's `run`;
        8. the runner.
    - Until lane B round 4 lands, the staged-C4 step refuses in production.
- (d) Any other domain refuses, so general production stays `qualification_missing` and its gates stay NOT PASSED.

**Ruling 6:** C4 for S8 only.
- It is evidence the S8 harness produces from the run's exact grant ledger and a principal-scoped inventory, including inherited subscription and management-group assignments.
- B refuses any other resource group, tenant or identity (B8), and never treats WP-B3's inventory as C4 (B7).

**Decision 35, as it bears on the lanes:**
- **Predicate** (35(a), (c) and (d); this amends 34(d)). `no-legitimate-unretained-reader/1`: no product-issued or deployment-configured reader-capable credential or configuration without retained materialization, from inception.
  - The trust boundary (35(b)):
    - The protocol participants are w0, drv, gw and the authenticated run actor.
    - Every inherited bypass principal is enumerated in the protected evidence store and is outside the boundary.
    - Any archive-applicable assignment at RG scope or below that is not in the ledger refuses.
  - Unknown or incomplete evidence stays Pending. A product-path witness refuses `c4_reader_capable_credential`.
  - A pass is bounded to the exact S8 RG at the observed times. Production C4 stays NOT PASSED.
- **B's input** (35(e)): two harness packets per report 879c99a7 section 4.2.
  - `vlite.s8-c4-foundation/1` is produced at the checkpoint.
  - `vlite.s8-c4-live/1` is produced before each drv-step producer call. It is bound to that call's stage: the seed intent and receipt, or the operation, attempt, fence and reservation.
  - There is no `SignedC4` envelope: authenticity in v1 is protected create-only retention, written only by the run actor.
  - Canonical form is the report's restricted RFC 8785/JCS profile. Raw SHA-256 artifact names and labelled domain-separated semantic digests are never substituted for each other.
  - The product makes no ARM call. On every producer call, B:
    - verifies canonical bytes and digests, the binding against the foundation's, the stage, freshness, and single use (journaled);
    - re-checks itself the custody, the route history, WP-B1 and the B3 reload.
- **The D9 wire is frozen** (35(f)) as report 879c99a7 section 6.1: `vlite.dd009-d9-candidate/1` and `vlite.dd009-d9-acceptance/1`, over its section 4.1 common types. 5(b) is the floor. Also adopted:
  - section 6.2's order and create-only semantics;
  - the acceptance key, which excludes the candidate, evidence and build hashes so that contradictory candidates collide;
  - section 6.3's every-invocation rules.
- **The verb** (35(f)) is a product admin CLI verb (I's `admin.rs` hunk, whose body is G's `publish_acceptance`).
  - It runs in an admitted drv-step job, authenticated by drv's Entra identity and authorized by the committed policy. The recorded acceptor is the principal that actually authenticated.
  - It works before any writer claim, because D9 precedes the bootstrap reservation.
  - A REST endpoint is not required; one added later needs its `site/api.html` row.
- **The producer and policy approval** (35(g)) are a canonical policy document committed at a landed HA SHA. D9 never approves its own producer.

**What item 0 declares.**
- The section 6.1 wire in `qualification.rs`:
  - Every object denies unknown and duplicate keys, and nothing has a `Default`.
  - Every literal is a one-value type: the schemas, `s8-campaign`, `disposable-v1`, `seeded-absent`, `mahpate/Vlite`, `success` and `vlite.dd009-d9-verifier/1`.
  - The prerequisites are exactly three, of kinds `s2-c`, `s3-b2` and `cr-s4-1`.
- B's C4 seam in `no_reader_sources.rs`.
- **Concretized prose types.** Report section 4.1 gives five types in prose only, and item 0 names their fields. G (for the wire) and B (for the packets) may correct these names with the CI child's producer, by change request to I, but only before any record or packet exists:
  - `TrustedStoreScope { resolver_id, endpoint, account, container, prefix }`, as amendment 2 defines it below (it replaced `account_resource_id`);
  - `SemanticDigest { protocol, value }`;
  - `TaggedDigest { algorithm, domain, value }`;
  - `Platform { os, architecture, filesystem }`;
  - `EvidenceRef { artifact, semantic_digest? }`, where the semantic digest is omitted, never null.
- **Packet B declares the full section 4.2 packet types itself**, in its own files: `C4Foundation`, `C4Live`, `LedgerEvidence`, `Grant`, `Scan`, `Page` and the findings, as amended by decision 35.
  - The foundation's predicate is `no-legitimate-unretained-reader/1`, not the report's `strict-no-archive-reader-capability/1`.
  - There is no `SignedC4`.

**Item 0 amendment 2: the campaign binding's product half.** These are coordinator asks 3(a)-(e). The definitions are frozen in `qualification.rs`, and the verb in I's new `tenant_provisioning/campaign_binding.rs`.

- **(b) No incarnation.** `Scope` is `{installation_id, scope_id, tenant_id, lineage, authority, operations}`. No product source defines an incarnation. Every seed genesis mints a fresh lineage, so a re-seeded scope already has a different `lineage`. G's acceptance key drops it too.
- **(c) `TrustedStoreScope { resolver_id, endpoint, account, container, prefix }`.**
  - `resolver_id` is the one-value literal `vlite.trusted-store/1`: the product's own resolution, from a `cloud_backup::Target` that `Target::validate` accepted and that the verb connected with. Nothing else constructs one.
  - `endpoint` is decision 23(a)'s canonical blob endpoint: lower-case scheme and host, no default port, no trailing slash. It is `https://{account}.blob.core.windows.net` when the target names none, which managed identity requires. `failover_lifecycle::canonical_store` derives it, shared with `store_id`, under the same one-path rule. So the authority scope's `{endpoint}/{container}` is exactly the `TargetBinding.authority_store_id` every transfer binds.
  - `account` is the target's validated storage account name.
  - `account_resource_id` is gone: no product record holds a storage ARM ID. The provisioning archive-target binding holds only the account name, and S8 creates no binding record. C4's producer derives the ARM ID from two bound values: `account_id = {binding.resource_group_id}/providers/Microsoft.Storage/storageAccounts/{binding.archive.account}`, and `archive_container_id = {account_id}/blobServices/default/containers/{binding.archive.container}`. This amends decision 36(a)'s derivation. B8 already confines the archive to that resource group.
  - `container` and `prefix` depend on the role:
    - the authority: the target's coordination container (its data container when it names none) and its prefix;
    - the archive: the target's data container and the same prefix;
    - the operations: the control target's (`--target-file`) coordination container and `{prefix}tenant-operations/`, the root every operation record is named under (`Deployments::connect`). G's acceptance goes under it.
  - Prefixes are byte-exact and end in `/`. A scope carries no SAS, query, auth mode or client ID.
- **(d) `ArchiveTargetDigest { protocol: "vlite.archive-target-sha256/1", value }`**, a closed literal in `CampaignBinding` and `D9Candidate`.
  - `value` is the SHA-256 of the exact bytes of the archive target file that seed-publish and the transfer verbs connect with. WP-B1's chain retains it as `archive_target_sha256`, K1 binds it as `EnrollmentTarget::archive_target_sha256` (`enrollment.rs:195`), and WP-B1's per-call verifier compares the two.
  - It is not K1's `EnrollmentBinding::target_sha256` (`enrollment.rs:246`). That one hashes the claim-scoped strict target (epoch, writer, claim, first head), which does not exist at seed or D9 time and changes on every claim.
  - It is not a provisioning `vlite.archive-target-binding/1` record either.
  - The bytes are the identity, so there is no canonical form: the harness copies the verb's value and never re-renders the file. S8 renders a per-role `client_id` into each archive-target secret, so seed-publish and every transfer verb must use drv's one byte-exact file, as WP-B1 and K1 already require.
- **(a) The verb.** It runs as a drv step after seed genesis:

  ```text
  vlite-server tenant-deployment campaign-binding --tenant <32 hex>
      --authority-target-file <file> [--authority-shared-key-file <file>]
      --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]
  ```

  - It is read-only and unaudited. On success it writes exactly two stdout lines, in order, before `vlite-server`'s report, which is not part of the contract. (Amendment 3 adds a third and a fourth line, below.)
  - Each line is `<marker> <JSON>`: printable ASCII, at most 16 KiB, with the JSON in RFC 8785 (JCS) form.
    1. `vlite.dd009-product-binding/1 {...}`: `{schema, scope, archive, archive_target_digest}`. The harness copies `scope`, `archive` and `archive_target_digest` into `CampaignBinding` verbatim.
    2. `vlite.dd009-seed-authorization/1 {...}`: `{schema, tenant_id, name, etag, raw_sha256, byte_length, bytes_base64}`. These are WP-B1's retained `no-readers-authorization.json` bytes in standard padded base64; they become the C4 foundation's `seed_authorization` artifact.
  - The golden lines are pinned in `campaign_binding::tests::amendment2_the_two_lines_are_frozen`.
  - Every value is the product's:
    - the authority record: installation, scope, lineage and the disposable-v1 profile;
    - the tenant's WP-B1 chain, verified against that record and the target file's exact bytes;
    - the store scopes above;
    - the authorization object, read by its name, ETag and SHA-256.
  - Lane I implements the body over WP-B1's loader, in the frozen order (section 8). The item 0 scaffold refused `campaign_binding_unavailable`.
- **(e) Reconciliation.**
  - G's and B's in-flight rounds built on the earlier shapes. Their fixtures and constructors must:
    - drop `incarnation_id`;
    - use `account` and `TrustedStoreResolver::Only`;
    - use `ArchiveTargetDigest` with `ArchiveTargetSha256::Only` for both `archive_target_digest` fields;
    - drop the incarnation from the acceptance key.
  - Item 0's shared `qualification::tests::candidate()` fixture already has these shapes. No other frozen signature changes.
- **Evidence** (commit `20952d5d`).
  - Tests: `campaign_binding::tests::amendment2_{store_scopes_are_the_transfer_store_ids, operations_scope_is_the_operation_records_root, the_archive_target_digest_is_the_exact_bytes, the_two_lines_are_frozen, a_line_is_printable_ascii_and_bounded, the_verb_refuses_until_wp_b1, the_cli_verb_takes_the_tenant_and_the_authority_target}` and `qualification::tests::amendment2_the_binding_has_no_incarnation_or_storage_arm_id`.
  - Validation:
    - `cargo test --locked --features server --lib --no-fail-fast`: 3677 passed, 0 failed, 10 ignored;
    - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo fmt --check`: clean;
    - `s8-scenarios.test.ps1`: 584 passed.
  - Mutants: each is one exact replacement, run as `cargo test --locked --features server --lib --no-fail-fast -- server::tenant_provisioning::campaign_binding server::failover::operations::phase_two::lifecycle::suffix::qualification server::tenant_provisioning::transfer::tests::dd009_the_store_id`, after which the file is restored and its SHA-256 checked. All 8 are killed.

    | Mutant | Replacement | Killed by |
    |---|---|---|
    | A2-M1: the raw endpoint | `let (endpoint, _) = canonical_store(target, container).map_err(invalid_target)?;` → `let endpoint = target.endpoint_url().map_err(invalid_target)?;` | `store_scopes_are_the_transfer_store_ids` |
    | A2-M2: the authority scope uses the data container | `scope_of(target, container, &target.prefix)` → `scope_of(target, &target.container, &target.prefix)` | `store_scopes_are_the_transfer_store_ids`, `the_two_lines_are_frozen` |
    | A2-M3: the operations prefix without its `/` | `scope_of(control, container, &format!("{operations_prefix}/"))` → `scope_of(control, container, operations_prefix)` | `operations_scope_is_the_operation_records_root`, `the_two_lines_are_frozen` |
    | A2-M4: no check that the operations prefix is the control target's | `if !operations_prefix.starts_with(&control.prefix) \|\| operations_prefix.ends_with('/') {` → `if false {` | `operations_scope_is_the_operation_records_root` |
    | A2-M5: no check that the digested bytes are the authority target | `!= Some(input.authority)` → `!= Some(input.authority) && false` | `the_archive_target_digest_is_the_exact_bytes` |
    | A2-M6: no line check | `if line.len() > MAX_LINE \|\| !line.bytes().all(\|b\| b == b' ' \|\| b.is_ascii_graphic()) {` → `if false {` | `a_line_is_printable_ascii_and_bounded` |
    | A2-M7: the digest over re-serialized bytes | `value: sha256_hex(bytes),` → `value: sha256_hex(&serde_json::to_vec(&serde_json::from_slice::<Target>(bytes).unwrap()).unwrap()),` | `the_archive_target_digest_is_the_exact_bytes` |
    | A2-M8 (`failover_lifecycle.rs`): no one-path check in `canonical_store` | `if joined(&format!("{endpoint}/{container}")) != joined(&id) {` → `if false {` | `store_scopes_are_the_transfer_store_ids`, `transfer::tests::dd009_the_store_id_names_the_path_the_connection_reads` |

**Item 0 amendment 3: the trusted invocation inputs.** This covers the coordinator's proposal P0-P4, the rulings on S5's review of lane K round 1 (AB1-AB4, KF1-KF3), and lane V's request 2. The types are frozen in I's new `tenant_provisioning/trusted_invocation.rs`; the evidence resolver and the two stage lines are in `campaign_binding.rs`.

- **P0. One context per verb invocation.**

  ```rust
  struct StorePair { store: Arc<dyn ObjectStore>, scope: TrustedStoreScope }   // store(), scope()
  struct C4Refs { foundation: ArtifactRef, live: ArtifactRef }                 // foundation(), live()
  struct InvocationFiles<'a> { control_target, authority_target, authority_key, evidence_target,
      campaign_binding, c4_foundation, c4_live }                               // the verb's files
  struct TrustedInvocation;                     // no serde, Clone or Default
  impl TrustedInvocation {
      fn connect(ops: &Operations, files: &InvocationFiles<'_>) -> Result<Self, ApiError>; // item 8
      fn now_unix_ms(&self) -> Result<u64, ApiError>;  // the server's clock, read on every call
      fn binding(&self) -> &CampaignBinding;
      fn archive_target_bytes(&self) -> &[u8];
      fn sets(&self) -> &Sets;
      fn authority(&self) -> &StorePair;
      fn operations(&self) -> &StorePair;
      fn archive(&self) -> &StorePair;
      fn evidence(&self) -> &StorePair;
      fn c4(&self) -> &C4Refs;
      fn claimed(self, objects: Objects, intent: Intent, landed: TransferLanded, owned: SuffixOwned)
          -> Result<ClaimedInvocation, ApiError>;
  }
  struct ClaimedInvocation;                     // not Clone
  impl ClaimedInvocation {
      fn invocation(&self) -> &TrustedInvocation;
      fn held(&self) -> &Held;                  // objects(), intent(), landed(), owned()
      fn no_readers_campaign(&self) -> NoReadersCampaign;        // B
      fn absent_plan_inputs(&self) -> Arc<dyn AbsentPlanInputs>;  // K
      fn suffix_custody(&self) -> Arc<dyn SuffixCustody>;         // V
  }
  ```

  - Only item 8's verb path calls `connect`, from the files the verb was given, through amendment 2's resolvers. Nothing deserializes an invocation. No packet or request field selects any part of it; the C4 refs select a packet, never a store.
  - One invocation serves both verbs. The D9 acceptance verb uses it unclaimed: seed preflight, before any claim, with no Transfer. A transfer `work` run claims its suffix, then binds the invocation to the held Transfer with `claimed`.
  - The binding's two halves:
    - `scope`, `archive` and `archive_target_digest` are resolved live, as amendment 2's product half, and must equal those in `--campaign-binding-file`.
    - The file's harness half is authenticated only by G's `verify`, against the create-only, provenance-checked acceptance (5(a), 35(f)). Nothing else trusts it.
  - Item 0 scaffold: `connect` refuses `qualification_missing`, and K's and V's views refuse.
  - **Amended (item 8, section 15):** `fn absent_plan_inputs(&self, route: control_state::Route) -> Arc<dyn AbsentPlanInputs>` and `fn suffix_custody(&self, observed: contract::StartupBinding) -> Arc<dyn SuffixCustody>`. K's view is PB's `absent_inputs(claimed, route)`, over the run's one successor route (CR-I8-2). V's is PC's `held_custody(claimed, observed)`, for the successor startup the driver observed in this run. Neither refuses any more.
- **P1. The invariants.** `TrustedInvocation` checks them when it is assembled, and `claimed` when it binds; anything else refuses `invocation_binding_mismatch`.
  - Each pair's scope is the binding's: `authority` is `scope.authority`, `operations` is `scope.operations`, `archive` is `archive`.
  - The sets read the authority pair's store under its prefix. `Sets` does not expose its data store, so `connect` builds the sets from the authority and archive pairs it connected.
  - The operations pair is the operation records' own store (the same `Arc`) under their root, `{Operations::prefix}/`. B's `no_reader_domain` takes this pair and no other store.
  - The archive and the authority are one archive target's: one endpoint, account and prefix.
  - The evidence store is a container of its own in the archive's account: not the archive's, the authority's or the operation records' container (P4, and the C4 v1 contract's "the evidence container is in the archive's account").
  - `claimed` requires:
    - a Transfer of the binding's tenant, in both the payload and the intent;
    - a grant and a T of that operation;
    - a target whose `authority_store_id` is the authority pair's `{endpoint}/{container}`, and whose prefix is the pair's;
    - the binding's installation, scope and lineage in the target.
- **The views.** Each is a view of one claimed invocation (G's also of an unclaimed one); none replaces it.
  - **G.** Item 8 implements G's `LiveBindings` over the invocation:
    - `now_unix_ms` is `now_unix_ms()`, and `trusted_binding` is `binding()`;
    - `operations_store` is `operations()`'s store and scope prefix;
    - `artifact` reads only through `evidence()`, with `If-Match: retention_revision`, and checks the raw SHA-256 and length;
    - G's `Invocation { binding }` is built from `binding()`.

    G's other `LiveBindings` methods stay G's contract; item 8 implements them over the same invocation.
  - **B.** `NoReadersCampaign` replaces B round 1's proposed struct. It is two shared `Arc`s (`Send + Sync + 'static`), with `invocation()` and `held()`. **The factory is frozen as follows**, replacing B's proposal:

    ```rust
    impl Operations {
        fn no_readers_authorizer(&self, campaign: NoReadersCampaign) -> Arc<dyn NoReadersAuthorizer>;
        fn no_reader_roster(&self, campaign: &NoReadersCampaign) -> Result<AbsentRoster, ClosureError>;
    }
    enum C4Expected<'a> { SeedPreflight { invocation: &'a TrustedInvocation },
        SuffixLive { sources: &'a NoReaderSources<'a> } }
    ```

    - `no_reader_roster` gives K's ABSENT roster:
      - `configuration_sha256` is WP-B1's approval digest, from the per-call verifier;
      - `revision` is `H("vlite.dd009-absent-roster/1", C({authorization: ObjectRef, configuration_sha256}))`, stable for the transfer.
    - `C4Expected::SeedPreflight` now takes the invocation, amending item 0's `{ coordination }`. B reads the seed chain through the authority pair, and the packets through the evidence pair.
  - **K (AB1).**

    ```rust
    struct AbsentRoster { configuration_sha256, revision }  // new(): two lower-case SHA-256 hex digests
    trait AbsentPlanInputs: Send + Sync {
        fn roster(&self) -> Result<AbsentRoster, ClosureError>;                      // B
        fn target_route(&self, startup: &contract::StartupBinding)
            -> Result<control_state::Route, ClosureError>;                           // R
        fn control_generation(&self) -> Result<u64, ClosureError>;                   // R
        fn live_route(&self) -> Result<closure::Route, ClosureError>;                // R
    }
    impl Backend<'_> { fn with_absent(self, inputs: Arc<dyn AbsentPlanInputs>) -> Self; } // K round 3
    ```

    K's ABSENT `plan()`:
    - `A` is the checkpointed plan's when K's ledger has one, because resume and `check_sources` require that exact plan. Otherwise it is `control_generation() + 1`. Only inside the adapter's `supersede` is `A` planned afresh, as `control_generation() + 1`, which must exceed the checkpointed `A`.
    - `route.sha256` is `control_state::route_digest(target_route(startup))`, for the `startup` K received in `binding(identity, startup)`. `readers` is empty, and `binding_generation` comes from the binding.
    - ~~The inventory is exactly the closures K3's `authenticate` requires: the base in current, and the head (K1's anchor) in replacement.~~ **Superseded by note 2:** the ABSENT inventory is WP-B1's approved-empty inventory, with `current` and `replacement` empty too.
    - `desired` is 0 and every list is empty. ~~Holds are K-ledger only (AB2)~~ (an ABSENT plan holds nothing, note 2), and `hold()` stays `Unavailable` for `ReaderEnrollment`.
    - `live_route()` serves `route()` and `check_route`.
  - **V (lane V request 2).**

    ```rust
    trait SuffixCustody: RecordOwnership + Send + Sync {
        fn expected_lifecycle(&self, identity: &contract::SuffixIdentity, round: &contract::VolumeRoundRef,
            readers: &closure::ResolvedClosure) -> Evidence<image_quarantine::Lifecycle>;
    }
    ```

    - `expected_lifecycle` is the exact lifecycle that `round` records:
      - `context`: the binding's installation (as `incarnation`), scope and lineage, the disposable-v1 profile, the authority prefix, and `identity`'s measurement profile;
      - `operation`, `generation` (L), `owner`, `fence` and `transfer_digest` (T): the held grant's, which `identity` must name;
      - `reservation` and `reservation_generation`: the retained reservation (`resolve_suffix_reservation`), which `identity` must name;
      - `successor` and `successor_head`: the successor's claim and first head as the authority pair reads them now, which must be the startup this run observed;
      - `reader`: `readers`' requirement; `round`: `round.round`.
    - `check`, its `RecordOwnership`, accepts exactly a lifecycle that `expected_lifecycle` returned in this invocation, field for field. It accepts it only while live custody holds: `Operations::suffix_holds`, the tenant's slot at L, and the retained reservation. Every read is fresh, any error is Pending, and custody stays held.
    - V's `ObjectRecordStore::fenced` takes it as `ownership`.
    - V's items 1 and 4 go to S2 as producers. Item 3 follows K rounds 2 and 3.
- **P3. The stage lines** (with the coordinator's ruling on stage references). Each stage line carries a product object's exact bytes, in the `vlite.dd009-seed-authorization/1` line's shape. The harness republishes the bytes create-only as an evidence object (`objects/<raw_sha256>`, `application/json`), so every packet reference, the stage's included, is an ordinary evidence reference. B derives the expected stage by reading the product objects through the invocation's pairs, and compares exact bytes, `raw_sha256` and `byte_length` with the packet's references. It never compares a `retention_revision` with a product ETag; a product ETag on the packet wire would be a separate `product_etag` field.
  - **`ProductObject` = `{schema, tenant_id, name, etag, raw_sha256, byte_length, bytes_base64}`**: the product name, the product ETag, and the exact bytes in standard padded base64.
  - `campaign-binding` writes four lines. After amendment 2's two, it writes:
    3. `vlite.dd009-seed-intent/1`: a `ProductObject` of WP-B1's retained `{prefix}seed-origins/v1/{tenant}/seed-intent.json`;
    4. `vlite.dd009-seed-receipt/1`: likewise, of `seed-receipt.json`.

    The seed-preflight stage is `{kind: "seed-preflight", seed_intent, seed_receipt}` over the republished bytes. B reads both leaves through the authority pair.
  - A new read-only verb prints the suffix-live stage:

    ```text
    vlite-server tenant-deployment transfer-stage --operation <32 hex>
        --authority-target-file <file> [--authority-shared-key-file <file>]
        --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]
    ```

    - Its one line is `vlite.dd009-c4-stage/1 {schema, tenant_id, operation_id, attempt_id, fence, name, etag, raw_sha256, byte_length, bytes_base64}`:
      - `operation_id`: the transfer;
      - `attempt_id`: a fresh product attempt without an execution label (`worker::attempt_id(None)`), so it is in the packet's `[A-Za-z0-9._-]{1,128}`;
      - `fence`: the journal's fence plus one (`suffix_predecessor`), at least 1;
      - the object fields: the reservation claim T ran under, by its name `SuffixReservation::reservation_id()` (`resolve_suffix_reservation`). **It is read through the operations pair**, not the authority pair as the proposal said: the phase-two journal is `{Operations::prefix}/failover/` in the operation records' store (`transfer.rs:140-141`).
    - The suffix-live stage is `{kind: "suffix-live", operation_id, attempt_id, fence, reservation}`, with `reservation` over the republished bytes. B derives `operation_id`, `attempt_id` and `fence` from the held grant, and the reservation's bytes through the operations pair.
    - It writes nothing.
  - The suffix run then takes that stage:

    ```text
    vlite-server tenant-deployment work --operation <32 hex>
        --authority-target-file <file> [--authority-shared-key-file <file>]
        --suffix-attempt <attempt_id> --suffix-fence <fence>
        --campaign-binding-file <file> --evidence-target-file <file> [--evidence-shared-key-file <file>]
        --c4-foundation-file <file> --c4-live-file <file>
        --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>] [--aca-job <job>]
    ```

    - The suffix flags come all together or not at all. Without them, `work` keeps today's behaviour.
    - The claim uses exactly `--suffix-attempt`. Before claiming, it refuses `fence_stale` unless the predecessor's fence plus one is `--suffix-fence`.
    - **It never takes the lost-acknowledgement adoption path** (`claim_suffix`'s `journal.attempt == attempt` branch). A journal that already names the attempt refuses. Otherwise two runs given one stage would hold one grant, and AB3's same-grant re-verification would admit both. A lost acknowledgement therefore costs a new stage and a new live packet.
    - Why a separate verb: attempt IDs are random per invocation (`worker.rs:140-156`), so only a product verb can name one in advance. The alternative, one invocation waiting for a packet at a stage-digest name, was rejected because it holds custody while it waits on the harness.
  - Each line is bounded at 16 KiB, so a product object over about 12 KiB is refused (`campaign_binding_unencodable`) rather than printed. WP-B1 allows 64 KiB per leaf; its leaves are small JSON records today.
  - The golden lines are pinned in `campaign_binding::tests::amendment3_the_stage_lines_are_frozen`, and the IDs and the fence in `amendment3_the_transfer_stage_is_in_the_packets_grammar`.
  - Item 8 implements both verbs and the `work` flags, and runs `s8-scenarios.test.ps1`, which pins `admin.rs`'s `Command::Work`, `work(` and `work_with(`.
- **P4. The evidence store.**
  - `--evidence-target-file` names a `cloud_backup::Target` with one container. `campaign_binding::evidence_scope` resolves it through the same resolver, and refuses a coordination container.
  - P1 requires it to be a container of its own in the archive's account.
  - B requires `foundation.evidence_container_id` to be lower(`{rg}/providers/Microsoft.Storage/storageAccounts/{evidence.account}/blobServices/default/containers/{evidence.container}`).
  - B reads every `ArtifactRef` through `evidence()` under its prefix, with `If-Match: retention_revision`.
  - The binding is unchanged.
- **The coordinator's rulings on lane K round 1, recorded.**
  - **AB2, for ABSENT only.** Holds are K-ledger only: create-only, with a fixed ID, released only after Drained. Residual: GC is not hold-aware. *(Withdrawn for ABSENT by note 2: an ABSENT plan names no closure, so it holds nothing.)*
  - **AB3.**
    - B's single use is keyed by `invocation_id` and bound to exactly one `SuffixLiveStage`, the grant's.
    - Re-verification within the grant (the same `invocation_id` and identical stage bytes) adopts the existing journal record after an exact readback. Anything else refuses.
    - Freshness (300 s, with 30 s skew) is re-checked on every call.
    - B adds one test, and K one with a real authorizer.
  - **AB4.** `archive_reference` becomes production for ABSENT only. The Handoff domain stays gated until the archive owner states completeness. *(Note 2 withdraws the ABSENT use: an ABSENT plan reads no closure. `Sets::ha_head_objects` and the completeness statement stay, for Handoff.)* **The completeness statement** is defined here:
    - For a head H, a reader of H reads exactly `manifest.json`, `objects/{d}` for each object the manifest names, each checkpoint's segment and bundle, and the index.
    - Its executable check copies only those objects into an empty store, opens it at H, and reads everything.
    - GC must protect unreleased K-ledger holds before Handoff relies on them.
  - **K round 3** also takes:
    - KF1: `pin_names` accepts an empty page that carries a marker, bounded by a page budget and the repeated-marker check;
    - KF2: `current()` acts under the held's own owner, or the adapter is per grant and built per run (item 8 builds it per run either way);
    - KF3: recorded as a residual (each hold embeds the full plan).
- **Section 3 ratifications.** K's `Backend<'a>` (it borrows K1's proof) and `ClosureAdapter::verified(sets, VerifiedEnrollment, &Binding)` replace item 0's `Backend` and `Backend::verified` shapes.
- **Evidence** (the amendment-3 commit `2100cd80`; its mutants below were added in a follow-up commit, as amendment 2's were).
  - Tests:
    - `trusted_invocation::tests::amendment3_{connect_refuses_until_item_8, an_invocation_holds_its_connected_pairs, every_pair_must_be_the_bindings (15 rows), claimed_binds_the_held_transfer_and_its_views_share_it, claimed_refuses_a_transfer_that_is_not_the_bindings (10 rows), k_absent_plan_inputs_refuse_until_item_8, v_suffix_custody_refuses_until_item_8, the_absent_roster_is_two_sha256_digests}`;
    - `campaign_binding::tests::amendment3_{the_evidence_scope_is_one_container, the_stage_lines_are_frozen, the_transfer_stage_is_in_the_packets_grammar}`.
  - These are new types and scaffolds, so there is no pre-change behavioural red. The mutants are the behavioural evidence.
  - Validation:
    - `cargo test --locked --features server --lib --no-fail-fast`: 3689 passed, 0 failed, 10 ignored;
    - after the last test-only edits (type aliases and rustfmt): the selectors `server::tenant_provisioning::trusted_invocation`, `server::tenant_provisioning::campaign_binding` and `...::suffix::qualification`, 23 passed;
    - `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo fmt --check`: clean;
    - `s8-scenarios.test.ps1`: 584 passed.
  - The seam line also adopts S3's CR-A-1 (`4cf4fd2a`, `Landed::over`), merged as `3d40688c`.
  - Mutants, on the amendment-3 commit `2100cd80`. Each is one exact replacement, run as `cargo test --locked --features server --lib --no-fail-fast -- server::tenant_provisioning::trusted_invocation server::tenant_provisioning::campaign_binding`; afterwards the file is restored and its SHA-256 checked. All 34 compiled and all are killed. Test names drop their `amendment3_` prefix where unambiguous.

    | Mutant | Replacement | Killed by |
    |---|---|---|
    | A3-M01: the authority pair's scope unchecked | `if authority.scope != binding.scope.authority {` → `if false {` | `every_pair_must_be_the_bindings` |
    | A3-M02: the sets' coordination store may be another | `if !Arc::ptr_eq(&coordination, &authority.store) \|\| prefix != authority.scope.prefix {` → `if prefix != authority.scope.prefix {` | `every_pair_must_be_the_bindings` |
    | A3-M03: the sets' coordination prefix unchecked | the same line → `if !Arc::ptr_eq(&coordination, &authority.store) {` | `every_pair_must_be_the_bindings` |
    | A3-M04: the operations pair's scope unchecked | `if operations.scope != binding.scope.operations {` → `if false {` | `every_pair_must_be_the_bindings` |
    | A3-M05: the operations store may be another than `Operations`' | `if !Arc::ptr_eq(&operations.store, &ops.store)` → `if false` | `every_pair_must_be_the_bindings` |
    | A3-M06: the operations root unchecked | `\|\| operations.scope.prefix != format!("{}/", ops.prefix)` → `\|\| false` | `every_pair_must_be_the_bindings` |
    | A3-M07: the archive pair's scope unchecked | `if archive.scope != binding.archive {` → `if false {` | `every_pair_must_be_the_bindings` |
    | A3-M08: one target, the endpoint | `if archive.scope.endpoint != authority.scope.endpoint` → `if false` | `every_pair_must_be_the_bindings` |
    | A3-M09: one target, the account | `\|\| archive.scope.account != authority.scope.account` → `\|\| false` | `every_pair_must_be_the_bindings` |
    | A3-M10: one target, the prefix | `\|\| archive.scope.prefix != authority.scope.prefix` → `\|\| false` | `every_pair_must_be_the_bindings` |
    | A3-M11: the evidence endpoint may be another | `if evidence.scope.endpoint != archive.scope.endpoint` → `if false` | `every_pair_must_be_the_bindings` |
    | A3-M12: the evidence account may be another | `\|\| evidence.scope.account != archive.scope.account` → `\|\| false` | `every_pair_must_be_the_bindings` |
    | A3-M13: the evidence container may be a role's | `\|\| shared` → `\|\| false` | `every_pair_must_be_the_bindings` |
    | A3-M14: only the archive's container excluded | `[&archive.scope, &authority.scope, &operations.scope]` → `[&archive.scope]` | `every_pair_must_be_the_bindings` |
    | A3-M15: the held operation unchecked (owned and landed together) | `if owned.operation_id() != intent.operation_id \|\| landed.operation_id() != intent.operation_id {` → `if false {` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M16: the payload tenant may differ from the intent's | `if *tenant_id != intent.tenant_id \|\| intent.tenant_id != self.binding.scope.tenant_id {` → `if intent.tenant_id != self.binding.scope.tenant_id {` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M17: the intent tenant may differ from the binding's | the same line → `if *tenant_id != intent.tenant_id {` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M18: the target's authority store ID unchecked | `if target.authority_store_id != format!("{}/{}", authority.endpoint, authority.container)` → `if false` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M19: the target's authority prefix unchecked | `\|\| target.authority_prefix != authority.prefix` → `\|\| false` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M20: the installation unchecked | `if target.installation_id != scope.installation_id` → `if false` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M21: the scope unchecked | `\|\| target.scope_id != scope.scope_id` → `\|\| false` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M22: the lineage unchecked | `\|\| target.lineage != scope.lineage` → `\|\| false` | `claimed_refuses_a_transfer_that_is_not_the_bindings` |
    | A3-M23: upper-case roster hex | `.all(\|b\| b.is_ascii_digit() \|\| (b'a'..=b'f').contains(&b))` → `.all(\|b\| b.is_ascii_hexdigit())` | `the_absent_roster_is_two_sha256_digests` |
    | A3-M24: longer roster digests | `value.len() == 64` → `value.len() >= 64` | `the_absent_roster_is_two_sha256_digests` |
    | A3-M25: the roster revision unchecked | `if !digest(&configuration_sha256) \|\| !digest(&revision) {` → `if !digest(&configuration_sha256) {` | `the_absent_roster_is_two_sha256_digests` |
    | A3-M26: the unwired V custody grants | `RecordOwnership::check`: `Err(Unknown::Missing(UNWIRED_CUSTODY))` → `Ok(())` | `v_suffix_custody_refuses_until_item_8` |
    | A3-M27: the unwired K roster grants | `roster`: `Err(ClosureError::Unavailable(UNWIRED))` → `AbsentRoster::new("0".repeat(64), "0".repeat(64))` | `k_absent_plan_inputs_refuse_until_item_8` |
    | A3-M28 (`campaign_binding.rs`): the evidence target may name a coordination container | `if target.coordination_container.is_some() {` → `if false {` | `the_evidence_scope_is_one_container` |
    | A3-M29: unpadded base64 | `bytes_base64: BASE64_STANDARD.encode(bytes),` → `bytes_base64: base64::prelude::BASE64_STANDARD_NO_PAD.encode(bytes),` | `amendment2_the_two_lines_are_frozen`, `amendment3_the_stage_lines_are_frozen` |
    | A3-M30: any graphic stage ID | `.all(\|b\| b.is_ascii_alphanumeric() \|\| b"._-".contains(&b))` → `.all(\|b\| b.is_ascii_graphic())` | `the_transfer_stage_is_in_the_packets_grammar`. Its campaign build failed out of memory, so it was rerun alone and compiled. |
    | A3-M31: empty or 129-byte stage IDs | `(1..=128).contains(&value.len())` → `(0..=129).contains(&value.len())` | `the_transfer_stage_is_in_the_packets_grammar` |
    | A3-M32: the stage's operation ID unchecked | `if !stage_id(operation_id) \|\| !stage_id(attempt_id) \|\| …` → the same without `!stage_id(operation_id) \|\|` | `the_transfer_stage_is_in_the_packets_grammar` |
    | A3-M33: fence 0 | `!(1..=MAX_SAFE_INTEGER).contains(&fence)` → `!(0..=MAX_SAFE_INTEGER).contains(&fence)` | `the_transfer_stage_is_in_the_packets_grammar` |
    | A3-M34: fences above 2^53-1 | `!(1..=MAX_SAFE_INTEGER).contains(&fence)` → `!(1..=u64::MAX).contains(&fence)` | `the_transfer_stage_is_in_the_packets_grammar` |

**Amendment 3, note 1 (decision 39): the suffix custody owns V's membership seal.** This settles S2's V round 2 finding V2-1 (Medium; liveness, not safety; reproduced by S2).
- **The finding.** V's `ClassificationAdapter::sealed()` called `custody.check(inputs.lifecycle)` before `Membership::seal`. `check` accepts only a lifecycle that `expected_lifecycle` returned, and that needs a `VolumeRoundRef`, which exists only after the seal. So no conforming custody could accept it, and `rounds()` and `assess` stayed Pending.
- **S2's ruling is adopted, with two bindings added.** The shape is frozen in `trusted_invocation.rs`:

  ```rust
  trait SuffixCustody: RecordOwnership + MembershipOwnership + Send + Sync {
      fn expected_lifecycle(&self, identity: &contract::SuffixIdentity, round: &contract::VolumeRoundRef,
          readers: &closure::ResolvedClosure) -> Evidence<image_quarantine::Lifecycle>;   // unchanged
  }
  // writer_authority::image::membership, frozen by S2 (producer 1):
  trait MembershipOwnership { fn check(&self, seal: &Seal) -> Evidence<()>; }
  ```

  - **The custody's `MembershipOwnership::check(seal)`** (item 8) accepts exactly a seal whose `operation_id`, `lifecycle_generation` (L), `fence` and `transfer_digest` (T) are the held grant's, and whose `successor_epoch` is T's landed epoch (E+1). It accepts only while live custody holds: `Operations::suffix_holds`, the tenant's slot at L still the transfer's, and the retained reservation. These are `RecordOwnership::check`'s conditions without the per-round fields, and every `Seal` field is a `Lifecycle` fact (S2's M6). Every read is fresh; any error is Pending, and custody stays held. `sealed_unix_ms` belongs to the ledger and is not compared.
  - **V** (round 3):
    - passes the custody as `Membership::seal`'s ownership (`&*custody` upcasts to `&dyn MembershipOwnership`);
    - builds the seal's facts from the identity and from the observed startup, whose epoch is E+1, and compares them;
    - drops the pre-round `check(inputs.lifecycle)`.

    `assess` keeps its per-round `expected_lifecycle` comparison through `RecordOwnership`. Both supertraits name their method `check`, so a direct call on a `dyn SuffixCustody` names its trait.
  - **Binding 1, on producer 1.** `Membership::seal` must refuse a seal whose `successor_epoch` is not its own `epoch() + 1`. It must call `ownership.check` with the requested seal around its effect, and compare any stored seal for idempotence only after that. Otherwise a check that sees only the seal could seal the wrong epoch, and a later attempt at a higher fence could never pass a check made against the stored seal.
  - **Binding 2, on item 8.** Item 8 opens the membership V seals over the invocation's authority pair (`authority()`'s store and prefix), at epoch `successor_epoch - 1`, and nowhere else.
  - The alternative, `check` accepting the held lifecycle modulo the round, is rejected as weaker (S2).
- **Code.** `SuffixCustody` gains the supertrait. The scaffold refuses both checks, which `amendment3_v_suffix_custody_refuses_until_item_8` pins, together with the upcast `Membership::seal` takes.

**Amendment 3, note 2 (decision 40, amendment 1): the ABSENT plan is WP-B1's approved-empty inventory.** It corrects AB1 and replaces K4's F1. The coordinator confirmed it after verifying the defect independently (`pool-briefs/dd009-decision-40a.md`).
- **The contradiction.**
  - WP-B1's `verify_no_readers_authorization` (`seed/no_readers_authorization.rs`) refuses `Configuration` unless `desired` is 0 and every inventory list is empty, `current` and `replacement` included, and the route names no reader.
  - The frozen B-to-K seam has B's authorizer run that verifier on K's plan in every K3 call.
  - K3's `authenticate` requires K1's anchor and the authority's current head in `replacement`, and the base in `current`, whatever the authority.
  - So AB1's plan fails WP-B1, and an empty plan fails the anchor check. With B's real authorizer, `begin` never reaches Prepared, so E4 never publishes the route. K3's tests passed because their fake authorizer omits WP-B1's inventory predicate.
- **The ruling** (K4's scope):
  1. **ABSENT `plan()`:**
     - `revision` and `configuration_sha256` come from `roster()`;
     - `desired` is 0, and `old`, `successors`, `current`, `replacement`, `inflight`, `restores` and `writer_roots` are empty;
     - the route is `{A, route_digest(target_route(startup)), readers: [], binding_generation}`, with A as AB1 rules;
     - it reads no authority base or head.
  2. **`authenticate`, `NoReadersAuthorization` arm.** After the authorization's digest and ETag and B's verification (WP-B1 and C4), it requires `current` and `replacement` to be empty (`Invalid` otherwise). It skips the anchor, base and current-head checks, which protect readers that ABSENT proves absent.
     - The K1 binding check before the arm is unchanged, and so is the `ReaderEnrollment` arm.
     - `kind()` already requires no raw pins when `desired` is 0, so `check_sources`' pin check stays vacuous.
  3. **ABSENT `hold()` and `closure()` refuse `Invalid("an ABSENT plan names no closure")`.** An empty inventory never reaches them, and a non-empty ABSENT inventory fails loudly.
     - AB2's and AB4's ABSENT parts are withdrawn. No protection is lost: GC never read K-ledger holds (AB2's residual).
     - `Sets::ha_head_objects` stays, for Handoff's completeness. The K3 review's F2 (a per-run (name, ETag) verification cache) and F3 (corruption is `Invalid`) are deferred to a later K5 on the Handoff path: ABSENT never calls `closure()`, and `ReaderEnrollment` stays `Unavailable` in production, so neither is reachable in the ACA-first minimum. RK1 stays open for Handoff.
  4. **K3-F1 is resolved by construction.** The plan no longer reads the moving head, so it is byte-stable across `begin`, `finish`, resume and `supersede` without a descent rule.
  5. **K4** (pool 954e2a2c) composes a positive run through WP-B1's real verifier: an authorizer that runs `verify_no_readers_authorization` on K's actual plan over WP-B1's test seed origin, from `begin` through Prepared to Closed. The test lives in a child module of WP-B1's test module (`seed/no_readers_authorization_k4_tests.rs`). Mutants K4-1 to K4-7:
     - a base back in `current`;
     - a head back in `replacement`;
     - the anchor check reapplied to ABSENT;
     - the empty-lists check dropped, killed by a K-side accepting authorizer while the composition shows that WP-B1 refuses too;
     - `hold()` returning `Ok`;
     - `closure()` returning `Ok`;
     - the authority re-read.
  6. **B round 3** (pool 56d63689) pins the approved-empty plan, and the negative that a non-empty `current` or `replacement` is refused with WP-B1's `Configuration` through B's authorizer. Neither WP-B1 nor B is relaxed.

## 5. Sequence

From the design's section 7. Its hour ranges are inferred effort, not dates.

| Item | Lane | Starts after |
|---|---|---|
| 0 | I: this registration | the F1 push (`07a6e04e`) |
| 1 | R: resource retirement first, then the route adapter, then the reservation and E4 provenance | item 0 |
| 2 | S: startup observation | item 0 and S2's evidence interface |
| 3 | A: admission composition with S | item 0, S3's flip, and S |
| 4 | B: WP-B4 | item 0; its positive branch waits on R's history, WP-B1 and C4 |
| 5 | K: the trusted K3 backend and wrapper | item 0, in parallel with 1-4; its positive ABSENT integration waits on S, A, B and R |
| 6 | V: S6 sources and the classification fence; honest known-member Pending first | S2's D7, C2c and C2d |
| 7 | G: the refusal matrix and typed bindings; the positive constructor waits on accepted inputs | item 0 |
| 8 | I: the final runner, context and seal wiring, and the two-resumer, cancel and unknown interleavings | 1-7 green |
| 9 | S7/E8 with I: integrated interleavings and the evidence handoff | 8 |

**ACA first transfer** (decision 33(b), the design's 6.1): T lands and is recorded, the successor serves, the route is published, the suffix is Pending, and custody is held.
- That needs G and I, R, S, the existing A, K's Prepared and replay, B with C1-C6, and V's complete known membership with an honest Pending.
- The second-transfer rows S8-05, S8-06A, S8-08, S8-11 and S8-12 stay BLOCKED / NOT EXECUTED, and `aca-old-volume-closure` stays NOT PASSED (6.2).

## 6. Item 0's evidence

**Tests.** Each pins only that its scaffold refuses, or that a frozen wire type is closed, under `--features server --lib -- item0`: 14 passed.

| Test | Pins |
|---|---|
| `control_state::suffix::tests::item0_the_route_history_scaffold_is_unsupported` | R's route history is `Unsupported` |
| `...::suffix::route_adapter::tests::item0_the_route_and_handoff_scaffolds_refuse_every_method` | R's route `target`, `publish` and `read`, and the handoff, refuse |
| `...::suffix::startup_adapter::tests::item0_the_startup_scaffold_refuses` | S's claim refuses |
| `...::suffix::admission_adapter_tests::item0_the_admission_port_is_s3s_adapter` | S3's `Adapter` is E5's `AdmissionPort` (type-level) |
| `reader_apply::closure::production::tests::item0_the_backend_has_no_verified_construction_yet` | K's `Backend::verified` is `Unavailable` |
| `...::suffix::closure_adapter::tests::item0_the_closure_scaffold_refuses_every_verb_it_can_be_given` | K's replay port refuses every verb |
| `tenant_provisioning::no_reader_sources::tests::item0_the_no_reader_sources_scaffold_is_unsupported` | B's constructors are `Unsupported` |
| `tenant_provisioning::no_reader_sources::tests::item0_the_c4_stage_is_closed_and_the_c4_verifier_is_unsupported` | both C4 stages round-trip; another kind or an extra field is refused; `verify_campaign_c4` is `Unsupported` |
| `image_quarantine::production::tests::item0_the_classification_and_round_scaffolds_refuse` | V's classification refuses; its round sources are `Unknown` |
| `...::suffix::qualification::tests::item0_the_d9_wire_parses_and_re_encodes` | a complete candidate and acceptance re-encode to the same JSON value |
| `...::suffix::qualification::tests::item0_every_d9_literal_is_closed` | each literal, changed, is refused |
| `...::suffix::qualification::tests::item0_the_d9_wire_denies_unknown_fields_and_other_prerequisite_counts` | an extra field at ten levels, and two or four prerequisites, are refused |
| `...::suffix::qualification::tests::item0_the_record_api_and_the_verifier_refuse` | `acceptance_key`, `publish_acceptance`, `read_acceptance` and `verify` refuse `qualification_missing` |
| `...::suffix::production::tests::item0_the_reservation_resolver_refuses` | I's reservation resolver refuses (superseded by lane I's tests, section 7) |

`...` is `failover::operations::phase_two::lifecycle`.

**Validation** of this commit's sources, run as `a039d28f`; the amend that recorded it changed only this paragraph:
- `cargo nextest run --locked --workspace --all-targets --all-features`: 6360 passed, 31 skipped.
- `cargo test --locked --features server --lib --no-fail-fast`: 3662 passed, 0 failed, 10 ignored.
- `cargo test --locked --features server --test server_guard_differential`: 23 passed.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo fmt --check`: clean.
- `node --test tests/admin_tools.test.cjs`, `python tests/api_reference.py` (952 items), `tests/openapi_contract.py`, `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass.
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 568 passed.

## 7. Lane I: the reservation context

`resolve_suffix_reservation`, frozen by item 0, now resolves the reservation T ran under. It is history, never a grant: it writes nothing and returns no dispatch, reservation or authority capability.
- It reads the phase-two journal object of `phase_two_id`. The SHA-256 of its exact bytes must equal T's receipt, `TransferLanded::receipt()`.
- It decodes the record and validates it with the journal's own validation, which checks the seal. The record must carry a `TransferPrepared` terminal and its execution.
- The sealed reservation's target must equal `expected_target`, including its lifecycle generation.
- It re-reads the retained claim through `claim_holds`. The claim must be exactly the sealed reservation, at a generation nothing in the target's reservation directory supersedes.
- It returns the claim's name and the generation.

A read that cannot settle now is 503 `transfer_indeterminate`; every other refusal is 409 `transfer_refused`. Either way the suffix takes no step and custody stays held.

**No production phase-two adapter.** `Driver::check_claim` and `Driver::check_superseded` now delegate to the journal-only free functions `claim_holds` and `not_superseded` in `failover_phase_two.rs`. Their bodies moved unchanged. The resolver calls them directly, so nothing implements `OfflineAdapter` outside tests.

**Tests**, under `server::failover::operations::phase_two::lifecycle::suffix::production`: 6. Item 0's `item0_the_reservation_resolver_refuses` is superseded; its file now holds these.

| Test | Pins |
|---|---|
| `lane_i_resolves_the_reservation_t_ran_under` | the claim's name and generation, for the fixture's real landed T |
| `lane_i_refuses_another_receipt_or_target` | another receipt, target ID or lifecycle generation is 409, and nothing is written |
| `lane_i_refuses_a_record_t_did_not_seal` | the dispatched `Reconciling` record, under its own digest, is 409 (the stage reader accepts it as dispatched) |
| `lane_i_refuses_a_forged_seal` | a `TransferPrepared` whose terminal digest does not verify, under its own digest, is 409 |
| `lane_i_refuses_a_missing_corrupt_foreign_or_superseded_claim` | each of five claim tamperings is 409 |
| `lane_i_an_unreadable_record_or_claim_is_indeterminate` | an unknown read of the record, the claim directory or the claim is 503; the authentic inputs then resolve |

**Red.**
- Tests first, against item 0's refusing stub: the success test and `lane_i_refuses_another_receipt_or_target` failed with `qualification_missing`. The three refusal tests then asserted only `is_err`, and passed, as a refusing stub must.
- LI-STUB replays the stub against the final tests, which assert the exact status and code. All 6 fail by assertion.

**Mutants.** Each is one exact text replacement (`mutate2.ps1`, `mutations-lanei.ps1` in the S5 session files), run under `server::failover::operations::phase_two`. Killed means a test assertion failed.

| Id | Patch | Killed by |
|---|---|---|
| LI-STUB | the resolver's body back to item 0's refusal | all 6 `lane_i_` tests |
| LI-M1 | `if format!("{:x}", Sha256::digest(&blob.bytes)) != receipt {` → `if false && ...` | `lane_i_refuses_another_receipt_or_target` |
| LI-M2 | `let (Some(TerminalOutcome::TransferPrepared { .. }), Some(execution)) =` → `let (_, Some(execution)) =` | `lane_i_refuses_a_record_t_did_not_seal` |
| LI-M3 | `if reservation.target != *expected_target {` → `if false && ...` | `lane_i_refuses_another_receipt_or_target` |
| LI-M4 | drop `claim_holds(journal, reservation)?;` | `lane_i_refuses_a_missing_corrupt_foreign_or_superseded_claim`, `lane_i_an_unreadable_record_or_claim_is_indeterminate` |
| LI-M5 | drop `validate_record(&record, id)?;` | `lane_i_refuses_a_forged_seal` |
| LI-M6 | `Error::Indeterminate`/`Journal(Indeterminate \| Unavailable)` arm → `_ if false =>` (every error 409) | `lane_i_an_unreadable_record_or_claim_is_indeterminate` |
| LI-M7 | `generation: reservation.generation,` → `generation: reservation.generation + 1,` | `lane_i_resolves_the_reservation_t_ran_under` |
| LI-M8 | in `claim_holds` (shared with the driver), drop `not_superseded(journal, expected)?;` | 10: the two `lane_i_` claim tests, and 8 phase-two tests, including `phase_two_every_acting_transition_rechecks_the_reservation_claim` and `phase_two_superseded_or_tampered_generation_refuses_every_step` |

**Validation**, run as `4a71dadc`; the amend that recorded it changed only this paragraph:
- `cargo test --locked --features server --lib --no-fail-fast`: 3667 passed, 0 failed, 10 ignored.
- `cargo test --locked --features server --test server_guard_differential`: 23 passed.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo fmt --check`: clean.
- `node --test tests/admin_tools.test.cjs`, `python tests/api_reference.py` (952 items), `tests/openapi_contract.py`, `tests/admin_route_coverage.py` and `tests/dashboard_tours.py site`: pass.

## 8. Lane I: the campaign-binding verb

Lane I implements the verb's body (section 4's "(a) The verb", and amendment 3's third and fourth lines) over WP-B1's loader, in the frozen order:
1. It reads both target files (`backup_policy::read_limited`). One it cannot read is 400 `invalid_target`, before any store is connected.
2. It connects to the authority with `cloud_recovery::connect_explicit`: the explicit key file, or else the target's managed identity, never an ambient key. A refusal keeps `RecoveryError`'s code, as 502.
3. It reads the authority target again and requires the same bytes, or `invalid_target`.
4. `render`, the testable core, parses both targets and reads the authority record through the connected coordination store. It refuses 409 `profile_unsupported` unless the record's writer profile is disposable-v1.
5. It verifies `--tenant`'s chain with `load_no_readers_authorization`, over the record's installation, scope and lineage and the authority target file's exact bytes. A refusal is WP-B1's own (`no_readers_authorization::api`), for example 409 `seed_publish_receipt_mismatch` or 503 `cloud_store_unavailable`.
6. It reads the authorization object by the verified reference, then the chain's `seed-intent.json` and `seed-receipt.json` by the references the verified authorization names. Each read (`read_exact`) is by name, bounded at WP-B1's 64 KiB, and must still have the reference's ETag and SHA-256.
   - An object that changed or vanished since the chain verified is WP-B1's `Changed`, and an unconfirmed read its `Unreadable`: both 503, retried.
   - A refused read is its `Store`: 502.
7. It renders all four lines, then writes them. Nothing is written unless every step succeeds.

The verb is read-only: it writes no object and authorizes nothing. B re-reads and re-verifies every printed object itself. The verb calls `ResolvedSeedOrigin::from_transfer` only to read, with the identity taken from the authority record, never from the wire.

**Tests**, under `server::tenant_provisioning::campaign_binding`: 16, of which these 7 are lane I's. They replace item 0's `amendment2_the_verb_refuses_until_wp_b1`. `Seeded` is WP-B1's approved ABSENT genesis (`approved_publish`) over fake stores, published with the managed authority target's exact bytes.

| Test | Pins |
|---|---|
| `e7_the_verb_reads_both_target_files_first` | a missing control or authority target file is 400 `invalid_target`, and nothing is written. It also passes a missing key file, so connecting first would refuse 502: `invalid_target` or `invalid_shared_key` |
| `e7_the_verb_prints_the_verified_chains_four_lines` | the four lines, in order, byte for byte: the record's identity, and the verified chain's authorization, intent and receipt objects by name, ETag and exact bytes |
| `e7_the_verb_refuses_an_unverified_chain_and_prints_nothing` | another tenant's chain, and the chain read with an equal target written differently, are `seed_publish_receipt_mismatch`, with nothing printed |
| `e7_the_verb_names_only_a_disposable_v1_authority` | a legacy authority is `profile_unsupported`, with nothing printed |
| `e7_each_product_object_is_read_by_its_digest_and_etag` | another SHA-256, ETag or name is 503 `cloud_store_unavailable`; an unconfirmed read is 503 and a refused one 502 `cloud_store_failed`; the object then reads again |
| `e7_a_read_that_fails_after_the_chain_verified_prints_nothing` | the chain verifies, then the verb's own last read is unconfirmed: 503, and nothing is printed. A first world pins the read count (WP-B1 reads the receipt twice, the verb once more), so the fault lands on the verb's read |
| `e7_render_reads_each_printed_object_again_by_its_digest_and_etag` | the review follow-up below. A first world pins each printed object's read count: the authorization 4, the intent 3 and the receipt 3, the last being the verb's own. Then each object changes just before the verb's read: other bytes, the same bytes under a new ETag, or removed. Each is 503 `cloud_store_unavailable`, with nothing printed |

**Red.** The first 5 tests were written first, against stub `render` and `read_exact` seams that kept the scaffold's refusal. All 5 failed by assertion: `campaign_binding_unavailable` where `invalid_target`, `seed_publish_receipt_mismatch` or `profile_unsupported` was expected, and an `Err` where the success and exact-read tests unwrap. CB-0 and CB-0r replay those stubs against all 6 final tests.

**Mutants.** Each is one exact replacement in `campaign_binding.rs` (`mutations-cb.ps1` over `mutate2.ps1` in the S5 session files), run as `cargo test --locked --features server --lib --no-fail-fast -- server::tenant_provisioning::campaign_binding` after a genuine baseline (`Compiling vlite`, 15 passed). The file is then restored and its SHA-256 checked. All 11 compiled, and all are killed by a failed assertion.

| Id | Patch | Killed by |
|---|---|---|
| CB-0 | `render` refuses `campaign_binding_unavailable` first (the scaffold) | `names_only_a_disposable_v1_authority`, `prints_the_verified_chains_four_lines`, `refuses_an_unverified_chain_and_prints_nothing`, `a_read_that_fails_after_the_chain_verified_prints_nothing` |
| CB-0r | `read_exact` refuses `campaign_binding_unavailable` first | `each_product_object_is_read_by_its_digest_and_etag`, `prints_the_verified_chains_four_lines`, `a_read_that_fails_after_the_chain_verified_prints_nothing` |
| CB-1 | `if record.writer_profile != Some(WriterProfile::DisposableV1) {` → `if false && ...` | `names_only_a_disposable_v1_authority` |
| CB-2 | the chain verified against `&serde_json::to_vec(&authority).unwrap()`, not the file's exact bytes | `refuses_an_unverified_chain_and_prints_nothing` (the managed target re-serializes byte-identically, so only the spaced form tells) |
| CB-3 | `if blob.etag != reference.etag \|\| sha256_hex(&blob.bytes) != reference.sha256 {` → `if blob.etag != reference.etag {` | `each_product_object_is_read_by_its_digest_and_etag` |
| CB-4 | the same line → `if sha256_hex(&blob.bytes) != reference.sha256 {` | `each_product_object_is_read_by_its_digest_and_etag` |
| CB-5 | a missing object → `StoreError::NotFound.into()` (404 `cloud_object_not_found`) | `each_product_object_is_read_by_its_digest_and_etag` |
| CB-5u | an unconfirmed read → WP-B1's `Refused(Store)` (502) | `each_product_object_is_read_by_its_digest_and_etag`, `a_read_that_fails_after_the_chain_verified_prints_nothing` |
| CB-6 | the intent and receipt references swapped | `prints_the_verified_chains_four_lines` |
| CB-7 | `out.write_all(b"early\n").ok();` before the chain is verified | `refuses_an_unverified_chain_and_prints_nothing`, `prints_the_verified_chains_four_lines`, `a_read_that_fails_after_the_chain_verified_prints_nothing` |
| CB-8 | a failed receipt read first writes a partial line; the success path is unchanged | `a_read_that_fails_after_the_chain_verified_prints_nothing` only |

**Validation:**
- `cargo test --locked --features server --lib --no-fail-fast`: 3808 passed, 0 failed, 13 ignored.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo +1.100.0 fmt --check`: clean.
- `admin.rs` is unchanged, so `s8-scenarios.test.ps1`'s pins are unaffected; it was not rerun.

**Residual, NOT RUN.** Steps 2 and 3 (connecting to the authority and re-reading its target) are not exercised offline: they need a live store, Azurite or the S8 campaign. No Azure call was made.

**Review follow-up (batch 47).** The coordinator's independent review of `2e6cbfee` was ACCEPT WITH FINDINGS, with no bug in the verb. It found two guards whose tests still passed with the guard removed:
- Medium: step 6 was never tested through `render`. A read by name alone (`store.get(name, MAX_CHAIN_OBJECT)?.bytes`) compiles through `From<StoreError> for ApiError`, and an unconfirmed read is 503 either way. So CB-3 and CB-4 covered `read_exact`'s internals, but not whether `render` calls it.
- Low: the step-1 test also passed with the reads moved after `connect_explicit`. A missing authority target is `invalid_target` from `connect_explicit` too, and a managed-identity connect does no I/O.

The follow-up is test-only:
- The step-1 test now passes a missing key file and requires 400. Connecting first refuses 502 instead: `invalid_target` or `invalid_shared_key`.
- `e7_render_reads_each_printed_object_again_by_its_digest_and_etag` changes each object just before the verb's own read. `before_get` counts only that object's Gets, so the change lands after WP-B1's last read.

`mutations-cbt.ps1` runs each mutant against the 15 old tests on `2e6cbfee` (`-Tag old`), then against the 16 new ones (`-Tag new`), each after a genuine baseline (`Compiling vlite`, 15 and 16 passed). All compiled. Each file is restored and its SHA-256 checked.

| Id | Patch | Old tests (15) | New tests (16) |
|---|---|---|---|
| CB-9 | both target reads moved after `connect_explicit` | survived, 15 passed | killed by `reads_both_target_files_first`: `(502, "invalid_shared_key")` where `(400, "invalid_target")` |
| CB-10a | `let authorization = read_exact(store.as_ref(), verified.reference())?;` → `let authorization = store.get(&verified.reference().name, MAX_CHAIN_OBJECT)?.bytes;` | survived, 15 passed | killed by `render_reads_each_printed_object_again_by_its_digest_and_etag`: other bytes give 409 `seed_publish_receipt_mismatch` |
| CB-10b | `let intent = read_exact(store.as_ref(), &chain.seed_intent)?;` → `let intent = store.get(&chain.seed_intent.name, MAX_CHAIN_OBJECT)?.bytes;` | survived, 15 passed | killed by the same test: the changed intent is printed (`Ok`) |
| CB-10c | `let receipt = read_exact(store.as_ref(), &chain.seed_receipt)?;` → `let receipt = store.get(&chain.seed_receipt.name, MAX_CHAIN_OBJECT)?.bytes;` | survived, 15 passed | killed by the same test: the changed receipt is printed (`Ok`) |

## 9. Lane I: the transfer-stage verb (item 8)

Item 8 implements amendment 3 P3's read-only `transfer-stage` verb, in place of item 0's refusal:

```text
vlite-server tenant-deployment transfer-stage --operation <32 hex>
    --authority-target-file <file> [--authority-shared-key-file <file>]
    --target-file <file> --object <name> --admin-dir <dir> [--shared-key-file <file>]
```

- **The CLI** (`admin.rs`) connects the authority target as the other transfer verbs do (`connect(files)`). It takes a fresh attempt without an execution label (`worker::attempt_id(None)`), so the attempt is in the live packet's grammar. `transfer-stage` is in the verb list and the usage text, and admits only `--operation` beside the authority flags.
- **The verb** (`campaign_binding::transfer_stage_verb`) refuses a malformed operation ID 404 `operation_not_found` before any store request. It then loads the operation and takes its stage from `transfer::suffix_stage`, which reads, in this order:
  1. the transfer's target and that target's authority names (`authority.names`): another authority is `lifecycle_target_mismatch`;
  2. T landed and sealed (`landed`), else 409 `transfer_not_landed`;
  3. a transfer that does not end at T (`ends_at_t`): the unrouted headless transfer is 409 `suffix_headless`;
  4. the reservation T ran under, through `resolve_suffix_reservation` over the phase-two journal;
  5. that reservation claim's exact bytes and ETag, by its name (`SuffixReservation::reservation_id()`), **through the operation records' store**, bounded at 64 KiB. A missing claim is 409 `transfer_refused`; any other failure is 503 `transfer_indeterminate`;
  6. the reservation resolved again, so the claim read still holds: exactly the sealed reservation, with no newer generation. A refusal passes through. The reservation itself cannot differ, because both resolutions read it from the sealed `TransferPrepared` record, which T's receipt pins byte for byte;
  7. the fence the next suffix claim takes: the suffix journal's predecessor fence plus one (`SuffixPredecessor::fence`, a new read-only accessor in `failover_suffix/journal.rs`).
- It renders the one `vlite.dd009-c4-stage/1` line with amendment 3's frozen `transfer_stage` and `line`, writes it once, and returns a JSON summary. It writes no object and authorizes nothing; B derives the expected stage from the held grant and the operation records' store itself.

**Tests**, under `server::tenant_provisioning::campaign_binding`. `transferred(head)` performs T over a served disposable-v1 authority in a store of its own (`Landed::over`).

| Test | Pins |
|---|---|
| `e7_transfer_stage_prints_the_stage_the_next_claim_takes` | the line names the transfer, the attempt, the journal's fence plus one, and T's reservation claim by name, ETag and exact bytes, read through the operation records' store. Nothing is written, and the next claim from that predecessor takes exactly that fence |
| `e7_transfer_stage_refuses_another_authority_a_transfer_without_a_suffix_or_no_operation` | another authority prefix is `lifecycle_target_mismatch`, an unrouted headless transfer `suffix_headless`, and an unknown operation `operation_not_found`. A malformed operation ID is `operation_not_found` while every read of the operation records' store refuses, so it is refused before any store request. Nothing is printed |
| `e7_transfer_stage_resolves_the_reservation_again_after_reading_its_claim` | a first world pins the claim's read count (one per resolution, and the verb's own); then the second resolution cannot read the claim: 503 `transfer_indeterminate`, and nothing is printed |
| `e7_the_cli_stage_verb_takes_the_operation_and_the_authority_target` | the CLI requires `--operation` and `--authority-target-file`, refuses any other option, and reads the authority target before the admin directory is touched |

**Red.** The 4 tests were written first, against a stub verb that refused 409 `transfer_stage_unavailable` and a CLI without the verb. All 4 failed by assertion (`ts-red.txt`, 0 passed, 4 failed):
- the CLI test: "invalid_arguments: the verb is not recognized";
- the success and re-resolution tests: `unwrap()` on `Err(transfer_stage_unavailable)`;
- the refusal test: `transfer_stage_unavailable` where `lifecycle_target_mismatch` was expected.

**Green.** `server::tenant_provisioning::campaign_binding`: 19 passed, 0 failed.

**Mutants.** Each is one exact replacement (`mutations-ts.ps1` over `mutate2.ps1` in the S5 session files), run as `cargo test --locked --features server --lib --no-fail-fast -- server::tenant_provisioning::campaign_binding` after a genuine baseline (`Compiling vlite`, 20 passed). Each file is then restored and its SHA-256 checked.

All compiled, and all are killed by a failed assertion:

| Id | Patch | Killed by |
|---|---|---|
| TS-1 | `authority.names(target)?;` deleted: any authority | `refuses_another_authority_...`: another authority's stage is printed (`unwrap_err` on `Ok`) |
| TS-2 | `if ends_at_t(` → `if false && ends_at_t(` | `refuses_another_authority_...`: the headless transfer's stage is printed |
| TS-3 | the second `resolve()?;` deleted | `resolves_the_reservation_again_after_reading_its_claim`: the pinned world's claim reads drop to two, so the armed fault is still pending after the verb |
| TS-4 | `.checked_add(1)` → `.checked_add(0)` | `prints_the_stage_the_next_claim_takes`: the line names the journal's own fence, not the next claim's |
| TS-5 | `ops.store.get(` → `authority.store.get(`: the claim read through the authority's store | `prints_the_stage_the_next_claim_takes` and `resolves_the_reservation_again_after_reading_its_claim`: 409 `transfer_refused`, the claim is not there |
| TS-6 | `if !super::is_hex(operation, 32) {` → `if false {` | `refuses_another_authority_...`: `operation_store_unavailable` where `operation_not_found` |

Two rows were strengthened during the campaign; the first-round logs are kept as `TS-3-r1.log` and `TS-6-r1.log`:
- **TS-6 first survived** (20 passed). `Operations::load` also answers `operation_not_found` for a malformed ID, but only after a store request. The refusal test now refuses every read of the operation records' store before the malformed-ID call, and the rerun kills TS-6.
- **TS-3** first replaced `if resolve()? != reservation {` with `if false && resolve()? != reservation {`, and was killed by the read-count pin. That comparison cannot fail, as step 6 explains, so the code is now `resolve()?;`, and TS-3 deletes it. It is killed again on the rerun.

**Validation:**
- `cargo test --locked --features server --lib --no-fail-fast`, with HA `73cb100d` (batch 47) merged: 3904 passed, 0 failed, 13 ignored.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings` and `cargo +1.100.0 fmt --check`: clean.
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`, which pins `admin.rs`'s `Command::Work`, `work(` and `work_with(`: 596 checks passed.

**Residual, NOT RUN.** Connecting to a live authority is not exercised offline, as for section 8. No Azure call was made.

**Review follow-up (the coordinator's review of `c05e92c6`: ACCEPT WITH FINDINGS, 2026-12-04).** The review found one Medium and four Lows:
- Medium: test 3 didn't pin the resolution after the verb's own read of the claim. A re-read of the same claim there, or the resolution moved above the read, survived.
- Low 1: step 5's own read was never faulted, so `stage_changed` and `stage_unreadable` could be swapped undetected.
- Low 2: `transfer_not_landed` was never reached by a test.
- Low 3: an ended transfer still got a line.
- Low 4: an operation that is not a transfer got 503 `operation_state_invalid`.

Lows 3 and 4 were behaviour. `transfer::suffix_stage` now reads two things before step 1:
- the operation's payload: anything but a transfer is 422 `not_a_transfer`. This is a new `transfer::not_a_transfer`, which the staged `work` run's `suffix_context::staged_transfer` (section 13) now uses too, so there is one derivation;
- the transfer's terminal record: an ended transfer is 409 `operation_terminal` (`super::ended`), even though its T landed and its reservation still resolves.

`not_a_transfer` comes only from the command line, so `tests/admin_tools.test.cjs` lists it in `NOT_FROM_PANEL_ROUTES`. The fixes for the Medium and Lows 1-2 are test-only.

**Tests** (new, in `server::tenant_provisioning::campaign_binding`). The helper `before_the_verbs_read` arms a change to run just before the verb's own read of the claim. That read is the claim's second Get, after the first resolution's and before the second's. The helper uses two nested one-shot `Memory::hook`s.

| Test | Pins |
|---|---|
| `e7_transfer_stage_refuses_a_reservation_superseded_before_its_read` | A newer-generation claim `{dir}{gen+1:020}.json`, written just before the verb's own read, is 409 `transfer_refused`. Only the resolution after that read can see it. Nothing is printed |
| `e7_transfer_stage_tells_a_vanished_claim_from_an_unreadable_one` | A fault on the verb's own read is 503 `transfer_indeterminate` ("could not be read now; nothing was printed; retry"). A claim removed just before that read is 409 `transfer_refused` ("vanished or changed while it was read"). The messages are the verb's own, not a resolution's. Nothing is printed |
| `e7_transfer_stage_refuses_a_non_transfer_an_unlanded_transfer_and_an_ended_one` | A set-readers operation is 422 `not_a_transfer`. A second accepted transfer whose T never ran is 409 `transfer_not_landed`. The landed transfer with its terminal record written is 409 `operation_terminal`. Nothing is printed |

**Red** (`tsf-red.txt`; selector `server::tenant_provisioning::campaign_binding`: 13 passed, 1 failed). The third test failed by assertion. The left side was `[(503, "operation_state_invalid"), (409, "transfer_not_landed"), None]`, so the ended transfer printed a line. The first two tests pin existing behaviour, and the "Old tests" column below shows their value.

**Mutants** (`mutations-tsf.ps1` and `mutations-tsf2.ps1` over `mutate2.ps1` in the S5 session files). Each is one exact replacement in `transfer.rs`, restored and hash-checked after its run. The selector is `server::tenant_provisioning`, after a genuine baseline (972 passed, 0 failed, 1 ignored). The "Old tests" column runs the same selector with the three new tests skipped.

| Id | Patch | Old tests | All tests: killed by |
|---|---|---|---|
| TSF-M1 | the post-read `resolve()?;` becomes `let _ = ops.store.get(reservation.reservation_id(), MAX_STAGE_CLAIM);` | not run | superseded, and the old `resolves_the_reservation_again_after_reading_its_claim` (the read's fault is discarded, so a line is printed) |
| TSF-M1b | the post-read `resolve()?;` becomes a re-read of the same claim, mapped to `stage_unreadable()`: the review's surviving mutant | survived (969 passed) | superseded alone |
| TSF-M2 | the post-read resolution moved above the verb's read | survived (969 passed) | superseded, and vanished/unreadable |
| TSF-M3 | `stage_changed` and `stage_unreadable` swapped in the verb's read | survived (969 passed) | vanished/unreadable |
| TSF-M4 | `ok_or_else(not_landed)` becomes `ok_or_else(stage_changed)` | survived (969 passed) | non-transfer/unlanded/ended |
| TSF-M5 | the terminal check deleted | the red | non-transfer/unlanded/ended |
| TSF-M6 | `not_a_transfer()` becomes `state_invalid()`, the pre-change 503 | the red | non-transfer/unlanded/ended |

**Validation**, on `6f07327b` (the composition, this follow-up, HA `291888f4` (batch 55) and PA's cherry-pick), with rustfmt's wrap of the new helper's signature:
- `cargo fmt --all -- --check`: clean after that wrap;
- `cargo test --locked --features server --lib --no-fail-fast`: 4086 passed, 0 failed, 13 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed, and `node --test tests/admin_tools.test.cjs` passes;
- cr-s4-1's `--exact` lists: 19 passed in the lib and 2 in `server_reader_apply_cli`.

## 10. Lane I: the trusted invocation's `connect`, and the staged claim (item 8)

**`TrustedInvocation::connect`** (P0, P1) replaces item 0's refusal. Amendment 3, note 3: `InvocationFiles` gains `evidence_key`, from `--evidence-shared-key-file`, which P3's `work` line already names. In this order:
1. It reads each of the six files once, exactly and bounded (`backup_policy::read_limited`), before anything is connected. A target file it cannot read is 400 `invalid_target`; the binding or a C4 reference file is 400 `invocation_file_invalid`.
2. It parses the authority and evidence targets, and resolves the evidence store's scope (`campaign_binding::evidence_scope`). An evidence target that names a coordination container is 400 `invalid_target` (P4).
3. It reads only the explicit key files (502 `invalid_shared_key`), never an ambient key, and connects from the bytes it read:
   - the authority target;
   - the authority target's data container alone, as a target of its own (`archive_target`), because `Sets` does not expose its data store;
   - the evidence target.

   A refusal keeps its code, as 502. Connecting does no I/O.
4. `assemble`, the testable core:
   - parses the control target, the binding file (`CampaignBinding`, strict) and both C4 references (`ArtifactRef`);
   - reads the authority record through the connected authority store. Only a disposable-v1 record is accepted (409 `profile_unsupported`);
   - computes the live product half with amendment 2's `product_binding`, over the record's installation, scope and lineage, the binding's tenant, both targets, the authority target file's exact bytes and the operation records' root. It must equal the file's `scope`, `archive` and `archive_target_digest`, else 409 `invocation_binding_mismatch`;
   - builds the sets over the authority and archive stores under the authority prefix, and each pair at its live scope, with the operations pair over `ops`'s own store. `new` then checks P1.

   The binding's harness half is authenticated only by G's `verify` (P0).

Unlike the campaign-binding verb, `connect` connects from the bytes it read, so it needs no re-read: every scope, the digest and the connection derive from one read of each file.

`connect` is `connect_with` over production's connector, `azure::connect`'s coordination store. The seam is private, so `connect` stays the only production constructor; tests pass a connector that records each connection over fake stores.

**The staged claim** (P3): `Operations::claim_staged_suffix(objects, intent, attempt, fence, landed, expected)`, in `failover_suffix/journal.rs`, claims exactly `--suffix-attempt` at `--suffix-fence`:
- unless `fence` is the predecessor's fence plus one, it refuses `actuator_fence_stale` before anything is written;
- it shares `claim_suffix`'s body (`claim_suffix_with`), without the lost-acknowledgement adoption. A journal that already names the attempt refuses `actuator_fence_stale`, so two runs given one stage never both hold its grant, and a lost acknowledgement costs a new stage;
- `claim_suffix` is unchanged: it still adopts.

`work`'s suffix flags, which take the staged claim, follow in the next slice.

**Tests** (selector `cargo test --locked --features server --lib -- server::tenant_provisioning::trusted_invocation server::tenant_provisioning::suffix_journal`):
- `trusted_invocation::tests::item8_connect_reads_every_file_before_connecting` (11 rows): each file is read before any key or connection, and refuses with its own code and name. A missing key file refuses only once every file was read. A binding that is not one refuses only after connecting, which does no I/O.
- `trusted_invocation::tests::item8_connect_connects_the_authority_its_archive_and_the_evidence`: `connect`'s success path, offline, through a connector seam (`connect_with`; production's connector is `azure::connect`'s coordination store). It records exactly three connections, in order:
  - the authority target, with its key;
  - its data container alone, the archive, with that key;
  - the evidence target, with its own key.

  It then holds those stores, the binding, the authority target's bytes and the C4 references.
- `trusted_invocation::tests::item8_connect_assembles_the_live_product_half_and_the_named_files`: each pair at its live scope, the operations pair over `ops`'s own store, and the sets over the authority and archive stores.
- `trusted_invocation::tests::item8_the_archive_is_the_authority_targets_data_container`.
- `trusted_invocation::tests::item8_connect_refuses_what_is_not_the_live_binding` (18 rows):
  - the 8 product-half rows (installation, scope, lineage, authority container, operations root, archive container, archive target digest, and an equal authority target written differently) pin the product-half comparison's own message;
  - the 2 evidence rows pin P1's own message;
  - the rest pin their codes.
- `suffix_journal::tests::item8_a_staged_claim_takes_exactly_its_attempt_and_fence`, and `item8_a_staged_claim_never_adopts_a_lost_acknowledgement`, which uses `Fault::After` on the claim's CAS.
- Removed: item 0's scaffold pin `amendment3_connect_refuses_until_item_8`.

**Red.** The tests use the new API, so the pre-change tree does not compile them. The red is the pre-change behaviour restored in place (mutants R1, R2 and R4 on the final tree), each failing by assertion:
- **R1:** `connect` refuses at entry, as item 0's scaffold did. Killed by `item8_connect_reads_every_file_before_connecting` ("the control target": `(409, "qualification_missing")` instead of `(400, "invalid_target")`) and `item8_connect_connects_the_authority_its_archive_and_the_evidence` (42/2, round 2).
- **R2:** `assemble` refuses at entry. Killed by `item8_connect_refuses_what_is_not_the_live_binding`, `item8_connect_assembles_the_live_product_half_and_the_named_files` and `item8_connect_reads_every_file_before_connecting` (40/3).
- **R4:** the staged claim is `claim_suffix`: it adopts, and has no fence pre-check. Killed by both staged-claim tests (41/2).

**Mutants** (`mutations-i8.ps1`, harness `mutate2.ps1`; one unique replacement each, restored and hash-checked). Round 1 ran on 46b9d053 with 43 tests. Round 2 ran on the final tree with 44 tests, re-running R1, M2 and M10 after the connector seam and the pinned rows. Results are passed/failed:

| ID | Mutation | Result | Killed by |
|---|---|---|---|
| M0 | `archive_target` returns the authority target unchanged | 42/1 | `item8_the_archive_is_the_authority_targets_data_container` |
| M1 | the product-half comparison off | 42/1 | `item8_connect_refuses_what_is_not_the_live_binding` |
| M2 | the `archive` comparison dropped | round 1: survived; round 2: 43/1 | round 1: P1's `new` refused the same row with the same code (`:434`, over the same value). Round 2, with the row pinning the product-half message: "another archive container: … the archive store is not the binding's archive scope" |
| M3 | the `archive_target_digest` comparison dropped | 42/1 | `item8_connect_refuses_what_is_not_the_live_binding` |
| M4 | the disposable-v1 check off | 42/1 | `item8_connect_refuses_what_is_not_the_live_binding` |
| M5 | the digest over re-serialized authority bytes, not the file's | 42/1 | `item8_connect_refuses_what_is_not_the_live_binding` ("an equal authority target, written differently") |
| M8 | the key files read before the six files | 42/1 | `item8_connect_reads_every_file_before_connecting` |
| M9 | the evidence-scope pre-check removed | 42/1 | `item8_connect_reads_every_file_before_connecting` |
| M10 | the archive connected with the authority target, not its data container | round 1: survived; round 2: 43/1 | round 1: no offline test observed the connected container. Round 2: `item8_connect_connects_the_authority_its_archive_and_the_evidence` (the second connection is the authority target) |
| M11 | the evidence key read from the authority key file | 42/1 | `item8_connect_reads_every_file_before_connecting` |
| S1 | the staged claim's fence pre-check off | 42/1 | `item8_a_staged_claim_takes_exactly_its_attempt_and_fence` |
| S2 | the `!adopt` refusal off | 41/2 | both staged-claim tests |
| S3 | `claim_suffix` without adoption | 41/2 | `item8_a_staged_claim_never_adopts_a_lost_acknowledgement`, and the existing `unknown_claim_retries_same_attempt_and_finishes_high_water_readback`: `claim_suffix` still settles its own lost acknowledgement |

All 13 guard mutants and the 3 reds are killed in their final round.

**Validation:**
- the selector above: 44 passed, 0 failed;
- `cargo fmt --all -- --check`: exit 0;
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 596 checks passed;
- `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3910 passed, 0 failed, 13 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: exit 0.

**Residuals:**
- `connect`'s success path now runs offline, through the connector seam over fake stores. NOT RUN: `azure::connect` itself against a live store, Azurite or the S8 campaign. No Azure call was made.
- The operations scope is resolved from `--target-file`'s bytes as `connect` reads them, while the CLI connected `ops` from its own read of that file. A file replaced between the two reads could name another container than `ops`'s store. P1 pins the store (`Arc::ptr_eq`) and root, but the scope's container is not re-derived from `ops`. The campaign-binding verb has the same property (amendment 2).
  - **Resolved for the staged run in section 13** (the slices 3-4 review's finding 4): `connect` now connects the control target itself, from its one read, and a staged run works on that store. The campaign-binding verb keeps the property.


## 11. Lane I: `work`'s staged suffix run (item 8, P3)

**The staged claim in `transfer::suffix`:**
- `SuffixRunner` gains `staged() -> Option<&StagedClaim>`, `None` by default. `StagedClaim {attempt, fence}` is the claim `transfer-stage` printed.
- `transfer::suffix` claims with `Operations::claim_staged_suffix` (section 10) when the runner has one. Otherwise it claims as before: `claim_suffix` by the work's own attempt (ruling D1 C).
- The qualified runner always has one, because its live C4 packet is bound to that attempt and fence.
- **Amendment 3, note 4** (lane I's own scaffold): `QualifiedSuffixRunner::new(qualification, claim)` replaces item 0's `new(VerifiedSuffixQualification)`, because every qualified run claims its stage. `transfer::SuffixRunner::staged` defaults to `None`, so every other runner is unchanged.

**`work`'s suffix flags** (P3's frozen line):
- `work` admits `--suffix-attempt`, `--suffix-fence`, `--campaign-binding-file`, `--evidence-target-file`, `[--evidence-shared-key-file]`, `--c4-foundation-file` and `--c4-live-file`, and since CR-I8-2 (section 14) `--successor-route-file`. No other verb does.
- They come all together: each missing one is named (`<flag> is required with the suffix flags`).
- They apply only to the work of one transfer, so they need `--operation` and `--authority-target-file`.
- `--suffix-attempt` must be in the live packet's grammar (`campaign_binding::stage_id`, `[A-Za-z0-9._-]{1,128}`). `--suffix-fence` must be a positive safe integer in canonical decimal (`campaign_binding::stage_fence`: digits only, no sign, no leading zero, at most 2^53-1). Both are as `transfer-stage` prints them.
- Errors are `invalid_arguments`, and never echo a value.
- Without the flags, `work` is unchanged, and `s8-scenarios.test.ps1`'s pins on `Command::Work`, `work(` and `work_with(` hold.

**The dispatch** (ruling 5(c)):
- `Command::TransferWork` carries `suffix: Option<Box<StagedSuffix>>`, boxed for clippy's `large_enum_variant`.
- With it, the runner is decided first, before `work_with` sweeps, claims or writes anything. `StagedSuffix::runner`:
  1. connects the invocation from the flags' files, `--target-file` and the authority pair (`TrustedInvocation::connect`, which only reads);
  2. qualifies it.
- The qualification is CR-I8-1's pre-claim C4, then G's `verify` over the live readers. Until both exist it refuses 409 `qualification_missing`, so in production a staged run claims nothing.
- The refusal is structural: only G's `verify` makes a `VerifiedSuffixQualification`, so no runner can be built without one.

**Tests** (in `server::tenant_provisioning::admin::tests::transfer_verbs`; selector `cargo test --locked --features server --lib -- dd009_e7_i8_ cli_work_takes_a_staged_suffix cli_a_staged_work_decides dd009_e5w_ cli_transfer_verbs_take_the_targets_store cli_work_takes_an_optional_operation e7_the_cli_stage_verb amendment3_the_transfer_stage_is_in_the_packets_grammar`, 15 tests):
- `dd009_e7_i8_a_staged_run_claims_exactly_its_stage`, through `work_with` with a staged test runner, after a pending suffix:
  - a stage at the journal's current fence, or at the fence after its next, refuses `actuator_fence_stale` before anything is claimed or run, and the control objects are unchanged;
  - the staged run claims exactly the stage's attempt and fence, never the work's own attempt, and keeps custody while pending;
  - the same stage again refuses `actuator_fence_stale`, nothing is claimed, and the runner does not run again;
  - a fresh stage completes and ends the transfer (`ended_by_suffix`), under the stage's attempt.
- `cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer`, through `tenant_deployment_command`:
  - each required flag missing is named;
  - the optional key alone is refused;
  - the flags are refused without `--authority-target-file`, with or without `--operation`, and on `transfer-stage` and `status`;
  - the attempt grammar is enforced (empty, `/`, a space, 129 characters), and so is the fence's (`0`, `-7`, `+7`, `07`, `7.0`, 2^53);
  - with and without the optional key, the flags are accepted and the authority target file is then read;
  - `USAGE` names the flags.
- `cli_a_staged_work_decides_its_runner_first_from_its_own_files`, end to end over loopback emulator targets on a closed port:
  - the same `work` without the flags refuses `operation_not_found` (`work_with`'s first check), while with them it refuses `invocation_file_invalid`: the runner is decided first;
  - a missing binding, evidence target, foundation reference, live reference or evidence key file refuses naming that file.
- The existing `dd009_e5w_*` suffix runs and the CLI rows pass unchanged. Their `Command::TransferWork` constructions add `suffix: None`.

**Red.** The tests use the new API, so the pre-change tree does not compile them. The red is the pre-change behaviour restored in place on the final tree, each failing by assertion:
- **R1:** `transfer::suffix` claims as the work's attempt (`claim_suffix`), ignoring the stage. `dd009_e7_i8_a_staged_run_claims_exactly_its_stage` fails: the stale stage (at the journal's current fence) is accepted, claimed as `worker-2`.
- **R2:** the parse drops the suffix flags (`suffix: None`). `cli_a_staged_work_decides_its_runner_first_from_its_own_files` fails: `operation_not_found`, so the runner was not decided first.
- **R3:** the dispatch ignores the staged run (`transfer::Unqualified`). `cli_a_staged_work_decides_its_runner_first_from_its_own_files` fails the same way.
- **R4:** `work` takes no suffix flags (`suffix_flags` is always `None`). `cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` (a missing flag goes unnamed, and the authority target file is read instead) and `cli_a_staged_work_decides_its_runner_first_from_its_own_files` fail.

**Mutants** (`mutations-i8w.ps1`, `mutate2.ps1`, the selector above; base 15 passed; `i8w-mutants.txt`). All 14 killed, R1-R4 included. "Staged" is `dd009_e7_i8_a_staged_run_claims_exactly_its_stage`, "flags" is `cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer`, and "first" is `cli_a_staged_work_decides_its_runner_first_from_its_own_files`.

| ID | Mutation | Killed by (how) |
|---|---|---|
| I8W-R1 | the suffix claims as the work's attempt (`claim_suffix`) | staged (the stale stage is claimed) |
| I8W-R2 | the parse drops the suffix flags | first (`operation_not_found`) |
| I8W-R3 | the dispatch ignores the staged run | first (`operation_not_found`) |
| I8W-R4 | `work` takes no suffix flags | flags, first |
| I8W-M1 | the staged claim takes the work's attempt | staged (the journal names `worker-2`) |
| I8W-M2 | the staged claim takes the journal's next fence, not the stage's | staged (the stale stage is claimed) |
| I8W-M3 | a missing flag is not named | flags |
| I8W-M4 | the flags are accepted without the authority target | flags (the target file is read instead) |
| I8W-M5 | the attempt grammar unchecked | flags (an empty attempt is accepted) |
| I8W-M6 | the fence's canonical digits unchecked | flags (`+7` is accepted) |
| I8W-M7 | the fence's safe-integer range unchecked | flags (2^53 is accepted) |
| I8W-M8 | the evidence key dropped | first (the emulator connect needs a key) |
| I8W-M9 | the binding and foundation files swapped | first (the wrong file is named) |
| I8W-M10 | the authority key dropped | first (the emulator connect needs a key) |

**Validation:**
- `cargo fmt --all -- --check`: exit 0.
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 596 checks passed.
- `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3913 passed, 0 failed, 13 ignored.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -j 6 -- -D warnings`: the first run failed `large_enum_variant` on `Command`; with the field boxed, exit 0.
- After the boxing, the selector passed 15 of 15 again, and I8W-R2 was re-run on the boxed line: killed by "first" (`i8w-mutants.txt`, "rerun"; round 1 is `i8w-mutants-r1.txt`).

**Residuals:**
- **Pending:** lane B round 4's `C4Expected::StagedSuffix` (CR-I8-1, ruled in `b533e49f`), and G's live readers (section 12). Until both are composed, the staged run refuses after connecting.
  - **Update (section 13):** B round 4's staged C4 is now composed. G's live readers remain: the D9 ports, pool plan `454b9b8f`.
- **NOT RUN offline:** the mapping of `--target-file` to the invocation's control target. Every offline invocation refuses at the binding parse, before the control target's bytes are compared with anything. Live, P1 pins the operations pair to `ops`'s store and root.
- **A malformed `--operation` with the suffix flags** is refused after the connect, which reads the authority record, rather than before any store request, as `work_with` refuses it without them.
- **The audit event** still names the work's own attempt. The suffix claim's attempt is the stage's, which the journal records and `transfer-stage` printed.


## 12. Lane I: G's `LiveBindings` view of the invocation (item 8)

`impl LiveBindings for TrustedInvocation` (amendment 3, the G view) is in `trusted_invocation.rs`. It reads only through the invocation.

**Readers with an authentic input:**
- `now_unix_ms` is the invocation's trusted clock.
- `trusted_binding` is `binding()`, per amendment 3's ruling. `connect` resolved its product half live. Its harness half is authenticated only by G's `verify`, against the accepted candidate.
- `operations_store` is the operations pair's store and scope prefix. P1 pins it to the binding's operations root (`{ops.prefix}/`).
- `artifact` reads only a bounded content address: `objects/<raw SHA-256>`, 1 byte to 1 MiB (G's bound). It reads through the evidence pair, under its prefix (`{prefix}objects/<sha>`, B's convention).
  - `ObjectStore` has no conditional GET, so `If-Match: retention_revision` is implemented as the read's ETag equalling the reference's retention revision. The exact length and raw SHA-256 are then checked.
  - Each refusal is 409 `qualification_missing` and names its check.
- `verify_target` is G's "existing trusted target binder against its retained bytes":
  - the retained `candidate.archive_target` must be byte for byte the authority target file `connect` read, whose digest the binding's live-verified product half carries;
  - `candidate.archive_target_digest` must be the binding's.

  It adds no digest algorithm.

**Readers that refuse.** Every other reader refuses 409 `qualification_missing` ("no authentic … exists yet"), naming the input it lacks, as G's finalized contract requires:

| Reader | The authentic input it lacks |
|---|---|
| `runtime` | an observation of the running image's admitted digest |
| `capacity_file` | the successor's admitted capacity file (S2's evidence) |
| `acceptance_provenance` | authentication of the acceptance's publisher and protected create-only retention |
| `authorize` | the committed acceptor policy and the acceptor's current authorization |
| `verify_prerequisite` | an accepted S2 C, S3 B2 or CR-S4-1 capability |
| `verify_capacity` | S2's accepted measurement, envelope and live volume sample |
| `verify_s7` | immutable S7 CI provenance |
| `verify_wp_b1` | WP-B1's verification of the candidate's seed-origin chain |

Until P5's readers landed (batch 67), G's `verify` over an invocation never reached `authorize`. It refused at `acceptance_provenance` (`qualification.rs:680`), the first reader it called that had no authentic input; it calls `authorize` only later, in `check_candidate`. From batch 67, `acceptance_provenance` was P4's real check, so `verify` reached `authorize`, which refused every candidate while the compiled W1b was a draft (section 17). Since the W1b approval, the compiled W1b passes `authorize`'s status check, and G refuses a candidate unless a published acceptance verifies: `verify` reads the acceptance back, runs S3's provenance check, then `check_candidate`, where `authorize` still refuses retained policy bytes, a campaign scope, identities or controls that don't hold, and each later reader refuses evidence it can't verify (section 17). A staged run with no published acceptance refuses earlier, at the acceptance read-back (section 13). Authorize-first is `publish_acceptance`'s order, not `verify`'s. (Corrected by the slices 3-4 review's finding 3: this sentence first said `verify` refused at its first `authorize` call.) Unless a published acceptance verifies, no invocation qualifies a suffix, and a staged `work` run (section 11) refuses before any claim. The approval itself passes no gate.

**Tests** (in `server::tenant_provisioning::trusted_invocation::tests`; selector `cargo test --locked --features server --lib -- server::tenant_provisioning::trusted_invocation::tests`, 16 tests, 4 of them new). They run over the `Live` fixture's in-memory pairs, through the trait:
- `item8_g_reads_the_invocations_clock_binding_and_operations_pair`: the clock is the invocation's (`NOW`), the binding is the live binding, and the operations reader is `ops`'s own store (pointer identity) with the binding's operations root, `{OPERATIONS}/`.
- `item8_g_reads_an_artifact_only_at_its_revision_and_digest`:
  - a retained object reads back its exact bytes;
  - six edits of its reference refuse, each naming its check: another revision (the revision), a digest that is not a SHA-256 (the address), another digest (unread), another length (the bytes), 0 bytes and more than 1 MiB (the address);
  - a retained object whose name is not its content address (`objects/planted`) refuses at the address;
  - an object outside the evidence prefix is never read;
  - a rewrite under the same name refuses at the revision;
  - other bytes of the same length at the address, named at their new revision, refuse at the bytes.
- `item8_g_verifies_the_target_against_the_bytes_connect_read`: the retained target that is the authority target file `connect` read passes. An equal target written differently refuses, and so do another `archive_target_digest` and an unretained target.
- `item8_g_refuses_every_reader_without_an_authentic_input`: each of the 8 readers in the table refuses 409 `qualification_missing` with a "no authentic …" message.
**Red.** The tests use the new trait implementation, so the pre-change tree does not compile them. The red is the pre-change behaviour restored in place (item 0 had no reader: each restores a refusing reader), each failing by assertion:
- **R1:** `artifact` refuses as unauthentic. `item8_g_reads_an_artifact_only_at_its_revision_and_digest` and `item8_g_verifies_the_target_against_the_bytes_connect_read` fail: "no authentic artifact exists yet".
- **R2:** the clock, binding and operations readers refuse. `item8_g_reads_the_invocations_clock_binding_and_operations_pair` fails: "no authentic clock exists yet".
- **R3:** `verify_target` refuses. `item8_g_verifies_the_target_against_the_bytes_connect_read` fails: "no authentic target exists yet".

**Mutants** (`mutations-i8g.ps1`, `mutate2.ps1`, the selector above; base 16 passed; `i8g-mutants.txt`). All 15 killed, R1-R3 included. "Pair" is `item8_g_reads_the_invocations_clock_binding_and_operations_pair`, "artifact" is `item8_g_reads_an_artifact_only_at_its_revision_and_digest`, "target" is `item8_g_verifies_the_target_against_the_bytes_connect_read`, and "refuses" is `item8_g_refuses_every_reader_without_an_authentic_input`.

| ID | Mutation | Killed by (how) |
|---|---|---|
| I8G-R1 | `artifact` refuses | artifact, target |
| I8G-R2 | the clock, binding and operations readers refuse | pair |
| I8G-R3 | `verify_target` refuses | target |
| I8G-M1 | the content-address name unchecked | artifact (the planted name is read) |
| I8G-M2 | the digest's form unchecked | artifact (the read is attempted: `NotFound`) |
| I8G-M3 | the byte bound unchecked | artifact (0 bytes reaches the bytes check) |
| I8G-M4 | the artifact read outside the evidence prefix | artifact, target (the retained object is not found) |
| I8G-M5 | the retention revision unchecked | artifact (the rewrite is accepted), target (the unretained target is accepted) |
| I8G-M6 | the length unchecked | artifact (another length is accepted) |
| I8G-M7 | the digest unchecked | artifact (other bytes at the address are accepted) |
| I8G-M8 | the target's bytes compared only for emptiness | target (an equal target written differently is accepted) |
| I8G-M9 | the target digest unchecked | target (another digest is accepted) |
| I8G-M10 | the operations reader returns the evidence store | pair (pointer identity) |
| I8G-M11 | the clock is 0 | pair |
| I8G-M12 | `authorize` accepts | refuses |

**Validation:**
- `cargo fmt --all -- --check`: exit 0.
- `deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 596 checks passed.
- `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3917 passed, 0 failed, 13 ignored.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -j 6 -- -D warnings`: the first run failed `type_complexity` on the artifact test's row type; with a `Row` alias, exit 0. The selector then passed 16 of 16 again.

**Residuals:**
- `artifact` cannot observe an object's media type or publisher through `ObjectStore`. Amendment 3's revision, digest and length checks are the whole check.
- `verify_wp_b1` could run WP-B1's verifier over the authority pair, as the campaign-binding verb does. It is deferred because production refuses at `acceptance_provenance` (or, with no acceptance, at the read-back) before reaching it.
- `runtime` could hash the executing binary, but the admitted image digest has no trusted in-process source.


## 13. Lane I: the composition slice (item 8): a staged run, qualified in CR-I8-1's order

This slice composes `work`'s staged suffix run (section 11) with B's staged C4 (lane B round 4, `4e3602f4`, CR-I8-1) and G (section 12). It folds in:
- the coordinator's rulings (a) and (b) on S3's B4 review F1;
- the slices 3-4 review (ACCEPT WITH FINDINGS): finding 1 (the runner could not carry CR-I8-1's order), finding 2 (no test pinned the qualified runner's staged claim), finding 3 (section 12's sentence on where `verify` refuses) and finding 4 (G's root of trust, ruled a must-fix);
- CR-I8-3, approved with conditions, and the coordinator's choices 1-3 with its sequencing condition.

**What a staged `work` runs, in order.** `StagedSuffix::runner` decides the runner before `work_with` sweeps, claims or writes anything (ruling 5(c), as CR-I8-1 amends it; section 4(c)):
1. **Connect** (`TrustedInvocation::connect`, which returns `(Control, TrustedInvocation)` and only reads). It reads `--target-file` once, among the invocation's files, and connects from those bytes, in order:
   - the control target's coordination store, with `--shared-key-file` alone, never an ambient key;
   - the authority target, its archive and the evidence target (section 10).

   `Control` names the control state (`--object`) and the operation records (`Deployments::names`) in that store. The invocation's operations pair is the same store at the binding's operations scope, so G reads its acceptance from the store `work` runs on (finding 4).
2. **The held transfer** (`staged_transfer`, ruling (a)). It writes nothing, and a run that cannot act consumes no C4 invocation. The operation `work` names must be:
   - a transfer, else 422 `not_a_transfer`;
   - of the campaign binding's tenant, else 409 `invocation_binding_mismatch`;
   - not ended (no terminal record), else 409 `operation_terminal`;
   - still its tenant's slot: `Reserved`, `Kind::Transfer`, the same operation and request digest, at the target's L. Else 409 `operation_terminal`, which also covers no slot;
   - without a cancellation request, else 409 `operation_cancelled`. The attempt settling the cancellation keeps its grant.
3. **B's C4 for the stage** (`verify_stage`: `verify_campaign_c4` over the invocation's evidence pair, with `C4Expected::StagedSuffix { invocation, intent, attempt_id, fence }`). Its create-only consumption record is the only pre-claim write. B's refusals (`c4_refused`) are:
   - Pending `Unreadable`: 503 `cloud_store_unavailable`;
   - any other Pending, Refused or Unsupported: 409 `qualification_missing`, naming B's outcome.

   Each message ends "nothing was claimed".
4. **The stage check** (`stage_claim`, finding 1). The stage B verified must be `C4Stage::SuffixLive`, of the intent's operation, at the flags' attempt and fence. Else 409 `qualification_missing` ("B's C4 verified another stage than the one this run claims"), before G. The runner's claim is derived from that stage.
5. **G.** `read_acceptance` from the invocation's operations pair (`LiveBindings::operations_store`), then `verify` of it with B's verified C4 and the invocation's live readers. In production G refuses: at the read-back while no acceptance is published, and otherwise at `acceptance_provenance` (section 12).
6. **The runner:** `QualifiedSuffixRunner::new(qualification, claim, invocation, intent, control)`.

**Then `work_with` runs** over `Control::deployments()`, the control state and operation records of that one read, never over the CLI's `deployments`. With that runner:
- **`resumable`.** A staged runner whose `ready()` refuses refuses `work` with that refusal, before anything is swept, claimed or written. It never falls through to steps 1-6 and T (finding 1). The qualified runner's `ready()` passes (finding 2).
- **`transfer::suffix`** claims the stage with `claim_staged_suffix`: the fence pre-check, never adopting (section 10).
  - Ruling (b): when the slot carries a cancellation request, the claim refuses 409 `operation_cancelled` before it raises the mark.
  - `claim_suffix_with`'s `claimable` checks this before the CAS and again inside it.
  - An adopting claim, the settler's, is unchanged (ruling D5).
- **`run(ops, &Arc<SuffixOwned>, &Arc<TransferLanded>)`** binds the invocation to the held transfer, its T and the grant `work` claimed (`TrustedInvocation::claimed_shared`; finding 1's missing call site). Until the ports are wired it then refuses 409 `qualification_missing` ("suffix runner"). The journal names the stage and the mark is its fence; the slot, the reservation and the guard stay held.

**Interfaces** (lane I's files, and the seams the coordinator approved):
- `QualifiedSuffixRunner { qualification, claim, invocation: Arc<TrustedInvocation>, intent, control }`: `new(qualification, claim, invocation, intent, control)`; `ready()` is `Ok`; `staged()` is `Some(claim)`. Section 3 is amended.
- `transfer::SuffixRunner::run(&self, ops, owned: &Arc<SuffixOwned>, landed: &Arc<TransferLanded>)`.
  - `TransferLanded` and `SuffixOwned` have no `Clone` by design, and the views hold `'static` state (`Arc<Held>`), so T and the grant are shared, never copied.
  - `claimed(self, ...)` keeps its by-value signature, which lane B's `no_reader_sources_tests.rs:1770` uses. It delegates to `claimed_shared(&Arc<Self>, objects, intent, Arc<TransferLanded>, Arc<SuffixOwned>)`.
- `trusted_invocation::Control` (the store, the control-state name and the operations root), with `objects()`, `ops()` and `deployments()`.
  - `TrustedInvocation::connect(files) -> (Control, Self)` no longer takes `ops`.
  - `InvocationFiles` gains `control_key` (`--shared-key-file`) and `object` (`--object`).
- `admin::Deployments::names(prefix, object)` is shared by `Deployments::connect` and `Control`. `Deployments` gains the accessors `ops()` and `objects()`.
  - `SuffixFlags::staged` takes the control key, and `tenant_deployment_command` passes `--shared-key-file` to the staged run. It is still the source's key too.
  - `run`'s `TransferWork` arm takes the deployments the staged runner returns.
- `StagedSuffix::runner(&operation) -> (Deployments, QualifiedSuffixRunner)` and `StagedSuffix::qualify(ops, objects, operation, invocation, control, c4)`, with `StagedC4` (B's C4, as a seam) and `verify_stage`.
- `Operations::claim_suffix_with`'s `claimable` (ruling (b)).
- CR-I8-3: `VerifiedSuffixQualification::for_test(measurement_profile)`, `#[cfg(test)]` only, `pub(in crate::server)`.

**The sequencing condition** (the coordinator's condition on choice 2; restated by decision 41, section 3, "Landing"). The qualified runner's `ready()` passes, and its `run()` refuses after the claim with custody held. That is acceptable only while G cannot pass in production. **No port that lets G pass in production (decision 41's D9 packets, and P5's delegations to them) lands before `run()` is wired, or else it lands in the same batch.**

**Change requests:**
- **CR-I8-1** (ruled in `b533e49f`; section 4(c), as amended there): composed here, steps 2-5. B round 4 is `4e3602f4`.
- **CR-I8-2** (approved 2026-12-04, with additions 1-5): `--successor-route-file`. It is not in this slice; it follows. Under decision 41's W6, a request-mode `suffix` run carries the route as `values.successor_route`, an ArtifactRef to the exact bytes the harness retains create-only. That is amendment 1 to the section 1.8 addendum, accepted; it supersedes addition 5's baked file. Its byte rules and CR-I8-2's checks 1-3 are in the addendum's section C.
- **CR-I8-3** (approved 2026-12-04, with conditions 1-4): implemented.
  1. `for_test` is under `#[cfg(test)]` exactly, with `pub(in crate::server)` and a doc comment saying it is test-only and that production constructs one only through `verify`.
  2. `dd009-e7-g.md`'s sentence is amended.
  3. It is recorded here and in section 3.
  4. G's real path stays covered. A staged run's G step is G's real `read_acceptance`, then `verify`. Test B's G row and the finding 4 test go through it and refuse at the read-back, for no acceptance is published. `for_test` is used only by the end-to-end test, which starts after qualification.

**Tests.** Selectors:
- `cargo test --locked --features server --lib -- item8_ dd009_e7_i8`: the composition's 19 tests;
- `cargo test --locked --features server --lib -- server::tenant_provisioning`: the campaign's selector.

New:
- **`trusted_invocation::tests::item8_a_staged_run_checks_its_transfer_before_b`** (ruling (a)). It has 10 rows, each in its own world, where the attempt settling the transfer already holds the suffix's grant:
  - another tenant's binding: 409 `invocation_binding_mismatch`;
  - an unknown operation: 404 `operation_not_found`;
  - not a transfer: 422 `not_a_transfer`;
  - sealed terminal while its slot is still reserved: 409 `operation_terminal`;
  - the slot of another operation, another request, another kind, or at another L, or no slot: each 409 `operation_terminal`;
  - a requested cancellation: 409 `operation_cancelled`.

  In every row B is never asked, nothing is written, and the journal's fence is still the settler's.
- **`trusted_invocation::tests::item8_b_then_g_qualify_a_stage_before_any_claim`** (CR-I8-1, finding 1):
  - B's four refusals (Refused, Pending Changed, Pending Unreadable, Unsupported), each asked once with this run's intent and claim. Each gives 409 `qualification_missing` or 503 `cloud_store_unavailable`, with a message naming B's outcome and ending "nothing was claimed".
  - Four stages B verified that are not this run's (another transfer's, another attempt, another fence, a seed-preflight stage): each 409 `qualification_missing`, "B's C4 verified another stage", before G.
  - This run's stage: G's real `read_acceptance` refuses at the read-back ("packet G", "acceptance read-back").
  - B's real `verify_stage`, over an evidence pair whose reads are observed: B reads through that pair and refuses Pending `Changed`, for no packet is retained.
  - B is asked 9 times in all, and nothing is consumed or claimed.
- **`trusted_invocation::tests::item8_a_qualified_run_claims_exactly_its_verified_stage`** (finding 2), through `transfer::suffix` with a `QualifiedSuffixRunner` (G's `for_test`, CR-I8-3):
  - a stage at the journal's current fence, or at the fence after its next, refuses `actuator_fence_stale` with nothing written;
  - the stage at the next fence is claimed exactly: the journal names `stage-1` at that fence, and the mark is raised to it. `run` then refuses `qualification_missing` ("suffix runner"), and the slot stays reserved;
  - the same stage again refuses `actuator_fence_stale`, with nothing written;
  - a runner over another installation's invocation claims its fresh stage, then `run`'s `claimed_shared` refuses `invocation_binding_mismatch` ("not the binding's installation, scope and lineage"), with custody held.
- **`trusted_invocation::tests::item8_a_cancellation_after_qualification_claims_nothing`** (ruling (b), end to end). Cancellation is requested after the runner was qualified and before `work` claims. The staged claim refuses `operation_cancelled`. Nothing is written, and the journal's fence and the mark are still the settler's.
- **`trusted_invocation::tests::item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target`** (finding 4):
  - the control target is connected once. Any later connection of it would reach a container holding a valid-looking acceptance;
  - the control state, the operation records and the invocation's operations pair are that one store, at the binding's operations scope. The control state is the object `--object` names (`deployments.json`, unparseable there, so `control_state_invalid`);
  - G's read-back there is `NotFound`, while the other container's acceptance is readable.
- **`suffix_journal::tests::item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler`** (ruling (b)):
  1. Cancellation is requested before the claim, between staging and the claim. The settler's adopting claim succeeds. The staged claim refuses `operation_cancelled`, nothing is written, the mark is unchanged, and the settler then appends its first event.
  2. Cancellation is requested between the claim's journal read and its CAS (a `Memory::hook` on the journal's GET). The claim refuses `operation_cancelled`, nothing is written, the mark is unchanged, and the settler can still claim.
- **`admin::tests::transfer_verbs::dd009_e7_i8_a_staged_run_that_is_not_ready_never_runs_t`** (finding 1). A staged runner whose `ready()` refuses refuses `work` with that refusal. The control objects are unchanged: no steps 1-6 and no T.

Changed:
- `item8_connect_reads_every_file_before_connecting`: 13 rows. Two are new: "the control key" (502 `invalid_shared_key`) and "no control key file, and no ambient key" (502 `invalid_input`).
- `item8_connect_connects_the_authority_its_archive_and_the_evidence`: four connections in order, the control target with its key first. `Control::deployments` is over the control store, with the operations root and `Deployments::names`.
- The runner signatures in `transfer_verbs.rs` and `transfer_composition.rs` take `&Arc<...>`.

**Residuals:**
- **The `TransferWork` arm's use of `Control::deployments`** over the CLI's `deployments` is reachable only once G passes.
  - Offline and in production, `StagedSuffix::runner` refuses at G: its connector is production's, and G's real readers refuse.
  - Its behavioural test lands with the first port that lets G pass, under the sequencing condition.
  - Until then it is pinned by the types: `runner` returns the deployments together with the runner.
- **The CLI still connects `Deployments::connect`** from its own read of `--target-file`, before the staged run's own read. On a staged run that store is never used. Connecting sends no request.
- **The control key is explicit only.** A staged run over an emulator target needs `--shared-key-file`. `azure::connect` accepts a key only for `emulator_shared_key` targets, so S8's managed-identity targets are unaffected. A live connect was NOT RUN, and no Azure call was made.
- **B's staged C4 against retained packets** (how the attempt and fence map onto B's live packet) is B's evidence (lane B round 4, `dd009-e7-b.md`). Offline, this slice observes it only as the Pending-`Changed` row, with the evidence pair read.
- **Decision 41's W6** moves staged `work`'s per-invocation values from flags into its request's `values` (step `suffix`, `--suffix-request`; the section 1.8 addendum, with amendment 1's `successor_route`). P5 wires it. The order above is unchanged.

**Red.** Each R mutant restores what this slice fixed, and the test named for it fails. The full campaign log is in the mutants table below; baseline at the campaign's start: 982 passed, 0 failed, 1 ignored (selector `server::tenant_provisioning`).
- R1, nothing about the transfer is read before B's C4 (ruling (a)): `item8_a_staged_run_checks_its_transfer_before_b` fails.
- R2, the runner claims the flags whatever stage B verified (finding 1): `item8_b_then_g_qualify_a_stage_before_any_claim` fails.
- R3, the qualified runner is never ready (finding 2's scaffold): `item8_a_qualified_run_claims_exactly_its_verified_stage` fails.
- R4, a staged runner that is not ready falls through to steps 1-6 and T (finding 1): `dd009_e7_i8_a_staged_run_that_is_not_ready_never_runs_t` fails.
- Ruling (b)'s B1, the staged claim ignores a requested cancellation: `item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler` fails, and so does the end-to-end `item8_a_cancellation_after_qualification_claims_nothing` (B1 rerun with its own baseline: 983 passed, 0 failed, 1 ignored).

**Mutants** (`mutations-i8c.ps1` over `mutate2.ps1` in the S5 session files; each is one exact, unique replacement, restored and hash-checked after its run):

| Mutant | What it reverts | Killed by |
|---|---|---|
| R1 | `staged_transfer` returns before any check | `item8_a_staged_run_checks_its_transfer_before_b` |
| R2 | the runner's claim is the flags, not the verified stage | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| R3 | the qualified runner's `ready()` refuses | `item8_a_qualified_run_claims_exactly_its_verified_stage` |
| R4 | `resumable` no longer refuses a staged runner that is not ready | `dd009_e7_i8_a_staged_run_that_is_not_ready_never_runs_t` |
| A1 | no cancellation check before B | test A (its "a requested cancellation" row) |
| A2 | no terminal check | test A |
| A3a | the slot's operation is not compared | test A |
| A3b | the slot's request digest is not compared | test A |
| A3c | the slot's L is not compared | test A |
| A4 | any reserved kind is accepted | test A |
| A5 | no lifecycle entry passes | test A |
| A6 | the binding's tenant is not compared | test A |
| A7 | `not_a_transfer` is 503, not 422 | test A |
| A8 | the transfer is checked after B's C4, not before | test A |
| B1 | the staged claim ignores a requested cancellation | `item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler` (case 1), `item8_a_cancellation_after_qualification_claims_nothing` |
| B2 | the adopting claim refuses a cancelled transfer too | 6 tests, among them `cancelled_suffix_settles_but_never_acts`, the journal test, and `dd009_e6_a_cancellation_that_raced_the_suffix_claim_is_never_sealed` |
| B3 | the in-CAS check is the slot check alone, so a cancellation requested between the claim's journal read and its CAS passes | `item8_a_staged_claim_refuses_a_cancelled_transfer_and_keeps_its_settler` (case 2) |
| B4 | the pre-CAS check is the slot check alone | survives, **equivalent**: the in-CAS `claimable()` (B3's target) refuses the same cancellation before any write, so the pre-CAS check only saves a journal read |
| Q2 | B's Pending `Unreadable` is 409 `qualification_missing`, not 503 `cloud_store_unavailable` | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| Q3 | the refusal no longer names B's outcome | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| Q4 | B reads the operation records' store, not the invocation's evidence pair | `item8_b_then_g_qualify_a_stage_before_any_claim` (its evidence-pair row) |
| Q6 | B is asked about another fence than the flags' | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| S1 | the verified stage's operation is not compared | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| S2 | the verified stage's attempt and fence are not compared with the flags | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| S3 | a verified stage that is not `SuffixLive` is claimed as the flags | `item8_b_then_g_qualify_a_stage_before_any_claim` |
| T1 | the qualified runner offers no staged claim, so `work` claims as its own attempt | `item8_a_qualified_run_claims_exactly_its_verified_stage` |
| T4 | `run` never binds the invocation to the held transfer (`claimed_shared`) | `item8_a_qualified_run_claims_exactly_its_verified_stage` (its foreign row) |
| C1 | the control store is connected from the authority target | `item8_connect_connects_the_authority_its_archive_and_the_evidence`, `item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target` |
| C2 | a second read and connection of the control target supplies the invocation's operations pair | `cli_a_staged_work_decides_its_runner_first_from_its_own_files`, `item8_connect_reads_every_file_before_connecting`, `item8_connect_connects_the_authority_its_archive_and_the_evidence`, `item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target` |
| C3 | the control state is a fixed object, not the one `--object` names | `item8_g_reads_its_acceptance_from_the_one_read_of_the_control_target` |
| G1 | G's operations store is the authority store | `item8_g_reads_the_invocations_clock_binding_and_operations_pair` |

30 of 31 killed; B4 is equivalent.

**Validation** (`validate.ps1` in the S5 session files, on the slice's tree):
- `cargo fmt --all -- --check`: exit 0.
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed.
- `cargo test --locked --features server --lib -j 6 --no-fail-fast`: 3992 passed, 0 failed, 13 ignored. The four extra one-test results in its output are child-process re-runs of the lib binary.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -j 6 -- -D warnings`: exit 0 (CI's lint toolchain).
- `node --test tests/admin_tools.test.cjs`: passed.

## 14. Lane I: CR-I8-2, the staged run's successor route (item 8)

CR-I8-2 was approved on 2026-12-04 with additions 1-5. PA (pool plan 42e7bda4, `81292544`) is the pure core, `successor_route.rs`: `decode`, and `check`, which runs checks 1-3 and the URL rules. This slice wires it into flag mode. Request mode (`suffix.values.successor_route`, amendment 1 to the section 1.8 addendum) is P5's.

**The flag.** `work`'s staged-suffix flags gain `--successor-route-file <file>`. It is required together with the others (`admin.rs`: `SUFFIX`, `USAGE`), so `work` now admits eight suffix flags, the last of which, `--evidence-shared-key-file`, is optional.

**The read (addition 1).** `StagedSuffix::runner` reads the file before any other file, and before connecting (`successor_route::read`). The read:
- reads the file once, taking at most 16 KiB + 1 bytes;
- passes the bytes to `successor_route::decode`, which refuses anything over 16 KiB, anything that is not UTF-8 JSON, duplicate keys and unknown fields (`control_state::Route` is `deny_unknown_fields`);
- refuses each failure with 400 `invocation_file_invalid`, naming the flag and never the contents.

**The frozen value.** The decoded route is the invocation's one route:
- `qualify` passes it to `staged_transfer`;
- `QualifiedSuffixRunner` keeps it (`new(qualification, claim, invocation, route, intent, control)`; section 3 is amended);
- `production::run` will give this same value to `RouteAdapter::new` and to K's `target_route` (PB's `absent_inputs(claimed, route)`).

**Where the checks run.** Both checks run `check_route` and refuse 409 `invocation_binding_mismatch`, naming the check and never a value:
- **before the staged claim:** in `staged_transfer`, after the transfer, slot and cancellation checks and before B's C4. T must have landed first (`transfer::landed`, else 409 `transfer_not_landed`), because check 1 needs T's epoch. A refusal consumes no C4 invocation and writes nothing;
- **again once claimed:** in `QualifiedSuffixRunner::run`, immediately after `claimed_shared`, over the claimed T's epoch and a fresh read of the held control state. A refusal there leaves the grant, the slot, the reservation and the guard held.

**What `check_route` compares with.** Every expected value comes from a trusted live source, never from the route:
- the tenant: the campaign binding's `scope.tenant_id`;
- the epoch: T's landed epoch (`TransferLanded::epoch`);
- the lineage: the binding's `scope.lineage`. `connect` resolved the binding's product half from the live authority record, so it is the record's lineage;
- the app: the Transfer target's `app_resource_id`;
- the binding generation: `ROUTE_BINDING_GENERATION` = 0, disposable-v1's (addition 3). `production::run` gives the same constant to `writer_admission::Adapter::new`, and its pin test lands with it;
- the predecessor, for a routed tenant (the slot's `expected_route` is `Some`): the directory's record for the tenant. It must be present, or the run refuses `check 3 (expected_route)`.

**After publication (lane I's decision; the CR is silent).** Once this transfer has published its route, the slot holds a receipt, and the directory's record is the published route, not the predecessor. So check 3 cannot run again against the predecessor. A routed tenant's retry would otherwise always refuse. With a receipt, `check_route` instead requires the published route to be exactly this route: the receipt's `route_digest` and the directory's record. That is check 3 by induction, because a route is only published by a run that passed these checks. Any other route refuses `check 3 (published)` before B, so it can never publish.

**Tests** (in `server::tenant_provisioning`):

| Test | Pins |
|---|---|
| `admin::tests::transfer_verbs::cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` | `--successor-route-file` is required with the other suffix flags; `USAGE` names it |
| `admin::tests::transfer_verbs::cli_a_staged_work_decides_its_runner_first_from_its_own_files` | Addition 1: a missing file, a file one byte over 16 KiB, a file that is not a route, one with an unknown field and one with a duplicate key each refuse 400 `invocation_file_invalid`, naming the flag and never echoing a planted value. They refuse even when the evidence target file is missing, so the route is read first. A route padded to exactly 16 KiB is read |
| `trusted_invocation::tests::item8_a_staged_run_checks_its_transfer_before_b` | Gains a row: a transfer whose T has not landed refuses 409 `transfer_not_landed` before B, because check 1 needs T's epoch |
| `trusted_invocation::tests::cr_i8_2_a_staged_run_checks_its_successor_route_before_b` | Addition 4: 21 rows, one per derived field, fixed field and URL rule, each refused before B, with B never asked, nothing written and the settler's grant held. The fixture's route reaches B twice: the same file twice is idempotent |
| `trusted_invocation::tests::cr_i8_2_a_routed_tenant_checks_its_anchored_predecessor` | Check 3: the predecessor's audience and lineage pass. Another audience, another lineage, an anchor of another route, and an anchored route missing from the directory each refuse before B |
| `trusted_invocation::tests::cr_i8_2_a_published_route_admits_only_itself` | After publication, for a bootstrap and for a routed tenant: the same route reaches B; another route, which passes checks 1 and 2, refuses `check 3 (published)` |
| `trusted_invocation::tests::cr_i8_2_a_claimed_run_checks_its_route_again` | After the claim: a route at another epoch, and a route that another run published over after qualification, each refuse in `run` with custody held. The journal names the claimed stage at its fence, unclosed, and the slot stays the transfer's |

**Red.** The two CLI tests compile against the pre-change code, and both fail by assertion (`cri82-red-cli.txt`): the pre-change parser answers "argument N is not an option of this command". The four `trusted_invocation` tests cannot compile against the pre-change signatures, because `qualify` and `QualifiedSuffixRunner::new` gain the route. Their red is the R-mutants M1 and M2 below, which restore the pre-change behaviour.

**Mutants** (`mutations-cri82.ps1` over `mutate2.ps1`, in the S5 session files). Each is one exact replacement, restored and hash-checked after its run. The selector is `server::tenant_provisioning`, after a genuine baseline (1114 passed, 1 failed, 1 ignored. The one failure was lane B's `seed::no_readers_authorization::tests::b1_foreign_tenant_lineage_identity_and_target_refuse`: its own `run(&env)` returned `Pending(Unreadable)` from its local staging I/O. It passed in all 16 mutant runs, 5 times out of 5 alone, and in its module's 52-test run. It is a load flake, unrelated to this slice, and I reported it to the coordinator).

| Id | Patch | Killed by |
|---|---|---|
| CR82-M1 | the pre-claim `check_route(..)` in `staged_transfer` removed: the pre-change behaviour | `cr_i8_2_a_staged_run_checks_its_successor_route_before_b`, `cr_i8_2_a_routed_tenant_checks_its_anchored_predecessor`, `cr_i8_2_a_published_route_admits_only_itself` |
| CR82-M2 | the claimed re-check in `run` removed: the pre-change behaviour | `cr_i8_2_a_claimed_run_checks_its_route_again` |
| CR82-M3 | the receipt ignored: `match (None::<&control_state::Receipt>, expected_route)` | published, claimed |
| CR82-M4 | the published route not compared: `if false && (..)` | published, claimed |
| CR82-M4b | the receipt's digest compared, but not the directory record | survived: enforced upstream. `valid_slot` already requires the record's digest, lineage and epoch to be the receipt's |
| CR82-M5 | an anchored route missing from the directory treated as no predecessor | routed |
| CR82-M6 | `tenant: &route.tenant` | staged |
| CR82-M7 | `landed_epoch: route.epoch.unwrap_or(landed_epoch)` | staged, claimed |
| CR82-M8 | `lineage: &format!("{:016x}", route.lineage)` | staged |
| CR82-M9 | `app_resource_id: &target.environment_resource_id` | staged, routed and published, plus `item8_a_qualified_run_claims_exactly_its_verified_stage` and `item8_b_then_g_qualify_a_stage_before_any_claim`: the fixture's route no longer passes |
| CR82-M10 | `binding_generation: route.binding_generation` | staged |
| CR82-M11 | `predecessor: predecessor.filter(\|_\| false)` | routed |
| CR82-M12 | the route read after `connect` | `cli_a_staged_work_decides_its_runner_first_from_its_own_files` |
| CR82-M13 | `file.take(MAX_ROUTE_BYTES as u64)`: the bound off by one | `cli_a_staged_work_decides_its_runner_first_from_its_own_files` |
| CR82-M14 | `SUFFIX[..6]`: the flag optional | `cli_work_takes_a_staged_suffix_runs_flags_together_for_one_transfer` |
| CR82-M15 | an unlanded T refused `operation_terminal` (`ok_or_else(slot_ended)`) | survived the campaign: no row reached it. `item8_a_staged_run_checks_its_transfer_before_b` gained a "T not landed" row, which deletes the phase two's operation record so T reads as never dispatched. Rerun as CR82-M15r, it is killed by that test |

"Staged", "routed", "published" and "claimed" are the four `cr_i8_2_*` tests, in the order of the test table.

**Addition 4, item by item:**
- each derived-field mismatch and URL-rule violation refuses before the staged claim with zero journal writes: the first `trusted_invocation` test (nothing is written, the journal included);
- a routed tenant whose audience or lineage differs from the anchored predecessor refuses: the second;
- the same file twice is idempotent: the first, before publication, and the third, after it;
- a different file on retry never publishes: after publication it refuses before B (the third). Before publication, a different route that passes checks 1-3 still passes them; the retry's K3 plan digest then differs from the retained plan, so the suffix stays Pending. That needs `production::run`, and its test lands there (residual R-CR82-1).

**Residuals.**
- **Addition 5:** the writer's domain, and a bootstrap's audience, are trusted from the operator, as `create`'s route is before its readiness proof. On S8 the harness binds them. The CI child builds the route from the ARM readback of the successor app's `properties.configuration.ingress.fqdn`, and retains the exact bytes create-only in the evidence store before the first `suffix` request. Under amendment 1, a request-mode `suffix` run reads them as `values.successor_route` (P5); no job bakes a route file.
- **R-CR82-1:** pinned in section 16 (D3, `d3_r_cr82_1_another_route_before_publication_never_publishes`). K's resume derives the plan for the route the run is given, so it finds K3's retained plan changed (`closed plan`). The retry is Pending before R is reached: nothing is journaled or published, and custody holds. The first route then publishes.
- **M4b survives:** under a receipt, the directory record's comparison is defence in depth. `Objects::read()`'s `valid_slot` already rejects a document whose record is not the receipt's route.

**Validation**, on batch 57 (`20a7b268`) plus this slice: `cargo fmt --all -- --check` is clean. The selectors `server::tenant_provisioning::trusted_invocation`, `server::tenant_provisioning::admin::tests::transfer_verbs::cli_` and `server::tenant_provisioning::successor_route` give 51 passed. The campaign's `server::tenant_provisioning` baseline is above. The full lib, clippy 1.100, s8-scenarios and node ran on this slice together with section 15's, and are recorded there.

## 15. Lane I: K's and V's views over the claimed invocation (item 8): PB and PC

Item 0 amendment 3 scaffolded K's ABSENT plan inputs (AB1) and V's custody (lane V request 2) as refusing views. The pool wrote both on lane I's briefs. The coordinator did the first pass, and lane I did the final review:
- **PB**, K's view (`absent_inputs.rs`): pool plan b51cd1f7 on revision 1 of the brief (`4b9ae3cb`, `pool-briefs/i8-pb-k-view.md`), result `48f45abc`;
- **PC**, V's view (`suffix_custody.rs`): pool plan ad04dae0, result `cfda9501`.

This slice wires both into `ClaimedInvocation` and deletes the scaffold.

**PB: accepted on static review.**
- It keeps the claimed invocation's two `Arc`s through `NoReadersCampaign`, so K reads the context B's authorizer keeps.
- `roster` is B's `no_reader_roster`, over an `Operations` built on the operations pair's own store and root. So B's same-`Arc` check holds.
- `target_route(startup)` returns the run's frozen route (CR-I8-2) only at `startup.epoch`. Any other epoch is `Changed`.
- `control_generation` and `live_route` read the held control state fresh, and the slot must still hold: the transfer's operation, request digest and kind at L. As the brief rules, a requested cancellation doesn't change K's inputs, so it is not checked here.
- `live_route` needs a published receipt of this operation and request, on a record with no reader that routes writer-only. Before publication it is `Changed`, as K3 expects.
- Every failed read is `Unavailable`. A document that reads as valid but differs is `Changed`.
- Revision 1: `Objects::read()`'s `valid_slot` rejects a foreign receipt operation, a route-digest mismatch and a missing record first, so those read as `Unavailable`. PB keeps the comparisons as defence in depth, and their mutants survive as enforced upstream.
- Evidence (the worker's, on Rust 1.99.1): 13 tests. Killed mutants:
  - a cloned roster store;
  - the epoch skipped;
  - the generation slot skipped or cached;
  - the live slot skipped;
  - a missing receipt, killed once a strengthened case was added;
  - the reader check skipped;
  - the target's binding generation;
  - a read error mapped to `Changed`.

  Survived, as revision 1 expects: the receipt operation, the request digest, and the record's existence and digest.

**PC: accepted on static review.**
- It keeps the same two `Arc`s, without copying either linear grant.
- `live()` checks, each read fresh, any error Pending:
  - `Operations::suffix_holds` on the held grant;
  - the tenant's slot at L is still the transfer's, with no cancellation requested;
  - the retained reservation, `resolve_suffix_reservation` at T's receipt.
- `expected_lifecycle`:
  - the identity must name the held grant's operation, L, attempt, fence and T receipt, and the retained reservation and its generation;
  - the successor is read from the authority pair at T's epoch. Its claim receipt and first head must be exactly the observed startup's, by locator, digest and revision;
  - the nonce is 32 lower-case hex, which `witness::decode` → `AttemptRecord::validate` already requires;
  - the lifecycle is recorded only once it is built.
- `RecordOwnership::check` accepts only a lifecycle this custody returned, under live custody.
- `MembershipOwnership::check(seal)` is section 4's decision-39 check: the held grant's operation, L, fence and T receipt, the successor epoch at T's epoch, then live custody.
- **Ambiguity resolved:** the capacity profile digest. The successor's context takes its measurement from the successor's own membership record, and the measurement profile ID must be the identity's. PC never derives a digest from that ID.
  - **Binding on `production::run`:** the startup adapter's expected `Context` carries the acceptance's capacity digest (`candidate.capacity.file.raw_sha256`). So the membership V reads is one the startup check admitted.
- Evidence (the worker's, on Rust 1.99.1): 13 tests. Seven mutant groups, all killed: identity, startup equality, lifecycle, grant, slot, reservation, and the seal at E or E+1. At integration (`0c71acb9`): fmt and clippy 1.100 clean, `server::tenant_provisioning` 1084 passed, 0 failed, 1 ignored (`pc-validate.txt`).

**Integration.**
- PC's source came in `0c71acb9`, with scaffold `80ac4918`'s two module lines and PB's stub.
- PB r1 is cherry-picked alone as `583d3c76`. Its scaffold, `ffc83489`, has the same module lines and stubs as `80ac4918`, so only PB's two files change.

**The wiring.**
- `ClaimedInvocation::absent_plan_inputs(route)` is `absent_inputs(self, route)`, and `ClaimedInvocation::suffix_custody(observed)` is `held_custody(self, observed)`. Section 3 is amended.
  - `route` is the runner's one decoded successor route (section 14).
  - `observed` is the successor startup the driver observed in this run.
- The scaffold is deleted: `Unwired`, `UNWIRED` and `UNWIRED_CUSTODY`. So are its pins, `amendment3_k_absent_plan_inputs_refuse_until_item_8` and `amendment3_v_suffix_custody_refuses_until_item_8`. Item 0's A3-M26 and A3-M27 mutated that scaffold, so they no longer apply.
- PB's and PC's `#![cfg_attr(not(test), allow(dead_code))]` are removed, because the accessors reach them. `trusted_invocation.rs` keeps its module-level `allow(dead_code)` until `production::run` calls the accessors.
- PC's test world now builds its custody through the accessor (`World::custody`). So PC's positive tests also pin that the accessor hands `held_custody` the observed startup unchanged.

**Tests** (in `server::tenant_provisioning`):

| Test | Pins |
|---|---|
| `trusted_invocation::tests::item8_k_absent_plan_inputs_are_the_claimed_invocations` | Replaces the K scaffold pin. Through the accessor: `target_route` is the run's route at its epoch, and `Changed` one epoch above. `control_generation` is the held control state's generation. `live_route` is `Changed`, because nothing is published |
| `trusted_invocation::tests::item8_v_suffix_custody_is_the_claimed_invocations` | Replaces the V scaffold pin. Through the accessor: a lifecycle the custody never returned is `Changed`. The held grant's seal at T's epoch passes under live custody. A seal one epoch above is `Changed` |
| `suffix_custody::tests` (13) | PC's, now through the accessor |
| `absent_inputs::tests` (13) | PB's, unchanged |

**Red.** The two new tests cannot compile against the pre-change accessors, because each gains an argument. Their red is VW-R1 and VW-R2 below, which restore the pre-change refusals.

**Mutants** (`mutations-views.ps1` over `mutate2.ps1`, in the S5 session files; results in `views-mutants.txt`). Each is one exact replacement in `trusted_invocation.rs`, restored and hash-checked after its run. The selectors are `server::tenant_provisioning::trusted_invocation`, `server::tenant_provisioning::absent_inputs` and `server::tenant_provisioning::suffix_custody`, which hold every caller of the two accessors and of `held_custody`. The baseline is 51 passed, 0 failed.

| Id | Patch | Killed by |
|---|---|---|
| VW-R1 | `absent_plan_inputs` returns a local view whose four inputs refuse `Unavailable`: the pre-change behaviour | `item8_k_absent_plan_inputs_are_the_claimed_invocations` |
| VW-R2 | `suffix_custody` returns a local custody whose three checks refuse `Missing`: the pre-change behaviour | `item8_v_suffix_custody_is_the_claimed_invocations`, and 11 of PC's 13 tests |
| VW-M1 | K is handed the route at `epoch + 1` | `item8_k_absent_plan_inputs_are_the_claimed_invocations` |
| VW-M2 | V is handed the observed startup without its first head | 10 of PC's tests, through `World::custody`. The item 8 V test alone cannot kill it: it never builds a lifecycle, the only use of `observed` |

**Validation**, of `61413e01`: batch 57 (`20a7b268`), CR-I8-2 (`31397d24`, section 14), PB r1 (`583d3c76`) and this slice. It covers section 14's slice too:
- `cargo fmt --all -- --check`: clean;
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed;
- `cargo test --locked --features server --lib --no-fail-fast`: 4177 passed, 0 failed, 13 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

## 16. Lane I: `production::run` (item 8)

Item 0 froze `Operations::suffix_context` and `production::run` as stubs that refuse `qualification_missing`. This section wires both, and the runner that calls them, in two sub-slices: D1, the identity context; D2, the ports, the take-overs and the runner. D3 follows S2's offline world (`tenant_provisioning/suffix_world.rs`, pre-registered in `4383e663`): the end-to-end and interleaving tests through the real ports.

**D1: the identity context.**
- `Operations::suffix_context(intent, landed, reservation, qualification)` returns E5's `IdentityContext`:
  - `reservation_id` and `reservation_generation`: the reservation T ran under (`resolve_suffix_reservation`, section 7);
  - `measurement_profile`: G's `measurement_profile()`;
  - `context_digest`: the SHA-256 of the JSON encoding of the successor's expected startup context, `startup_context` below.
- `suffix_context::startup_context(intent, landed, qualification)` is that context, S2's `image_quarantine::Context`:
  - `writer_profile`: `disposable-v1`;
  - `incarnation`, `scope` and `lineage`: those of T's record;
  - `store_prefix`: the transfer target's `authority_prefix`;
  - `measurement`: G's verified measurement.

  It is exactly the context a disposable-v1 attempt registers before `register_member` (`writer_authority/disposable.rs`). There `store_prefix` is the archive target's prefix, which every invocation binds to the transfer target's `authority_prefix`: `claimed_shared` checks it, and so do `reader_inputs.rs` and the closure adapter. The startup adapter requires the successor's registered context to equal it (`registered.context != self.context`), so the identity binds the one context S admits.
- T must be this transfer's: its operation, at the target's L, over the target's installation, scope and lineage. Otherwise it is 409 `operation_state_invalid`.
- **G's amendment.** S5 is G's accountable lane (section 2). `VerifiedSuffixQualification` now keeps the verified capacity file's measurement (`CapacityFile::measurement`): its `measurement_profile_id`, and its raw SHA-256 as `capacity_profile_digest`. `verify` sets it.
  - `measurement_profile()` reads its ID, and `measurement()` returns it;
  - `for_test` takes a `MeasurementProfile`. Section 3 is amended.
  - This settles section 15's binding on `production::run`: the expected context's capacity digest is that of the capacity file G verified.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::item8_the_identity_context_is_ts_reservation_and_gs_measurement` | Every field. `startup_context` is the expected `Context`. The digest is the SHA-256 of its JSON. Another capacity digest gives another digest. Another operation, L, installation, scope or lineage refuses 409 `operation_state_invalid` |
| `suffix::qualification::tests::positive_publish_read_verify_and_exact_retry` (extended) | `verified.measurement()` is `measured-s8` with the accepted capacity file's raw SHA-256 |

**D1 red.** Before D1, `suffix_context` refused `qualification_missing`, so the identity test panicked on that `Err` (`d1-red.txt`).

**D1 mutants** (`mutations-d1.ps1` over `mutate2.ps1`, results in `d1-mutants.txt`). Each is one exact replacement, restored and hash-checked after its run.
- They ran on `4383e663` plus the D1 working tree.
- The selectors are `server::tenant_provisioning::trusted_invocation` and `suffix::qualification`, which hold every caller of `suffix_context`, `startup_context` and G's measurement. The baseline is 53 passed, 0 failed.
- The D1 code then moved unchanged, by fast-forwards, onto batch 58 (`b16c099f`) and batch 59 (`85ac50c8`), where these selectors pass again (section 16's validation).

| Id | Patch | Killed by |
|---|---|---|
| D1-R1 | `suffix_context` returns the pre-change refusal | the identity test |
| D1-M1 | the expected context's measurement has no capacity digest | the identity test |
| D1-M2 | the expected context has no measurement | the identity test |
| D1-M3 | the reservation generation plus one | the identity test |
| D1-M4 | the reservation ID taken from the operation | the identity test |
| D1-M5 | the digest taken over the context without its measurement | the identity test |
| D1-M6 | `store_prefix` from the authority store ID. The first run hit a locked test executable (LNK1104); the rerun is recorded | the identity test |
| D1-M7 | `incarnation` from the scope | the identity test |
| D1-M8 to D1-M12 | one T check removed each: operation, L, installation, scope, lineage | the identity test, at that check's row |
| G-M1 | G's `verify` drops the capacity digest: the pre-change G | `positive_publish_read_verify_and_exact_retry` |
| G-M2 | `measurement_profile()` reads the capacity digest | `positive_publish_read_verify_and_exact_retry` and the identity test |

**D2: the ports, the take-overs and the runner.**

`production::run(ops, claimed, context, startup, qualification, route)` (section 3 is amended) runs in this order:
1. `startup` must be the context `context` binds (the SHA-256 of its JSON is `context_digest`), carrying G's verified measurement. Otherwise it is 409 `operation_state_invalid`, before any port exists.
2. It builds `ProductionPorts` (below).
3. Unless cancellation was requested, it installs every resource fence before E5 dispatches anything (I1):
   - R's guard take-over (`Guards::take_over_suffix`);
   - then R's control-state take-over (`Objects::take_over_suffix`, at the invocation's clock).

   A cancelled suffix installs neither. The control state refuses a cancelled slot's fence, and under cancellation the driver only settles.
4. It runs E5's driver (`run_suffix`) and returns its `SuffixResult`. Pending keeps custody, and only E5's resolved completion reaches E6.

`ProductionPorts<'a>` builds one adapter per port over the claimed invocation:
- **Handoff (R):** `HandoffAdapter` over the guard beside the authority pair's record (`Guards::new(authority store, authority prefix)`), for the binding's tenant. It is fenced at the grant's `ResourceOwner`.
- **Route (R):** `RouteAdapter` over the held control state (`Held::shared_objects`; `Held` now keeps an `Arc<Objects>`). It is fenced at the same owner, toward the frozen route (CR-I8-2), with the plan digest below.
  - Both of R's adapters take the grant's live journal check, `Operations::suffix_holds` over the held grant, as their owner check.
- **Startup (S):** `StartupAdapter` over:
  - the invocation's sets, and its archive target, decoded from the bytes `connect` read;
  - the transfer target's authority store;
  - the expected `startup` context;
  - E+1's attempt membership (`MembershipClaimHistory` at T's epoch).
- **Admission (A):** S3's `Adapter` over T's record, at the route's binding generation. That is addition 3's one value, which CR-I8-2 checks against `ROUTE_BINDING_GENERATION`.
- **Closure (K):** `Replay`, built when E5 first binds it.
  - It verifies the successor's strict enrollment at T's record and the route's binding generation, as A does.
  - It binds the closure to that enrollment's epoch, writer, nonce and memory-binding generation, to the identity's operation and L, and to the seed's ABSENT authorization the held transfer names. That authorization comes from `NoReadersCampaign::no_readers_authorization`, which is B's loader as B's roster reads it.
  - It wraps K's `ClosureAdapter::verified(..)` with PB's absent inputs and B's authorizer.
  - Every later call requires that binding. Before E5 binds one, they are `Changed`.
- **Classification (V):** `Classification`, built when E5 first reaches it, over the startup E5 bound K to:
  - E's membership in the authority pair (`Membership::open` at the successor's epoch minus one);
  - PC's custody of that startup;
  - the invocation's clock, as the seal time.

  Before a startup is bound, it is Pending.
- **Plan digest (R's `PlanDigest`):** for every route read and publication:
  - It re-reads S's startup and A's first head and admission, fresh.
  - It resumes K3 under E5's own owner: the driver's `owner`, the SHA-256 of the identity's operation and attempt, at the grant's fence.
  - The plan's proof must be the digest E5 derives from that startup, admission and K3 checkpoint. The plan's route must be K3's planned route: its digest, generation and binding generation.
  - It then returns K3's retained plan digest.
  - D2 made a pending or unresolved read a 503 refusal. D3 amends this (L4): the error is E5's `PortError`, so such a read keeps the suffix Pending, and a refusal stays itself.

The runner, `QualifiedSuffixRunner::run`, after `claimed_shared` and CR-I8-2's second check:
- resolves the reservation T ran under (`resolve_suffix_reservation` over the phase-two journal at T's receipt);
- then `suffix_context` and `startup_context`;
- then `production::run`.

`trusted_invocation.rs` drops its module-level `allow(dead_code)`. `production::run` reaches every accessor, and clippy finds nothing dead.

| Test (`server::tenant_provisioning::trusted_invocation::tests`) | Pins |
|---|---|
| `item8_a_qualified_run_claims_exactly_its_verified_stage` (amended) | It now runs over `World::over`: T moved the invocation's own authority pair, so its guard and record are where a production run finds them. The claimed stage runs E5 and is `Pending("suffix evidence pending")`, with custody held, where the scaffold refused |
| `item8_a_qualified_run_fences_its_resources_then_drives_e5` | For two successive stages, each run: is Pending; leaves the guard `write_enabled`, with that stage's owner; leaves the control state's `suffix_fences` exactly that stage's owner; has E5 journal `LandedBound` then `HandoffConfirmed` for the stage; keeps the slot reserved, with no terminal (I3, for Pending at the startup port) |
| `item8_a_cancelled_suffix_installs_no_fence_and_only_settles` | A cancelled grant, which the adopting claim takes: the run is Pending, and the guard and the control state are unchanged |
| `item8_the_production_run_needs_the_startup_context_its_identity_binds` | Another startup context, or another measurement: 409 `operation_state_invalid`, with nothing written |

**D2 red.** The first three tests failed on the pre-D2 runner, which refused `qualification_missing` ("the production suffix runner is not implemented yet"); see `d2-red.txt`. The fourth needs `run`'s new signature, so its red is D2-M4 and D2-M5.

**D2 mutants** (`mutations-d2.ps1` over `mutate2.ps1`, results in `d2-mutants.txt`). They ran on `85ac50c8` plus the working tree. The selectors are `server::tenant_provisioning::trusted_invocation` (with PD's `connect_tests`) and `suffix::production`, which hold every caller of `production::run` and of the runner's `run`. The baseline is 38 passed, 0 failed.

| Id | Patch | Killed by |
|---|---|---|
| D2-R1 | The runner refuses `qualification_missing` after its route check: the pre-change behaviour | the claims, fences and cancelled tests |
| D2-M1 | I1: the guard take-over skipped. The handoff then finds no suffix owner | the fences and claims tests |
| D2-M2 | I1: the control-state take-over skipped | the fences test |
| D2-M3 | The take-overs run under cancellation | the cancelled test |
| D2-M4 | The startup context's digest check skipped | the context test |
| D2-M5 | The measurement check weakened to presence | the context test |
| D2-M6 | The guard read beside another prefix than the authority pair's | the fences and claims tests |
| D2-M7 | The fences name another owner: the grant's fence plus one | the fences test |
| D2-M8 | The runner hands `production::run` another startup context than its identity binds | the claims, fences and cancelled tests |

The tests are named by their middle words: the claims test is `item8_a_qualified_run_claims_exactly_its_verified_stage`, the fences test `item8_a_qualified_run_fences_its_resources_then_drives_e5`, the cancelled test `item8_a_cancelled_suffix_installs_no_fence_and_only_settles`, and the context test `item8_the_production_run_needs_the_startup_context_its_identity_binds`.

**Not yet killable: D3.** Without a world where a successor claimed, was admitted and enrolled, these parts are reached by no test. D3 covers them over S2's world:
- `Replay`'s enrollment and binding;
- the plan digest's checks;
- V's lazy construction;
- `no_readers_authorization`;
- mutants I2 and I4-I7, A3, R-CR82-1, and the interleavings (section 1 rule 5).

**Validation**, of `ec0e1872`: HA `85ac50c8` (batch 59) plus D1 and D2:
- `cargo fmt --all -- --check`: clean;
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed;
- `cargo test --locked --features server --lib --no-fail-fast`: 4268 passed, 0 failed, 17 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

**D3: `production::run` end to end over S2's world.**

S2's offline world (`tenant_provisioning/suffix_world.rs`, `43786eae`, in HA since batch 61) holds a started successor at E+1:
- its claim, its first head and its admission at `ROUTE_BINDING_GENERATION`;
- its strict enrollment, and B's seed authorization;
- E's membership, open, with one predecessor member on `predecessor-volume`;
- nothing sealed, and no P2a capacity record.

`World::claimed(attempt)` takes the transfer over at the next fence, with its own live C4 packet.

D3's tests are `tenant_provisioning/suffix_context_tests.rs`, mounted in `suffix_context.rs` beside the world, which is private there. Each test resolves the identity context and the expected startup context as the runner does:
- `resolve_suffix_reservation`, `suffix_context` and `startup_context`;
- under G's measurement of the successor's registered context (`for_test`).

It then calls `production::run`. Faults and hooks sit in the fake stores, at the real backends' store calls. They are armed relative to E5's sixth event, ReaderPlanPrepared, which follows the driver's admission read and K3's begin, and precedes R's route read.

**Where a run ends.** V classifies E's one volume as Pending, with one reason: producer 4, "no exact root observation". So every run in this world ends at PendingClassification, and E5's completion is out of `production::run`'s reach here. I4-I7 stay pinned at E6:
- `suffix_seal_tests::dd009_e6_*`;
- `transfer_composition::dd009_compose_a_driver_completion_ends_the_transfer_through_work`;
- `transfer_verbs::dd009_e6_work_finishes_a_sealed_suffix_with_no_claim_and_no_t` and `dd009_the_end_never_releases_a_guard_another_operation_holds`.

| Test (`server::tenant_provisioning::suffix_context::tests`) | Pins |
|---|---|
| `d3_a_qualified_run_drives_e5_from_t_to_classification` | E5 journals the ten events from LandedBound to PendingClassification over every production port. The run is Pending, with custody (I3): the slot is the transfer's reservation, nothing is terminal, the guard is `write_enabled` under the grant's owner, and the control state's one suffix fence is the grant's. R published exactly the frozen route. V's one round is E's volume. V sealed E's membership under the grant: its operation and fence, the successor's epoch, and the invocation's clock. The one reason is producer 4's |
| `d3_a_rerun_resumes_without_new_effects` | The same invocation again appends nothing, and leaves the control state and the guard as they were. L2: K3's ledger is the grant's (E5's owner at the grant's fence), and the rerun keeps its bytes |
| `d3_a_takeover_fences_the_previous_attempt_out` | Rule 5, two resumers. A second claim at the next fence fences the guard and the control state under its owner, takes K3's ledger over, and resumes K3's plan to the same classification. The fenced first attempt then refuses 409 and writes nothing: no journal, control-state, guard or K3 write |
| `d3_a_raced_cancellation_before_the_first_run_only_settles` | Rule 5, cancel, before any run. The settler installs no fence, journals observations only, and dispatches no handoff, plan or route. It is Pending, with the guard and the control state as they were and nothing published or terminal. L3: no K3 ledger exists |
| `d3_a_raced_cancellation_after_the_plan_never_publishes` | Rule 5, cancel, after K3 prepared the first attempt's plan and its publication was not applied. The settler never publishes and journals observations only. The guard and the control state's fence stay the first attempt's. L3: K3's ledger keeps its bytes and its revision |
| `d3_an_unknown_publication_is_read_back_or_left_unresolved` | Rule 5, unknown, at R's control-state compare-and-swap. Applied: R reads it back within the run, which goes on to V's classification. Not applied: `suffix effect unresolved`, with no RouteObserved, nothing published and custody held; the next run publishes it |
| `d3_r_cr82_1_another_route_before_publication_never_publishes` | Residual R-CR82-1 (section 14). Before publication, another route that passes checks 1-3 is Pending: K's resume derives the plan for the route the run is given, so it finds K3's retained plan changed before R is reached. Nothing is journaled or published, K3's ledger is still the grant's, and custody holds. The first route then publishes |
| `d3_a3_a_resumed_run_reads_its_admission_again` | A3. With the admission record gone, a resumed run is Pending and appends nothing; custody holds |
| `d3_the_plan_digest_rereads_the_admission` | R's plan digest reads A again. The admission vanishes just before ReaderPlanPrepared: R's route read is Pending, nothing is published or observed, and custody holds |
| `d3_the_plan_digest_needs_the_proof_of_the_fresh_admission` | The plan's proof is the fresh admission's. The same bytes at a new revision make it stale: Pending, with nothing published or observed |
| `d3_i2_an_unstarted_successor_waits_without_reentering_the_prefix` | I2. An unstarted successor is Pending at S's claim, after LandedBound and HandoffConfirmed. Those two events are the only objects created: no reservation, T or phase-two record, and no authority, archive or evidence object |
| `d3_l5_only_a_definitive_refusal_is_visible_at_warn` | L5, end to end, through the lib test binary's log capture (`test_globals::logged`). With B's seed authorization gone, B refuses it (`MissingAuthorization`): the run is Pending at K's binding, with custody, and E5 logs exactly one warn, `(Invalid) … is refused (MissingAuthorization)`. With one unknown read of it: no warn, a debug `(Unreadable)`, and the next run reaches V's classification |

Lane I's unit tests for L1, L4 and L5:

| Test | Pins |
|---|---|
| `trusted_invocation::tests::item8_the_production_run_needs_the_startup_context_its_identity_binds` (a third row) | L1: a context that names another measurement profile refuses 409 `operation_state_invalid`, with nothing written |
| `suffix::route_adapter::tests::route_target_is_frozen_and_requires_current_authentic_plan_evidence` (amended) | L4: a Pending plan digest stays Pending for both publish and read, with no write; a refusal stays a refusal |
| `suffix::production::tests::item8_enrollment_refusals_are_pending_in_their_own_category` | L5: stale is `Changed`; a 503, or an unread claim or first-head receipt, is `Unreadable`; every other refusal is `Invalid`. Each is Pending, and its subject names the code |
| `trusted_invocation::tests::item8_b_refusals_are_pending_in_their_own_category` | L5: B's refused or unsupported is `Invalid`, changed is `Changed`, and readback or unreadable is `Unreadable`. Each is Pending |

**S3's review of D1 and D2 (L1-L5), resolved.** The coordinator ruled that L1, L3 and L5 are fixed red-first in D3, and left L2 and L4 to lane I.
- **L1, fixed.** `run` also refuses 409 `operation_state_invalid`, before any port, when `context.measurement_profile` is not G's `measurement_profile()`. PC's custody compares the successor's profile with the identity's, so such a run was Pending on every attempt.
- **L2, documented and pinned.** K's `resume` runs `Backend::take_over(owner)`, which commits K3's ledger even for the same owner: the same bytes at a new revision. So E5's resume and R's plan digest (each route read and publication) write K3. These writes are:
  - fenced: `take_over` refuses an owner that does not follow (`closure takeover fence`; K's `takeover_rejects_paused_absent_append_at_store_cas` and `held_owner_not_last_installed_owner_controls_finish_and_supersede`), and S7a's R1 hook `k3_takeover_after_the_final_owner_check_refuses_the_stale_commit` (`ccd91d2c`, batch 63) pins the commit after the final owner check;
  - idempotent: the same owner writes the same bytes;
  - never an effect: a failed commit is K's Pending.

  A read-only K3 view would need an accessor in K's lane (`closure::encode` is private to `reader_apply::closure`). The rerun, takeover, cancel and R-CR82-1 tests pin the behaviour.
- **L3: not reachable through E5, and pinned with a further layer.** Every run binds K before it resumes K. K's binding plans through B's roster (PB's `roster`, B's `no_reader_roster`). B's `live_transfer` refuses a cancelled grant twice:
  - `suffix_holds` refuses the claim-time grant (`uncancelled`);
  - the live slot must have `cancellation_requested: false` ("Transfer slot, L or cancellation changed").

  So a cancelled grant is Pending at K's binding, and K3 is never created or committed. The two cancel tests pin this.
  - `Replay::resume` also refuses under the claim's cancellation (`Changed`, "K: the operation is cancelled"), and R's plan digest resumes through it. This layer does not depend on B's roster.
  - D3-L3 removes the new layer and survives. So does D3-L3d, which also removes the live slot's check, because the claim-time check holds. D3-L3e removes all three, and both cancel tests kill it.
  - No settlement is lost, because a cancelled grant meets K3 absent or Prepared, never Drained or Closed:
    - K drains only after R published the route;
    - R never publishes a slot whose cancellation was requested;
    - the slot refuses a cancellation once the route is activated.

    E5 begins, supersedes and finishes only after `acting` or an observed route.
- **L4, fixed.** R's `PlanDigest` returns E5's `PortError` (section 3 is amended). A Pending from `Fresh::digest` reaches E5 as Pending, so the run is `Ok(Pending)`, never `Err(503 suffix_evidence_pending)`. `refusal` no longer wraps the plan digest.
- **L5, fixed.** The contract's Pending categories are closed (`contract.rs`, `category_valid`: Missing, Unreadable, Invalid, Changed, Persistence and Capacity), and a journaled reason with any other category fails to decode. So a definitive refusal is `Invalid`, as K's own and `EpochMembership`'s are, and never `Unreadable`:
  - B (`authorization_pending`, section 3 is amended): refused or unsupported is `Invalid`, where unsupported was `Unreadable`;
  - the enrollment (`enrollment_pending`): stale is `Changed`; a 503, or `reader_enrollment_unproven` with "… receipt unavailable", is `Unreadable`; every other refusal is `Invalid`. Before, every refusal but stale was `Invalid`, transient reads included;
  - E5's `outcome` (S5's lane) logs an `Invalid` Pending at warn, and every other Pending at debug. Custody is kept either way;
  - `EpochMembership` is unchanged: `Membership::open` does no I/O, so its `Invalid` is exact.

  The enrollment's two receipt cases are matched by message. **CR-D3-1**, to `reader_apply::enrollment`'s owner: give an unreadable claim or first-head receipt a 503, or a code of its own, so lane I can drop the message match.
  **R-D3-1: CR-D3-1 is deferred past the campaign.** K's lane is closed, so the coordinator gave lane I both ends of CR-D3-1 (2026-12-05). `enrollment.rs` maps every error of each receipt read to one message: `map_err(|_| unproven("claim receipt unavailable"))` (line 127) and "first-head receipt unavailable" (line 170), so NotFound and a transient read look the same. Splitting them needs K's file and K's tests. Until then, lane I keeps the message match. It decides only a Pending's category, `Unreadable` rather than `Invalid`, and so its log level; custody holds either way. The cost is visibility: a receipt that is gone for good waits at debug, not warn.

**D3 reds.**
- L4: before the change, both plan-digest tests panicked on `Err(ApiError { status: 503, code: "suffix_evidence_pending", … })`, with "Missing: …/admission.json" and "Changed: the route plan is not fresh startup, admission and K3 evidence" (`d3-red-plandigest.txt`). D3-L4 restores that effect.
- L1 and L5: the mutants D3-L1, D3-L5a, D3-L5c and D3-L5f restore the pre-change behaviour, and the tests above fail on them.
- L3 has no red. S3's write was not reachable through E5 before D3 (see L3 above), and D3-L3, which removes only the new layer, survives. D3-L3e removes all three checks, and both cancel tests kill it.
- The other D3 tests passed on D2's code. They cover what D2 left unkillable, and their evidence is the mutants they kill.

**D3 mutants** (`mutations-d3.ps1`, `double-d3.ps1` and `triple-d3.ps1` over `mutate2.ps1`, in the S5 session files; results in `d3-mutants.txt`). Each is one exact, unique replacement, except D3-L3d's two and D3-L3e's three, restored and hash-checked after its run. They ran on `b74e4a95` (HA `4e15010a` plus D3). The selectors are `server::tenant_provisioning::suffix_context`, `server::tenant_provisioning::trusted_invocation` and `lifecycle::suffix::`. The baseline is 171 passed, 0 failed, 1 ignored.

| Id | Patch | Killed by |
|---|---|---|
| D3-L1 | `run` no longer binds the context's measurement profile (L1; D2-M9) | the context test |
| D3-L3 | `Replay::resume`'s cancellation guard removed (the new layer) | survives: B's roster refuses first (see below) |
| D3-L3b | R's plan digest resumes K's adapter directly, past the guard | survives: the same reason |
| D3-L3d | The guard and `live_transfer`'s live-slot check (`cancellation_requested: false`) removed | survives: `suffix_holds` refuses the claim-time grant |
| D3-L3e | Every check removed: the guard, the live-slot check, and `suffix_holds`' `uncancelled(owned)` | both cancel tests |
| D3-L4 | R refuses a Pending plan digest as 503 `suffix_evidence_pending` (L4's pre-change effect) | R's `route_target_is_frozen_and_requires_current_authentic_plan_evidence`, and both plan-digest tests |
| D3-L5a | Every enrollment refusal but stale is `Invalid` (L5's pre-change mapping) | the enrollment mapping test |
| D3-L5b | An enrollment receipt it could not read is `Invalid` | the enrollment mapping test |
| D3-L5c | B's unsupported authorization is `Unreadable` (L5's pre-change mapping) | the B mapping test |
| D3-L5d | B's refused authorization is `Unreadable` | the B mapping test and the L5 test |
| D3-L5e | B's changed authorization is `Unreadable` | the B mapping test |
| D3-L5f | E5 logs an `Invalid` Pending at debug, like a wait | the L5 test |
| D3-M1 | R's plan digest resumes K3 under another owner: the grant's fence plus one | the end-to-end, rerun, takeover, unknown-publication, R-CR82-1 and L5 tests |
| D3-M2 | R's plan digest no longer checks the plan's proof against the fresh evidence | the proof test |
| D3-M3 | R's plan digest no longer checks the plan's route against K3's planned route | survives (see below) |
| D3-M4 | K's binding names another operation | the nine D3 tests whose run passes K's binding: the end-to-end, rerun, takeover, cancel-after-the-plan, unknown-publication, R-CR82-1, both plan-digest and L5 tests |
| D3-M5 | K's adapter is built without the ABSENT plan inputs | the same nine |
| D3-M6 | K's adapter is built without B's no-readers authorizer | the same nine but the rerun test |
| D3-M7 | K's replay doesn't record the startup E5 bound, so V never builds | the end-to-end, takeover, unknown-publication, R-CR82-1 and L5 tests |
| D3-M8 | V classifies the successor's own membership, not E's | the end-to-end, takeover, unknown-publication, R-CR82-1 and L5 tests |
| D3-M9 | K's enrollment check is given no lifecycle record, not T's | survived D3; FU-D3-1's `d3_k_binds_only_a_successor_enrolled_at_ts_record` kills it (section 17) |
| D3-M10 | The enrollment mapping keeps every refusal `Changed` | the enrollment mapping test |

The tests are named by their middle words: the context test is `trusted_invocation::tests::item8_the_production_run_needs_the_startup_context_its_identity_binds`, the enrollment mapping test `suffix::production::tests::item8_enrollment_refusals_are_pending_in_their_own_category`, the B mapping test `trusted_invocation::tests::item8_b_refusals_are_pending_in_their_own_category`, and the rest are section 16's D3 tests above.

**What survives, and why.**
- **D3-L3, D3-L3b and D3-L3d** are unreachable. K binds before it resumes, and K's binding plans through B's roster, whose `live_transfer` refuses a cancelled grant at its claim-time check even without its live-slot check. So no run under a cancelled grant reaches `resume`. D3-L3e shows that the cancel tests catch the loss of all three.
- **D3-M3** is masked. A plan whose route is not K3's planned route never reaches the plan digest: E5's `route_plan` compares the plan with the route it was given, and R's `validate` and `target` compare that route with the frozen one. The check stays, as defense in depth for a caller other than E5.
- **D3-M9 is a coverage gap, not an equivalent.** K's own tests pin the check that `Expect.lifecycle` turns on: `enrollment.rs`, cases `lifecycle`, `lifecycle-epoch` and `lifecycle-base`. D3-M9 removes only lane I's passing of T's record. In S2's world, the successor's attempt is T's record's by construction, so no D3 test can tell. Killing it needs an enrolled successor whose attempt's revision, epoch or base differs from T's record. That is a follow-up for S2's world (**FU-D3-1**), and section 17's FU-D3-1 test now kills it over S2's `World::rewritten()`.

**D3 validation**, of `b74e4a95` (HA `4e15010a` plus D3), with this record:
- `cargo fmt --all -- --check`: clean;
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed;
- `cargo test --locked --features server --lib --no-fail-fast`: 4290 passed, 0 failed, 17 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

## 17. Lane I: P5, G's live readers (decision 41)

**The split.** The coordinator approved it on 2026-12-05, as lane I proposed. G's `LiveBindings` over the invocation (section 12) delegate each live reader to a file of its own, mounted in `trusted_invocation.rs` with `#[path]`. Each file and its tests are its owner's. Lane I reviews and integrates them.

| File | Owner | Readers | Delegates to |
|---|---|---|---|
| `trusted_invocation_live_s2.rs` | S2 | `runtime`, `capacity_file`, `verify_capacity` | P2's `d9_readers::{runtime, capacity}` (`dd009-s2-d9-readers.md`, "P5's delegations") |
| `trusted_invocation_live_s3.rs` | S3 | `acceptance_provenance`, `verify_prerequisite`, `verify_wp_b1` | P4's `d9_readers::{provenance, prerequisite, wp_b1}` (`dd009-s3-d9-p4.md`, "What P5 passes") |
| `trusted_invocation_live_s7.rs` | the pool, on lane I's brief; S7a reviews | `verify_s7` | P3's `d9_readers::s7::verify_s7_result` |
| `trusted_invocation.rs` | lane I | `authorize`, `verify_target`, `artifact`, `now_unix_ms`, `trusted_binding`, `operations_store` | P1's `authorize` and `controls` |

- Each owner's tests go in `trusted_invocation_live_<owner>_tests.rs`, mounted from the owner's file with `#[cfg(test)] #[path = "..."] mod tests;`, so no owner edits another's file or lane I's.
- **Landing.** Section 13's sequencing condition is met: `production::run` is wired (D1 and D2, batch 61). While the compiled W1b was a draft, G refused every candidate at `authorize`, so each owner's file landed when it was ready, behind that refusal: S3's and S7's in batch 67, and S2's in batch 68 (`e5afb5f9`). The approved W1b removes that cover: a candidate that passes `authorize` reaches every later reader, so each reader's own checks refuse evidence that doesn't verify, and G refuses a candidate unless a published acceptance verifies against every reader. The approval itself passes no gate.

**The skeleton** moves each reader verbatim into its owner's file. Each still refuses `qualification_missing`, naming its input. It adds what the owners read:
- **G's call point.** P2's `CallPoint`: Publication (mode (a) while S2's guard holds, else (b)) or Work ((b) only). An invocation is at `work`'s call point, with no retained capacity file, until d9-accept's assembler calls `at_publication(candidate.capacity.file)`. `call_point()` and `retained_capacity()` read it. Mode (a) needs the candidate's retained file, so the default fails closed: an invocation that skips `at_publication` reads less, never more.
- **The compiled W1b.** `acceptor_policy()` is P1's `parse_acceptor_policy` over the bytes this binary was built with. Its `locators` name the evidence objects the live readers read (`image_receipt`, `request_prefix`), and its `s7` and `capabilities` sections are P3's and P4's expectations.
- **G's evidence reader, `read_evidence(artifact, max)`** (decision 41 W2). It applies `artifact()`'s content-address, retention-revision, length and SHA-256 checks at the caller's bound, through the evidence pair, and refuses `qualification_missing` as `artifact()` does.
  - It is capped at the raw job log's 64 MiB (P3's `MAX_LOG`), and it doesn't check the media type: P3's and P4's raw logs are `text/plain` (`dd009-d9-v1-p3.md`, `dd009-s8-s7-provenance.md`). `artifact()` is `read_evidence` at G's 1 MiB, unchanged.
  - P3's `verify_s7_result` and P4's `verify_prerequisite` take it as their `read`: `&|artifact, max| invocation.read_evidence(artifact, max)`.
  - PE's `drv_request::read_artifact` is W6's request-artifact reader. It keeps its JSON-only media type and its `drv_request_*` codes, so it is not G's evidence reader.
- **The clamp** (the coordinator's ruling on PE's `read_artifact`). Its `max` was clamped to the request fields' 1 MiB, `1..=max.min(MAX_ARTIFACT_BYTES)`. It is now `1..=max`. W6's request forms still pass their own bounds (1 MiB, and 16 KiB for `successor_route`), so nothing they accept changes.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::p5_an_invocation_is_at_works_call_point_until_publication` | An invocation is at Work with no retained capacity file. `at_publication(r)` moves it to Publication, offering `r`. The compiled W1b parses, and its locators are `requests/v1/` and `receipts/v1/image.json` |
| `trusted_invocation::tests::p5_g_reads_evidence_within_the_callers_bound` | A `text/plain` log of 1 MiB + 1 reads at 64 MiB. G's `artifact()`, a 1 MiB read, and a read above 64 MiB each refuse `qualification_missing`, naming the check. At 1 MiB, `read_evidence` is `artifact()` |
| `drv_request::tests::artifact_reader_reads_up_to_its_own_bound` | An artifact of 1 MiB + 1 reads at `max` = 64 MiB with one bounded GET; at 1 MiB it refuses `drv_request_invalid` before any GET |

**Reds.**
- The clamp: before the fix, `artifact_reader_reads_up_to_its_own_bound` failed on `drv_request_invalid` "artifact reference has invalid form" at `max` = 64 MiB (`p5-red-clamp.txt`).
- `read_evidence`: written first with the pre-change behaviour, every evidence read at G's 1 MiB, `p5_g_reads_evidence_within_the_callers_bound` failed on `qualification_missing` "reference is not a bounded content address" (`p5-red-evidence.txt`).
- The call point: its test passed on its first run; its evidence is mutants P5-M1 to P5-M3.

**Mutants** (`mutations-p5.ps1` over `mutate2.ps1`, in the S5 session files; results in `p5-mutants.txt`). Each is one exact, unique replacement, restored and hash-checked after its run, on the skeleton's first commit (`b69a4310` here; built as `1a3ad39e`). The selectors are `server::tenant_provisioning::drv_request`, `server::tenant_provisioning::trusted_invocation` and `server::tenant_provisioning::d9_accept`, with a baseline of 102 passed, 0 failed. All seven are killed.

| Id | Patch | Killed by |
|---|---|---|
| P5-C1 | The clamp restored: `1..=max.min(MAX_ARTIFACT_BYTES)` | `artifact_reader_reads_up_to_its_own_bound` |
| P5-E1 | `read_evidence` at G's 1 MiB whatever the caller's bound: `1..=max.min(MAX_ARTIFACT)` | the evidence test |
| P5-E2 | No cap at the log's bound: `if false && max > MAX_EVIDENCE` | the evidence test |
| P5-E3 | G's `artifact()` reads at the log's 64 MiB | the evidence test, and `item8_g_reads_an_artifact_only_at_its_revision_and_digest` |
| P5-M1 | An invocation is at Publication by default | the call-point test |
| P5-M2 | `at_publication` keeps Work | the call-point test |
| P5-M3 | At Publication, the retained capacity file is not offered | the call-point test |

The evidence test is `p5_g_reads_evidence_within_the_callers_bound`, and the call-point test `p5_an_invocation_is_at_works_call_point_until_publication`.

**The owners' fixture** (test-only, `89654bd1`). Lane I's `World` in `trusted_invocation_tests.rs` is the owners' fixture. From an owner's tests it is `super::super::tests::`:
- `World::new()`;
- `world.invoked(binding(|b| ..))`, an invocation over the world, with each pair as `connected` scopes it;
- `world.retain(bytes, media_type)`, which retains the bytes create-only in the invocation's evidence store at their content address and returns the reference;
- `world.{authority, archive, evidence}`;
- `NOW`;
- `binding(edit)`, which now takes any `FnOnce`.

`TrustedInvocation::for_test` is also test-visible crate-wide.

**s2-c in mode (b).** P4's doc leaves `s2-c`'s live member fact to P5 (decision 41 section 1.6). It is S2's: `live_s2::s2c_live_fact(inv)`, P2's `s2c_live_fact(&successor, &binding.binary_sha256)`. Lane I composes it into `verify_prerequisite` for `PrerequisiteKind::S2C`, before P4's check ("`s2-c`'s live member fact", below).

**What each owner reads** (all `pub(in crate::server)`, or private to `trusted_invocation` and so visible to its children):
- `invocation.binding()`, `sets()`, `archive_target_bytes()`, `authority()`, `evidence()` (each pair's `store` and `scope.prefix`), `now_unix_ms()`, `call_point()`, `retained_capacity()`;
- `invocation.read_evidence(artifact, max)`, and `LiveBindings::artifact` (G's 1 MiB);
- `super::acceptor_policy()`.

**Lane I's P5 parts after the readers**, each below:
- W6's request mode for every drv step: `transfer`, `transfer-stage` and `work --request` (W6a), and `work --suffix-request` (W6b);
- `s2-c`'s live fact, S2's `s2c_live_fact`, composed into `verify_prerequisite`;
- FU-D3-1's test, which kills D3-M9 over S2's `World::rewritten()` through K's replay port.

**P5 skeleton validation**, of `e17acbc9`: D3's `b74e4a95` plus the skeleton, the same code as this branch's `89654bd1`, which differs from it only in the record:
- `cargo fmt --all -- --check`: clean;
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 597 checks passed;
- `cargo test --locked --features server --lib --no-fail-fast`: 4293 passed, 0 failed, 17 ignored.
  - A first run, sharing the CPU with D3's validation, failed `gateway_mode::tests::a_stalled_request_body_times_out_and_frees_its_slot`, a timing test P5 doesn't touch.
  - That test then passed five runs out of five alone, and the full lib passed when re-run on its own.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

**`authorize`** (lane I; decision 41 section 1.5). `LiveBindings::authorize` is `TrustedInvocation::authorize_under(ACCEPTOR_POLICY, PRODUCER_POLICY, candidate, acceptor)`, over the W1b and W1a this binary was built with. `PRODUCER_POLICY`, the compiled `s8-producer-policy.json`, is new. In this order:
1. It reads the candidate's retained W1b (`acceptor_policy`) and W1a (C4's `producer_policy_approval`) through `artifact()`. A refused read names the field, for example "could not be read: NotFound (the candidate's acceptor_policy)".
2. P1's `authorize` checks the compiled bytes, the retained copies, the candidate and the acceptor.
3. It reads W5's controls: P1's `check_controls` over the evidence pair's store and prefix and the invocation's binding, which reads the campaign-ended marker, then the revocation marker. G calls `authorize` before and after the qualification, so a marker created between the two calls refuses the second.

Until the W1b approval, the compiled W1b was a draft, so G refused every candidate at `authorize`: P1's check refused a draft first. The approved W1b passes that check, and the rest of `authorize` still refuses: a retained W1b or W1a that can't be read or isn't the compiled bytes, an empty compiled W1a, a campaign domain, resource group, S7 repository or run actor that isn't W1b's, and an acceptor that isn't drv under W1b's authentication kind; then W5's controls refuse a malformed evidence prefix, and a campaign-ended or revocation marker that is present or unreadable. Past `authorize`, `check_candidate` reads the running image, C4's digests, the candidate's retained artifacts and target, the capacity file, S7's result, the three prerequisites and WP-B1, each refusing evidence it can't verify, then calls `authorize` again. So d9-accept publishes only a candidate that every reader verifies, and `verify` qualifies a staged run only over a published acceptance that verifies again. The approval itself passes no gate. `authorize_under` takes the policies as arguments only so that tests can pass their own: an approved copy, or an explicit draft.

- **One derivation of the revocation marker** (P4's integration note 1). P1's `check_not_revoked` now names its marker with P4's `provenance::revocation_marker`, and no longer derives the key's stem itself. Its refusals are unchanged: a name it cannot derive is still "acceptance key derivation failed". `controls.rs` drops its module-level `dead_code` allowance, because lane I now calls it. `authorize.rs` keeps its allowance until the CLI arm calls `acceptor_from_claims`.
- **The item-8 table** (`item8_g_refuses_every_reader_without_an_authentic_input`) now gives each reader its own expected refusal. A row for an owner's stub keeps "no authentic", and `authorize`'s row is the unretained W1b, named by its field. When an owner's file lands, lane I sets that owner's rows in the same push. S3's three come first (S3 sends their texts), then S2's three and the pool's one.
- **W6's marker wording.** `drv_request::consume`'s two 503 `drv_request_unavailable` messages said "do not retry". The CI child asked whether that meant "stop the step". It means never reuse the n, because an unconfirmed create may already have spent it. Both now say "never reuse this n: a retry takes the step's next n", the d9-accept contract's retry rule. The code is unchanged, and no test pins the text.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::p5_authorize_checks_both_retained_policies_and_w5s_markers` | Under an approved W1b (P1's fixture) and the compiled W1a, over an `s8_domain` binding: the candidate's retained copies pass. A policy retained at the other's reference refuses with P1's "retained acceptor/producer policy differs from compiled bytes". An unretained one refuses "could not be read: NotFound", naming its field. A campaign-ended or revocation marker refuses ("campaign ended", "acceptance revoked"), and once it is deleted, the next call passes |
| `trusted_invocation::tests::p5_authorize_is_under_the_compiled_draft_policy` | The trait is under the compiled W1b, never the candidate's copy. The candidate passes `authorize_under` with the approved copy it retained, yet the trait refuses it: "acceptor policy is a draft" while the compiled W1b is a draft, and "retained acceptor policy differs from compiled bytes" once it is approved. An explicit draft refuses at the draft check under either status. **Tripwire:** a trait that authorized under the candidate's retained copy (AU-6) fails under either status. Status-aware since the W1b approval repairs (below); until then it pinned the draft refusal alone, and approving W1b would have broken it |
| `trusted_invocation::tests::item8_g_refuses_every_reader_without_an_authentic_input` (restructured) | Every reader refuses 409 `qualification_missing` with its own refusal. `authorize`'s row is "could not be read: NotFound (the candidate's acceptor_policy)" |

**Red.** Both `authorize` tests were written first, against a stub `authorize_under` that refused as the skeleton did. Both failed (`p5-red-authorize.txt`): the first on its first call, with the stub's "no authentic committed acceptor policy …", and the second on its "acceptor policy is a draft" assertion. AU-R restores the stub.

**Mutants** (`mutations-auth.ps1` over `mutate2.ps1`, in the S5 session files; results in `auth-mutants.txt`). Each is one exact, unique replacement, restored and hash-checked after its run, on `c26efca9` plus this change. The selectors are `server::tenant_provisioning::trusted_invocation`, `server::tenant_provisioning::d9_readers` and `server::tenant_provisioning::d9_accept`, with a baseline of 152 passed, 0 failed. All twelve are killed.

| Id | Patch | Killed by |
|---|---|---|
| AU-R | The trait's `authorize` is the stub again (R) | the item-8 table and the draft test |
| AU-1 | The retained W1b is read from C4's producer field | the policies test |
| AU-2 | The retained W1a is read from the `acceptor_policy` field | the policies test |
| AU-3b | P1's refusal is ignored (`.ok()`). AU-3's `.or(Ok(()))` did not compile, because P1 returns the parsed policy | the policies test and the draft test |
| AU-4 | W5's controls are not read | the policies test |
| AU-5 | The trait swaps the compiled W1b and W1a | the draft test |
| AU-6 | The trait authorizes under the candidate's own retained W1b, not the compiled bytes | the item-8 table and the draft test |
| AU-7 | A refused read no longer names the candidate's field | the item-8 table and the policies test |
| AU-8 | The campaign-ended marker is not read | P1's `absent_markers_pass_in_order_with_exact_names_and_bounds` and `marker_presence_and_all_non_not_found_errors_refuse`, and the policies test |
| AU-9 | The revocation marker is not read | the same three |
| AU-10 | P4's `REVOKED_PREFIX` names another prefix | P1's `absent_markers_pass_in_order_with_exact_names_and_bounds`, `revocation_only_reader_also_fails_closed` and `marker_presence_and_all_non_not_found_errors_refuse`, and P4's four provenance tests: one derivation, which both see |
| AU-11 | A marker name that cannot be derived is read as absent | P1's `invalid_prefix_or_binding_refuses_without_effects` |

The policies test is `p5_authorize_checks_both_retained_policies_and_w5s_markers`, the draft test is `p5_authorize_is_under_the_compiled_draft_policy`, and the item-8 table is `item8_g_refuses_every_reader_without_an_authentic_input`. These kills are historical: they are of the draft test's draft-only form, at `c26efca9`. Its status-aware form's are in the W1b approval repairs (below).

**`authorize` validation**, of `cf3de199` (HA `0540140b` plus this change):
- `cargo fmt --all -- --check`: clean;
- `pwsh -NoProfile -File deploy/azure-container-apps/ha/s8-scenarios.test.ps1`: 603 checks passed;
- `cargo test --locked --features server --lib --no-fail-fast`: 4304 passed, 0 failed, 17 ignored;
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean;
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

**Integration of S3's and S7's readers** (batch 67; one merge of `c078fbf1` and `8e1190c1` into lane I's line):
- **S3's `live_s3`** (`c078fbf1`, on `c26efca9`): `acceptance_provenance`, `verify_prerequisite` and `verify_wp_b1` over P4's readers, with seven tests and twelve mutants, all killed. Lane I accepted it.
- **S7's `live_s7`** (`8e1190c1`, the pool's plan `ade8d4a0` on lane I's brief, on `c28daf1d`): `verify_s7` over P3's `verify_s7_result`, its expectation from the compiled W1b, with seven tests and four mutants. S7a accepted it. The merge takes only its two product files: the scratch branch's `pool-briefs/` brief and the worker's `pool-results/` record stay out of the tree.
- In the same commit, because each file alone turns the lib red:
  - The item-8 table sets the four rows. S3's three rows refuse with P4's messages: the fixture binding is outside G's S8 domain, the compiled W1b is a draft, and there is no seed authorization. S7's row refuses with the evidence reader's, because the fixture retained no W2 result. Only S2's three rows still have the stub's "no authentic".
  - Lane I's test helpers `s8_domain` and `EVIDENCE_PREFIX` become `pub(super)`. S3's tests drop their copy of `s8_domain`, and S7's tests use `EVIDENCE_PREFIX`, not a literal `c4/`.
  - `acceptor_policy()` drops its `dead_code` allowance, because both readers call it.
- The worker ran clippy on 1.99.1. This commit's validation runs it on 1.100.0.

Validation of the merge (`21aea417`):
- `cargo fmt --check`: clean.
- `s8-scenarios.test.ps1`: 603 checks passed.
- `cargo test --locked --features server --lib --no-fail-fast`: 4318 passed, 0 failed, 17 ignored. That is the authorize commit's 4304 plus the owners' 14 tests.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean, the pool's file included.
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.

**d9-accept's CLI arm** (lane I; amendment 2 of the section 1.8 addendum, its section I). `tenant-deployment d9-accept` is the drv step `d9`:
- **Routing.** `tenant_deployment_command` hands the verb to `d9_accept::cli` before the generic parser. So the verb parses its own flags, and every refusal, an argument's included, prints its refused line first. The usage text names the verb, its flags and its two lines. The `vlite-server` help defers to that text ("run without a verb for usage"), so it is unchanged.
- **`cli`** takes the addendum's common fixed args, `--tenant` (32 lowercase hex) and `--request` (one ASCII digit), and no other flag. A bad or missing flag is 400 `invalid_arguments`, and no refusal echoes a value. Then, in this order:
  1. it holds `--admin-dir`'s control-state lock for the rest of the verb (`hold_admin_dir`, which the generic parser now shares, with the same refusals);
  2. it connects for the files the args name;
  3. it runs `accept`;
  4. its first stdout line is the accepted line, and the verb returns its JSON as the report.

  A failed write of the accepted line is `internal_error`, so exit 0 means the line was written. Every refusal writes the refused line, then fails `<code>: <message>`, which `vlite-server` prints to stderr as `{"error":…}` with exit 1.
- **`accept`** assembles at G's publication call point over the candidate's retained capacity file (`candidate.capacity.file`). It returns the acceptance with its stored object. G's new `acceptance_object` reads the acceptance back once more after `publish_acceptance`: under the binding's operations root (`check_root`), with a native revision, and byte-equal to the acceptance's canonical encoding. On adoption, the object is the original one.
- **The production connection** is `trusted_invocation::D9Connected`:
  - It reads the control, authority and evidence target files once each. It connects their stores, with only the explicit key files, through `connect_stores`, which the staged `connect` now shares.
  - Its claims are those of the managed-identity token for the control target, whose store holds the operation records.
  - Its invocation is `assemble_parsed`, which is split out of `assemble`, over the candidate's binding and the request's C4 pair, then `at_publication(candidate.capacity.file)`. A binding whose product half isn't the live one refuses "the candidate binding's product half is not the live one".
  - B's `C4Expected::SeedPreflight` runs over the invocation's own C4 pair and evidence store. Its refusal maps as a staged run's does (`suffix_context::c4_refused`, now `pub(super)`).
- **Allowances and drift.**
  - `at_publication`, `call_point` and `retained_capacity` lose their `dead_code` allowances, and so do the modules `authorize.rs`, `policy.rs` and `s7.rs`. The arm and the owners' readers now call them in production.
  - `drv_request.rs` keeps its allowance until W6's request mode reads the other steps' values.
  - S7a's drift notes (2026-12-05) are fixed. `reservation_context.rs` and `closure_adapter.rs` now name their production callers, and lose their allowances. The CR-I8-2 test's doc no longer names the deleted unwired runner. Section 3's item-8 bullet points to D3's `PortError`.

| Test | Pins |
|---|---|
| `d9_accept::tests::cli_prints_the_accepted_line_naming_the_stored_object` | Exit 0. `cli` connects for the files the fixed args name, while it holds the admin directory's lock. Its one line is the accepted line, in JCS. It names the acceptance object as the operations store holds it (name, ETag, raw SHA-256, length), with the acceptance's time, candidate digest and tenant. The report is that JSON. A second request adopts the acceptance, and its line names the same object |
| `d9_accept::tests::cli_prints_the_refused_line_for_every_refusal` | Exit 1. Every refusal prints the refused line (code, schema, status), then fails `<code>: <message>`. These arguments are 400 `invalid_arguments`, connect nothing and echo no value: a per-invocation flag, no `--request`, an `n` of 10 or a letter, an uppercase tenant, and an object outside the set protocol. A busy admin directory is 409 `admin_dir_busy`, before any connection. A refused connection, and a refusal of the verb, keep their own code and status |
| `d9_accept::tests::cli_fails_when_the_accepted_line_cannot_be_written` | A stdout that refuses the line fails `internal_error`, although the acceptance is published |
| `d9_accept::tests::the_acceptance_object_is_read_back_byte_for_byte` | G's `acceptance_object` returns `accept`'s object. Other bytes at its name, a read without a revision, and another operations root that holds the same bytes each refuse `qualification_missing` |
| `trusted_invocation::tests::p5_d9_connects_from_its_target_files_and_assembles_at_publication` | `D9Connected` reads its three target files and connects each store from those bytes (control, authority, archive, evidence); it reads no binding or C4 file. Its evidence pair is the evidence store's, and its claims are the control target's. Its invocation is at publication, over the candidate's capacity file and the operation records B verifies against. A binding whose product half isn't the live one refuses. B's refusal maps as a staged run's. An unreadable target file refuses before any connection |
| `admin::tests::cli_routes_d9_accept_to_its_own_flags` | `tenant-deployment d9-accept` parses its own flags, never the generic parser's, and the usage text names it |
| `d9_accept`'s existing tests (amended) | `assemble` gets the candidate's retained capacity file (the fixture asserts it), and `accept` returns the acceptance with its object |

**Red.** The arm is new code, so its red is the R-mutants, which restore the pre-change behaviour. D9-R1 removes the routing, so the verb is the generic parser's unknown verb again. D9-R2 and D9-R3 remove the two lines. All three are killed (below).

**Mutants** (`mutations-d9cli.ps1`, `d9cli-mutants.txt`): one exact replacement each, over the selectors `d9_accept`, `trusted_invocation`, `d9_readers`, `admin::tests::cli`, `suffix_context` and `suffix::qualification` (baseline 229 passed). All 18 are killed:

| Mutant | Change | Killed by |
|---|---|---|
| D9-R1 | R: no routing; the generic parser takes the verb | `admin::tests::cli_routes_d9_accept_to_its_own_flags` |
| D9-R2 | R: no accepted line | `cli_prints_the_accepted_line_naming_the_stored_object`, `cli_fails_when_the_accepted_line_cannot_be_written` |
| D9-R3 | R: no refused line | `cli_prints_the_refused_line_for_every_refusal` |
| D9-M1 | a failed write of the accepted line is ignored | `cli_fails_when_the_accepted_line_cannot_be_written` |
| D9-M2 | the admin lock is not taken | both `cli_prints_…` tests |
| D9-M3 | the lock is dropped before the connection | `cli_prints_the_accepted_line_naming_the_stored_object` |
| D9-M4 | `--tenant` is not checked as 32 lowercase hex | `cli_prints_the_refused_line_for_every_refusal` |
| D9-M5 | `--request` takes several digits | `cli_prints_the_refused_line_for_every_refusal` |
| D9-M6 | the object name is not validated | `cli_prints_the_refused_line_for_every_refusal` |
| D9-M7 | the line names the raw SHA-256 as the ETag | `cli_prints_the_accepted_line_naming_the_stored_object` |
| D9-M8 | the object is not read back after publication | `cli_prints_the_accepted_line_naming_the_stored_object`, `the_acceptance_object_is_read_back_byte_for_byte` |
| D9-M9 | the invocation is assembled over the capacity measurement, not the file | eleven `d9_accept` tests (the fixture's `assemble` asserts the file) |
| D9-M10 | a read-back without a revision is accepted | `the_acceptance_object_is_read_back_byte_for_byte` |
| D9-M11 | the read-back bytes are not compared | `the_acceptance_object_is_read_back_byte_for_byte` |
| D9-M12 | the read-back does not check the operations root | `the_acceptance_object_is_read_back_byte_for_byte` |
| D9-M13 | the invocation is not at G's publication call point | `p5_d9_connects_from_its_target_files_and_assembles_at_publication` |
| D9-M14 | the claims are read for the authority target | `p5_d9_connects_from_its_target_files_and_assembles_at_publication` |
| D9-M15 | B's refusal becomes `internal_error` | `p5_d9_connects_from_its_target_files_and_assembles_at_publication` |

Four test cases exist because the mutants were designed first: the lock held during the connection (D9-M3), the object row (D9-M6), the read without a revision (D9-M10), and the other root holding the same bytes (D9-M12). Without them, those four survive.

**The panel's code pin.** `hold_admin_dir` now builds its refusals as `ApiError`s, so the code scan in `tests/admin_tools.test.cjs` finds two more codes in `admin.rs`: `invalid_arguments` and `admin_dir_invalid`. Both come only from the command line, from its flags and its `--admin-dir` lock, so the test lists them in `NOT_FROM_PANEL_ROUTES` with that reason. `admin_dir_busy` keeps its dashboard hint, because the server raises it too.

Validation of the arm, on S2's `e5afb5f9`:
- `cargo fmt --check`: clean.
- `s8-scenarios.test.ps1`: 603 checks passed.
- `cargo test --locked --features server --lib --no-fail-fast`: 4333 passed, 0 failed, 17 ignored. The first run exited 101 with no test summary, and its filtered log kept no error line. The re-run of the same tree passed, and `validate.ps1` now keeps `error` lines.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed. Before the two codes were listed, it failed on them.

**W6a: `transfer`, `transfer-stage` and `work --request <n>`** (lane I; decision 41 W6, and sections A to E of the section 1.8 addendum). In a drv job, each of the three verbs reads its input through request `n` of its own step (`xfer`, `stage`, `work`), in place of `--request-file` or `--operation`:
- **The flags.** `--request <n>` (one ASCII digit) needs `--tenant` (32 lowercase hex, the job's tenant), `--evidence-target-file` with an optional `--evidence-shared-key-file`, and the authority target. It excludes `--request-file`, `--operation` and every flag of a staged run. Without it, `work` and `transfer-stage` take no `--tenant`, and `transfer` and `transfer-stage` take no evidence target. Every refusal is 400 `invalid_arguments`, before any file, lock or store is touched, and none echoes a value.
- **The evidence pair** (`trusted_invocation::evidence_pair`) comes from one read of the evidence target file, with its explicit key file only, under the target's scope prefix (`campaign_binding::evidence_scope`: one container, with no coordination container). The request and what it references are read through it, with P6's `drv_request::read` and `read_artifact`, which check every value's form.
- **`xfer`.** `transfer --request <n>` reads the request, then the TransferRequest it references, within the verb's `MAX_BYTES`. It runs the transfer over those exact bytes, as `--request-file` does. The request's single-use marker is the verb's first persistent lifecycle or store mutation, after the command line's local lock and audit setup (`control-state.lock` and `audit.jsonl`, which `hold_admin_dir` and `audit::Log::open` create first; the W6 review's wording, item 4). It comes after `transfer::check` (one read of the authority, for the marker and the exact target) and before `accept`. A later `n` for the same TransferRequest is the transfer's idempotent replay.
- **`stage` and `work` (T, unstaged).** `requested_operation` reads the request and loads the operation it names. It refuses unless that operation is `--tenant`'s (section D: `drv_request_mismatch`, "the operation's tenant"). Only then is the marker written: the verb's first persistent lifecycle or store mutation, after the same local lock and audit setup (section E). `transfer-stage` then reads that operation's stage, as `--operation` does. `work` runs that transfer's T, as `--operation` does, and the suffix keeps custody, because the command line never runs it unqualified.
- **The marker** is P6's `consume`: `requests/v1/consumed/{step}/{n}.json` under the operation records' root (`{ops.prefix}/`), naming the request's raw SHA-256. The same `n` again is `drv_request_consumed` and writes nothing.
- **No mixed sources.** `TransferWorkSource` is `Operation { operation, suffix }` or `Drv(DrvRequest)`, so a requested `work` cannot carry a staged run's flags. `OperationSource` (`Flag` or `Drv`) now serves only `transfer-stage`, and `RequestSource` (`File` or `Drv`) only `transfer`.
- **Visibility.** `drv_request::mismatch` is `pub(in crate::server)`, so the verbs name the field that differs. `transfer.rs`'s `tests` module is `pub(super)`, and its loopback `not_found` server and `Stop` guard are visible in the tenant-provisioning module, for the command-line test.
- **Drift (S7a's note).** Line 1125's sentence was made to end at batch 67: from then on `verify` reached `authorize`, which refused every candidate under the draft W1b. Since the W1b approval, line 1125 also says what refuses under the approved W1b (row 69, at the end of this section).

| Test | Pins |
|---|---|
| `admin::tests::transfer_verbs::requests::w6_request_flags_refuse_their_misuse` | Sixteen argument lists, each 400 `invalid_arguments` with its exact refusal and no echoed value: `--request` with `--request-file`, `--operation` or a staged run's flag; an `n` of 10 or a letter; no `--tenant`, an uppercase one, no evidence target, or no authority target; `--tenant` on `work` or `transfer-stage` without `--request`; an evidence flag on `transfer` or `transfer-stage` without it; and `status --request` |
| `…::requests::w6_each_verb_reads_its_request_first_through_its_evidence_target` | From the command line, each verb's first request is one GET of `requests/v1/{step}/7.json` under the evidence target's prefix, to a loopback endpoint that answers 404, and the verb refuses `drv_request_missing`. An evidence key file that cannot be read refuses `invalid_shared_key`, and no request is sent |
| `…::requests::w6_transfer_runs_over_the_bytes_its_xfer_request_references` | The transfer runs over the referenced TransferRequest's exact bytes, as `--request-file`'s. The marker names the request's raw SHA-256. The same `n` again is `drv_request_consumed` and writes nothing. The next `n`, for the same TransferRequest, is the idempotent replay |
| `…::requests::w6_a_refused_xfer_request_writes_nothing` | Six rows, each refused with nothing written: another tenant's request, no request, an unretained TransferRequest, another tenant's TransferRequest or one naming another authority (each refused as `--request-file`'s bytes are), and a marker that cannot be written (`drv_request_unavailable`) |
| `…::requests::w6_transfer_stage_reads_the_operation_its_stage_request_names` | `transfer-stage --request` reads the named operation's stage, and the marker is its only write. Another tenant's operation, or none, refuses before the marker |
| `…::requests::w6_work_runs_t_for_the_transfer_its_work_request_names` | `work --request` runs T of the named transfer, as `--operation` does, and the suffix keeps custody. The marker precedes any sweep, claim or write: when it cannot be written, nothing is. Another tenant's operation refuses before the marker |
| `trusted_invocation::tests::w6_evidence_pair_connects_the_evidence_target_it_read` | One read of the evidence target file, and only its explicit key file: the connector gets exactly the parsed target, and the pair's prefix is its scope prefix. An unreadable file, or a target with a coordination container, refuses before anything is connected |

**Red.** The request mode is new code, so its red is the R-mutants, which restore the pre-change behaviour. W6-R1 to W6-R3 remove `--request` from each verb's flags, W6-R4 refuses an `xfer` request, and W6-R5 refuses a `work` or `stage` request. All five are killed (below).

**Mutants** (`mutations-w6a.ps1` over `mutate2.ps1`, in the S5 session files; results in `w6a-mutants.txt` and `w6a-mutants-2.txt`). Each is one exact, unique replacement, restored and hash-checked after its run. The selectors are `server::tenant_provisioning::admin::tests::transfer_verbs`, `server::tenant_provisioning::trusted_invocation::tests::w6_` and `server::tenant_provisioning::drv_request`, with a baseline of 111 passed, 0 failed. All 26 are killed.

| Id | Patch | Killed by |
|---|---|---|
| W6-R1 | `transfer` takes no `--request` (pre-change flags) (R) | the flags test and the command-line test |
| W6-R2 | `transfer-stage` takes no `--request` or `--tenant` (pre-change flags) (R) | the flags test and the command-line test |
| W6-R3 | `work` takes no `--request` or `--tenant` (pre-change flags) (R) | the flags test and the command-line test |
| W6-R4 | `transfer` refuses an `xfer` request (R) | the `xfer` test, the refused-`xfer` test and the command-line test |
| W6-R5 | A `work` or `stage` request is refused (R) | the `work` test, the `stage` test and the command-line test |
| W6-M1 | No single-use marker is written | the `xfer` test, the refused-`xfer` test, the `work` test and the `stage` test |
| W6-M2 | The marker is written outside the operation records' root | the `xfer` test, the `stage` test, the `work` test and the refused-`xfer` test |
| W6-M3 | `xfer`: the marker is written after the transfer is accepted | the refused-`xfer` test |
| W6-M4 | `xfer`: the marker is written before the authority check | the refused-`xfer` test |
| W6-M5 | `work` and `stage`: the operation's tenant is not compared | the `work` test and the `stage` test |
| W6-M6 | `work` and `stage`: the operation is neither loaded nor checked before the marker | the `work` test and the `stage` test |
| W6-M7 | `work` and `stage`: the request's marker is not written | the `work` test and the `stage` test |
| W6-M8 | The request is always read at `n` 0 | the `xfer` test, the `work` test, the `stage` test and the command-line test |
| W6-M9 | `transfer-stage` reads the `work` step's request | the `stage` test and the command-line test |
| W6-M10 | `work` reads the `stage` step's request | the `work` test and the command-line test |
| W6-M11 | The parser's exclusions are dropped | the flags test |
| W6-M12 | `--request`'s digit is read as 0 | the command-line test |
| W6-M13 | `--request` takes several digits | the flags test |
| W6-M14 | `--tenant` is not checked as 32 lowercase hex | the flags test |
| W6-M15 | `--request` does not need the evidence target | the flags test |
| W6-M16 | `--request` does not need the authority target | the flags test |
| W6-M17 | `transfer` and `transfer-stage` take the evidence flags without `--request` | the flags test |
| W6-M18 | `work` and `transfer-stage` take `--tenant` without `--request` | the flags test |
| W6-M19 | The evidence key file is not passed to the evidence pair | the command-line test |
| W6-M20 | The evidence pair reads no key file | the command-line test |
| W6-M21 | The evidence pair's prefix is not the target's scope prefix | the command-line test and the evidence-pair test |

The tests are named by their middle words. All but one are `admin::tests::transfer_verbs::requests::`: the flags test is `w6_request_flags_refuse_their_misuse`, the command-line test `w6_each_verb_reads_its_request_first_through_its_evidence_target`, the `xfer` test `w6_transfer_runs_over_the_bytes_its_xfer_request_references`, the refused-`xfer` test `w6_a_refused_xfer_request_writes_nothing`, the `stage` test `w6_transfer_stage_reads_the_operation_its_stage_request_names` and the `work` test `w6_work_runs_t_for_the_transfer_its_work_request_names`. The evidence-pair test is `trusted_invocation::tests::w6_evidence_pair_connects_the_evidence_target_it_read`.

**The disk incident.** The first campaign ran out of disk at W6-M4. `mutate2.ps1` wrote the mutant before its `try`, so the failed write left `admin.rs` empty. Every later mutant then either could not find its text or did not compile (W6-M20's first run). The tree was restored from git, and stale target directories were deleted. `mutate2.ps1` now writes the mutant inside its `try`, so a failed write still restores the file. W6-M4 to W6-M21 ran again on `d5bf9a53` (`w6a-mutants-2.txt`). W6-R1 to W6-M3 ran on `2d92f38f`, whose Rust code is `d5bf9a53`'s: the rebase onto `c87a9731` changed only the qualify suite's pins.

**The qualify suite.** `qualify-disposable-writer.test.ps1` pins `admin.rs` lines (`Test-RustLine`). On `d5bf9a53` it passed 2789 checks; W6a changes none of the lines it pins.

**W6a validation**, of `f3d934ca`: `d5bf9a53` merged with HA `23f58f40` (`59f65f5c`), plus its validation fixes:
- `cargo fmt --all -- --check`: clean.
- `s8-scenarios.test.ps1`: 603 checks passed.
- `cargo test --locked --features server --lib --no-fail-fast`: 4345 passed, 0 failed, 17 ignored. The first run, on `59f65f5c`, failed one test outside the campaign's selectors: `campaign_binding::tests::e7_the_cli_stage_verb_takes_the_operation_and_the_authority_target` pinned `transfer-stage --tenant` as an unknown option. W6a gives `transfer-stage` that flag, so the row now pins W6a's refusal by name, up to its `; usage`.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean. The first run flagged W6a's nested evidence-flag check (`collapsible_if`). It is one let-chain now. W6-M17 ran again on that form as W6-M17b (`w6a-mutants-3.txt`), and the flags test kills it; the script carries the new text.
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.
- `qualify-disposable-writer.test.ps1`: 2789 checks passed.

**W6b: `work --suffix-request <n>`** (lane I; decision 41 W6, step `suffix`; sections A, D and E of the section 1.8 addendum). In a drv job, the staged work of a transfer reads its stage, campaign binding, C4 pair and successor route through request `n` of step `suffix`, in place of `--operation` and the suffix flags:
- **The flags.** `work --suffix-request <n>` takes the fixed args `--request` takes: `--tenant`, the evidence target and the authority target, beside the control target, object and admin directory. It excludes `--request`, `--operation` and every flag of a staged run, and only `work` takes it. The parser builds `TransferWorkSource::Suffix(RequestedSuffix)` with the tenant, `n` and the target files (`DrvFiles`). The staged run connects its own stores from those files when it runs, as a flags-staged run does.
- **The connection** is `DrvConnected`, which d9-accept and the suffix now share (renamed from `D9Connected`, and `DrvFiles` from `D9Files`). It reads the control, authority and evidence target files once each, and connects their stores with only the explicit key files. Its evidence pair holds the request and what it references. Its `staged` assembles the invocation of the request's binding and C4 pair as d9-accept's is (`assembled`), but at `work`'s call point, with no retained capacity file. A binding whose product half isn't the live one refuses, naming "the suffix request's campaign binding".
- **`RequestedSuffix::runner_over`** follows the addendum's order (section E), then section 13's:
  1. the request: `--tenant`'s, at step `suffix` and this `n` (P6's `read`, which checks every value's form, including its references' 1 MiB and 16 KiB bounds);
  2. the successor route it references, read within `successor_route::MAX_ROUTE_BYTES` and strictly decoded (CR-I8-2 addition 1, which amendment 1 moves into the request);
  3. the campaign binding it references, which must be `--tenant`'s and the request's run (section D);
  4. the invocation of that binding and the request's C4 pair (`staged`);
  5. `qualify_stage` for the request's stage (its attempt and fence), with the request's `SuffixGate`.
- **`qualify_stage`** is now the one order for the flags' run (`StagedSuffix::qualify`, with no gate) and for a requested one:
  1. the held transfer and its successor route (`staged_transfer`);
  2. a requested run's single-use marker, under the invocation's operations root (P6's `consume`): written once those reads pass, and before B's C4, whose consumption record would otherwise be the run's first write (section E);
  3. B's C4 for the stage;
  4. a requested run's binding digest, which must be the one B verified (section D: `drv_request_mismatch`, "binding_digest");
  5. the stage claim;
  6. G.

  A refusal before the marker writes nothing, so its `n` is not spent. A refusal after it (B's, the digest's or G's) keeps the marker, and a retry takes the step's next `n`.
- **Section D's operation tenant** (the request's tenant is the operation's) is `staged_transfer`'s check: it refuses an invocation whose binding isn't the held transfer's (`invocation_binding_mismatch`).
- **B's seam.** `RequestedC4` takes the operation records the run connected, because they come from the connection. In production it is `verify_stage`.
- **Allowances.** `drv_request.rs` and `suffix_context.rs` lose their module `dead_code` allowances: production now reads every step's values. `drv_request::invalid` is `pub(in crate::server)`.
- **The fixture.** `World::invocation` delegates to `invocation_with(binding, c4, edit)`, and `Control::for_test(store, object, operations)` names a test control target's operation records.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::w6::w6_a_suffix_request_qualifies_its_stage_and_writes_its_marker_before_b` | The invocation holds the binding and the C4 pair the request references. B is asked once, over the run's operation records, for the request's operation, attempt and fence, after the marker, which names the request's raw SHA-256, is written. G then runs; here it refuses at its acceptance read-back. The same `n` again is `drv_request_consumed`, writes nothing and doesn't ask B. A binding digest B verified that isn't the request's is `drv_request_mismatch` after B, and its marker stays |
| `…::w6::w6_a_refused_suffix_request_spends_no_n_and_never_asks_b` | Eleven refusals, each with nothing written and B never asked: no request, or another tenant's; an unretained successor route, or one that isn't a route; an unretained campaign binding, or one that isn't a binding; another tenant's binding, or another run's; and, once the invocation is assembled, an operation that isn't the landed transfer, a route CR-I8-2's checks refuse, and a marker that can't be written (`drv_request_unavailable`). The invocation is assembled only once the request's reads pass |
| `…::w6::w6_drv_connected_assembles_a_requested_run_at_work` | `DrvConnected` from three target files: its evidence pair is the evidence store under the target's prefix. Its `staged` invocation holds the given binding and C4 pair, at `work`'s call point with no retained capacity file, on the connection's clock, over the control target's operation records, and reads no claims. A binding whose product half isn't the live one refuses, naming the suffix request's binding |
| `admin::tests::transfer_verbs::requests::w6_request_flags_refuse_their_misuse` (extended) | Thirty-two argument lists now, each pinned up to its `; usage`. The new ones: `--request` with `--suffix-request`; `--suffix-request` with `--operation` or each of the six staged-run flags; `--suffix-request` with an `n` of 10, no `--tenant` or an uppercase one, no evidence target, or no authority target; `--suffix-request` on `transfer`, `transfer-stage` or `status`. `work`'s `--tenant` refusal now names both flags |
| `…::requests::w6_each_verb_reads_its_request_first_through_its_evidence_target` (extended) | `work --suffix-request 7`'s first request is one GET of `requests/v1/suffix/7.json` under the evidence target's prefix, and an unreadable evidence key sends none |

**Red.** W6b's request mode is new code, so its red is the R-mutants: W6b-R1 removes `--suffix-request` from `work`'s flags, and W6b-R2 makes `runner_over` refuse at once, as if no requested staged run existed. Both are killed (below).

**Mutants** (`mutations-w6b.ps1` over `mutate2.ps1`, in the S5 session files; results in `w6b-mutants.txt`). Each is one exact, unique replacement, restored and hash-checked after its run. They ran on `0b598c2e`: W6b before its rebase onto `f3d934ca` and before its two clippy fixes, which touch no mutant's lines (below). The selectors are `server::tenant_provisioning::admin::tests::transfer_verbs`, `…::trusted_invocation`, `…::drv_request`, `…::d9_accept` and `…::suffix_context`, with a baseline of 217 passed, 0 failed. 26 of the 28 are killed. W6b-M19 and W6b-M21 survive, and both fail closed.

| Id | Patch | Killed by |
|---|---|---|
| W6b-R1 | `work` takes no `--suffix-request` (pre-change flags) (R) | the flags test and the command-line test |
| W6b-R2 | No requested staged run: `runner_over` refuses at once (R) | the command-line test, the refusal test and the qualify test |
| W6b-M1 | The request's marker is not written | the qualify test and the refusal test |
| W6b-M2 | The marker is written after B's C4 | the qualify test and the refusal test |
| W6b-M3 | The marker is written before the held-transfer checks | the refusal test |
| W6b-M4 | The binding digest B verified is not compared with the request's | the qualify test |
| W6b-M5 | The marker is written outside the operations root | the qualify test and the refusal test |
| W6b-M6 | The marker is written in the evidence store | the qualify test and the refusal test |
| W6b-M7 | The request is read at `n` 0 | the command-line test and the qualify test |
| W6b-M8 | The campaign binding's tenant is not checked | the refusal test |
| W6b-M9 | The campaign binding's run is not checked | the refusal test |
| W6b-M10 | The stage's fence is not the request's | the qualify test |
| W6b-M11 | The stage's attempt is not the request's | the qualify test |
| W6b-M12 | The route is read from the binding's reference | the qualify test and the refusal test |
| W6b-M13 | The binding is read from the route's reference | the qualify test and the refusal test |
| W6b-M14 | The C4 pair is swapped | the qualify test |
| W6b-M15 | `--request` and `--suffix-request` together are admitted | the flags test |
| W6b-M16 | `--suffix-request` admits `--operation` and the staged run's flags | the flags test |
| W6b-M17 | `--suffix-request` runs W6a's `work` request | the command-line test |
| W6b-M18 | The staged run connects its control target without its key | the command-line test |
| W6b-M19 | The staged run's authority target is the control target | survives (see below) |
| W6b-M20 | The staged run connects its evidence target without its key | the command-line test |
| W6b-M21 | The requested run's runner is dropped, so `work` runs with `Unqualified` | survives (see below) |
| W6b-M22 | The staged invocation is at publication, not `work` | the connection test |
| W6b-M23 | The staged invocation names d9-accept's binding source | the connection test |
| W6b-M24 | The evidence pair's prefix is empty | the command-line test and the connection test |
| W6b-M25 | The evidence pair is the authority store | the command-line test and the connection test |
| W6b-M26 | d9-accept's invocation, now through the shared assembly, is not at publication | d9's `p5_d9_connects_from_its_target_files_and_assembles_at_publication` |

The tests are named by their middle words. The qualify test is `w6::w6_a_suffix_request_qualifies_its_stage_and_writes_its_marker_before_b`, the refusal test `w6::w6_a_refused_suffix_request_spends_no_n_and_never_asks_b` and the connection test `w6::w6_drv_connected_assembles_a_requested_run_at_work`, all under `trusted_invocation::tests::`. The flags and command-line tests are W6a's, as extended above.

**What survives, and why** (at `0b598c2e`; the W6 follow-ups below kill both at `f723e5e3`).
- **W6b-M19** passes the control target file as the staged run's authority target. No test reads a requested run's target files past its request: `DrvConnected` touches no store before the request read, and the parser and the run are one function with no seam (the qualify suite pins its lines). The mutant fails closed. `staged` would read the authority record through the control target's store and prefix, and check the binding's archive-target digest against the control target's bytes, so it refuses before the marker: the run spends no `n` and writes nothing. The rehearsal's first `suffix` step would show it. *Qualified by the W6 review (item 3):* that refusal holds only when the two targets' bytes or scopes differ.
- **W6b-M21** drops the requested run's runner, so `work` runs with `Unqualified`. Only a qualified run reaches that arm, and G refuses every candidate under the draft W1b, so no test can reach it. It fails closed too: with no qualified runner, the suffix keeps custody. *Superseded (item 2):* the draft-based reachability argument no longer stands once W1b is approved. The handoff is now a seam a fixture-qualified runner reaches.

**Clippy 1.100** (folded into W6b's commit). The parser's authority check for a request flag is one let-chain (`collapsible_if`), and the refusal test's rows have a `Row` alias (`type_complexity`).

**Equivalents not run.** `runner_over` reads the route within `MAX_ROUTE_BYTES` and the binding within `MAX_BINDING_BYTES`. P6's form check already bounds both references at 16 KiB and 1 MiB, and `read_artifact` refuses an object whose length isn't its reference's. So raising either read bound changes nothing a test, or production, could see.

**`s2-c`'s live member fact** (lane I; decision 41 section 1.6). G's `verify_prerequisite` of `s2-c` now reads S2's live member fact (`live_s2::s2c_live_fact`) first, then S3's P4 check of the retained evidence, which every kind still gets:
- In mode (b), `s2-c` refuses unless the claimed successor is a disposable-v1 writer of the admitted file running the binding's executable. Mode (a) has no live fact, and neither have `s3-b2` and `cr-s4-1`. The match over `PrerequisiteKind` is exhaustive, so a new kind must decide.
- **Why the fact comes first** (an agent decision; section 1.6 orders neither). Both are reads, and G refuses on either. With the fact first, the whole composition shows through the production trait under either compiled W1b:
  - the fact's refusal;
  - the fact passing, then P4's refusal;
  - the other kinds reaching P4 directly.

  With P4 first, nothing past P4 could be observed while W1b is a draft, so the composition would need a seam. P4's refusal follows the compiled W1b. A draft refuses at its status. An approved one refuses evidence that names a semantic digest, before it reads anything (the W1b approval repairs, below).
- **The item-8 table.** Its `verify_prerequisite` row is `s2-c`'s, so it now refuses with S2's pending successor ("D9 successor: writer epoch 1 has no claim yet (pending)"), not P4's draft.
- **S2's fixture.** S2's owner fixture (`live_s2::tests::S2`, with `bound`, `OTHER` and `CLAIMED`) is visible within `trusted_invocation`, test-only, so lane I's test reuses S2's claimed successor. `s2c_live_fact` loses its `dead_code` allowance.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::p5_s2c_reads_s2s_live_fact_then_p4s_check` | Over S2's fixture, through the trait. A claimed successor running another executable refuses `s2-c` with S2's fact ("s2-c: the claimed successor is not a disposable-v1 writer of the admitted file and the binding's binary"), and refuses `s3-b2` and `cr-s4-1` with P4's refusal. A claimed successor running the binding's executable, and mode (a) at publication, reach P4's refusal for `s2-c`. P4's refusal is the compiled W1b's: the draft's "D9 prerequisite acceptor policy is not approved", or, once approved, "D9 prerequisite evidence carries a semantic digest nothing verifies", since each prerequisite here names one (status-aware since the W1b approval repairs, below) |
| `trusted_invocation::tests::item8_g_refuses_every_reader_without_an_authentic_input` (one row) | `verify_prerequisite`'s row (`s2-c`) refuses with S2's pending successor |

**Red.** Before the composition, the new test failed on its first assertion (`s2c-red.txt`). `s2-c`, over the claimed successor running another executable, refused with P4's "D9 prerequisite acceptor policy is not approved", not S2's fact. S2C-R restores that behaviour.

**Mutants** (`mutations-s2c.ps1`; results in `s2c-mutants.txt`, whose header line says "W6b mutants" because it was copied from W6b's script). They ran on `996b49d7`, which is W6b's `0b598c2e` plus this change, before the rebase. The selectors are `trusted_invocation`, `d9_readers` and `d9_accept`, with a baseline of 186 passed. All six are killed:

| Id | Patch | Killed by |
|---|---|---|
| S2C-R | No composition: P4's check only (R) | the `s2-c` test and the item-8 table |
| S2C-M1 | The live fact is read after P4's check | the `s2-c` test and the item-8 table |
| S2C-M2 | Every kind reads the live fact | the `s2-c` test, and S3's `p5_s3_prerequisite_reads_the_compiled_acceptor_policy` |
| S2C-M3 | The live fact's refusal is ignored | the `s2-c` test and the item-8 table |
| S2C-M4 | `s2-c` skips P4's check once its live fact passes | the `s2-c` test |
| S2C-M5 | `s3-b2` reads the live fact, not `s2-c` | the `s2-c` test, the item-8 table, and S3's test |

These kills are of the `s2-c` test's draft-only form. Its status-aware form's are in the W1b approval repairs (below).

**FU-D3-1: D3-M9 is killed** (lane I, over S2's `World::rewritten()` from `369579dd`). D3-M9 (section 16: K's enrollment check is given no lifecycle record) survived D3, because in S2's world the successor's attempt is T's record by construction.
- **The world.** In `World::rewritten()`, the successor started over E+1's record as rewritten after T: T's epoch, writer state and base, but another revision. Its strict enrollment verifies unbound to a lifecycle, and refuses at T's record (S2's `the_rewritten_successor_enrolls_only_unbound_to_t`).
- **K's port, asked directly.** A full run stops before K there, because A's admission checks the same record first (`writer_admission.rs:281`). So the test asks K's port directly, as E5's driver asks it at `ReaderPlanPrepared`. `production::k_binding` (test-only) builds a run's `ProductionPorts` and calls the closure port's `binding` with E5's identity and the successor's observed startup.
- `suffix_context_tests`' `run_to` preamble is now `resolved`, which the new test shares.

| Test | Pins |
|---|---|
| `suffix_context::tests::d3_k_binds_only_a_successor_enrolled_at_ts_record` | In the world as T left it, E5's run reaches `ReaderPlanPrepared`, and K's port then binds the observed startup again (its epoch and nonce). In the rewritten world, E5's run stops before K, and K's port refuses the startup its unbound enrollment names: Pending, `Invalid`, "K: the successor's enrollment (reader_enrollment_unproven: strict enrollment lifecycle or route differs)" |

**Red.** The test passes on D3's code, so its evidence is D3-M9, run again as D3-M9-FU (`mutations\D3-M9-FU.log`). K's port binds the rewritten successor (`Ok((2, "5a5a…"))`), and the test fails. Section 16's D3-M9 row is now killed.

**Drift** (S7a's note, 2026-12-05). In `cloud_backup/azure.rs`, `ManagedIdentityClaims`, `managed_identity_claims`, `claims_from_bearer` and `claims_missing` lose their "P5 wires the D9 acceptor" allowances. `DrvConnected::connect` has called `managed_identity_claims` in production since d9-accept's arm, and a non-test `cargo check` is clean without them.

**Validation of `1dfd3d32`** (W6b, s2-c, FU-D3-1 and the drift, on `5a1366c9`):
- `cargo fmt --all -- --check`: clean.
- `s8-scenarios.test.ps1`: 603 checks passed.
- `cargo test --locked --features server --lib --no-fail-fast`: 4350 passed, 0 failed, 17 ignored. That is W6a's 4345 plus five new tests: W6b's three, s2-c's and FU-D3-1's.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.
- `qualify-disposable-writer.test.ps1`: 2789 checks passed. W6b's parser changes none of the `admin.rs` lines it pins.

**W6 follow-ups** (the W6 review: plan `19dfef7c` at `c75756db`, lane A `5e8bbb0f` and lane B `0f782c37`, which found no security defect; the coordinator's items 1 to 5, 2026-12-05). Items 1 to 3 are code and tests in `f723e5e3`, with decision 41's amendment A (`dd009-d9-v1-values.md` section J). Items 4 and 5 are text.

1. **`--object` is checked before any target file (LOW).** At `c75756db`, `tenant_deployment_command` built `Source` at `admin.rs:2809-2814`, but validated it only at `:2960-2962`. By then `drv_request_of` (`:2841`, `:2876`, `:2915`) and `connect(files)` (`:2929`) had read the target files. So `--object ../bad` with an unreadable evidence target refused `invalid_target`, not `invalid_arguments`. Now `parse_command` validates `source` as soon as the flags are read (`admin.rs:3145` at `f723e5e3`). That is before the verb reads or connects anything, and before `--admin-dir` is locked or its audit log opened.

| Test | Pins |
|---|---|
| `admin::tests::transfer_verbs::requests::w6_transfer_request_refuses_a_malformed_object_before_any_target_file` | `transfer --request 7` with `--object ../state.json` and none of its three target files present refuses exactly `invalid_arguments: control_state.object must be a relative [a-z0-9._/-] name outside the set protocol`, and the admin directory stays empty: no lock and no audit log |
| `…::requests::w6_transfer_stage_request_refuses_a_malformed_object_before_any_target_file` | The same, for `transfer-stage --request 7` |
| `…::requests::w6_work_request_refuses_a_malformed_object_before_any_target_file` | The same, for `work --request 7` |
| `…::requests::w6_work_suffix_request_refuses_a_malformed_object_before_any_target_file` | The same, for `work --suffix-request 7` |

**Red:** W6-R1 moves the validation back after the verb's reads, its position at `c75756db`. It is killed: 117 passed and 5 failed, the four tests above and `dd009_a1_a_refusal_before_the_verb_runs_writes_its_code`, whose bad-object rows then refuse `invalid_target`.

2. **M21's handoff, through a seam.** `transfer_work` now takes its staged runs from a `StagedRunners` (`admin.rs:2622`), which has two methods:
   - `flagged`: the suffix flags' run of an operation;
   - `requested`: a `--suffix-request` run, with its request's operation.

   Production's is `QualifiedRunners` (`:2641`). Its runners exist only once their run has qualified (`StagedSuffix::runner` and `RequestedSuffix::runner`), so production's behaviour is unchanged.

   A test reaches the handoff through a fixture runner, whatever the compiled W1b. Once W1b is approved, production reaches it too. It stays fail-closed: a dropped runner works with `Unqualified`, which keeps custody. But such a run may consume its request or B's C4, and run the recovery sweep, first (the pool's W1b approval analysis, `73c95241`).

| Test | Pins |
|---|---|
| `admin::tests::transfer_verbs::dd009_w6_work_hands_a_requested_run_its_qualified_runner` | `transfer_work` with a `--suffix-request` source and a fixture `StagedRunners`. Its `requested` returns the transfer's operation, the lab's deployments, and a runner staged at `stage-1` and the next fence. The command's own deployments are another lab's, which has no such transfer. The runner's stage is claimed: the journal's attempt and fence are `stage-1`'s. Its `run` is called, leaving the suffix pending `evidence-2`, and custody stays. The drv line says T is landed, journaled and not ended, with that pending reason, at exit 0 |

**Mutants:**
- W6b-M21: the runner is dropped, so `work` runs `Unqualified`.
- W6b-M21b: the requested run works on the command's deployments, not its invocation's.

Both are killed by the handoff test alone (121 passed, 1 failed each), so the survivor recorded above is gone.

3. **M19, qualified.** W6b-M19's refusal before the marker ("What survives", above) holds only when the authority and control targets differ in bytes or scope. If both files held the same bytes, assembly would pass, so only the routing keeps a requested run's authority its own. A test now pins that routing from the command line's own parse.

| Test | Pins |
|---|---|
| `trusted_invocation::tests::w6::w6_the_command_line_routes_a_requested_run_to_its_authority_target` | `admin::parse_command` of `work --suffix-request 7` gives a `RequestedSuffix` whose control, authority and evidence target files and object are the flags'. `DrvConnected` over those files assembles an invocation whose archive-target bytes are the authority target's, over the authority target's store. Given the control target as its authority target (a distinguishable file: another container, with no coordination container), assembly refuses before the marker, and no store is written: first `writer_authority_missing`, while the control target's root holds no authority record; then, once it holds one, `invocation_binding_mismatch`, since the product half's archive-target digest is over the authority target's bytes |

**Mutants:**
- W6b-M19: the requested run's authority target is the control target.
- W6b-M19b: its control target is the authority target.

Both are killed by the routing test alone (121 passed, 1 failed each), so the survivor recorded above is gone.

4. **Wording.** W6a's `xfer` and `stage`/`work` bullets now say the marker is the first persistent lifecycle or store mutation, after the command line's local lock and audit setup. `control-state.lock` and `audit.jsonl` are created first: `admin.rs:2569-2588` and `:2963-2968` at `c75756db`.

5. **R-W6-1, an accepted residual.** `xfer`, `stage` and `work` check the campaign run and binding by form only (frozen v1; `drv_request_tests.rs:780-789`, `optional_anchors_accept_well_formed_untrusted_values`). Cross-campaign placement relies on the per-run, actor-only evidence account. Hardening comes after S8.

**s8-scenarios' S8-09-set-readers guard, re-derived.**
- Amendment A moves the command line's verb arms into `run_to`; `run` is `run_to` writing to stdout. It also gives `work_with` a `Worked` sink, which `work` passes fresh.
- The guard pinned `pub(super) fn run(` and `work`'s exact call. It now reads `run_to`'s arms, and `work`'s call ends `&mut Worked::default(), ) }`.
- Its claim is unchanged: `work` without `--authority-target-file` hands `work_with` no transfer authority and the refusing production suffix runner. This re-derivation follows batch 34's (`58f63004`) and E4c's (`710f133f`).

**Validation of `f723e5e3`** (amendment A and items 1 to 3, on HA `c75756db`), with this commit's s8-scenarios guard:
- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo test --locked --features server --lib --no-fail-fast`: 4364 passed, 0 failed, 17 ignored. Twelve tests are new: the four precedence tests, amendment A's six, the handoff test and the routing test.
- `s8-scenarios.test.ps1`: 649 checks passed on pwsh 7 and on Windows PowerShell 5.1. Without the re-derived guard it fails "The work verb no longer runs work: re-derive S8-09-set-readers".
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.
- `qualify-disposable-writer.test.ps1` (pwsh): 3731 checks passed. Amendment A keeps every `admin.rs` line it pins.

**W1b approval repairs** (the coordinator's items from the pool's approval-impact analysis: plan `73c95241`, report rows 59 and 60, and the doc rows 70 and 72; 2026-12-05). The analysis flipped W1b to `approved` in a scratch copy: 39,659 bytes, SHA-256 `0454bcdc2f67d953c64e49aaa7672c552b7919b14dd8e98a63a3978f41c112f7`. It differs only in its status, a run actor and a capacity record. Two of lane I's tests assumed the compiled W1b is a draft. Both are now status-aware, and keep their names and their claims. Each reads the compiled status (`compiled_w1b_approved`), as `live_s3`'s `p5_s3_prerequisite_reads_the_compiled_acceptor_policy` does.

- **`p5_authorize_is_under_the_compiled_draft_policy`** (row 59). Under approval, the trait refuses the fixture's candidate with "retained acceptor policy differs from compiled bytes", correctly: the candidate's retained copy is rewritten for its actor, so it is not the compiled bytes. The test now:
  - shows first that the candidate passes `authorize_under` with that copy, so the trait's refusal is the compiled policy's;
  - expects the draft check's refusal under a draft, and the retained-bytes refusal under approval;
  - refuses an explicit draft (the approved copy, with `status` set to `draft`) at the draft check through `authorize_under`, whatever the compiled status.

  The tripwire stays. A trait that authorized under the candidate's retained copy (AU-6) would pass the candidate under either status, so the test would fail.
- **`p5_s2c_reads_s2s_live_fact_then_p4s_check`** (row 60). S2's wrong-executable assertion is unchanged. Under approval, P4 reads further:
  - Its first refusal past the status is the semantic digest's, which `s3-b2`'s fixture evidence names.
  - `s2-c`'s and `cr-s4-1`'s name none, so they reach P4's read of the W2 result. G's reader refuses that read ("the retained artifact could not be read: NotFound"), since S2's world retains no W2 result. That is the reader's refusal, from inside P4.

  So each prerequisite here now names a semantic digest. Every path that reaches P4 then refuses in P4's own words, before reading anything, under either status: "D9 prerequisite acceptor policy is not approved" under a draft, and "D9 prerequisite evidence carries a semantic digest nothing verifies" once approved. Under a draft the digest changes nothing, since the status check comes first. S2's fact reads no evidence, so it changes nothing there either. Authentic W2 coverage stays S3's (`live_s3`).

**Red** (`p5-red-approved.txt`). Under the synthetic approved W1b, at `f723e5e3`, both tests fail as the analysis found:
- the first at `:3312`, with "retained acceptor policy differs from compiled bytes", not the draft's refusal;
- the second at `:3484`: `s3-b2` refuses "semantic digest nothing verifies", not the status.

A probe in the same build recorded each path's refusal under approval (above). The explicit draft refused "acceptor policy is a draft", and a candidate that retained the exact compiled bytes passed both retained-policy checks and refused "run actor directory mismatch".

**Green.** Both tests pass under the synthetic approved W1b (`p5-green-approved.txt`). Under the committed draft they pass with the rest of `server::tenant_provisioning` (1300 passed, in the serial run below) and with the full library (the validation below).

**Mutants** (`p5-mutants-spec.ps1` over `mutate-multi.ps1`, in the S5 session files). Each is one exact, unique replacement in `trusted_invocation.rs`, restored and hash-checked after its run.
- Under the synthetic approved W1b, the selector is the two tests alone (baseline 2 passed; `p5-mutants-approved.txt`), since other suites refuse approved bytes by design (the analysis's other rows).
- Under the committed draft, the selectors are `server::tenant_provisioning::trusted_invocation`, `…::d9_readers` and `…::d9_accept`, on this change's final tree (baseline 187 passed, 0 failed; `p5-mutants-draft.txt`).

All twelve are killed.

| Id | Patch | Approved W1b | Committed draft |
|---|---|---|---|
| P5-M1 | The trait authorizes under the candidate's retained W1b, not the compiled bytes (AU-6) | the authorize test | the authorize test and the item-8 table |
| S2C-M1 | The live fact is read after P4's check | the `s2-c` test | the `s2-c` test and the item-8 table |
| S2C-M2 | Every kind reads the live fact | the `s2-c` test | the `s2-c` test, and S3's `p5_s3_prerequisite_reads_the_compiled_acceptor_policy` |
| S2C-M3 | The live fact's refusal is ignored | the `s2-c` test | the `s2-c` test and the item-8 table |
| S2C-M4 | `s2-c` skips P4's check once its live fact passes | the `s2-c` test | the `s2-c` test |
| S2C-M5 | `s3-b2` reads the live fact, not `s2-c` | the `s2-c` test | the `s2-c` test, the item-8 table and S3's test |

The authorize test is `p5_authorize_is_under_the_compiled_draft_policy`, the `s2-c` test `p5_s2c_reads_s2s_live_fact_then_p4s_check`, and the item-8 table `item8_g_refuses_every_reader_without_an_authentic_input`, all under `trusted_invocation::tests::`.

The order (the coordinator's condition 2) is killed under both statuses: S2C-M1 reads the fact after P4, and S2C-M4 skips P4 after it. The approved column needs only the two tests, so the repairs alone keep each claim under approval.

**W6b-M21 under approval.** The handoff test reaches the arm through a fixture `StagedRunners` (the W6 follow-ups, item 2), so it needs no approved fixture. Approving W1b makes the arm reachable in production too, and it stays fail-closed there.

**Not in this change:** the analysis's rows 56 to 58, which are P1's `authorize_tests.rs` and `policy_tests.rs`, and row 69, the narrative of a universal draft refusal (`:1125`, `:1772`, `:1844` and `:1974`). Row 71, W6b-M21's draft-based rationale, is superseded in the W6 follow-ups.

**Test output** (an amendment A follow-up). Amendment A's lines go to `out`, which in production is `std::io::stdout()` (`run` and `tenant_deployment_command`). libtest captures `print!`, not a write to `std::io::stdout()`. So the tests that ran commands through those wrappers printed their lines into the test runner's own output: 154 lines from 65 tests at `d78307f7`, in a serial run of `server::tenant_provisioning`. Most were `Lab::report`'s report lines, through `run_on`.

One such line split a failing test's status line, so the mutant runner read A1-M6's kill as a survivor (values-doc section J). Anyone else parsing `cargo test` output could misread a kill the same way.

The fix, in the tests only (production is unchanged):
- `run_on` runs `run_to` into `std::io::sink()`, and so does `dd009_a_transfer_acts_only_from_the_command_line_over_its_store`'s own closure.
- `admin::tests::command_line` is `tenant_deployment_command_to` into the sink. It replaces `tenant_deployment_command` at 21 call sites in the admin tests.
- `campaign_binding`'s two calls stay, since their refusals print nothing. A test that reads the lines keeps its own buffer (`run_lined`, and the `_to` calls).

**Evidence.** A serial run of `server::tenant_provisioning` (`--test-threads=1`, under the committed draft W1b) now prints no line: 1300 passed, 0 failed, 4 ignored (`p5-draft-tp-serial-3.txt`). Before the fix, the same run printed 154 lines (`p5-draft-tp-serial.txt`):

| Marker | Lines |
|---|---|
| `vlite.dd009-transfer-report/1` | 121 |
| `vlite.dd009-drv-work/1` | 30 |
| `vlite.dd009-d9-refused/1` | 2 |
| `vlite.dd009-c4-stage/1` | 1 |

No test asserts the absence of output, since a test cannot capture a direct write to stdout. So this run is the evidence, and a mutant reverting the fix would survive every test.

**Validation of this change** (the W1b approval repairs, the test-output fix and the A1 mutants' record, on `d78307f7`), under the committed draft W1b:
- `cargo fmt --all -- --check`: clean.
- `cargo +1.100.0 clippy --locked --workspace --all-targets --all-features -- -D warnings`: clean.
- `cargo test --locked --features server --lib --no-fail-fast`: 4364 passed, 0 failed, 17 ignored, with no line printed to the runner's output. No test is added, renamed or removed, so every CI-required list keeps its count.
- `cargo test --locked --features server --lib -- server::tenant_provisioning --test-threads=1`: 1300 passed, 0 failed, 4 ignored, no line printed.
- `s8-scenarios.test.ps1` (pwsh): 649 checks passed.
- `node --test tests/admin_tools.test.cjs`: 1 passed, 0 failed.
- `qualify-disposable-writer.test.ps1` (pwsh): 3731 checks passed. This change's `admin.rs` edits are in its test module, and no harness suite pins those lines.

The synthetic approved W1b was swapped in only for the red, the approved green and the approved mutants, then restored: the committed policy is `a61e985a…`, unchanged.

**W1b approval: the narrative of a universal draft refusal** (the approval-impact analysis's row 69, plan `73c95241`; 2026-12-05). It lands only with the W1b approval. Four lines said, as current state, that G refuses every candidate at `authorize` because the compiled W1b is a draft: `:1125` (section 12), and `:1772`, `:1844` and `:1974` (this section). Each keeps its draft-era reading, in the past tense, and now says what refuses under the approved W1b:
- the approved W1b passes `authorize`'s status check (`d9_readers/authorize.rs:19-21`), and `authorize` still refuses retained policies that can't be read or aren't the compiled bytes, a campaign scope, identities or W5's controls that don't hold (`trusted_invocation.rs:792-823`; `d9_readers/authorize.rs:22-68`; `d9_readers/controls.rs:8-47`);
- past it, `check_candidate` reads the running image, C4's digests, the candidate's retained artifacts and target, the capacity file, S7's result, the three prerequisites and WP-B1, and calls `authorize` again (`failover_suffix/qualification.rs:997-1109`);
- so d9-accept publishes only a candidate that every reader verifies (`publish_acceptance`'s `check_candidate`, `failover_suffix/qualification.rs:544`), and `verify` qualifies a staged run only over a published acceptance that verifies again (`failover_suffix/qualification.rs:701-746`; the staged runner reads it first, `suffix_context.rs:396-404`).

The approval itself passes no gate. The landing rule (`:1772`) rested on the draft's refusal, and all three owners' files landed under it (batches 67 and 68). Dated history, red runs, mutant tables and validations are unchanged, and every existing line keeps its number, so cites into this file still resolve. The item-8 test's doc comment also said the compiled W1b is a draft (`trusted_invocation_tests.rs:1596`); it now says only that the prerequisite reader is under the compiled W1b, which holds under either status. No code or test behaviour changes.
