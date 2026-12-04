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
//! - S's result is the `StartupBinding` of the canonical `claim.json`, as
//!   E5's frozen `StartupPort` returns it, read here until packet S lands.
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
};
use crate::server::{
    authority::{AuthorityStore, WriterProfile},
    cloud_backup::{
        self as cloud, Cond, ObjectStore, Upload,
        fake::{Fault, Op},
    },
    cloud_recovery::tests::{Env, setup_ha_profiled},
    reader_apply::closure,
    tenant_provisioning::{SuffixOwned, TransferLanded, landed_fixture::Landed},
    writer_authority::image,
    writer_fence::{
        State, WriterFence,
        admission::{Budget, SnapshotReceipt},
        admission_record::{Adapter, MAX_BYTES, admission_name, decode},
        attempt::{AttemptIdentity, AttemptNonce, ClaimLinkage},
        first_head::first_head_name,
    },
};
use std::{cell::Cell, time::Instant};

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
        let record = &t.record;
        let receipt = serde_json::to_vec(&image::Receipt {
            schema: "vlite.writer-image-receipt/1".into(),
            attempt: image::AttemptRecord {
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                target: serde_json::from_slice(&target).unwrap(),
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
            },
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
        // B's fence: its first head opens the latch and records admission.
        let fence = WriterFence::disposable(
            AuthorityStore::new(env.meta.clone(), PREFIX.into()),
            claim.clone(),
            AttemptIdentity {
                installation_id: record.installation_id.clone(),
                scope_id: record.scope_id.clone(),
                lineage: record.lineage.clone(),
                target: serde_json::from_slice(&target).unwrap(),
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

    /// Packet S's result: the canonical `claim.json`, as E5's frozen
    /// `StartupPort` returns it, before any first head is observed.
    fn startup(&self) -> contract::StartupBinding {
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

/// E5's ports around S3's adapter: the handoff, S's claim, and spies that
/// count the closure binding (the step after admission) and every route
/// call, and pend.
struct Ports {
    startup: contract::StartupBinding,
    admission: Adapter,
    bindings: Cell<usize>,
    routes: Cell<usize>,
}

impl Ports {
    fn new(world: &World) -> Self {
        Self {
            startup: world.startup(),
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

impl StartupPort for Ports {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        Ok(self.startup.clone())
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
    type Startup = Self;
    type Admission = Adapter;
    type Route = Self;
    type Closure = Self;
    type Classification = Self;
    fn handoff(&self) -> &Self {
        self
    }
    fn startup(&self) -> &Self {
        self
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
