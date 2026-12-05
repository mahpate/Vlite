//! DD-009 slice E, the E6 review's ruling 1: E5's driver composed with K3,
//! E4 and E6 through `work`. A [`Composed`] runner drives the real driver
//! (`driver::run_suffix`) over ports that act for real wherever this crate
//! can: the guard's handoff, K3's reader closure (`closure::begin`,
//! `finish`, `resume` and `reresolve`) over the reader-enrollment fixture's
//! authentic records, at T's epoch, and E4's route publication on the Lab's
//! control state, read back from its slot. Only the successor's claim, its
//! first head, its admission and the volumes' classification are evidence
//! fixtures. Nothing forges the completion: the driver resolves it, and
//! `work` hands it to E6 (`end_suffix`).

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::*;
use crate::server::cloud_recovery::tests::Env;
use crate::server::control_state::route_digest;
use crate::server::reader_apply::enrollment::{self, Expect, VerifiedEnrollment};

type KResult<T> = Result<T, closure::ClosureError>;

/// The reader-enrollment object the binding names.
const ENROLLMENT: &str = "ops/reader-materializations/tenant/app/g8/enrollment.json";

/// What the classification port answers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Classify {
    /// Two volumes, each committed.
    Commits,
    /// Two volumes, the first one pending.
    Pending,
    /// No volume at all: the roster is empty.
    Empty,
}

/// The driver over composed ports, as `work`'s suffix runner. `readers`
/// chooses K3's closure kind: a reader fleet to hand over (`Handoff`), or
/// none desired (`NoReadersRequired`).
struct Composed<'a> {
    lab: &'a Lab,
    readers: bool,
    classify: Cell<Classify>,
    /// The epoch the first head names in place of the claim's, if set.
    head_epoch: Cell<Option<u64>>,
    env: Env,
    verified: VerifiedEnrollment,
    enrollment: Vec<u8>,
    binding: closure::Binding,
    inventory: closure::Inventory,
    closures: Vec<closure::ReferenceClosure>,
    /// K3's plan, fixed by its first read: its route publishes at the
    /// control state's next generation then.
    plan: RefCell<Option<closure::Plan>>,
    owner: RefCell<closure::Owner>,
    entries: RefCell<Vec<closure::Entry>>,
    holds: RefCell<BTreeMap<String, closure::HeldReference>>,
    journals: RefCell<BTreeMap<String, Vec<u8>>>,
    /// The closure kinds the classification was handed.
    kinds: RefCell<Vec<&'static str>>,
    runs: Cell<usize>,
}

fn receipt(name: &str) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator: name.into(),
        digest: cloud_backup::sha_hex(name.as_bytes()),
        revision: format!("native-{name}"),
    }
}

fn object(name: &str, digest: &str) -> closure::ObjectRef {
    closure::ObjectRef {
        name: name.into(),
        sha256: digest.into(),
        etag: format!("etag-{name}"),
    }
}

fn reference(head: HeadRef) -> closure::ReferenceClosure {
    closure::ReferenceClosure {
        manifest: object(
            &format!("sets/{}/manifest", head.set_id),
            &head.manifest_sha256,
        ),
        segments: vec![object(
            &format!("sets/{}/database", head.set_id),
            &"d".repeat(64),
        )],
        index: head.index_sha256.as_ref().map(|d| object("index", d)),
        head,
    }
}

fn root(name: &str) -> closure::Root {
    closure::Root {
        volume: "volume".into(),
        ancestors: vec!["root".into(), name.into()],
    }
}

fn kerror(error: closure::ClosureError) -> driver::PortError {
    driver::PortError::Pending(contract::PendingReason {
        category: "Changed".into(),
        subject: format!("K3 {error:?}"),
    })
}

impl<'a> Composed<'a> {
    /// For the transfer `operation`, reserved in `lab`.
    fn new(lab: &'a Lab, operation: &str, readers: bool, classify: Classify) -> Self {
        let (env, _, bytes) = enrollment::tests::fixture();
        let verified =
            enrollment::verify(&env.sets, "vlite/prod/", &bytes, Expect::default()).unwrap();
        let t = verified.target();
        let observed = env.sets.read_authority().unwrap().unwrap().record;
        let current = vec![reference(observed.base.unwrap())];
        let anchor = HeadRef {
            epoch: t.selected_head.epoch,
            set_id: t.selected_head.set_id.clone(),
            manifest_sha256: t.selected_head.manifest_sha256.clone(),
            index_sha256: t.selected_head.index_sha256.clone(),
            sequence: t.selected_head.sequence,
            chain_sha256: t.selected_head.chain_sha256.clone(),
        };
        let mut replacement = vec![reference(anchor)];
        let head = observed.head.unwrap();
        if replacement[0].head != head {
            replacement.push(reference(head.clone()));
        }
        let mut record = serde_json::to_value(verified.binding())
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        record.insert("schema".into(), "vlite.reader-enrollment-binding/1".into());
        record.insert("operation_id".into(), "reader-materialization".into());
        let enrollment = serde_json::to_vec(&record).unwrap();
        let lifecycle_generation = lab
            .snapshot()
            .lifecycle(SEEDED)
            .map(|entry| entry.generation)
            .unwrap();
        let binding = closure::Binding {
            operation: operation.into(),
            lifecycle_generation,
            epoch: t.epoch,
            writer: t.writer_id.clone(),
            nonce: t.startup_attempt_nonce.clone(),
            binding_generation: t.memory_binding_generation,
            authority: closure::Authority::ReaderEnrollment(closure::ObjectRef {
                name: ENROLLMENT.into(),
                sha256: cloud_backup::sha_hex(&enrollment),
                etag: "enrollment-etag".into(),
            }),
        };
        let inventory = closure::Inventory {
            revision: "inventory-etag".into(),
            configuration_sha256: "f".repeat(64),
            desired: usize::from(readers),
            old: if readers {
                vec![closure::Reader {
                    id: "old".into(),
                    slot: root("old"),
                    head: current[0].head.clone(),
                }]
            } else {
                vec![]
            },
            successors: if readers {
                vec![closure::Reader {
                    id: "new".into(),
                    slot: root("new"),
                    head,
                }]
            } else {
                vec![]
            },
            current,
            replacement,
            inflight: vec![],
            restores: vec![],
            writer_roots: vec![root("writer")],
        };
        let closures = inventory
            .current
            .iter()
            .chain(&inventory.replacement)
            .cloned()
            .collect();
        Self {
            lab,
            readers,
            classify: Cell::new(classify),
            head_epoch: Cell::new(None),
            env,
            verified,
            enrollment,
            binding,
            inventory,
            closures,
            plan: RefCell::new(None),
            owner: RefCell::new(closure::Owner {
                owner_digest: "a".repeat(64),
                fence: 1,
            }),
            entries: RefCell::new(vec![]),
            holds: RefCell::new(BTreeMap::new()),
            journals: RefCell::new(BTreeMap::new()),
            kinds: RefCell::new(vec![]),
            runs: Cell::new(0),
        }
    }

    /// The successor's route at T's epoch: dedicated, writer-only, with
    /// the binding's generation, and reader-routed only with a fleet.
    fn route(&self) -> Route {
        let mut route = Route::dedicated_for_test(SEEDED, self.binding.epoch);
        route.binding_generation = self.binding.binding_generation;
        route.reader = self.readers.then(|| "https://reader.example".into());
        route
    }

    fn plan(&self) -> closure::Plan {
        self.plan
            .borrow_mut()
            .get_or_insert_with(|| closure::Plan {
                route: closure::Route {
                    generation: self.lab.snapshot().generation() + 1,
                    sha256: route_digest(&self.route()),
                    readers: if self.readers {
                        vec!["new".into()]
                    } else {
                        vec![]
                    },
                    binding_generation: self.binding.binding_generation,
                },
                binding: self.binding.clone(),
                inventory: self.inventory.clone(),
            })
            .clone()
    }

    /// The route binding the slot's receipt makes for `plan`, if the slot
    /// holds the receipt of exactly that route at its planned generation.
    fn bound(
        &self,
        snapshot: &Snapshot,
        plan: &driver::RoutePlan,
    ) -> Option<contract::RouteBinding> {
        let Some(Slot::Reserved {
            receipt: Some(receipt),
            ..
        }) = snapshot.lifecycle(SEEDED).map(|entry| &entry.slot)
        else {
            return None;
        };
        if receipt.route_digest != route_digest(&plan.route)
            || receipt.generation != plan.route_generation
        {
            return None;
        }
        Some(contract::RouteBinding {
            receipt: contract::ReceiptRef {
                locator: format!("control-state/lifecycle/{SEEDED}"),
                digest: cloud_backup::sha_hex(&serde_json::to_vec(receipt).unwrap()),
                revision: receipt.generation.to_string(),
            },
            generation: receipt.generation,
            route_digest: receipt.route_digest.clone(),
            plan_digest: cloud_backup::sha_hex(&serde_json::to_vec(&self.plan()).unwrap()),
        })
    }

    /// Whether the control state publishes K3's planned route.
    fn published(&self) -> bool {
        let plan = self.plan();
        matches!(
            self.lab.snapshot().lifecycle(SEEDED).map(|entry| &entry.slot),
            Some(Slot::Reserved { receipt: Some(receipt), .. })
                if receipt.route_digest == plan.route.sha256
                    && receipt.generation == plan.route.generation
        )
    }

    /// The references K3 still holds, by their closures.
    fn held(&self) -> Vec<closure::ReferenceClosure> {
        self.holds
            .borrow()
            .values()
            .map(|held| held.closure.clone())
            .collect()
    }
}

impl closure::ClosurePort for Composed<'_> {
    fn plan(&self) -> KResult<closure::Plan> {
        Ok(Composed::plan(self))
    }
    fn enrollment(&self, name: &str) -> KResult<(Vec<u8>, String)> {
        assert_eq!(name, ENROLLMENT);
        Ok((self.enrollment.clone(), "enrollment-etag".into()))
    }
    fn pin_names(&self) -> KResult<Vec<String>> {
        Ok(vec![])
    }
    fn pin_object(&self, _: &str) -> KResult<(Vec<u8>, String)> {
        Err(closure::ClosureError::Unavailable("no pin"))
    }
    fn closure(&self, head: &HeadRef) -> KResult<closure::ReferenceClosure> {
        self.closures
            .iter()
            .find(|c| &c.head == head)
            .cloned()
            .ok_or(closure::ClosureError::Unavailable("archive"))
    }
    fn hold(
        &self,
        id: &str,
        closure: &closure::ReferenceClosure,
        reason: &str,
    ) -> KResult<closure::HeldReference> {
        let held = closure::HeldReference {
            id: id.into(),
            reason: reason.into(),
            closure: closure.clone(),
        };
        if let Some(prior) = self.holds.borrow().get(id) {
            assert_eq!(prior, &held);
            return Ok(prior.clone());
        }
        self.holds.borrow_mut().insert(id.into(), held.clone());
        Ok(held)
    }
    fn held(&self, id: &str) -> KResult<Option<closure::HeldReference>> {
        Ok(self.holds.borrow().get(id).cloned())
    }
    fn release(
        &self,
        held: &closure::HeldReference,
        _: &closure::Binding,
        owner: &closure::Owner,
    ) -> KResult<()> {
        assert_eq!(&*self.owner.borrow(), owner);
        assert_eq!(self.holds.borrow_mut().remove(&held.id), Some(held.clone()));
        Ok(())
    }
    fn serving(&self, reader: &str) -> KResult<closure::Serving> {
        assert!(self.published(), "serving before the route");
        let plan = Composed::plan(self);
        Ok(closure::Serving {
            reader: reader.into(),
            epoch: plan.binding.epoch,
            writer: plan.binding.writer.clone(),
            nonce: plan.binding.nonce.clone(),
            binding_generation: plan.binding.binding_generation,
            head: plan.inventory.successors[0].head.clone(),
        })
    }
    fn route(&self) -> KResult<closure::Route> {
        if !self.published() {
            return Err(closure::ClosureError::Unavailable("route not applied"));
        }
        Ok(Composed::plan(self).route)
    }
    fn drain(&self) -> KResult<closure::DrainProof> {
        assert!(self.published(), "drain before the route");
        self.read_drain()
    }
    fn read_drain(&self) -> KResult<closure::DrainProof> {
        Ok(closure::DrainProof {
            inventory_revision: self.inventory.revision.clone(),
            settled: vec![],
            outstanding: vec![],
        })
    }
    fn journal(&self, digest: &str, bytes: &[u8]) -> KResult<()> {
        self.journals
            .borrow_mut()
            .insert(digest.into(), bytes.to_vec());
        Ok(())
    }
    fn read_journal(&self, digest: &str) -> KResult<Vec<u8>> {
        self.journals
            .borrow()
            .get(digest)
            .cloned()
            .ok_or(closure::ClosureError::Unavailable("journal"))
    }
}

impl closure::ClosureIndex for Composed<'_> {
    fn owner(&self, _: &closure::Binding) -> KResult<closure::Owner> {
        Ok(self.owner.borrow().clone())
    }
    fn entries(&self, _: &closure::Binding) -> KResult<Vec<closure::Entry>> {
        Ok(self.entries.borrow().clone())
    }
    fn append(&self, entry: &closure::Entry) -> KResult<()> {
        assert_eq!(&entry.owner, &*self.owner.borrow());
        assert_eq!(
            entry.previous,
            self.entries
                .borrow()
                .last()
                .map(|e| cloud_backup::sha_hex(&serde_json::to_vec(e).unwrap()))
        );
        self.entries.borrow_mut().push(entry.clone());
        Ok(())
    }
}

impl driver::HandoffPort for Composed<'_> {
    fn hand_over(
        &self,
        landed: &TransferLanded,
    ) -> Result<contract::ReceiptRef, driver::PortError> {
        self.lab
            .guards()
            .enable_writes(SEEDED, landed.operation_id())
            .map_err(driver::PortError::Refused)?;
        Ok(receipt("handoff"))
    }
}

impl driver::StartupPort for Composed<'_> {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, driver::PortError> {
        Ok(contract::StartupBinding {
            claim: receipt("claim"),
            epoch: self.binding.epoch,
            writer: self.binding.writer.clone(),
            nonce: self.binding.nonce.clone(),
            first_head: None,
        })
    }
}

impl driver::AdmissionPort for Composed<'_> {
    fn first_head(
        &self,
        _: &TransferLanded,
        startup: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, driver::PortError> {
        Ok(contract::StartupBinding {
            epoch: self.head_epoch.get().unwrap_or(startup.epoch),
            first_head: Some(receipt("first-head")),
            ..startup.clone()
        })
    }
    fn admitted(
        &self,
        _: &contract::StartupBinding,
    ) -> Result<contract::ReceiptRef, driver::PortError> {
        Ok(receipt("admission"))
    }
}

impl driver::RoutePort for Composed<'_> {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<driver::RouteTarget, driver::PortError> {
        let expected_route = match self.lab.snapshot().lifecycle(SEEDED).map(|e| &e.slot) {
            Some(Slot::Reserved {
                receipt: Some(receipt),
                ..
            }) => Some(receipt.route_digest.clone()),
            Some(Slot::Reserved { expected_route, .. }) => expected_route.clone(),
            other => panic!("the transfer's slot: {other:?}"),
        };
        Ok(driver::RouteTarget {
            expected_route,
            route: self.route(),
        })
    }
    fn publish(
        &self,
        plan: &driver::RoutePlan,
    ) -> Result<contract::RouteBinding, driver::PortError> {
        assert!(
            matches!(
                self.entries.borrow().last().map(|entry| &entry.event),
                Some(closure::Event::Checkpoint { .. })
            ),
            "publish before K3's Prepared checkpoint"
        );
        let published = self
            .lab
            .deployments()
            .objects
            .update(NOW, |s| {
                s.transfer_route(
                    &plan.tenant,
                    &plan.operation_id,
                    plan.lifecycle_generation,
                    plan.expected_route.as_deref(),
                    &plan.route,
                    plan.route_generation,
                    &plan.proof_digest,
                )
            })
            .map_err(driver::PortError::Refused)?;
        self.bound(&published, plan)
            .ok_or_else(|| driver::PortError::Unresolved(receipt("route")))
    }
    fn read(
        &self,
        plan: &driver::RoutePlan,
    ) -> Result<Option<contract::RouteBinding>, driver::PortError> {
        Ok(self.bound(&self.lab.snapshot(), plan))
    }
}

impl driver::ClosureReplayPort for Composed<'_> {
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        _: &contract::StartupBinding,
    ) -> Result<closure::Binding, driver::PortError> {
        assert_eq!(identity.operation_id, self.binding.operation);
        Ok(self.binding.clone())
    }
    fn resume(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::Resumed, driver::PortError> {
        *self.owner.borrow_mut() = owner.clone();
        closure::resume(self, self, &self.env.sets, &self.verified, binding, owner).map_err(kerror)
    }
    fn begin(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::ParentHeld, driver::PortError> {
        *self.owner.borrow_mut() = owner.clone();
        closure::begin(self, self, &self.env.sets, &self.verified, binding, owner).map_err(kerror)
    }
    fn supersede(&self, _: closure::ParentHeld) -> Result<closure::ParentHeld, driver::PortError> {
        Err(kerror(closure::ClosureError::Changed(
            "no superseding plan",
        )))
    }
    fn finish(
        &self,
        held: closure::ParentHeld,
    ) -> Result<closure::ResolvedClosure, driver::PortError> {
        held.finish(self, self, &self.env.sets, &self.verified)
            .map_err(kerror)
    }
    fn reresolve(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, driver::PortError> {
        closure::reresolve(
            self,
            self,
            &self.env.sets,
            &self.verified,
            binding,
            owner,
            digest,
        )
        .map_err(kerror)
    }
}

impl driver::ClassificationPort for Composed<'_> {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, driver::PortError> {
        if self.classify.get() == Classify::Empty {
            return Ok(vec![]);
        }
        Ok(["volume-b", "volume-a"]
            .into_iter()
            .map(|volume| contract::VolumeRoundRef {
                volume: volume.into(),
                round: format!("round-{volume}"),
                roster_revision: "roster-etag".into(),
                inventory_revision: "inventory-etag".into(),
                dependencies: vec![receipt("dependency")],
            })
            .collect())
    }
    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<driver::VolumeOutcome, driver::PortError> {
        self.kinds.borrow_mut().push(match readers.kind() {
            closure::ClosureKind::Handoff => "Handoff",
            closure::ClosureKind::NoReadersRequired(_) => "NoReadersRequired",
        });
        if self.classify.get() == Classify::Pending {
            return Ok(driver::VolumeOutcome::Pending(vec![
                contract::PendingReason {
                    category: "Capacity".into(),
                    subject: round.volume.clone(),
                },
            ]));
        }
        Ok(driver::VolumeOutcome::Committed(receipt(&format!(
            "quarantine/{}",
            round.volume
        ))))
    }
}

impl driver::SuffixPorts for Composed<'_> {
    type Handoff = Self;
    type Startup = Self;
    type Admission = Self;
    type Route = Self;
    type Closure = Self;
    type Classification = Self;
    fn handoff(&self) -> &Self {
        self
    }
    fn startup(&self) -> &Self {
        self
    }
    fn admission(&self) -> &Self {
        self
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

impl transfer::SuffixRunner for Composed<'_> {
    fn ready(&self) -> Result<(), ApiError> {
        Ok(())
    }

    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        self.runs.set(self.runs.get() + 1);
        let context = driver::IdentityContext {
            reservation_id: landed.phase_two_id().into(),
            reservation_generation: 1,
            context_digest: "d".repeat(64),
            measurement_profile: "measurement-v1".into(),
        };
        driver::run_suffix(ops, owned, landed, &context, self)
    }
}

/// The kinds of the suffix log's events, in order.
fn kinds(lab: &Lab, id: &str) -> Vec<String> {
    lab.deployments()
        .ops
        .read_suffix_events(id)
        .unwrap()
        .events
        .iter()
        .map(|payload| {
            serde_json::to_value(&payload.event).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect()
}

/// A transfer reserved in `lab` for the seeded tenant: its ID.
fn reserved(lab: &Lab) -> String {
    let report = lab.report(SEEDED).unwrap();
    lab.reserved(&request("transfer-1", SEEDED, &report))
}

/// The transfer `id` keeps custody after its route was published: the
/// guard write-enabled by it, its slot held with the route's receipt,
/// nothing sealed, and its suffix open.
fn custody_after_publication(lab: &Lab, id: &str) {
    assert_eq!(lab.guard(), Some((State::WriteEnabled, id.to_owned())));
    assert!(
        matches!(
            lab.slot(SEEDED),
            Some(Slot::Reserved { operation_id, receipt: Some(_), .. }) if operation_id == id
        ),
        "{:?}",
        lab.slot(SEEDED)
    );
    assert_eq!(lab.terminal(id), None);
    let journal = journal_of(lab, id);
    assert!(!journal.closed, "the suffix stays open");
    assert_eq!(
        journal.suffix.and_then(|suffix| suffix.completion_digest),
        None
    );
}

/// The events of one run of the driver that completes, in its order (D3).
const COMPLETED: [&str; 14] = [
    "LandedBound",
    "HandoffConfirmed",
    "ClaimObserved",
    "FirstHeadObserved",
    "AdmissionConfirmed",
    "ReaderPlanPrepared",
    "RouteObserved",
    "ReaderClosed",
    "RoundClosed",
    "QuarantineCommitted",
    "RoundClosed",
    "QuarantineCommitted",
    "CompletionResolved",
    "SealPrepared",
];

/// DD-009 slice E, the E6 review's ruling 1: a completion the driver
/// resolves over K3's closure and E4's route ends the transfer through
/// `work`, for both closure kinds. One work runs T, claims the suffix and
/// runs the driver: the handoff, K3 `Prepared`, the route published at
/// T's epoch at K3's planned generation, K3 `Closed`, both volumes
/// committed and the completion resolved. E6 then seals `Succeeded` with
/// the slot's receipt of exactly that route, closes the suffix, and
/// releases the guard and then the slot. K3 released the old readers'
/// references and still holds the replacement's. Later work finds the
/// transfer ended and writes nothing.
#[test]
fn dd009_compose_a_driver_completion_ends_the_transfer_through_work() {
    for (readers, kind) in [(true, "Handoff"), (false, "NoReadersRequired")] {
        let lab = Lab::listed();
        let id = reserved(&lab);
        let composed = Composed::new(&lab, &id, readers, Classify::Commits);
        let worked = lab.work_by(&id, "worker-1", &composed).unwrap();
        assert_eq!(
            (
                &worked["outcome"],
                &worked["transfer"]["epoch"],
                &worked["transfer"]["journal_recorded"],
                &worked["transfer"]["ended"],
                &worked["transfer"]["suffix_pending"]
            ),
            (
                &json!("transferred"),
                &json!(2),
                &json!(true),
                &json!(true),
                &Value::Null
            ),
            "{kind}: {worked}"
        );
        assert_eq!(
            composed.binding.epoch, 2,
            "{kind}: K3's binding is at T's epoch"
        );
        ended_by_suffix(&lab, &id);
        assert_eq!(kinds(&lab, &id), COMPLETED, "{kind}");
        assert!(
            composed.kinds.borrow().iter().all(|seen| *seen == kind),
            "{kind}: {:?}",
            composed.kinds.borrow()
        );
        let plan = composed.plan();
        let Some(TerminalOutcome::Succeeded { receipt }) = lab.terminal(&id) else {
            panic!("{kind}: {:?}", lab.terminal(&id))
        };
        assert_eq!(
            (
                receipt.operation_id.as_str(),
                receipt.route_digest.as_str(),
                receipt.generation,
                receipt.epoch
            ),
            (
                id.as_str(),
                plan.route.sha256.as_str(),
                plan.route.generation,
                2
            ),
            "{kind}"
        );
        assert_eq!(
            lab.snapshot().record_for(SEEDED),
            Some(&composed.route()),
            "{kind}: the published route"
        );
        let journal = journal_of(&lab, &id);
        assert!(journal.closed, "{kind}");
        let completion = lab
            .deployments()
            .ops
            .read_suffix_events(&id)
            .unwrap()
            .events
            .into_iter()
            .find_map(|payload| match payload.event {
                contract::SuffixEvent::CompletionResolved { completion, .. } => Some(completion),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            journal.suffix.unwrap().completion_digest,
            Some(cloud_backup::sha_hex(
                &serde_json::to_vec(&completion).unwrap()
            )),
            "{kind}: the suffix closed with the completion the driver resolved"
        );
        assert_eq!(
            completion.route.plan_digest,
            cloud_backup::sha_hex(&serde_json::to_vec(&plan).unwrap())
        );
        let held = composed.held();
        assert_eq!(
            held.len(),
            plan.inventory.replacement.len(),
            "{kind}: K3 holds the replacement only"
        );
        assert!(
            plan.inventory
                .replacement
                .iter()
                .all(|closure| held.contains(closure)),
            "{kind}"
        );
        let objects = lab.objects();
        let again = lab.work_by(&id, "worker-2", &composed).unwrap();
        assert_eq!(again["transfer"]["ended"], true, "{kind}: {again}");
        assert_eq!(lab.objects(), objects, "{kind}: nothing written");
        assert_eq!(
            composed.runs.get(),
            1,
            "{kind}: the suffix never runs again"
        );
    }
}

/// DD-009 slice E, the E6 review's ruling 1: a volume whose classification
/// is pending keeps custody. The work exits 0 with the suffix pending,
/// after the route was published and K3 closed: nothing is sealed, the
/// guard and the slot stay held, and the suffix stays open, ending its log
/// with the pending classification. A later work by another attempt, once
/// the volumes commit, resumes K3's closed closure, reads the published
/// route back (it publishes nothing) and ends the transfer.
#[test]
fn dd009_compose_a_pending_classification_keeps_custody_until_it_commits() {
    for readers in [true, false] {
        let lab = Lab::listed();
        let id = reserved(&lab);
        let composed = Composed::new(&lab, &id, readers, Classify::Pending);
        let worked = lab.work_by(&id, "worker-1", &composed).unwrap();
        assert_eq!(
            (
                &worked["transfer"]["ended"],
                &worked["transfer"]["suffix_pending"]
            ),
            (&json!(false), &json!("suffix evidence pending")),
            "{readers}: {worked}"
        );
        custody_after_publication(&lab, &id);
        assert_eq!(
            kinds(&lab, &id),
            [
                "LandedBound",
                "HandoffConfirmed",
                "ClaimObserved",
                "FirstHeadObserved",
                "AdmissionConfirmed",
                "ReaderPlanPrepared",
                "RouteObserved",
                "ReaderClosed",
                "RoundClosed",
                "PendingClassification",
            ],
            "{readers}"
        );
        let published = lab.snapshot();
        composed.classify.set(Classify::Commits);
        let worked = lab.work_by(&id, "worker-2", &composed).unwrap();
        assert_eq!(worked["transfer"]["ended"], true, "{readers}: {worked}");
        ended_by_suffix(&lab, &id);
        assert_eq!(
            lab.snapshot().record_for(SEEDED),
            published.record_for(SEEDED),
            "{readers}: the route was published once"
        );
        let logged = kinds(&lab, &id);
        assert_eq!(logged[10..], COMPLETED, "{readers}: {logged:?}");
        assert_eq!(composed.runs.get(), 2);
    }
}

/// DD-009 slice E, the E6 review's ruling 1: an empty volume roster never
/// completes. The driver stops pending after K3 closed, with no round, no
/// classification and no completion, so the work exits 0 with the suffix
/// pending and custody kept: nothing is sealed, the guard and the slot
/// stay held, and the suffix stays open. Another run finds it the same.
#[test]
fn dd009_compose_an_empty_roster_never_completes() {
    for readers in [true, false] {
        let lab = Lab::listed();
        let id = reserved(&lab);
        let composed = Composed::new(&lab, &id, readers, Classify::Empty);
        for attempt in ["worker-1", "worker-2"] {
            let worked = lab.work_by(&id, attempt, &composed).unwrap();
            assert_eq!(
                (
                    &worked["transfer"]["ended"],
                    &worked["transfer"]["suffix_pending"]
                ),
                (&json!(false), &json!("suffix evidence pending")),
                "{readers}, {attempt}: {worked}"
            );
            custody_after_publication(&lab, &id);
            let logged = kinds(&lab, &id);
            assert_eq!(
                logged.last().map(String::as_str),
                Some("ReaderClosed"),
                "{readers}, {attempt}: {logged:?}"
            );
            assert!(
                !logged.iter().any(|kind| matches!(
                    kind.as_str(),
                    "RoundClosed" | "PendingClassification" | "CompletionResolved"
                )),
                "{readers}, {attempt}: {logged:?}"
            );
        }
        assert!(composed.kinds.borrow().is_empty(), "no volume was assessed");
    }
}

/// A target whose old writer serves it at E=2, for a listed tenant never
/// routed: its transfer's T lands at 3.
fn served_at_two() -> Lab {
    Lab::build_over(true, None, |target| {
        let store = AuthorityStore::new(target.clone(), AUTHORITY.into());
        let created = store
            .create_profiled(
                "installation",
                "scope",
                LINEAGE,
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let (first, claimed) = store.claim(&created, 42).unwrap();
        let served = store.advance_head(&first, &claimed, head(10)).unwrap();
        let prepared = store
            .prepare_transfer(&served, served.record.epoch, &served.record.revision)
            .unwrap();
        let (claim, claimed) = store.claim(&prepared, 43).unwrap();
        store
            .advance_head(
                &claim,
                &claimed,
                HeadRef {
                    epoch: 2,
                    ..head(11)
                },
            )
            .unwrap();
        claim
    })
}

/// The suffix of the transfer `id` stopped pending with only `logged` in
/// its log: K3 began nothing, no route was published and nothing is
/// sealed.
fn never_acted(lab: &Lab, composed: &Composed<'_>, id: &str, worked: &Value, logged: &[&str]) {
    assert_eq!(
        (
            &worked["transfer"]["ended"],
            &worked["transfer"]["suffix_pending"]
        ),
        (&json!(false), &json!("suffix evidence pending")),
        "{worked}"
    );
    assert_eq!(kinds(lab, id), logged);
    assert!(composed.entries.borrow().is_empty(), "K3 began nothing");
    assert!(composed.held().is_empty(), "K3 holds nothing");
    assert!(
        matches!(
            lab.slot(SEEDED),
            Some(Slot::Reserved { operation_id, receipt: None, .. }) if operation_id == id
        ),
        "no route: {:?}",
        lab.slot(SEEDED)
    );
    assert_eq!(lab.snapshot().record_for(SEEDED), None);
    assert_eq!(lab.terminal(id), None);
}

/// DD-009 slice E: startup evidence is acted on only at the epoch T moved
/// to, which the successor's one claim takes (`authority.rs` `claim`). The
/// old writer served E=2 here, so T lands at 3, while the successor's
/// claim, K3's binding and the route all name 2: above every floor of this
/// never-routed tenant, so E4 would publish it and E6 would seal it. The
/// driver stops pending before it records the claim, so the work exits 0
/// with the suffix pending, having handed over the guard (T's own effect)
/// and done nothing else.
#[test]
fn dd009_compose_a_startup_claim_not_at_ts_epoch_is_never_acted_on() {
    let lab = served_at_two();
    let id = reserved(&lab);
    let composed = Composed::new(&lab, &id, true, Classify::Commits);
    let worked = lab.work_by(&id, "worker-1", &composed).unwrap();
    assert_eq!(lab.record().epoch, 3, "T landed at 3");
    assert_eq!(composed.binding.epoch, 2);
    never_acted(
        &lab,
        &composed,
        &id,
        &worked,
        &["LandedBound", "HandoffConfirmed"],
    );
}

/// DD-009 slice E: the same for the first head. The successor claimed at
/// T's epoch, but its first head names another; the driver stops pending
/// before it records the first head.
#[test]
fn dd009_compose_a_first_head_not_at_ts_epoch_is_never_acted_on() {
    let lab = Lab::listed();
    let id = reserved(&lab);
    let composed = Composed::new(&lab, &id, true, Classify::Commits);
    composed.head_epoch.set(Some(3));
    let worked = lab.work_by(&id, "worker-1", &composed).unwrap();
    never_acted(
        &lab,
        &composed,
        &id,
        &worked,
        &["LandedBound", "HandoffConfirmed", "ClaimObserved"],
    );
}
