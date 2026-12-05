use super::*;
use crate::server::tenant_provisioning::landed_fixture::Landed;
use crate::server::{
    authority::HeadRef,
    cloud_backup::{
        self as cloud,
        fake::{Fault, Op},
    },
    reader_apply::enrollment::{self, Expect, VerifiedEnrollment},
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
};

type KResult<T> = Result<T, closure::ClosureError>;

struct Fake {
    lab: Landed,
    env: crate::server::cloud_recovery::tests::Env,
    verified: VerifiedEnrollment,
    owner: RefCell<closure::Owner>,
    entries: RefCell<Vec<closure::Entry>>,
    plan: RefCell<closure::Plan>,
    enrollment: Vec<u8>,
    closures: Vec<closure::ReferenceClosure>,
    holds: RefCell<BTreeMap<String, closure::HeldReference>>,
    journals: RefCell<BTreeMap<String, Vec<u8>>>,
    log: RefCell<Vec<String>>,
    published: RefCell<Option<contract::RouteBinding>>,
    stopped: RefCell<Option<String>>,
    failure: Cell<u8>,
    bad_target: Cell<u8>,
    conflict: Cell<bool>,
    supersedes: Cell<bool>,
    handoff_applied: Cell<bool>,
    quarantines: RefCell<BTreeMap<String, contract::ReceiptRef>>,
    mutate_completion: Cell<bool>,
    fault: Cell<Option<Fault>>,
    round_mode: Cell<u8>,
    pending_volume: Cell<bool>,
    superseded_plans: RefCell<Vec<(String, String)>>,
}

fn receipt(name: &str) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator: name.into(),
        digest: cloud::sha_hex(name.as_bytes()),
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

impl Fake {
    fn new(readers: bool) -> Self {
        let lab = Landed::new();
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
        let binding = closure::Binding {
            operation: lab.intent().operation_id.clone(),
            lifecycle_generation: lab.landed().lifecycle_generation().0,
            epoch: t.epoch,
            writer: t.writer_id.clone(),
            nonce: t.startup_attempt_nonce.clone(),
            binding_generation: t.memory_binding_generation,
            authority: closure::Authority::ReaderEnrollment(closure::ObjectRef {
                name: "ops/reader-materializations/tenant/app/g8/enrollment.json".into(),
                sha256: cloud::sha_hex(&enrollment),
                etag: "enrollment-etag".into(),
            }),
        };
        let mut route =
            control_state::Route::dedicated_for_test(&lab.intent().tenant_id, binding.epoch);
        route.binding_generation = binding.binding_generation;
        route.reader = readers.then(|| "https://reader.example".into());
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
        let plan = closure::Plan {
            route: closure::Route {
                generation: 8,
                sha256: control_state::route_digest(&route),
                readers: if readers { vec!["new".into()] } else { vec![] },
                binding_generation: binding.binding_generation,
            },
            binding,
            inventory,
        };
        Self {
            lab,
            env,
            verified,
            owner: RefCell::new(closure::Owner {
                owner_digest: "a".repeat(64),
                fence: 1,
            }),
            entries: RefCell::new(vec![]),
            plan: RefCell::new(plan),
            enrollment,
            closures,
            holds: RefCell::new(BTreeMap::new()),
            journals: RefCell::new(BTreeMap::new()),
            log: RefCell::new(vec![]),
            published: RefCell::new(None),
            stopped: RefCell::new(None),
            failure: Cell::new(0),
            bad_target: Cell::new(0),
            conflict: Cell::new(false),
            supersedes: Cell::new(false),
            handoff_applied: Cell::new(false),
            quarantines: RefCell::new(BTreeMap::new()),
            mutate_completion: Cell::new(false),
            fault: Cell::new(None),
            round_mode: Cell::new(0),
            pending_volume: Cell::new(false),
            superseded_plans: RefCell::new(vec![]),
        }
    }

    fn step(&self, name: &str) -> Result<(), PortError> {
        self.log.borrow_mut().push(name.into());
        if self.stopped.borrow().as_deref() == Some(name) {
            return match self.failure.get() {
                1 => Err(PortError::Unresolved(receipt(name))),
                2 => Err(PortError::Refused(ApiError::new(
                    axum::http::StatusCode::CONFLICT,
                    "operation_fence_stale",
                    "test refused",
                ))),
                _ => missing(),
            };
        }
        Ok(())
    }
    fn run(&self, owned: &SuffixOwned) -> Result<SuffixResult, ApiError> {
        run_suffix(
            self.lab.operations(),
            owned,
            self.lab.landed(),
            &context(&self.lab),
            self,
        )
    }
    fn events(&self) -> Vec<contract::SuffixEvent> {
        self.lab
            .operations()
            .read_suffix_events(&self.lab.intent().operation_id)
            .unwrap()
            .events
            .into_iter()
            .map(|p| p.event)
            .collect()
    }
    fn target_route(&self) -> control_state::Route {
        let plan = self.plan.borrow();
        let mut route = control_state::Route::dedicated_for_test(
            &self.lab.intent().tenant_id,
            plan.binding.epoch,
        );
        route.binding_generation = plan.binding.binding_generation;
        route.reader = (plan.inventory.desired != 0).then(|| "https://reader.example".into());
        route
    }
    fn check_owner(&self, owner: &closure::Owner) {
        let log = self
            .lab
            .operations()
            .read_suffix_events(&self.lab.intent().operation_id)
            .unwrap();
        let identity = log.events.last().unwrap().event.identity();
        assert_eq!(
            owner.owner_digest,
            cloud::sha_hex(
                &serde_json::to_vec(&(&identity.operation_id, &identity.attempt)).unwrap()
            )
        );
        assert_eq!(owner.fence, identity.fence);
    }
    fn closed_count(&self) -> usize {
        self.entries
            .borrow()
            .iter()
            .filter(|e| matches!(e.event, closure::Event::Checkpoint { .. }))
            .count()
    }
}

fn kerror(_: closure::ClosureError) -> PortError {
    PortError::Pending(contract::PendingReason {
        category: "Changed".into(),
        subject: "K3 readback".into(),
    })
}

impl closure::ClosurePort for Fake {
    fn plan(&self) -> KResult<closure::Plan> {
        Ok(self.plan.borrow().clone())
    }
    fn enrollment(&self, _: &str) -> KResult<(Vec<u8>, String)> {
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
        self.log.borrow_mut().push("hold".into());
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
        self.log.borrow_mut().push("release".into());
        assert_eq!(self.holds.borrow_mut().remove(&held.id), Some(held.clone()));
        Ok(())
    }
    fn serving(&self, reader: &str) -> KResult<closure::Serving> {
        assert!(self.published.borrow().is_some(), "serving before route");
        self.log.borrow_mut().push("serving".into());
        let plan = self.plan.borrow();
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
        if self.published.borrow().is_none() {
            return Err(closure::ClosureError::Unavailable("route not applied"));
        }
        Ok(self.plan.borrow().route.clone())
    }
    fn drain(&self) -> KResult<closure::DrainProof> {
        assert!(self.published.borrow().is_some(), "drain before route");
        self.log.borrow_mut().push("drain".into());
        self.read_drain()
    }
    fn read_drain(&self) -> KResult<closure::DrainProof> {
        Ok(closure::DrainProof {
            inventory_revision: self.plan.borrow().inventory.revision.clone(),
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

impl closure::ClosureIndex for Fake {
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
                .map(|e| cloud::sha_hex(&serde_json::to_vec(e).unwrap()))
        );
        self.entries.borrow_mut().push(entry.clone());
        Ok(())
    }
}

impl HandoffPort for Fake {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        self.step("handoff-read")?;
        if !self.handoff_applied.replace(true) {
            self.log.borrow_mut().push("handoff-effect".into());
        }
        if let Some(fault) = self.fault.take() {
            self.lab
                .memory()
                .fault(Op::Put, "journal.json", fault, 0, 1);
        }
        Ok(receipt("handoff"))
    }
}
impl StartupPort for Fake {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        self.step("claim")?;
        let b = &self.plan.borrow().binding;
        let mut claim = receipt("claim");
        if self.mutate_completion.get() {
            claim.digest = "0".repeat(64);
        }
        Ok(contract::StartupBinding {
            claim,
            epoch: b.epoch,
            writer: b.writer.clone(),
            nonce: b.nonce.clone(),
            first_head: None,
        })
    }
}
impl AdmissionPort for Fake {
    fn first_head(
        &self,
        _: &TransferLanded,
        startup: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, PortError> {
        self.step("first-head")?;
        let mut result = startup.clone();
        result.first_head = Some(receipt("first-head"));
        Ok(result)
    }
    fn admitted(&self, _: &contract::StartupBinding) -> Result<contract::ReceiptRef, PortError> {
        self.step("admission")?;
        Ok(receipt("admission"))
    }
}
impl RoutePort for Fake {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        self.step("target")?;
        let mut route = self.target_route();
        match self.bad_target.get() {
            1 => route.writer.push_str("-changed"),
            2 => route.tenant = "f".repeat(32),
            3 => route.epoch = Some(route.epoch.unwrap() + 1),
            4 => route.binding_generation += 1,
            _ => {}
        }
        Ok(RouteTarget {
            expected_route: None,
            route,
        })
    }
    fn publish(&self, plan: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        self.step("publish")?;
        assert!(self.closed_count() >= 1, "publish before Prepared");
        assert!(matches!(
            self.events().last(),
            Some(contract::SuffixEvent::ReaderPlanPrepared { .. })
        ));
        assert_eq!(plan.route_generation, self.plan.borrow().route.generation);
        if self.conflict.replace(false) {
            return Err(PortError::Refused(ApiError::new(
                axum::http::StatusCode::CONFLICT,
                "control_state_generation_mismatch",
                "A moved",
            )));
        }
        let receipt = control_state::Receipt {
            operation_id: plan.operation_id.clone(),
            request_digest: self.lab.intent().request_digest.clone(),
            generation: plan.route_generation,
            route_digest: control_state::route_digest(&plan.route),
            lineage: plan.route.lineage,
            epoch: plan.route.epoch.unwrap(),
            proof_digest: plan.proof_digest.clone(),
        };
        assert_eq!(plan.tenant, self.lab.intent().tenant_id);
        assert_eq!(
            plan.lifecycle_generation,
            self.plan.borrow().binding.lifecycle_generation
        );
        assert!(plan.expected_route.is_none());
        let binding = contract::RouteBinding {
            receipt: contract::ReceiptRef {
                locator: format!("control-state/lifecycle/{}", plan.tenant),
                digest: cloud::sha_hex(&serde_json::to_vec(&receipt).unwrap()),
                revision: plan.route_generation.to_string(),
            },
            generation: plan.route_generation,
            route_digest: receipt.route_digest,
            plan_digest: cloud::sha_hex(&serde_json::to_vec(&*self.plan.borrow()).unwrap()),
        };
        *self.published.borrow_mut() = Some(binding.clone());
        Ok(binding)
    }
    fn read(&self, _: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        self.step("route-read")?;
        if self.log.borrow().iter().any(|e| e == "publish")
            && !self
                .events()
                .iter()
                .any(|e| matches!(e, contract::SuffixEvent::RouteObserved { .. }))
        {
            self.log
                .borrow_mut()
                .push("route-readback-before-event".into());
        }
        Ok(self.published.borrow().clone())
    }
}
impl ClosureReplayPort for Fake {
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        startup: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        self.step("binding")?;
        assert_eq!(identity.operation_id, self.plan.borrow().binding.operation);
        assert_eq!(startup.epoch, self.plan.borrow().binding.epoch);
        Ok(self.plan.borrow().binding.clone())
    }
    fn resume(
        &self,
        b: &closure::Binding,
        o: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        self.step("resume")?;
        self.check_owner(o);
        *self.owner.borrow_mut() = o.clone();
        closure::resume(self, self, &self.env.sets, &self.verified, b, o).map_err(kerror)
    }
    fn begin(
        &self,
        b: &closure::Binding,
        o: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        self.step("begin")?;
        self.check_owner(o);
        *self.owner.borrow_mut() = o.clone();
        closure::begin(self, self, &self.env.sets, &self.verified, b, o).map_err(kerror)
    }
    fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        self.step("supersede")?;
        if !self.supersedes.get() {
            return Err(PortError::Pending(contract::PendingReason {
                category: "Changed".into(),
                subject: "route plan superseded".into(),
            }));
        }
        // Real K3 supersession (CR-E3-1): the same index gains one chained
        // Prepared checkpoint whose plan differs only in its route generation;
        // the inventory and every hold are kept.
        let from = held.checkpoint().to_owned();
        self.plan.borrow_mut().route.generation += 1;
        let next = held
            .supersede(self, self, &self.env.sets, &self.verified)
            .map_err(kerror)?;
        self.superseded_plans
            .borrow_mut()
            .push((from, next.checkpoint().to_owned()));
        Ok(next)
    }
    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        self.step("finish")?;
        held.finish(self, self, &self.env.sets, &self.verified)
            .map_err(kerror)
    }
    fn reresolve(
        &self,
        b: &closure::Binding,
        o: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        self.step("reresolve")?;
        self.check_owner(o);
        closure::reresolve(self, self, &self.env.sets, &self.verified, b, o, digest).map_err(kerror)
    }
}
impl ClassificationPort for Fake {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        self.step("rounds")?;
        let mut rounds: Vec<_> = ["volume-b", "volume-a"]
            .into_iter()
            .map(|v| contract::VolumeRoundRef {
                volume: v.into(),
                round: format!("round-{v}"),
                roster_revision: "roster-etag".into(),
                inventory_revision: "inventory-etag".into(),
                dependencies: vec![receipt("dependency")],
            })
            .collect();
        match self.round_mode.get() {
            1 => {
                rounds.pop();
            }
            2 => {
                rounds.clear();
            }
            3 => {
                rounds[1] = rounds[0].clone();
            }
            _ => {}
        }
        Ok(rounds)
    }
    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        self.step(&format!("assess:{}", round.volume))?;
        assert_eq!(
            matches!(readers.kind(), closure::ClosureKind::Handoff),
            self.plan.borrow().inventory.desired != 0
        );
        if self.pending_volume.get() {
            return Ok(VolumeOutcome::Pending(vec![contract::PendingReason {
                category: "Capacity".into(),
                subject: round.volume.clone(),
            }]));
        }
        let result = self
            .quarantines
            .borrow_mut()
            .entry(round.volume.clone())
            .or_insert_with(|| {
                self.log
                    .borrow_mut()
                    .push(format!("commit:{}", round.volume));
                receipt(&format!("quarantine/{}", round.volume))
            })
            .clone();
        Ok(VolumeOutcome::Committed(result))
    }
}
impl SuffixPorts for Fake {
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

struct Waiting;

fn missing<T>() -> Result<T, PortError> {
    Err(PortError::Pending(contract::PendingReason {
        category: "Missing".into(),
        subject: "waiting for evidence".into(),
    }))
}

impl HandoffPort for Waiting {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        missing()
    }
}
impl StartupPort for Waiting {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        missing()
    }
}
impl AdmissionPort for Waiting {
    fn first_head(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, PortError> {
        missing()
    }
    fn admitted(&self, _: &contract::StartupBinding) -> Result<contract::ReceiptRef, PortError> {
        missing()
    }
}
impl RoutePort for Waiting {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        missing()
    }
    fn publish(&self, _: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        missing()
    }
    fn read(&self, _: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        missing()
    }
}
impl ClosureReplayPort for Waiting {
    fn binding(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        missing()
    }
    fn resume(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        missing()
    }
    fn begin(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        missing()
    }
    fn supersede(&self, _: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        missing()
    }
    fn finish(&self, _: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        missing()
    }
    fn reresolve(
        &self,
        _: &closure::Binding,
        _: &closure::Owner,
        _: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        missing()
    }
}
impl ClassificationPort for Waiting {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        missing()
    }
    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        missing()
    }
}
impl SuffixPorts for Waiting {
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

fn context(lab: &Landed) -> IdentityContext {
    IdentityContext {
        reservation_id: lab.landed().phase_two_id().into(),
        reservation_generation: 1,
        context_digest: "d".repeat(64),
        measurement_profile: "measurement-v1".into(),
    }
}

#[test]
fn pending_port_keeps_the_landed_checkpoint_without_completing() {
    let lab = Landed::new();
    let owned = lab.claim("suffix").unwrap();
    let result = run_suffix(
        lab.operations(),
        &owned,
        lab.landed(),
        &context(&lab),
        &Waiting,
    )
    .unwrap();
    assert!(matches!(result, SuffixResult::Pending(_)));
    let log = lab
        .operations()
        .read_suffix_events(owned.operation_id())
        .unwrap();
    assert_eq!(log.events.len(), 1);
    assert!(matches!(
        log.events[0].event,
        contract::SuffixEvent::LandedBound { .. }
    ));
    lab.operations().suffix_holds(&owned).unwrap();
}

#[test]
fn both_closure_kinds_complete_in_order_with_exact_receipts_and_digest() {
    for readers in [false, true] {
        let fake = Fake::new(readers);
        let owned = fake.lab.claim("suffix").unwrap();
        let SuffixResult::Complete(resolved) = fake.run(&owned).unwrap() else {
            panic!("not complete")
        };
        let events = fake.events();
        let kinds: Vec<_> = events
            .iter()
            .map(|e| {
                serde_json::to_value(e).unwrap()["kind"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            kinds,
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
                "QuarantineCommitted",
                "RoundClosed",
                "QuarantineCommitted",
                "CompletionResolved",
            ]
        );
        let contract::SuffixEvent::CompletionResolved {
            identity,
            completion,
        } = events.last().unwrap()
        else {
            unreachable!()
        };
        assert_eq!(identity.attempt, owned.attempt());
        assert_eq!(identity.fence, owned.fence_generation());
        assert_eq!(
            resolved.digest(),
            cloud::sha_hex(&serde_json::to_vec(completion).unwrap())
        );
        assert_eq!(
            completion
                .rounds
                .iter()
                .map(|r| r.volume.as_str())
                .collect::<Vec<_>>(),
            ["volume-b", "volume-a"]
        );
        assert_eq!(completion.quarantines.len(), 2);
        let prepared = match &events[5] {
            contract::SuffixEvent::ReaderPlanPrepared { receipt, .. } => &receipt.digest,
            _ => unreachable!(),
        };
        let proof = cloud::sha_hex(
            &serde_json::to_vec(&(&completion.startup, &completion.admission, prepared)).unwrap(),
        );
        let receipt = control_state::Receipt {
            operation_id: identity.operation_id.clone(),
            request_digest: identity.request_digest.clone(),
            generation: completion.route.generation,
            route_digest: completion.route.route_digest.clone(),
            lineage: fake.target_route().lineage,
            epoch: completion.startup.epoch,
            proof_digest: proof,
        };
        assert_eq!(
            completion.route.receipt.digest,
            cloud::sha_hex(&serde_json::to_vec(&receipt).unwrap())
        );
        assert_eq!(
            completion.route.receipt.revision,
            completion.route.generation.to_string()
        );
        assert_eq!(
            completion.route.receipt.locator,
            format!("control-state/lifecycle/{}", identity.tenant)
        );
        let log = fake.log.borrow();
        let position = |value: &str| log.iter().position(|v| v == value).unwrap();
        assert!(position("begin") < position("publish"));
        assert!(position("publish") < position("route-readback-before-event"));
        assert!(position("route-readback-before-event") < position("drain"));
        assert!(position("drain") < position("assess:volume-b"));
        assert!(position("assess:volume-b") < position("assess:volume-a"));
        assert_eq!(log.iter().filter(|v| *v == "reresolve").count(), 1);
        fake.lab.operations().suffix_holds(&owned).unwrap();
    }
}

#[test]
fn restart_is_idempotent_for_current_identity_and_reresolves_for_new_owner() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    let events = fake.events();
    let holds = fake.holds.borrow().clone();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    assert_eq!(fake.events(), events);
    let next = fake.lab.claim("new-owner").unwrap();
    assert!(matches!(
        fake.run(&next).unwrap(),
        SuffixResult::Complete(_)
    ));
    let new_events = fake.events();
    assert_eq!(new_events.len(), events.len() * 2);
    assert!(
        new_events[events.len()..]
            .iter()
            .all(|e| e.identity().attempt == "new-owner")
    );
    assert_eq!(*fake.holds.borrow(), holds);
    let log = fake.log.borrow();
    for effect in [
        "begin",
        "publish",
        "handoff-effect",
        "commit:volume-b",
        "commit:volume-a",
    ] {
        assert_eq!(
            log.iter().filter(|e| e.as_str() == effect).count(),
            1,
            "{effect}"
        );
    }
}

#[test]
fn pending_at_each_boundary_stops_then_restart_adopts_effects() {
    for boundary in [
        "handoff-read",
        "claim",
        "first-head",
        "admission",
        "binding",
        "resume",
        "begin",
        "target",
        "route-read",
        "publish",
        "finish",
        "rounds",
        "assess:volume-b",
        "assess:volume-a",
        "reresolve",
    ] {
        let fake = Fake::new(true);
        *fake.stopped.borrow_mut() = Some(boundary.into());
        let owned = fake.lab.claim("suffix").unwrap();
        assert!(
            matches!(fake.run(&owned).unwrap(), SuffixResult::Pending(_)),
            "{boundary}"
        );
        assert!(
            !fake
                .events()
                .iter()
                .any(|e| matches!(e, contract::SuffixEvent::CompletionResolved { .. }))
        );
        assert_eq!(fake.log.borrow().last().unwrap(), boundary, "{boundary}");
        *fake.stopped.borrow_mut() = None;
        assert!(
            matches!(fake.run(&owned).unwrap(), SuffixResult::Complete(_)),
            "{boundary}"
        );
        let log = fake.log.borrow();
        for effect in [
            "begin",
            "publish",
            "handoff-effect",
            "commit:volume-b",
            "commit:volume-a",
        ] {
            // Stopped attempts are logged separately from successfully applied effects.
            let maximum = if effect == boundary { 2 } else { 1 };
            assert!(
                log.iter().filter(|e| e.as_str() == effect).count() <= maximum,
                "{boundary}: {effect}"
            );
        }
    }
}

#[test]
fn unresolved_and_refused_stop_without_later_effect_or_blind_retry() {
    for failure in [1, 2] {
        let fake = Fake::new(true);
        fake.failure.set(failure);
        *fake.stopped.borrow_mut() = Some("publish".into());
        let owned = fake.lab.claim("suffix").unwrap();
        for attempt in 1..=2 {
            let result = fake.run(&owned);
            if failure == 1 {
                assert!(matches!(result.unwrap(), SuffixResult::Pending(_)));
            } else {
                assert_eq!(result.err().unwrap().code, "operation_fence_stale");
            }
            assert_eq!(fake.log.borrow().last().unwrap(), "publish");
            assert!(fake.published.borrow().is_none());
            assert!(!fake.log.borrow().iter().any(|e| e == "drain"));
            assert!(fake.quarantines.borrow().is_empty());
            assert_eq!(
                fake.log.borrow().iter().filter(|e| *e == "publish").count(),
                attempt
            );
        }
    }
}

#[test]
fn route_target_rejects_digest_tenant_epoch_and_binding_before_publish() {
    for bad in 1..=4 {
        let fake = Fake::new(true);
        fake.bad_target.set(bad);
        // Isolate checks after the digest check by making K3 agree with the
        // invalid target bytes. Its epoch/tenant still disagree with startup.
        if bad >= 2 {
            let mut route = fake.target_route();
            match bad {
                2 => route.tenant = "f".repeat(32),
                3 => route.epoch = Some(route.epoch.unwrap() + 1),
                4 => route.binding_generation += 1,
                _ => unreachable!(),
            }
            fake.plan.borrow_mut().route.sha256 = control_state::route_digest(&route);
        }
        let owned = fake.lab.claim("suffix").unwrap();
        assert!(matches!(
            fake.run(&owned).unwrap(),
            SuffixResult::Pending(_)
        ));
        assert!(!fake.log.borrow().iter().any(|e| e == "publish"));
        assert!(
            fake.holds
                .borrow()
                .values()
                .any(|h| h.reason.starts_with("lifecycle:"))
        );
    }
}

#[test]
fn publish_conflict_supersedes_or_stays_pending_without_retrying_another_a() {
    for available in [false, true] {
        let fake = Fake::new(true);
        fake.conflict.set(true);
        fake.supersedes.set(available);
        let owned = fake.lab.claim("suffix").unwrap();
        let result = fake.run(&owned).unwrap();
        assert_eq!(matches!(result, SuffixResult::Complete(_)), available);
        let log = fake.log.borrow();
        assert_eq!(log.iter().filter(|e| *e == "supersede").count(), 1);
        assert_eq!(
            log.iter().filter(|e| *e == "publish").count(),
            if available { 2 } else { 1 }
        );
        if !available {
            assert!(fake.published.borrow().is_none());
            assert!(
                fake.holds
                    .borrow()
                    .values()
                    .any(|h| h.closure.head.epoch == 1)
            );
        } else {
            let chains = fake.superseded_plans.borrow();
            assert_eq!(chains.len(), 1);
            assert_ne!(chains[0].0, chains[0].1);
            // One chained step on K3's own index, the inventory unchanged.
            assert_eq!(
                checkpoints(&fake)[..2],
                [chains[0].0.clone(), chains[0].1.clone()]
            );
            assert_eq!(fake.plan.borrow().route.generation, 9);
            assert_eq!(fake.plan.borrow().inventory.revision, "inventory-etag");
        }
    }
}

/// K3's checkpoint digests, in index order.
fn checkpoints(fake: &Fake) -> Vec<String> {
    fake.entries
        .borrow()
        .iter()
        .filter_map(|entry| match &entry.event {
            closure::Event::Checkpoint { digest } => Some(digest.clone()),
            _ => None,
        })
        .collect()
}

/// The Prepared checkpoints E1 recorded, in log order.
fn prepared_events(fake: &Fake) -> Vec<String> {
    fake.events()
        .into_iter()
        .filter_map(|event| match event {
            contract::SuffixEvent::ReaderPlanPrepared { receipt, .. } => Some(receipt.digest),
            _ => None,
        })
        .collect()
}

/// The first run stops at `port`, before it publishes or closes anything.
fn stopped_at(fake: &Fake, owned: &SuffixOwned, port: &str) {
    *fake.stopped.borrow_mut() = Some(port.into());
    assert!(matches!(fake.run(owned).unwrap(), SuffixResult::Pending(_)));
    *fake.stopped.borrow_mut() = None;
}

/// `steps` real K3 supersessions (`ParentHeld::supersede`) under the index's
/// current owner that no run recorded: the crash window between K3's durable
/// checkpoint and E1's `ReaderPlanPrepared`. Returns the Prepared chain.
fn supersede_unrecorded(fake: &Fake, steps: usize) -> Vec<String> {
    let binding = fake.plan.borrow().binding.clone();
    let owner = fake.owner.borrow().clone();
    let closure::Resumed::Prepared(mut held) =
        closure::resume(fake, fake, &fake.env.sets, &fake.verified, &binding, &owner).unwrap()
    else {
        panic!("expected Prepared")
    };
    let mut chain = vec![held.checkpoint().to_owned()];
    for _ in 0..steps {
        fake.plan.borrow_mut().route.generation += 1;
        held = held
            .supersede(fake, fake, &fake.env.sets, &fake.verified)
            .unwrap();
        chain.push(held.checkpoint().to_owned());
    }
    chain
}

/// E5 driver review F1, the report's regression: K3 durably superseded the
/// recorded plan and the run stopped before E1 recorded the successor. The
/// same owner's retry adopts exactly that step, then publishes its route
/// and completes; no takeover is needed.
#[test]
fn a_same_owner_retry_adopts_the_supersession_a_crash_left_unrecorded() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    stopped_at(&fake, &owned, "publish");
    let chain = supersede_unrecorded(&fake, 1);
    assert_eq!(prepared_events(&fake), chain[..1]);
    let retry = fake.run(&owned).unwrap();
    assert!(matches!(retry, SuffixResult::Complete(_)), "{retry:?}");
    assert_eq!(prepared_events(&fake), chain);
    assert_eq!(fake.events().len(), 14);
    assert_eq!(
        fake.published
            .borrow()
            .as_ref()
            .map(|route| route.generation),
        Some(9)
    );
    assert_eq!(
        fake.log.borrow().iter().filter(|e| *e == "begin").count(),
        1
    );
}

/// F1: the run's own supersession whose `ReaderPlanPrepared` append never
/// applied (`Fault::Before`) stops unresolved with nothing published; the
/// same owner's retry adopts K3's step and completes, with one K3 begin,
/// one supersession and one route.
#[test]
fn an_unapplied_supersession_append_is_adopted_by_the_same_owner_retry() {
    let fake = Fake::new(true);
    fake.conflict.set(true);
    fake.supersedes.set(true);
    let owned = fake.lab.claim("suffix").unwrap();
    // LandedBound through the first ReaderPlanPrepared are appends 0 to 5.
    fake.lab
        .memory()
        .fault(Op::Put, "journal.json", Fault::Before, 6, 1);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(SuffixPending {
            reason: "suffix effect unresolved"
        })
    ));
    let chain = fake.superseded_plans.borrow().clone();
    assert_eq!(chain.len(), 1);
    assert_eq!(prepared_events(&fake), [chain[0].0.clone()]);
    assert!(fake.published.borrow().is_none());
    let retry = fake.run(&owned).unwrap();
    assert!(matches!(retry, SuffixResult::Complete(_)), "{retry:?}");
    assert_eq!(
        prepared_events(&fake),
        [chain[0].0.clone(), chain[0].1.clone()]
    );
    let log = fake.log.borrow();
    for (effect, count) in [("begin", 1), ("supersede", 1)] {
        assert_eq!(
            log.iter().filter(|e| *e == effect).count(),
            count,
            "{effect}"
        );
    }
    assert_eq!(
        fake.published
            .borrow()
            .as_ref()
            .map(|route| route.generation),
        Some(9)
    );
}

/// F1: the adoption is an ordinary append. When it never applies, the run
/// stops unresolved before any route, and the next retry adopts.
#[test]
fn an_unapplied_adoption_stops_unresolved_then_the_next_retry_adopts() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    stopped_at(&fake, &owned, "publish");
    let chain = supersede_unrecorded(&fake, 1);
    fake.lab
        .memory()
        .fault(Op::Put, "journal.json", Fault::Before, 0, 1);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(SuffixPending {
            reason: "suffix effect unresolved"
        })
    ));
    assert_eq!(prepared_events(&fake), chain[..1]);
    assert!(fake.published.borrow().is_none());
    let retry = fake.run(&owned).unwrap();
    assert!(matches!(retry, SuffixResult::Complete(_)), "{retry:?}");
    assert_eq!(prepared_events(&fake), chain);
}

/// F1's refusals: replay adopts nothing but the one step this owner took
/// from the plan it recorded last. Two steps ahead, a step another owner
/// appended, a changed binding, a released hold, or a route observed for
/// the old plan each keep `record`'s refusal: the retry stays pending with
/// its log, route and holds unchanged.
#[test]
fn replay_refuses_every_supersession_but_its_own_single_step() {
    for case in [
        "two-steps",
        "other-owner",
        "binding",
        "released-hold",
        "route-observed",
    ] {
        let fake = Fake::new(true);
        let first = fake.lab.claim("suffix").unwrap();
        let owned = match case {
            "other-owner" => {
                // The first owner began K3's plan; the second resumed and
                // recorded it, then the first's late step landed in K3.
                stopped_at(&fake, &first, "publish");
                let stale = fake.owner.borrow().clone();
                let second = fake.lab.claim("second").unwrap();
                stopped_at(&fake, &second, "publish");
                let current = std::mem::replace(&mut *fake.owner.borrow_mut(), stale);
                supersede_unrecorded(&fake, 1);
                *fake.owner.borrow_mut() = current;
                second
            }
            "route-observed" => {
                stopped_at(&fake, &first, "finish");
                supersede_unrecorded(&fake, 1);
                first
            }
            _ => {
                stopped_at(&fake, &first, "publish");
                supersede_unrecorded(&fake, if case == "two-steps" { 2 } else { 1 });
                first
            }
        };
        match case {
            "binding" => fake.plan.borrow_mut().binding.binding_generation += 1,
            "released-hold" => {
                let id = fake.holds.borrow().keys().next().unwrap().clone();
                fake.holds.borrow_mut().remove(&id);
            }
            _ => {}
        }
        let events = fake.events();
        let published = fake.published.borrow().clone();
        let holds = fake.holds.borrow().clone();
        assert!(
            matches!(
                fake.run(&owned).unwrap(),
                SuffixResult::Pending(SuffixPending {
                    reason: "suffix evidence pending"
                })
            ),
            "{case}"
        );
        assert_eq!(fake.events(), events, "{case}");
        assert_eq!(*fake.published.borrow(), published, "{case}");
        assert_eq!(*fake.holds.borrow(), holds, "{case}");
        assert_eq!(
            published.map(|route| route.generation),
            (case == "route-observed").then_some(8),
            "{case}"
        );
    }
}

#[test]
fn lost_append_ack_adopts_exact_tail_and_continues_in_the_same_run() {
    let fake = Fake::new(true);
    fake.fault.set(Some(Fault::After));
    let owned = fake.lab.claim("suffix").unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    let events = fake.events();
    assert_eq!(events.len(), 13);
    assert!(matches!(
        events[1],
        contract::SuffixEvent::HandoffConfirmed { .. }
    ));
    assert!(matches!(
        events[2],
        contract::SuffixEvent::ClaimObserved { .. }
    ));
}

#[test]
fn unapplied_append_stops_before_the_next_step_then_restart_records_once() {
    let fake = Fake::new(true);
    fake.fault.set(Some(Fault::Before));
    let owned = fake.lab.claim("suffix").unwrap();
    let result = fake.run(&owned).unwrap();
    assert!(matches!(
        result,
        SuffixResult::Pending(SuffixPending {
            reason: "suffix effect unresolved"
        })
    ));
    assert_eq!(fake.events().len(), 1);
    assert!(!fake.log.borrow().iter().any(|e| e == "claim"));
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    assert_eq!(fake.events().len(), 13);
}

#[test]
fn completion_rereads_every_dependency_instead_of_trusting_events() {
    for boundary in [
        "claim",
        "first-head",
        "admission",
        "binding",
        "reresolve",
        "target",
        "route-read",
        "rounds",
        "assess:volume-b",
        "assess:volume-a",
    ] {
        let fake = Fake::new(true);
        let owned = fake.lab.claim("suffix").unwrap();
        assert!(matches!(
            fake.run(&owned).unwrap(),
            SuffixResult::Complete(_)
        ));
        let events = fake.events();
        *fake.stopped.borrow_mut() = Some(boundary.into());
        let result = resolve_completion(
            fake.lab.operations(),
            &owned,
            fake.lab.landed(),
            &context(&fake.lab),
            &fake,
        )
        .unwrap();
        assert!(matches!(result, SuffixResult::Pending(_)), "{boundary}");
        assert_eq!(fake.events(), events);
    }
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    fake.mutate_completion.set(true);
    assert!(matches!(
        resolve_completion(
            fake.lab.operations(),
            &owned,
            fake.lab.landed(),
            &context(&fake.lab),
            &fake
        )
        .unwrap(),
        SuffixResult::Pending(_)
    ));
}

#[test]
fn cancelled_grant_only_settles_and_keeps_custody() {
    let fake = Fake::new(true);
    fake.lab
        .objects()
        .update(1_700_000_000_001, |snapshot| {
            snapshot.request_cancel(
                &fake.lab.intent().tenant_id,
                &fake.lab.intent().operation_id,
                1_700_000_000_001,
            )
        })
        .unwrap();
    let owned = fake.lab.claim("cancelled").unwrap();
    assert!(owned.cancellation_requested());
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(_)
    ));
    let log = fake.log.borrow();
    for acting in [
        "handoff-read",
        "begin",
        "supersede",
        "publish",
        "assess:volume-b",
        "assess:volume-a",
    ] {
        assert!(!log.iter().any(|e| e == acting), "{acting}");
    }
    assert!(fake.events().iter().all(contract::SuffixEvent::settling));
    assert!(
        fake.lab
            .objects()
            .read()
            .unwrap()
            .0
            .lifecycle(&fake.lab.intent().tenant_id)
            .is_some()
    );
}

#[test]
fn identity_rejects_a_foreign_landed_transfer_and_invalid_context() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    let foreign = Landed::new();
    // The independently sealed transfer has a different authority revision/receipt.
    assert!(
        owned
            .identity(foreign.landed(), &context(&fake.lab))
            .is_err()
    );
    let mut invalid = context(&fake.lab);
    invalid.context_digest = "not-a-digest".into();
    assert!(owned.identity(fake.lab.landed(), &invalid).is_err());
}

#[test]
fn interruption_at_every_event_boundary_recovers_without_duplicate_effects() {
    for boundary in 0..13 {
        let fake = Fake::new(true);
        let owned = fake.lab.claim("suffix").unwrap();
        fake.lab
            .memory()
            .fault(Op::Put, "journal.json", Fault::Before, boundary, 1);
        assert!(
            matches!(fake.run(&owned).unwrap(), SuffixResult::Pending(_)),
            "{boundary}"
        );
        assert_eq!(fake.events().len(), boundary, "{boundary}");
        assert!(
            matches!(fake.run(&owned).unwrap(), SuffixResult::Complete(_)),
            "{boundary}"
        );
        assert_eq!(fake.events().len(), 13);
        let log = fake.log.borrow();
        for effect in [
            "begin",
            "publish",
            "handoff-effect",
            "commit:volume-b",
            "commit:volume-a",
        ] {
            assert_eq!(
                log.iter().filter(|e| e.as_str() == effect).count(),
                1,
                "{boundary}: {effect}"
            );
        }
    }
}

#[test]
fn an_equal_historical_event_is_not_an_ambiguous_append_tail() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    let mut run = Run::new(
        fake.lab.operations(),
        &owned,
        fake.lab.landed(),
        &context(&fake.lab),
    )
    .unwrap();
    let old = run.log.events[0].event.clone();
    fake.lab
        .memory()
        .fault(Op::Put, "journal.json", Fault::Before, 0, 1);
    assert!(matches!(run.append(old), Err(PortError::Unresolved(_))));
    assert_eq!(fake.events().len(), 13);
}

#[test]
fn pending_classification_is_durable_and_later_resolves_without_losing_a_volume() {
    let fake = Fake::new(false);
    let owned = fake.lab.claim("suffix").unwrap();
    fake.pending_volume.set(true);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(_)
    ));
    let events = fake.events();
    let Some(contract::SuffixEvent::PendingClassification { pending, .. }) = events.last() else {
        panic!("no durable Pending")
    };
    assert_eq!(pending.reasons[0].category, "Capacity");
    assert_eq!(pending.rounds[0].volume, "volume-b");
    assert!(fake.quarantines.borrow().is_empty());
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(_)
    ));
    assert_eq!(fake.events(), events);
    fake.pending_volume.set(false);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    let events = fake.events();
    assert!(matches!(
        events.last(),
        Some(contract::SuffixEvent::CompletionResolved { .. })
    ));
    assert_eq!(fake.quarantines.borrow().len(), 2);
}

#[test]
fn completion_rejects_missing_duplicate_or_changed_volume_rosters() {
    for mode in [1, 2, 3] {
        let fake = Fake::new(true);
        let owned = fake.lab.claim("suffix").unwrap();
        assert!(matches!(
            fake.run(&owned).unwrap(),
            SuffixResult::Complete(_)
        ));
        fake.round_mode.set(mode);
        assert!(matches!(
            resolve_completion(
                fake.lab.operations(),
                &owned,
                fake.lab.landed(),
                &context(&fake.lab),
                &fake
            )
            .unwrap(),
            SuffixResult::Pending(_)
        ));
    }
}

#[test]
fn restart_rejects_changed_prepared_or_route_evidence_from_closed_k3() {
    for field in 0..7 {
        let fake = Fake::new(true);
        let owned = fake.lab.claim("suffix").unwrap();
        assert!(matches!(
            fake.run(&owned).unwrap(),
            SuffixResult::Complete(_)
        ));
        if field == 0 {
            let binding = fake.plan.borrow().binding.clone();
            fake.lab
                .operations()
                .append_suffix_event(
                    &owned,
                    &contract::SuffixEvent::ReaderPlanPrepared {
                        identity: owned
                            .identity(fake.lab.landed(), &context(&fake.lab))
                            .unwrap(),
                        receipt: checkpoint(&binding, &"0".repeat(64)),
                    },
                )
                .unwrap();
        } else {
            let mut published = fake.published.borrow_mut();
            let route = published.as_mut().unwrap();
            match field {
                1 => route.generation += 1,
                2 => route.route_digest = "0".repeat(64),
                3 => route.plan_digest = "0".repeat(64),
                4 => route.receipt.locator.push_str("-other"),
                5 => route.receipt.digest = "0".repeat(64),
                6 => route.receipt.revision.push('0'),
                _ => unreachable!(),
            }
        }
        assert!(
            matches!(fake.run(&owned).unwrap(), SuffixResult::Pending(_)),
            "{field}"
        );
        assert_eq!(
            fake.log.borrow().iter().filter(|e| *e == "publish").count(),
            1
        );
    }
}

#[test]
fn cancellation_after_publication_never_commits_classification_or_completion() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    *fake.stopped.borrow_mut() = Some("finish".into());
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(_)
    ));
    fake.lab
        .objects()
        .update(1_700_000_000_001, |snapshot| {
            snapshot.request_cancel(
                &fake.lab.intent().tenant_id,
                &fake.lab.intent().operation_id,
                1_700_000_000_001,
            )
        })
        .unwrap();
    let cancelled = fake.lab.claim("cancelled").unwrap();
    *fake.stopped.borrow_mut() = None;
    let before = fake.log.borrow().len();
    assert!(matches!(
        fake.run(&cancelled).unwrap(),
        SuffixResult::Pending(_)
    ));
    let log = fake.log.borrow();
    for acting in [
        "handoff-read",
        "begin",
        "supersede",
        "publish",
        "assess:volume-b",
        "assess:volume-a",
    ] {
        assert!(!log[before..].iter().any(|e| e == acting), "{acting}");
    }
    let events = fake.events();
    assert!(
        events
            .iter()
            .filter(|e| e.identity().attempt == "cancelled")
            .all(contract::SuffixEvent::settling)
    );
    assert!(matches!(
        events.last(),
        Some(contract::SuffixEvent::PendingClassification { .. })
    ));
    assert!(fake.quarantines.borrow().is_empty());
}

#[test]
fn completed_suffix_keeps_the_e6_tail_shape_even_when_a_later_read_is_pending() {
    let fake = Fake::new(true);
    let owned = fake.lab.claim("suffix").unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    let events = fake.events();
    fake.pending_volume.set(true);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Pending(_)
    ));
    assert_eq!(fake.events(), events);
    fake.pending_volume.set(false);
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    assert_eq!(fake.events(), events);

    let identity = owned
        .identity(fake.lab.landed(), &context(&fake.lab))
        .unwrap();
    fake.lab
        .operations()
        .append_suffix_event(
            &owned,
            &contract::SuffixEvent::SealPrepared {
                identity: identity.clone(),
                receipt: receipt("seal"),
            },
        )
        .unwrap();
    assert!(matches!(
        fake.run(&owned).unwrap(),
        SuffixResult::Complete(_)
    ));
    assert_eq!(fake.events().len(), events.len() + 1);
    fake.lab
        .operations()
        .append_suffix_event(
            &owned,
            &contract::SuffixEvent::HandoffConfirmed {
                identity,
                receipt: receipt("handoff"),
            },
        )
        .unwrap();
    assert!(matches!(
        resolve_completion(
            fake.lab.operations(),
            &owned,
            fake.lab.landed(),
            &context(&fake.lab),
            &fake
        )
        .unwrap(),
        SuffixResult::Pending(_)
    ));
}

/// DD-009 E7 item 9 phase 2: the B+K pair under E5 (BK-G3).
#[path = "driver_bk_tests.rs"]
mod bk_e5;
