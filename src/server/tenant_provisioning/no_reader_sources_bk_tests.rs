//! DD-009 E7 item 9, pair B+K (`dd009-e7-integrated.md` §3.3, BK-G1 and
//! BK-G2): B's real no-readers authorizer and roster under K's production
//! closure `Backend`, over `Composition`'s approved-empty campaign.
//!
//! Item 8 wires lane I's `AbsentPlanInputs` to PB's `absent_inputs`, over a
//! claimed invocation (`ClaimedInvocation::absent_plan_inputs`).
//! `Composition` builds no claimed invocation, so `Glue` stands in for PB.
//! Its roster is B's real `no_reader_roster`, as PB's is, and its route is
//! the successor's writer-only route, already live. Each test first asserts
//! that B's side is real and live, so no mutant can hide behind a vacuous
//! arrangement.

use super::*;
use crate::server::{
    reader_apply::enrollment::ObjectBinding,
    tenant_provisioning::trusted_invocation::AbsentPlanInputs,
};

/// Test glue in place of PB's `absent_inputs`, over B and R's state.
struct Glue {
    ops: Operations,
    campaign: NoReadersCampaign,
    /// The planned route, already published: `live_route` returns it.
    route: closure::Route,
}

/// The successor's writer-only route, as K's and WP-B1's tests build it.
fn writer_only(tenant: &str, startup: &contract::StartupBinding) -> control_state::Route {
    let mut route = control_state::Route::dedicated_for_test(tenant, startup.epoch);
    route.writer = format!("https://{}.internal", startup.writer);
    route.reader = None;
    route
}

impl AbsentPlanInputs for Glue {
    fn roster(&self) -> Result<AbsentRoster, ClosureError> {
        self.ops.no_reader_roster(&self.campaign)
    }

    fn target_route(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<control_state::Route, ClosureError> {
        Ok(writer_only(
            &self.campaign.held().intent().tenant_id,
            startup,
        ))
    }

    fn control_generation(&self) -> Result<u64, ClosureError> {
        Ok(self.route.generation - 1)
    }

    fn live_route(&self) -> Result<closure::Route, ClosureError> {
        Ok(self.route.clone())
    }
}

/// The successor's startup: the verified enrollment's claim and first head.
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

fn owner() -> closure::Owner {
    closure::Owner {
        owner_digest: "b".repeat(64),
        fence: 1,
    }
}

/// K's production backend over `fixture`, with B's real authorizer and
/// `Glue`, taken over by `owner()`.
fn backend(fixture: &Composition) -> closure::production::Backend<'_> {
    let held = fixture.campaign.held();
    let startup = startup(&fixture.verified);
    let target = writer_only(&held.intent().tenant_id, &startup);
    let route = closure::Route {
        generation: held.objects().read().unwrap().0.generation() + 1,
        sha256: control_state::route_digest(&target),
        readers: vec![],
        binding_generation: fixture.plan.binding.binding_generation,
    };
    let backend = closure::production::Backend::verified(
        fixture.campaign.invocation().sets(),
        &fixture.verified,
        &fixture.plan.binding,
    )
    .expect("K's backend binds B's verified enrollment")
    .with_no_readers(
        fixture
            .world
            .operations
            .no_readers_authorizer(fixture.campaign.clone()),
    )
    .with_absent(Arc::new(Glue {
        ops: fixture.world.operations.clone(),
        campaign: fixture.campaign.clone(),
        route,
    }))
    .with_startup(startup);
    backend.take_over(&owner()).expect("K3 takeover");
    backend
}

fn begin(fixture: &Composition, backend: &closure::production::Backend<'_>) -> closure::ParentHeld {
    closure::begin(
        backend,
        backend,
        fixture.campaign.invocation().sets(),
        &fixture.verified,
        &fixture.plan.binding,
        &owner(),
    )
    .unwrap_or_else(|error| panic!("K's begin must reach Prepared through B: {error:?}"))
}

fn live_packet(fixture: &Composition) -> String {
    format!("retained/{}", fixture.world.live_ref.name)
}

/// B's C4 invocation records (`consume_c4_invocation`).
fn c4_consumptions(fixture: &Composition) -> Vec<String> {
    let ops = &fixture.world.operations;
    ops.store
        .list(&format!("{}/c4-invocations/", ops.prefix))
        .unwrap()
}

/// B's persisted inventory manifests (WP-B3's `persist`).
fn manifests(fixture: &Composition) -> Vec<String> {
    let root = format!(
        "{}reader-closure/v1/",
        fixture.world.binding.scope.authority.prefix
    );
    fixture
        .world
        .authority
        .names()
        .into_iter()
        .filter(|name| name.starts_with(&root) && name.contains("/inventories/"))
        .collect()
}

/// B's side is real and live before K runs: custody resolves, B's own
/// roster resolves, the live C4 packet is retained, and B has neither
/// consumed C4 nor persisted an inventory yet.
fn assert_real_b(fixture: &Composition) {
    assert!(
        fixture.sources().custody().is_ok(),
        "custody must be live, not Pending"
    );
    assert!(
        fixture
            .world
            .operations
            .no_reader_roster(&fixture.campaign)
            .is_ok(),
        "B's real roster must resolve"
    );
    assert!(
        fixture
            .world
            .evidence
            .memory
            .raw(&live_packet(fixture))
            .is_some(),
        "the live C4 packet must be retained"
    );
    assert!(
        c4_consumptions(fixture).is_empty(),
        "C4 is not consumed yet"
    );
    assert!(
        manifests(fixture).is_empty(),
        "no inventory is persisted yet"
    );
}

#[test]
fn bk_g1_real_b_authorizes_k_production_absent_from_prepared_to_closed() {
    let fixture = Composition::new(false);
    assert_real_b(&fixture);
    let backend = backend(&fixture);
    let held = begin(&fixture, &backend);
    assert_eq!(
        c4_consumptions(&fixture).len(),
        1,
        "K's authenticate ran B's suffix-live C4"
    );
    assert_eq!(
        manifests(&fixture).len(),
        1,
        "B reloaded and persisted its inventory inside K's begin"
    );
    let resolved = held
        .finish(
            &backend,
            &backend,
            fixture.campaign.invocation().sets(),
            &fixture.verified,
        )
        .unwrap_or_else(|error| panic!("K's finish must reach Closed through B: {error:?}"));
    assert!(matches!(
        resolved.kind(),
        closure::ClosureKind::NoReadersRequired(_)
    ));
}

#[test]
fn bk_g1_lost_c4_after_prepared_is_b_changed_at_k_finish() {
    let fixture = Composition::new(false);
    assert_real_b(&fixture);
    let backend = backend(&fixture);
    let held = begin(&fixture, &backend);
    fixture.world.evidence.memory.remove(&live_packet(&fixture));
    assert!(
        fixture
            .world
            .evidence
            .memory
            .raw(&live_packet(&fixture))
            .is_none()
    );
    match held.finish(
        &backend,
        &backend,
        fixture.campaign.invocation().sets(),
        &fixture.verified,
    ) {
        Err(ClosureError::Changed(reason)) => assert_eq!(
            reason, "no-readers live evidence changed",
            "the Changed must be B's C4 recheck inside K's finish"
        ),
        Err(error) => panic!("lost C4 must be B's Changed through K: {error:?}"),
        Ok(_) => panic!("K closed without B's live C4"),
    }
}

#[test]
fn bk_g2_b_roster_names_k_absent_plan_and_begin_accepts_it() {
    let fixture = Composition::new(false);
    assert_real_b(&fixture);
    let invocation = fixture.campaign.invocation();
    let intent = fixture.campaign.held().intent();
    let Payload::Transfer { target, .. } = &intent.payload else {
        unreachable!()
    };
    let proof = b1::load_no_readers_authorization(&b1::ResolvedSeedOrigin::from_transfer(
        invocation.sets(),
        &intent.tenant_id,
        &target.installation_id,
        &target.scope_id,
        &target.lineage,
        invocation.archive_target_bytes(),
    ))
    .expect("WP-B1's approved-empty authorization");
    let roster = fixture
        .world
        .operations
        .no_reader_roster(&fixture.campaign)
        .expect("B's real roster");
    let backend = backend(&fixture);
    let plan = closure::ClosurePort::plan(&backend).expect("K plans ABSENT from B's roster");
    assert_eq!(
        plan.inventory.configuration_sha256,
        proof.configuration_sha256(),
        "K's ABSENT plan names WP-B1's approval digest"
    );
    assert_eq!(
        plan.inventory.revision,
        roster.revision(),
        "K's ABSENT plan names B's roster revision"
    );
    let held = begin(&fixture, &backend);
    assert_eq!(
        held.plan_digest().unwrap(),
        crate::server::cloud_backup::sha_hex(&serde_json::to_vec(&plan).unwrap()),
        "Prepared binds exactly the plan B's roster named"
    );
}

/// BK-G3's B side (`failover_suffix/driver_bk_tests.rs`, the pair under
/// E5): `Composition::new(false)` for the suffix tree, which cannot name it.
/// The suffix tree builds B's real authorizer from `operations` and
/// `campaign` itself; this module keeps its own checks of B's side.
pub(in crate::server) struct SuffixComposition(Composition);

impl SuffixComposition {
    pub(in crate::server) fn approved_empty() -> Self {
        Self(Composition::new(false))
    }

    pub(in crate::server) fn operations(&self) -> &Operations {
        &self.0.world.operations
    }

    pub(in crate::server) fn campaign(&self) -> &NoReadersCampaign {
        &self.0.campaign
    }

    /// K's ABSENT binding: the verified enrollment's claim, and WP-B1's
    /// approved-empty authorization.
    pub(in crate::server) fn binding(&self) -> &closure::Binding {
        &self.0.plan.binding
    }

    /// B is real and live, and has neither consumed C4 nor persisted an
    /// inventory yet (`assert_real_b`).
    pub(in crate::server) fn assert_real_b(&self) {
        assert_real_b(&self.0);
    }

    /// B's C4 invocation records.
    pub(in crate::server) fn c4_consumptions(&self) -> usize {
        c4_consumptions(&self.0).len()
    }

    /// B's persisted inventory manifests.
    pub(in crate::server) fn manifests(&self) -> Vec<String> {
        manifests(&self.0)
    }
}
