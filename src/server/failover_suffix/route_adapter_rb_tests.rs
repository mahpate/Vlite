//! DD-009 E7 item 9, pair R+B (`dd009-e7-integrated.md` §3): R's real E4
//! route history, consumed through B's trusted sources. Custody is made live
//! first, so no mutant can hide behind a Pending custody. `retain_identity`
//! is copied because its home (`no_reader_sources_tests.rs`) is in flight.

use super::*;
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::driver::IdentityContext,
    reader_apply::no_readers::{self, Sources},
    tenant_provisioning::SuffixOwned,
};

/// `adapter`, also returning the claimed suffix owner.
fn adapter_with_owned(lab: &Arc<Landed>) -> (RouteAdapter, RoutePlan, Arc<SuffixOwned>) {
    let owned = Arc::new(lab.claim("route-a").unwrap());
    let owner = ResourceOwner::of(&owned);
    let objects = Arc::new(Objects::new(lab.memory().clone(), "control/state.json"));
    let route =
        control_state::Route::dedicated_for_test(&lab.intent().tenant_id, lab.landed().epoch());
    let owned_check = owned.clone();
    let lab_check = lab.clone();
    let adapter = RouteAdapter::new(
        objects,
        owner,
        route.clone(),
        Arc::new(|_| Ok("e".repeat(64))),
        Arc::new(move || lab_check.operations().suffix_holds(&owned_check)),
    );
    adapter.take_over(1).ok().expect("route takeover");
    let plan = RoutePlan {
        tenant: route.tenant.clone(),
        operation_id: lab.intent().operation_id.clone(),
        lifecycle_generation: 1,
        expected_route: None,
        route,
        route_generation: lab.objects().read().unwrap().0.generation() + 1,
        proof_digest: "f".repeat(64),
    };
    (adapter, plan, owned)
}

fn retain_identity(lab: &Landed, owned: &SuffixOwned) {
    let identity = owned
        .identity(
            lab.landed(),
            &IdentityContext {
                reservation_id: lab.landed().phase_two_id().into(),
                reservation_generation: 1,
                context_digest: "d".repeat(64),
                measurement_profile: "measurement-v1".into(),
            },
        )
        .unwrap();
    lab.operations()
        .append_suffix_event(
            owned,
            &contract::SuffixEvent::LandedBound {
                identity,
                receipt: contract::ReceiptRef {
                    locator: "retained-transfer".into(),
                    digest: lab.landed().receipt().into(),
                    revision: "native-etag".into(),
                },
            },
        )
        .unwrap();
}

/// B's live sources, after asserting that custody itself resolves.
fn live_sources<'a>(
    lab: &'a Landed,
    owned: &'a SuffixOwned,
) -> crate::server::tenant_provisioning::no_reader_sources::NoReaderSources<'a> {
    let sources = lab
        .operations()
        .no_reader_sources(lab.objects(), lab.intent(), owned)
        .unwrap_or_else(|_| panic!("an authentic held Transfer constructs B's sources"));
    assert!(
        sources.custody().is_ok(),
        "custody must be live, not Pending"
    );
    sources
}

#[test]
fn rb_g1_published_e4_link_reaches_b_exactly_as_r_retains_it() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan, owned) = adapter_with_owned(&lab);
    retain_identity(&lab, &owned);
    adapter
        .publish(&plan)
        .ok()
        .expect("R's real E4 publication");
    let sources = live_sources(&lab, &owned);
    let history = sources
        .route_history()
        .unwrap_or_else(|_| panic!("B returns R's authenticated history"));
    assert_eq!(history.links.len(), 1, "the published E4 link reaches B");
    assert_eq!(
        history.current,
        Some(control_state::route_digest(&plan.route))
    );
    let (snapshot, _) = lab.objects().read().unwrap();
    let live = match snapshot.lifecycle(&plan.tenant).map(|entry| &entry.slot) {
        Some(Slot::Reserved {
            receipt: Some(receipt),
            ..
        }) => receipt.clone(),
        _ => panic!("the published slot carries its receipt"),
    };
    assert_eq!(
        history.links[0].slot_receipt, live,
        "B's link is the live slot's receipt"
    );
    assert_eq!(
        Ok(history),
        lab.objects().no_reader_route_history(
            &plan.tenant,
            &plan.operation_id,
            owned.lifecycle_generation()
        ),
        "B adds nothing of its own to R's history"
    );
}

#[test]
fn rb_g2_current_writer_only_route_without_genesis_is_unsupported_through_b() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan, owned) = adapter_with_owned(&lab);
    retain_identity(&lab, &owned);
    adapter
        .publish(&plan)
        .ok()
        .expect("R's real E4 publication");
    let mut value: serde_json::Value =
        serde_json::from_slice(&lab.memory().raw("control/state.json").unwrap()).unwrap();
    assert!(
        value
            .as_object_mut()
            .unwrap()
            .remove("transfer_provenance")
            .is_some(),
        "the publication retained a provenance head"
    );
    lab.memory()
        .set_raw("control/state.json", &serde_json::to_vec(&value).unwrap());
    let (snapshot, _) = lab.objects().read().expect("control state still decodes");
    assert_eq!(
        snapshot
            .record_for(&plan.tenant)
            .map(control_state::route_digest),
        Some(control_state::route_digest(&plan.route)),
        "the current writer-only route remains"
    );
    let sources = live_sources(&lab, &owned);
    assert!(
        matches!(
            sources.route_history(),
            Err(no_readers::Outcome::Unsupported { .. })
        ),
        "a current writer-only route without genesis is not history"
    );
}

#[test]
fn rb_g3_orphan_e4_link_stays_invisible_through_b() {
    use crate::server::cloud_backup::ObjectStore;
    let lab = Arc::new(Landed::new());
    let (adapter, plan, owned) = adapter_with_owned(&lab);
    retain_identity(&lab, &owned);
    let links = |lab: &Landed| {
        lab.memory()
            .list("control/state.json.transfer-history/")
            .unwrap()
            .len()
    };
    let genesis = links(&lab);
    // Skip the link's create-only put, then fail the control-state CAS.
    lab.memory()
        .fault(Op::Put, "control/state.json", Fault::Before, 1, 1);
    assert!(adapter.publish(&plan).is_err());
    assert_eq!(links(&lab), genesis + 1, "the orphan E4 link is retained");
    let sources = live_sources(&lab, &owned);
    let history = sources
        .route_history()
        .unwrap_or_else(|_| panic!("the committed genesis still resolves"));
    assert!(
        history.links.is_empty(),
        "an orphan E4 link is not committed history"
    );
    assert_eq!(history.current, None);
    adapter.publish(&plan).ok().expect("settled publication");
    let history = sources
        .route_history()
        .unwrap_or_else(|_| panic!("the committed publication resolves"));
    assert_eq!(history.links.len(), 1);
}
