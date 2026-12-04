//! DD-009 E7, packet A (S3 B2): the production admission port is S3's
//! existing `writer_fence::admission_record::Adapter`, with no duplicate
//! and no change to it. These tests compose it as lane I constructs it
//! (item 8), with packet S's result, under E5's driver.
//!
//! - The world is real. T moves a disposable-v1 archive's authority to E+1
//!   (`Landed::over`, CR-A-1). The successor B claims E+1 and republishes
//!   T's base as its first set; S2's claim receipt binds T's revision, ETag
//!   and base; and B's fence confirms its first head, which opens B's latch
//!   and publishes its admission record.
//! - S's result is packet S's `StartupAdapter` over B's canonical
//!   `claim.json`, B's registered attempt history and the trusted target and
//!   context, as E5's driver calls it. The tests check it against the claim's
//!   exact bytes. S and A fence alike: past E+1 both refuse with
//!   `writer_fenced`, whether B's claim evidence is valid, missing or invalid
//!   (S-3).
//! - The adapter's lifecycle is T's landed record. Its route binding
//!   generation is the trusted profile's, never L's generation and never a
//!   route generation A: a disposable writer binds no memory, so its claim
//!   binds generation 0 (decision 27).
//! - Missing, changed or unreadable admission stops a run before the
//!   closure binding, the step after admission, so no route call is made. A
//!   rerun rereads admission and never trusts its journaled event, and the
//!   record may lag a latch that is already open.
//!
//! The adapter's own checks (its record codec, each refused field and each
//! pending category) are `writer_admission_tests`'; none is repeated here.

use super::{
    SuffixResult, contract,
    driver::{
        AdmissionPort, ClassificationPort, ClosureReplayPort, HandoffPort, IdentityContext,
        PortError, RoutePlan, RoutePort, RouteTarget, StartupPort, SuffixPorts, VolumeOutcome,
        run_suffix,
    },
    startup_adapter::{LocalClaimHistory, StartupAdapter},
};
use crate::server::{
    authority::{AuthorityStore, WriterProfile},
    cloud_backup::{
        self as cloud, Cond, ObjectStore, Upload,
        fake::{Fault, Op},
    },
    cloud_recovery::tests::{Env, setup_ha_profiled},
    failover::operations::phase_two::lifecycle::store_id,
    image_quarantine::{Context, MeasurementProfile, Peak, Reservation},
    reader_apply::closure,
    tenant_provisioning::{SuffixOwned, TransferLanded, landed_fixture::Landed},
    writer_authority::image::{
        self,
        history::{self, ClaimRequest, Provenance, Registration},
    },
    writer_fence::{
        State, WriterFence,
        admission::{Budget, SnapshotReceipt},
        admission_record::{Adapter, MAX_BYTES, admission_name, decode},
        attempt::{AttemptIdentity, AttemptNonce, ClaimLinkage},
        first_head::first_head_name,
    },
};
use std::{cell::Cell, path::PathBuf, sync::Arc, time::Instant};

const PREFIX: &str = "vlite/prod/";
const NONCE: [u8; 16] = [0x5a; 16];
/// The trusted profile's route binding generation. A disposable writer
/// refuses any memory-bindings file at startup, so its claim binds 0.
const PROFILE_GENERATION: u64 = 0;
/// A route generation E4 could plan (A). Every route generation is at
/// least 1; E5's driver tests plan 8.
const ROUTE_GENERATION: u64 = 8;

/// T over a real archive, then the successor B's claim, first head and
/// admission over T's record.
struct World {
    env: Env,
    lab: Landed,
    fence: WriterFence,
    target: Vec<u8>,
    archive: cloud::Target,
    context: Context,
    history: PathBuf,
    _root: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        Self::with(|_, _| {})
    }

    /// `before_first_head` gets the archive and the admission record's
    /// name just before B's fence confirms its first head.
    fn with(before_first_head: impl FnOnce(&Env, &str)) -> Self {
        let (env, authority, _) = setup_ha_profiled(Some(WriterProfile::DisposableV1));
        let base = authority
            .read()
            .unwrap()
            .record
            .head
            .expect("E serves a head");
        let old = env.sets.open_archive_ha_at(&base).unwrap();
        let lab = Landed::over(env.meta.clone(), PREFIX);
        let t = authority.read().unwrap();
        assert_eq!(
            &t.record,
            lab.landed().record(),
            "T's landed record is live"
        );
        assert_eq!(t.record.base.as_ref(), Some(&base), "T froze E's head");
        let (claim, _) = authority.claim(&t, 2_000).unwrap();
        // B republishes T's base as its first set at E+1.
        let mut manifest = old.manifest;
        let uploads: Vec<_> = manifest
            .manifest
            .objects
            .iter()
            .map(|entry| {
                Upload::bytes(
                    if entry.role == cloud::ROLE_DATABASE {
                        cloud::ROLE_DATABASE
                    } else {
                        cloud::ROLE_BUNDLE
                    },
                    env.data
                        .raw(&format!(
                            "{PREFIX}sets/{}/objects/{}",
                            manifest.manifest.set_id, entry.sha256
                        ))
                        .unwrap(),
                )
            })
            .collect();
        manifest.manifest.set_id = cloud::new_set_id(2_000).unwrap();
        manifest.authority.epoch = claim.epoch;
        manifest.authority.writer_id = claim.writer_id.clone();
        env.sets
            .publish_ha(
                &authority,
                &claim,
                &manifest,
                &uploads,
                2_000,
                &cloud::fake::open,
            )
            .unwrap();
        // S2's claim receipt: T's revision, ETag and base.
        let target = serde_json::to_vec(&serde_json::json!({
            "account": "archive", "container": "data",
            "coordination_container": "coordination", "prefix": PREFIX,
        }))
        .unwrap();
        let archive: cloud::Target = serde_json::from_slice(&target).unwrap();
        let record = &t.record;
        let attempt = image::AttemptRecord {
            installation_id: record.installation_id.clone(),
            scope_id: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            target: archive.clone(),
            epoch: record.epoch,
            nonce: AttemptNonce::new(NONCE).hex(),
            revision: record.revision.clone(),
            etag: t.etag.clone(),
            base: image::BaseRef {
                set_id: base.set_id.clone(),
                epoch: base.epoch,
                sequence: base.sequence,
                manifest_sha256: base.manifest_sha256.clone(),
            },
        };
        let receipt = serde_json::to_vec(&image::Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: attempt.clone(),
            writer_id: claim.writer_id.clone(),
            claim_epoch: claim.epoch,
            claim_revision: claim.revision.clone(),
            claimed_unix_ms: 2_000,
        })
        .unwrap();
        image::decode_claim_receipt(&receipt).unwrap();
        env.meta
            .put(
                &image::coordination_name(PREFIX, claim.epoch, "claim.json"),
                &receipt,
                Cond::Create,
            )
            .unwrap();
        // S2's attempt history: the attempt registered under the trusted
        // context before its work, with its claim request.
        let context = Context {
            writer_profile: "disposable-v1".into(),
            incarnation: record.installation_id.clone(),
            scope: record.scope_id.clone(),
            lineage: record.lineage.clone(),
            store_prefix: PREFIX.into(),
            measurement: Some(MeasurementProfile {
                measurement_profile_id: "lane-a.1".into(),
                capacity_profile_digest: "a".repeat(64),
            }),
        };
        let root = tempfile::tempdir().unwrap();
        let history_epoch = root
            .path()
            .join(image::fingerprint(
                &record.installation_id,
                &record.scope_id,
                &record.lineage,
            ))
            .join(format!("e-{:020}", record.epoch));
        let directory = history_epoch.join(history::HISTORY);
        std::fs::create_dir_all(&directory).unwrap();
        let registration = Registration::new(
            attempt.clone(),
            context.clone(),
            &"b".repeat(32),
            &Reservation {
                id: "c".repeat(32),
                sample_revision: 1,
                peak: Peak {
                    additional_bytes: 4096,
                    inodes: 4,
                },
            },
            &Provenance {
                process: history::Process::Unavailable,
                replica: None,
                binary_sha256: "d".repeat(64),
            },
            1,
        );
        let request = ClaimRequest {
            schema: history::CLAIM_REQUEST_SCHEMA.into(),
            operation_id: registration.operation_id.clone(),
            nonce: attempt.nonce.clone(),
            epoch: attempt.epoch,
            revision: attempt.revision.clone(),
            etag: attempt.etag.clone(),
            requested_unix_ms: 2_000,
        };
        std::fs::write(
            directory.join(format!("{}.json", attempt.nonce)),
            serde_json::to_vec(&registration).unwrap(),
        )
        .unwrap();
        std::fs::write(
            directory.join(format!("{}.claim.json", attempt.nonce)),
            serde_json::to_vec(&request).unwrap(),
        )
        .unwrap();
        // B's fence: its first head opens the latch and records admission.
        let fence = WriterFence::disposable(
            AuthorityStore::new(env.meta.clone(), PREFIX.into()),
            claim.clone(),
            AttemptIdentity {
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                target: archive.clone(),
                epoch: claim.epoch,
                writer_id: claim.writer_id.clone(),
                attempt: AttemptNonce::new(NONCE),
            },
            ClaimLinkage {
                claim_receipt_sha256: cloud::sha_hex(&receipt),
                memory_binding_generation: PROFILE_GENERATION,
            },
            Budget {
                commits: 10,
                bytes: 1 << 20,
            },
        )
        .unwrap();
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        let observed = authority.read().unwrap();
        let head = observed.record.head.clone().expect("B's first set");
        fence.begin_ledger(head.sequence).unwrap();
        let cut = fence.cut_snapshot(head.sequence).unwrap();
        before_first_head(&env, &admission_name(PREFIX, claim.epoch));
        fence
            .confirm_snapshot(
                &cut,
                &SnapshotReceipt {
                    observed,
                    set_id: head.set_id.clone(),
                    database_sha256: head.chain_sha256.clone(),
                },
            )
            .unwrap();
        Self {
            env,
            lab,
            fence,
            target,
            archive,
            context,
            history: history_epoch,
            _root: root,
        }
    }

    fn landed(&self) -> &TransferLanded {
        self.lab.landed()
    }

    fn name(&self) -> String {
        admission_name(PREFIX, self.landed().epoch())
    }

    /// An object's exact receipt: its name, its bytes' digest and its ETag.
    fn exact(&self, name: &str) -> contract::ReceiptRef {
        let blob = self.env.meta.get(name, MAX_BYTES).unwrap();
        contract::ReceiptRef {
            locator: name.into(),
            digest: cloud::sha_hex(&blob.bytes),
            revision: blob.etag,
        }
    }

    /// Packet S's adapter over this archive, B's attempt history (C2c's
    /// local reader, until producer 1's ledger is wired) and the trusted
    /// target and context.
    fn startup_port(&self) -> StartupAdapter {
        StartupAdapter::new(
            self.env.sets.clone(),
            self.archive.clone(),
            store_id(&self.archive).unwrap(),
            self.context.clone(),
            Arc::new(LocalClaimHistory::new(self.history.clone())),
        )
    }

    /// Packet S's result: B's claim, before any first head is observed.
    fn startup(&self) -> contract::StartupBinding {
        ok(self.startup_port().claim(self.landed()), "S's claim")
    }

    /// The canonical `claim.json`'s exact binding, read without S.
    fn claim_binding(&self) -> contract::StartupBinding {
        let name = image::coordination_name(PREFIX, self.landed().epoch(), "claim.json");
        let blob = self.env.meta.get(&name, MAX_BYTES).unwrap();
        let receipt = image::decode_claim_receipt(&blob.bytes).unwrap();
        contract::StartupBinding {
            claim: self.exact(&name),
            epoch: receipt.claim_epoch,
            writer: receipt.writer_id,
            nonce: receipt.attempt.nonce,
            first_head: None,
        }
    }

    /// S3's adapter over this archive, its target and T's landed record,
    /// with the route binding generation `generation`.
    fn adapter(&self, generation: u64) -> Adapter {
        Adapter::new(
            self.env.sets.clone(),
            self.target.clone(),
            self.landed().record().clone(),
            generation,
        )
    }

    /// The admission port as lane I constructs it (item 8): the route
    /// binding generation is the trusted profile's.
    fn admission_port(&self) -> Adapter {
        self.adapter(PROFILE_GENERATION)
    }

    /// The admission receipts the suffix journaled.
    fn admissions(&self) -> Vec<contract::ReceiptRef> {
        self.lab
            .operations()
            .read_suffix_events(&self.lab.intent().operation_id)
            .unwrap()
            .events
            .into_iter()
            .filter_map(|payload| match payload.event {
                contract::SuffixEvent::AdmissionConfirmed { receipt, .. } => Some(receipt),
                _ => None,
            })
            .collect()
    }

    /// One run of E5's driver over `ports`. It is never complete here: the
    /// closure binding pends.
    fn run(&self, owned: &SuffixOwned, ports: &Ports) {
        let context = IdentityContext {
            reservation_id: self.landed().phase_two_id().into(),
            reservation_generation: 1,
            context_digest: "d".repeat(64),
            measurement_profile: "measurement-v1".into(),
        };
        let result =
            run_suffix(self.lab.operations(), owned, self.landed(), &context, ports).unwrap();
        assert!(matches!(result, SuffixResult::Pending(_)), "{result:?}");
    }
}

/// `result`'s value, or a panic naming its error.
fn ok<T>(result: Result<T, PortError>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(PortError::Pending(why)) => panic!("{what}: Pending {} {}", why.category, why.subject),
        Err(PortError::Unresolved(receipt)) => panic!("{what}: Unresolved {}", receipt.locator),
        Err(PortError::Refused(error)) => panic!("{what}: Refused {}", error.code),
    }
}

/// E5's ports around S3's adapter: the handoff, packet S's adapter, and
/// spies that count the closure binding (the step after admission) and
/// every route call, and pend.
struct Ports {
    startup: StartupAdapter,
    admission: Adapter,
    bindings: Cell<usize>,
    routes: Cell<usize>,
}

impl Ports {
    fn new(world: &World) -> Self {
        Self {
            startup: world.startup_port(),
            admission: world.admission_port(),
            bindings: Cell::new(0),
            routes: Cell::new(0),
        }
    }

    /// The closure bindings and the route calls so far.
    fn calls(&self) -> (usize, usize) {
        (self.bindings.get(), self.routes.get())
    }

    fn route(&self) -> PortError {
        self.routes.set(self.routes.get() + 1);
        pending("route")
    }
}

fn pending(subject: &str) -> PortError {
    PortError::Pending(contract::PendingReason {
        category: "Missing".into(),
        subject: subject.into(),
    })
}

impl HandoffPort for Ports {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        Ok(contract::ReceiptRef {
            locator: "guard/handoff".into(),
            digest: "a".repeat(64),
            revision: "1".into(),
        })
    }
}

impl RoutePort for Ports {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        Err(self.route())
    }
    fn publish(&self, _: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        Err(self.route())
    }
    fn read(&self, _: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        Err(self.route())
    }
}

impl ClosureReplayPort for Ports {
    fn binding(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        self.bindings.set(self.bindings.get() + 1);
        Err(pending("closure"))
    }
    fn resume(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        unreachable!("the closure binding pends")
    }
    fn begin(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        unreachable!("the closure binding pends")
    }
    fn supersede(&self, _: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        unreachable!("the closure binding pends")
    }
    fn finish(&self, _: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        unreachable!("the closure binding pends")
    }
    fn reresolve(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
        _: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        unreachable!("the closure binding pends")
    }
}

impl ClassificationPort for Ports {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        unreachable!("the closure binding pends")
    }
    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        unreachable!("the closure binding pends")
    }
}

impl SuffixPorts for Ports {
    type Handoff = Self;
    type Startup = StartupAdapter;
    type Admission = Adapter;
    type Route = Self;
    type Closure = Self;
    type Classification = Self;
    fn handoff(&self) -> &Self {
        self
    }
    fn startup(&self) -> &StartupAdapter {
        &self.startup
    }
    fn admission(&self) -> &Adapter {
        &self.admission
    }
    fn route(&self) -> &Self {
        self
    }
    fn closure(&self) -> &Self {
        self
    }
    fn classification(&self) -> &Self {
        self
    }
}

/// S's claim, K1's first head over T's record, then the admission record's
/// exact receipt: never the first head's or the claim's.
#[test]
fn the_production_port_composes_ss_claim_with_its_first_head_and_record() {
    let world = World::new();
    let port = world.admission_port();
    let claim = world.startup();
    assert_eq!(
        claim,
        world.claim_binding(),
        "S's result is the claim's exact binding"
    );
    let startup = ok(port.first_head(world.landed(), &claim), "first head");
    let first = world.exact(&first_head_name(PREFIX, world.landed().epoch()));
    assert_eq!(startup.first_head.as_ref(), Some(&first), "K1's first head");
    assert_eq!(
        contract::StartupBinding {
            first_head: None,
            ..startup.clone()
        },
        claim,
        "S's claim, unchanged"
    );
    let admitted = ok(port.admitted(&startup), "admission");
    assert_eq!(admitted, world.exact(&world.name()), "the record's receipt");
    assert_ne!(admitted.revision, first.revision);
    assert_ne!(admitted.revision, claim.claim.revision);
}

/// The route binding generation is the trusted profile's. Built with L's
/// generation or a route generation A instead, the port refuses B's first
/// head, so no admission is ever read.
#[test]
fn the_route_binding_generation_is_the_profiles_never_l_or_a() {
    let world = World::new();
    let claim = world.startup();
    let lifecycle = world.landed().lifecycle_generation().0;
    for generation in [lifecycle, ROUTE_GENERATION] {
        assert_ne!(generation, PROFILE_GENERATION);
        match world.adapter(generation).first_head(world.landed(), &claim) {
            Err(PortError::Pending(why)) => {
                assert_eq!(
                    (why.category.as_str(), why.subject.as_str()),
                    ("Invalid", "first-head")
                )
            }
            _ => panic!("generation {generation} must refuse the first head"),
        }
    }
    ok(
        world.admission_port().first_head(world.landed(), &claim),
        "the profile's generation",
    );
}

/// A run stops at admission, before the closure binding, so it never calls
/// the route, when the record is missing, unreadable, malformed or binds
/// another startup. Unbroken, the same run confirms the record's exact
/// receipt and reaches the closure binding.
#[test]
fn missing_changed_or_unreadable_admission_makes_no_route_call() {
    let world = World::new();
    let owned = world.lab.claim("whole").unwrap();
    let ports = Ports::new(&world);
    world.run(&owned, &ports);
    assert_eq!(ports.calls(), (1, 0), "the closure binding is reached");
    assert_eq!(world.admissions(), [world.exact(&world.name())]);
    type Break = fn(&World);
    let cases: [(&str, Break); 5] = [
        ("missing", |w| w.env.meta.remove(&w.name())),
        ("unreadable", |w| {
            w.env.meta.fault(Op::Get, &w.name(), Fault::Refuse, 0, 1)
        }),
        ("malformed", |w| w.env.meta.set_raw(&w.name(), b"{}")),
        ("another startup", |w| {
            let mut record = decode(&w.env.meta.raw(&w.name()).unwrap()).unwrap();
            record.attempt_nonce = "a".repeat(32);
            w.env.meta.set_raw(&w.name(), &record.encode().unwrap());
        }),
        ("an earlier head", |w| {
            let mut record = decode(&w.env.meta.raw(&w.name()).unwrap()).unwrap();
            record.opened_head.sequence -= 1;
            w.env.meta.set_raw(&w.name(), &record.encode().unwrap());
        }),
    ];
    for (why, break_admission) in cases {
        let world = World::new();
        break_admission(&world);
        let owned = world.lab.claim("broken").unwrap();
        let ports = Ports::new(&world);
        world.run(&owned, &ports);
        assert_eq!(ports.calls(), (0, 0), "{why}: no closure binding, no route");
        assert!(world.admissions().is_empty(), "{why}: no admission event");
    }
}

/// B serves, its latch open, before its admission record is published: the
/// run stops at admission. Once the record is published, a rerun confirms
/// it and reaches the closure binding.
#[test]
fn admission_may_lag_a_latch_that_is_already_open() {
    let world = World::with(|env, name| env.meta.fault(Op::Put, name, Fault::Refuse, 0, 1));
    world.fence.admit_mutation().expect("B's latch is open");
    assert!(
        world.env.meta.raw(&world.name()).is_none(),
        "not yet recorded"
    );
    let owned = world.lab.claim("lag").unwrap();
    let ports = Ports::new(&world);
    world.run(&owned, &ports);
    assert_eq!(ports.calls(), (0, 0), "serving is not recorded admission");
    assert!(world.admissions().is_empty());
    world.fence.retry_admission_record(Instant::now(), false);
    let exact = world.exact(&world.name());
    world.run(&owned, &ports);
    assert_eq!(ports.calls(), (1, 0));
    assert_eq!(world.admissions(), [exact]);
}

/// A rerun rereads the record: rewritten (the same bytes, a new ETag) or
/// removed after its event was journaled, it stops the rerun at admission.
#[test]
fn a_rerun_rereads_admission_and_never_trusts_its_event() {
    let world = World::new();
    let owned = world.lab.claim("rerun").unwrap();
    let ports = Ports::new(&world);
    world.run(&owned, &ports);
    let exact = world.exact(&world.name());
    assert_eq!(ports.calls(), (1, 0));
    assert_eq!(world.admissions(), std::slice::from_ref(&exact));
    let bytes = world.env.meta.raw(&world.name()).unwrap();
    world.env.meta.set_raw(&world.name(), &bytes);
    assert_ne!(world.exact(&world.name()).revision, exact.revision);
    world.run(&owned, &ports);
    assert_eq!(ports.calls(), (1, 0), "rewritten: stopped at admission");
    world.env.meta.remove(&world.name());
    world.run(&owned, &ports);
    assert_eq!(ports.calls(), (1, 0), "removed: stopped at admission");
    assert_eq!(world.admissions(), [exact], "the one journaled event");
}

/// A later epoch fences B: S and A both refuse with the fence, never
/// Pending, and E5's run stops before any closure binding, route call or
/// admission event. A managed transfer cannot start while this suffix holds
/// the target's lifecycle guard (`lifecycle_guard_held`), so the authority's
/// own transfer step moves E+1 to E+2 here.
#[test]
fn a_later_transfer_fences_s_and_a_alike() {
    let world = World::new();
    let owned = world.lab.claim("fenced").unwrap();
    let authority = AuthorityStore::new(world.env.meta.clone(), PREFIX.into());
    let current = authority.read().unwrap();
    let later = authority
        .prepare_transfer(&current, current.record.epoch, &current.record.revision)
        .unwrap();
    assert_eq!(later.record.epoch, world.landed().epoch() + 1);
    let fenced = |what: &str, result: Result<contract::StartupBinding, PortError>| match result {
        Err(PortError::Refused(error)) => assert_eq!(error.code, "writer_fenced", "{what}"),
        Err(PortError::Pending(why)) => panic!("{what}: Pending {} {}", why.category, why.subject),
        Err(PortError::Unresolved(receipt)) => panic!("{what}: Unresolved {}", receipt.locator),
        Ok(binding) => panic!("{what}: accepted {binding:?}"),
    };
    fenced("S", world.startup_port().claim(world.landed()));
    fenced(
        "A",
        world
            .admission_port()
            .first_head(world.landed(), &world.claim_binding()),
    );
    let ports = Ports::new(&world);
    let context = IdentityContext {
        reservation_id: world.landed().phase_two_id().into(),
        reservation_generation: 1,
        context_digest: "d".repeat(64),
        measurement_profile: "measurement-v1".into(),
    };
    let refused = run_suffix(
        world.lab.operations(),
        &owned,
        world.landed(),
        &context,
        &ports,
    )
    .expect_err("a fenced successor's suffix refuses");
    assert_eq!(refused.code, "writer_fenced");
    assert_eq!(ports.calls(), (0, 0));
    assert!(world.admissions().is_empty());
}

/// A fence dominates missing or invalid claim evidence. Once the authority
/// is past E+1, nothing at E+1 can be admitted: A reads the authority first
/// and refuses with the fence, and S's contract is "a missing claim is
/// Pending or a definite fencing refusal". So S refuses with the fence too,
/// rather than leaving the suffix Pending on evidence that can never count.
#[test]
fn a_fence_dominates_missing_or_invalid_claim_evidence() {
    let code = |result: Result<contract::StartupBinding, PortError>| match result {
        Err(PortError::Refused(error)) => error.code.to_string(),
        Err(PortError::Pending(why)) => format!("Pending {} {}", why.category, why.subject),
        Err(PortError::Unresolved(receipt)) => format!("Unresolved {}", receipt.locator),
        Ok(_) => "accepted".into(),
    };
    let mut observed = Vec::new();
    for variant in ["claim absent", "claim request absent", "claim malformed"] {
        let world = World::new();
        let binding = world.claim_binding();
        match variant {
            "claim absent" => {
                world.env.meta.remove(&binding.claim.locator);
            }
            "claim request absent" => std::fs::remove_file(
                world
                    .history
                    .join(history::HISTORY)
                    .join(format!("{}.claim.json", binding.nonce)),
            )
            .unwrap(),
            "claim malformed" => world.env.meta.set_raw(&binding.claim.locator, b"{broken"),
            _ => unreachable!(),
        }
        let authority = AuthorityStore::new(world.env.meta.clone(), PREFIX.into());
        let current = authority.read().unwrap();
        authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        assert_eq!(
            code(world.admission_port().first_head(world.landed(), &binding)),
            "writer_fenced",
            "A, {variant}"
        );
        observed.push((variant, code(world.startup_port().claim(world.landed()))));
    }
    assert!(
        observed.iter().all(|(_, code)| code == "writer_fenced"),
        "S under a later epoch: {observed:?}"
    );
}
