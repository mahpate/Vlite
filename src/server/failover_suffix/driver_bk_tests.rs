//! DD-009 E7 item 9 phase 2, pair B+K under E5 (`dd009-e7-integrated.md`
//! §3.3, BK-G3): E5's `run_suffix` drives K's E5 wrapper, `ClosureAdapter`,
//! configured with B's real no-readers authorizer over lane B's
//! approved-empty campaign (BK-G1's `Composition`, as `SuffixComposition`).
//!
//! - Real: E5's driver and suffix journal; K's `ClosureAdapter` over K's
//!   production backend; B's authorizer and roster (WP-B1, C4 suffix-live,
//!   and WP-B3's reload and persist).
//! - Test glue: lane I's `AbsentPlanInputs`, as in BK-G1 (item 8 builds it
//!   from a `ClaimedInvocation`, which the campaign does not keep), and E5's
//!   other ports, which belong to other packets: each returns the
//!   campaign's own evidence.
//! - Every call E5 makes on the adapter is recorded with its outcome and
//!   passed through unchanged.

use super::*;
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::closure_adapter::ClosureAdapter,
    reader_apply::enrollment::ObjectBinding,
    tenant_provisioning::{
        no_reader_sources::SuffixComposition,
        trusted_invocation::{AbsentPlanInputs, AbsentRoster, NoReadersCampaign},
    },
};
use std::sync::Arc;

/// Test glue for lane I's item-8 `AbsentPlanInputs`, as in BK-G1: B's real
/// roster, and the successor's writer-only route, already live.
struct Glue {
    ops: Operations,
    campaign: NoReadersCampaign,
    binding_generation: u64,
    live: closure::Route,
}

/// The successor's writer-only route for `startup`, at K's binding
/// generation. E5 requires that generation of the route it publishes;
/// BK-G1's route keeps `dedicated_for_test`'s, which K alone never checks.
fn writer_only(
    tenant: &str,
    startup: &contract::StartupBinding,
    binding_generation: u64,
) -> control_state::Route {
    let mut route = control_state::Route::dedicated_for_test(tenant, startup.epoch);
    route.writer = format!("https://{}.internal", startup.writer);
    route.reader = None;
    route.binding_generation = binding_generation;
    route
}

impl AbsentPlanInputs for Glue {
    fn roster(&self) -> Result<AbsentRoster, closure::ClosureError> {
        self.ops.no_reader_roster(&self.campaign)
    }

    fn target_route(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<control_state::Route, closure::ClosureError> {
        Ok(writer_only(
            &self.campaign.held().intent().tenant_id,
            startup,
            self.binding_generation,
        ))
    }

    fn control_generation(&self) -> Result<u64, closure::ClosureError> {
        Ok(self.live.generation - 1)
    }

    fn live_route(&self) -> Result<closure::Route, closure::ClosureError> {
        Ok(self.live.clone())
    }
}

/// The successor's startup as S and A observe it: the verified enrollment's
/// claim and first head.
fn startup(verified: &VerifiedEnrollment) -> contract::StartupBinding {
    let binding = verified.binding();
    let receipt = |object: &ObjectBinding| contract::ReceiptRef {
        locator: object.name.clone(),
        digest: object.sha256.clone(),
        revision: object.etag.clone(),
    };
    contract::StartupBinding {
        claim: receipt(&binding.claim),
        epoch: binding.epoch,
        writer: binding.writer_id.clone(),
        nonce: verified.target().startup_attempt_nonce.clone(),
        first_head: Some(receipt(&binding.first_head)),
    }
}

/// This run's identity context: the reservation Composition retained, under
/// a context of its own. Composition retained B's custody identity with a
/// `LandedBound` E5 never wrote (context `"d"` x64), which E5 would refuse
/// as changed evidence, so E5 runs as the grant's next invocation and
/// records its own `LandedBound`. B's custody then follows E5's identity,
/// the log's last.
fn e5_context(ops: &Operations, operation: &str) -> IdentityContext {
    let log = ops.read_suffix_events(operation).unwrap();
    let [retained] = log.events.as_slice() else {
        panic!("Composition retains exactly B's custody identity");
    };
    let retained = retained.event.identity();
    assert_eq!(retained.context_digest, "d".repeat(64));
    IdentityContext {
        reservation_id: retained.reservation_id.clone(),
        reservation_generation: retained.reservation_generation,
        context_digest: "e".repeat(64),
        measurement_profile: retained.measurement_profile.clone(),
    }
}

/// E5's receipt for a K3 checkpoint `digest`.
fn k3_checkpoint(binding: &closure::Binding, digest: &str) -> contract::ReceiptRef {
    contract::ReceiptRef {
        locator: format!("reader-closure/{}", binding.operation),
        digest: digest.into(),
        revision: digest.into(),
    }
}

fn describe(error: &PortError) -> String {
    match error {
        PortError::Pending(reason) => format!("Pending {}: {}", reason.category, reason.subject),
        PortError::Unresolved(receipt) => format!("Unresolved {}", receipt.locator),
        PortError::Refused(error) => format!("Refused {}: {}", error.code, error.message),
    }
}

fn kind_name(kind: &closure::ClosureKind) -> &'static str {
    match kind {
        closure::ClosureKind::Handoff => "Handoff",
        closure::ClosureKind::NoReadersRequired(_) => "NoReadersRequired",
    }
}

/// K's Prepared state through the adapter.
struct Prepared {
    checkpoint: String,
    plan_digest: String,
}

/// K's Closed state through the adapter.
#[derive(Debug, PartialEq)]
struct Closed {
    digest: String,
    prepared: String,
    kind: closure::ClosureKind,
}

#[derive(Default)]
struct Seen {
    /// Each adapter call E5 made, and its outcome.
    calls: Vec<String>,
    prepared: Option<Prepared>,
    /// From `finish`, then from the completion's `reresolve`.
    closed: Vec<Closed>,
    /// B's C4 invocation records and manifests after each K state.
    effects: Vec<(&'static str, usize, usize)>,
    published: Option<contract::RouteBinding>,
    /// The Closed checkpoint of each closure E5 handed to V's port.
    assessed: Vec<String>,
}

/// E5's ports. The closure port is K's real `ClosureAdapter`, observed.
struct Ports<'a> {
    b: &'a SuffixComposition,
    adapter: ClosureAdapter,
    startup: contract::StartupBinding,
    route: control_state::Route,
    request_digest: String,
    seen: RefCell<Seen>,
}

impl Ports<'_> {
    fn call<T>(&self, verb: &str, result: &Result<T, PortError>, ok: impl FnOnce(&T) -> String) {
        let outcome = match result {
            Ok(value) => ok(value),
            Err(error) => describe(error),
        };
        self.seen
            .borrow_mut()
            .calls
            .push(format!("{verb}: {outcome}"));
    }

    fn effects(&self, state: &'static str) {
        let effects = (state, self.b.c4_consumptions(), self.b.manifests().len());
        self.seen.borrow_mut().effects.push(effects);
    }

    fn closed(&self, readers: &closure::ResolvedClosure, state: &'static str) {
        self.seen.borrow_mut().closed.push(Closed {
            digest: readers.digest().into(),
            prepared: readers.prepared_checkpoint().into(),
            kind: readers.kind().clone(),
        });
        self.effects(state);
    }
}

impl HandoffPort for Ports<'_> {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        Ok(receipt("handoff"))
    }
}

impl StartupPort for Ports<'_> {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        Ok(contract::StartupBinding {
            first_head: None,
            ..self.startup.clone()
        })
    }
}

impl AdmissionPort for Ports<'_> {
    fn first_head(
        &self,
        _: &TransferLanded,
        claim: &contract::StartupBinding,
    ) -> Result<contract::StartupBinding, PortError> {
        Ok(contract::StartupBinding {
            first_head: self.startup.first_head.clone(),
            ..claim.clone()
        })
    }

    fn admitted(&self, _: &contract::StartupBinding) -> Result<contract::ReceiptRef, PortError> {
        Ok(receipt("admission"))
    }
}

impl RoutePort for Ports<'_> {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        Ok(RouteTarget {
            expected_route: None,
            route: self.route.clone(),
        })
    }

    /// R's publication, bound to K's Prepared plan digest, as R's
    /// `PlanDigest` is.
    fn publish(&self, plan: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        let plan_digest = match &self.seen.borrow().prepared {
            Some(prepared) => prepared.plan_digest.clone(),
            None => panic!("E5 publishes the route only after K's Prepared"),
        };
        let receipt = control_state::Receipt {
            operation_id: plan.operation_id.clone(),
            request_digest: self.request_digest.clone(),
            generation: plan.route_generation,
            route_digest: control_state::route_digest(&plan.route),
            lineage: plan.route.lineage,
            epoch: plan.route.epoch.unwrap(),
            proof_digest: plan.proof_digest.clone(),
        };
        let binding = contract::RouteBinding {
            receipt: contract::ReceiptRef {
                locator: format!("control-state/lifecycle/{}", plan.tenant),
                digest: cloud::sha_hex(&serde_json::to_vec(&receipt).unwrap()),
                revision: plan.route_generation.to_string(),
            },
            generation: plan.route_generation,
            route_digest: receipt.route_digest,
            plan_digest,
        };
        self.seen.borrow_mut().published = Some(binding.clone());
        Ok(binding)
    }

    fn read(&self, _: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        Ok(self.seen.borrow().published.clone())
    }
}

impl ClosureReplayPort for Ports<'_> {
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        startup: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        let result = self.adapter.binding(identity, startup);
        self.call("binding", &result, |_| "bound".into());
        result
    }

    fn resume(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        let result = self.adapter.resume(binding, owner);
        self.call("resume", &result, |resumed| {
            match resumed {
                closure::Resumed::NotStarted => "NotStarted",
                closure::Resumed::Prepared(_) => "Prepared",
                closure::Resumed::Closed(_) => "Closed",
                closure::Resumed::Drained(_) => "Drained",
            }
            .into()
        });
        result
    }

    fn begin(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        let result = self.adapter.begin(binding, owner);
        if let Ok(held) = &result {
            self.seen.borrow_mut().prepared = Some(Prepared {
                checkpoint: held.checkpoint().into(),
                plan_digest: held.plan_digest().unwrap(),
            });
            self.effects("Prepared");
        }
        self.call("begin", &result, |_| "Prepared".into());
        result
    }

    fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        let result = self.adapter.supersede(held);
        self.call("supersede", &result, |_| "Prepared".into());
        result
    }

    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        let result = self.adapter.finish(held);
        if let Ok(readers) = &result {
            self.closed(readers, "Closed");
        }
        self.call("finish", &result, |readers| {
            format!("Closed {}", kind_name(readers.kind()))
        });
        result
    }

    fn reresolve(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        let result = self.adapter.reresolve(binding, owner, digest);
        if let Ok(readers) = &result {
            self.closed(readers, "re-resolved");
        }
        self.call("reresolve", &result, |readers| {
            format!("Closed {}", kind_name(readers.kind()))
        });
        result
    }
}

impl ClassificationPort for Ports<'_> {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        Ok(vec![contract::VolumeRoundRef {
            volume: "volume".into(),
            round: "round-volume".into(),
            roster_revision: "roster-etag".into(),
            inventory_revision: "inventory-etag".into(),
            dependencies: vec![receipt("dependency")],
        }])
    }

    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        self.seen
            .borrow_mut()
            .assessed
            .push(readers.digest().into());
        Ok(VolumeOutcome::Committed(receipt(&format!(
            "quarantine/{}",
            round.volume
        ))))
    }
}

impl SuffixPorts for Ports<'_> {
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

#[test]
fn bk_g3_e5_drives_k_adapter_with_real_b_from_prepared_to_closed() {
    let b = SuffixComposition::approved_empty();
    let ops = b.operations();
    let campaign = b.campaign();
    let held = campaign.held();
    let invocation = campaign.invocation();
    let binding = b.binding().clone();
    let verified = enrollment::verify(
        invocation.sets(),
        &invocation.binding().scope.authority.prefix,
        invocation.archive_target_bytes(),
        Expect::default(),
    )
    .expect("the adapter verifies the campaign's enrollment itself");
    let startup = startup(&verified);
    let route = writer_only(
        &held.intent().tenant_id,
        &startup,
        binding.binding_generation,
    );
    let live = closure::Route {
        generation: held.objects().read().unwrap().0.generation() + 1,
        sha256: control_state::route_digest(&route),
        readers: vec![],
        binding_generation: binding.binding_generation,
    };
    let adapter = ClosureAdapter::verified(invocation.sets().clone(), verified, &binding)
        .unwrap_or_else(|error| panic!("K's adapter binds B's campaign: {}", describe(&error)))
        .with_absent(Arc::new(Glue {
            ops: ops.clone(),
            campaign: campaign.clone(),
            binding_generation: binding.binding_generation,
            live,
        }))
        .with_no_readers(ops.no_readers_authorizer(campaign.clone()));
    let ports = Ports {
        b: &b,
        adapter,
        startup,
        route,
        request_digest: held.intent().request_digest.clone(),
        seen: RefCell::default(),
    };
    let context = e5_context(ops, &held.intent().operation_id);
    let identity = held.owned().identity(held.landed(), &context).unwrap();

    b.assert_real_b();
    let result = run_suffix(ops, held.owned(), held.landed(), &context, &ports);
    let seen = ports.seen.borrow();
    assert_eq!(
        seen.calls,
        [
            "binding: bound",
            "resume: NotStarted",
            "begin: Prepared",
            "finish: Closed NoReadersRequired",
            "binding: bound",
            "reresolve: Closed NoReadersRequired",
        ],
        "E5 drives K's adapter from Prepared to Closed through B, then re-resolves Closed"
    );
    assert!(
        matches!(result, Ok(SuffixResult::Complete(_))),
        "E5 completes through B and K: {result:?}"
    );
    let events: Vec<_> = ops
        .read_suffix_events(&identity.operation_id)
        .unwrap()
        .events
        .into_iter()
        .map(|payload| payload.event)
        .filter(|event| event.identity() == &identity)
        .collect();
    let kinds: Vec<_> = events
        .iter()
        .map(|event| serde_json::to_value(event).unwrap()["kind"].clone())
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
            "CompletionResolved",
        ]
    );

    // B consumed its suffix-live C4 once, and persisted its inventory, inside
    // K's begin. B persists the inventory it authorizes against on every K
    // authentication, and that inventory lists the operation's records, so
    // after E5's appends K's finish and the completion's reresolve each
    // persist a new manifest; C4's identical stage is adopted every time.
    assert_eq!(
        seen.effects,
        [("Prepared", 1, 1), ("Closed", 1, 2), ("re-resolved", 1, 3)],
        "B's C4 records and manifests after each K state"
    );
    assert_eq!(b.c4_consumptions(), 1);

    let prepared = seen.prepared.as_ref().unwrap();
    let [closed, reresolved] = seen.closed.as_slice() else {
        panic!("K closed once and re-resolved once");
    };
    assert_eq!(closed, reresolved, "E5's completion re-resolves K's Closed");
    assert!(matches!(
        closed.kind,
        closure::ClosureKind::NoReadersRequired(_)
    ));
    assert_eq!(
        closed.prepared, prepared.checkpoint,
        "K closed its Prepared"
    );
    assert_ne!(closed.digest, prepared.checkpoint);
    let roster = ops.no_reader_roster(campaign).unwrap();
    let kind = serde_json::to_value(&closed.kind).unwrap();
    let proof = &kind["NoReadersRequired"];
    assert_eq!(proof["configuration_sha256"], roster.configuration_sha256());
    assert_eq!(
        proof["inventory_revision"],
        roster.revision(),
        "K's Closed proof names B's roster"
    );
    let recorded = |wanted: &str| {
        events
            .iter()
            .find_map(|event| match (wanted, event) {
                (
                    "ReaderPlanPrepared",
                    contract::SuffixEvent::ReaderPlanPrepared { receipt, .. },
                )
                | ("ReaderClosed", contract::SuffixEvent::ReaderClosed { receipt, .. }) => {
                    Some(receipt.clone())
                }
                (
                    "CompletionResolved",
                    contract::SuffixEvent::CompletionResolved { completion, .. },
                ) => Some(completion.reader_closed.clone()),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        recorded("ReaderPlanPrepared"),
        k3_checkpoint(&binding, &prepared.checkpoint),
        "E5 records K's Prepared checkpoint"
    );
    assert_eq!(
        recorded("ReaderClosed"),
        k3_checkpoint(&binding, &closed.digest),
        "the K3 digest E5 records is K's Closed one"
    );
    assert_eq!(
        recorded("CompletionResolved"),
        k3_checkpoint(&binding, &closed.digest)
    );
    assert_eq!(
        seen.assessed,
        [closed.digest.clone(), closed.digest.clone()],
        "V's port is handed K's Closed closure"
    );

    // K's own ledger, read afresh through the adapter.
    let owner = closure::Owner {
        owner_digest: cloud::sha_hex(
            &serde_json::to_vec(&(&identity.operation_id, &identity.attempt)).unwrap(),
        ),
        fence: identity.fence,
    };
    match ports.adapter.resume(&binding, &owner) {
        Ok(closure::Resumed::Closed(readers)) => assert_eq!(
            Closed {
                digest: readers.digest().into(),
                prepared: readers.prepared_checkpoint().into(),
                kind: readers.kind().clone(),
            },
            *closed,
            "K's ledger holds the Closed checkpoint E5 recorded"
        ),
        Ok(_) => panic!("K's ledger is not Closed"),
        Err(error) => panic!("K's ledger is unreadable: {}", describe(&error)),
    }
}
