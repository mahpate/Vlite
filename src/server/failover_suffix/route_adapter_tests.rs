//! DD-009 E7, packet R's tests. Item 0 pins the scaffold: every method
//! refuses `qualification_missing`. Packet R replaces this with its
//! red-first tests and mutants (`dd009-e7-scope.md`).

use super::*;
use crate::server::cloud_backup::fake::{Fault, Op};
use crate::server::{control_state, tenant_provisioning::landed_fixture::Landed};

fn refused<T>(result: Result<T, PortError>) -> bool {
    matches!(result, Err(PortError::Refused(error)) if error.code == "qualification_missing")
}

#[test]
fn item0_the_route_and_handoff_scaffolds_refuse_every_method() {
    let lab = Landed::new();
    let landed = lab.landed();
    let startup = contract::StartupBinding {
        claim: contract::ReceiptRef {
            locator: "claim".into(),
            digest: "0".repeat(64),
            revision: "1".into(),
        },
        epoch: landed.epoch(),
        writer: "writer".into(),
        nonce: "nonce".into(),
        first_head: None,
    };
    let planned = closure::Route {
        generation: 1,
        sha256: "0".repeat(64),
        readers: vec![],
        binding_generation: 1,
    };
    let plan = RoutePlan {
        tenant: lab.intent().tenant_id.clone(),
        operation_id: lab.intent().operation_id.clone(),
        lifecycle_generation: 1,
        expected_route: None,
        route: control_state::Route::dedicated_for_test(&lab.intent().tenant_id, landed.epoch()),
        route_generation: 1,
        proof_digest: "0".repeat(64),
    };
    let route = RouteAdapter::unwired();
    assert!(refused(route.target(landed, &startup, &planned)));
    assert!(refused(route.publish(&plan)));
    assert!(refused(route.read(&plan)));
    assert!(refused(HandoffAdapter::unwired().hand_over(landed)));
}

fn adapter(lab: &Arc<Landed>) -> (RouteAdapter, RoutePlan) {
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
    (adapter, plan)
}

#[test]
fn route_publishes_and_reads_exact_plan_and_retained_chain() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    let binding = adapter.publish(&plan).ok().expect("route publication");
    assert_eq!(binding.plan_digest, "e".repeat(64));
    assert_eq!(binding.generation, plan.route_generation);
    assert_eq!(adapter.read(&plan).ok().unwrap(), Some(binding));
    let history = lab
        .objects()
        .no_reader_route_history(&plan.tenant, &plan.operation_id, 1)
        .unwrap();
    assert_eq!(history.links.len(), 1);
    assert_eq!(
        history.links[0].slot_receipt.proof_digest,
        plan.proof_digest
    );
    assert_eq!(
        history.current,
        Some(control_state::route_digest(&plan.route))
    );
}

#[test]
fn route_lost_applied_and_unapplied_response_is_settled_before_retry() {
    for fault in [Fault::Before, Fault::After] {
        let lab = Arc::new(Landed::new());
        let (adapter, plan) = adapter(&lab);
        lab.memory()
            .fault(Op::Put, "control/state.json", fault, 1, 1);
        let result = adapter.publish(&plan);
        assert_eq!(result.is_ok(), fault == Fault::After);
        let unresolved = match result {
            Err(PortError::Unresolved(reference)) => Some(reference),
            Ok(_) => None,
            Err(_) => panic!("a lost unapplied route response must remain unresolved"),
        };
        let published = adapter.publish(&plan).ok().expect("settled publication");
        if let Some(reference) = unresolved {
            assert_eq!(
                reference, published.receipt,
                "unresolved names the exact expected receipt, not its proof"
            );
        }
        let version = lab.objects().read().unwrap().1;
        assert_eq!(adapter.publish(&plan).ok().unwrap(), published);
        assert_eq!(
            lab.objects().read().unwrap().1,
            version,
            "adoption must not re-ETag"
        );
    }
}

#[test]
fn route_rejects_wrong_l_epoch_route_proof_and_plan() {
    let lab = Arc::new(Landed::new());
    let (adapter, mut plan) = adapter(&lab);
    plan.lifecycle_generation += 1;
    assert!(adapter.publish(&plan).is_err());
    plan.lifecycle_generation -= 1;
    plan.route.epoch = Some(lab.landed().epoch() + 1);
    assert!(adapter.publish(&plan).is_err());
    plan.route.epoch = Some(lab.landed().epoch());
    plan.route.writer.push_str("/foreign");
    assert!(adapter.publish(&plan).is_err());
    plan.route.writer =
        control_state::Route::dedicated_for_test(&plan.tenant, lab.landed().epoch()).writer;
    adapter.publish(&plan).ok().expect("valid publication");
    plan.proof_digest = "a".repeat(64);
    assert!(
        adapter.read(&plan).is_err(),
        "a receipt with another proof is not this plan"
    );
    plan.proof_digest = "f".repeat(64);
    plan.route_generation += 1;
    assert!(
        adapter.read(&plan).is_err(),
        "a receipt at another A is not this plan"
    );
}

#[test]
fn route_target_is_frozen_and_requires_current_authentic_plan_evidence() {
    let lab = Arc::new(Landed::new());
    let (mut adapter, plan) = adapter(&lab);
    let startup = contract::StartupBinding {
        claim: contract::ReceiptRef {
            locator: "claim".into(),
            digest: "a".repeat(64),
            revision: "native-etag".into(),
        },
        epoch: lab.landed().epoch(),
        writer: "full-writer".into(),
        nonce: "full-nonce".into(),
        first_head: None,
    };
    let mut planned = closure::Route {
        generation: plan.route_generation,
        sha256: control_state::route_digest(&plan.route),
        readers: vec![],
        binding_generation: plan.route.binding_generation,
    };
    let version = lab.objects().read().unwrap().1;
    assert_eq!(
        adapter
            .target(lab.landed(), &startup, &planned)
            .ok()
            .unwrap()
            .route,
        plan.route
    );
    planned.sha256 = "0".repeat(64);
    assert!(adapter.target(lab.landed(), &startup, &planned).is_err());
    planned.sha256 = control_state::route_digest(&plan.route);
    planned.binding_generation += 1;
    assert!(adapter.target(lab.landed(), &startup, &planned).is_err());
    adapter.binding.as_mut().unwrap().plan_digest = Arc::new(|_| {
        Err(PortError::Refused(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "plan_changed",
            "current K3 evidence changed",
        )))
    });
    assert!(adapter.publish(&plan).is_err());
    // Evidence the plan digest finds pending stays E5's Pending (section 16).
    adapter.binding.as_mut().unwrap().plan_digest = Arc::new(|_| {
        Err(PortError::Pending(contract::PendingReason {
            category: "Changed".into(),
            subject: "current K3 evidence changed".into(),
        }))
    });
    assert!(matches!(
        adapter.publish(&plan),
        Err(PortError::Pending(reason)) if reason.category == "Changed"
    ));
    assert!(matches!(
        adapter.read(&plan),
        Err(PortError::Pending(reason)) if reason.category == "Changed"
    ));
    assert_eq!(
        lab.objects().read().unwrap().1,
        version,
        "no target/evidence failure may write"
    );
}

#[test]
fn route_planned_a_conflict_never_moves_the_plan() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    lab.objects()
        .update(2, |current| Ok(current.clone()))
        .unwrap();
    let before = lab.objects().read().unwrap().1;
    assert!(
        matches!(adapter.publish(&plan), Err(PortError::Refused(error)) if error.code == "control_state_generation_mismatch")
    );
    assert_eq!(lab.objects().read().unwrap().1, before);
    assert!(
        lab.objects()
            .read()
            .unwrap()
            .0
            .record_for(&plan.tenant)
            .is_none()
    );
}

#[test]
fn route_a_cas_race_requests_supersession_without_moving_a() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    let resource = adapter.binding.as_ref().unwrap();
    let result = resource
        .objects
        .publish_suffix_route(&resource.owner, &plan, 2, || {
            (resource.check_owner)()?;
            resource
                .objects
                .update(3, |current| Ok(current.clone()))
                .map(drop)
        });
    assert!(
        matches!(result, Err(error) if error.code == "control_state_generation_mismatch"),
        "a concurrent A CAS conflict must select E5's K3 supersession branch"
    );
    assert!(
        lab.objects()
            .read()
            .unwrap()
            .0
            .record_for(&plan.tenant)
            .is_none()
    );
}

#[test]
fn route_takeover_after_final_check_rejects_old_cas() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    let resource = adapter.binding.as_ref().unwrap();
    let mut next = resource.owner.clone();
    next.fence += 1;
    next.attempt = "route-b".into();
    let result = resource
        .objects
        .publish_suffix_route(&resource.owner, &plan, 2, || {
            resource
                .objects
                .take_over_suffix(&plan.tenant, &next, 3, || Ok(()))
        });
    assert!(
        result.is_err(),
        "an old route CAS must not commit after takeover"
    );
    assert!(
        lab.objects()
            .read()
            .unwrap()
            .0
            .record_for(&plan.tenant)
            .is_none()
    );
}

#[test]
fn route_takeover_at_store_commit_rejects_old_cas_without_retry() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    let resource = adapter.binding.as_ref().unwrap();
    let mut next = resource.owner.clone();
    next.fence += 1;
    next.attempt = "route-b".into();
    let objects = resource.objects.clone();
    let tenant = plan.tenant.clone();
    // The publication first retains its immutable link; only pause the CAS head.
    let memory = lab.memory().clone();
    let target = memory.clone();
    memory.hook(Op::Put, "control/state.json.transfer-history/", move || {
        target.hook(Op::Put, "control/state.json", move || {
            objects
                .take_over_suffix(&tenant, &next, 3, || Ok(()))
                .unwrap();
        });
    });
    assert!(adapter.publish(&plan).is_err());
    assert!(
        lab.objects()
            .read()
            .unwrap()
            .0
            .record_for(&plan.tenant)
            .is_none()
    );
}

#[test]
fn route_readback_failure_is_not_a_confirmed_publication() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    let memory = lab.memory().clone();
    let target = memory.clone();
    memory.hook(Op::Put, "control/state.json.transfer-history/", move || {
        let target_get = target.clone();
        target.hook(Op::Put, "control/state.json", move || {
            target_get.fault(Op::Get, "control/state.json", Fault::Before, 0, 1);
        });
    });
    assert!(adapter.publish(&plan).is_err());
    assert!(
        lab.objects()
            .read()
            .unwrap()
            .0
            .record_for(&plan.tenant)
            .is_some()
    );
    assert!(adapter.publish(&plan).is_ok());
}

#[test]
fn route_current_writer_only_without_genesis_and_orphan_links_confer_nothing() {
    let lab = Arc::new(Landed::new());
    let (adapter, plan) = adapter(&lab);
    lab.memory()
        .fault(Op::Put, "control/state.json", Fault::Before, 1, 1);
    assert!(adapter.publish(&plan).is_err());
    let history = lab
        .objects()
        .no_reader_route_history(&plan.tenant, &plan.operation_id, 1)
        .unwrap();
    assert!(
        history.links.is_empty(),
        "an orphan E4 link is not committed history"
    );
    adapter.publish(&plan).ok().unwrap();
    let history = lab
        .objects()
        .no_reader_route_history(&plan.tenant, &plan.operation_id, 1)
        .unwrap();
    lab.memory().remove(&history.reservation.name);
    assert!(
        lab.objects()
            .no_reader_route_history(&plan.tenant, &plan.operation_id, 1)
            .is_err()
    );
    let mut value: serde_json::Value =
        serde_json::from_slice(&lab.memory().raw("control/state.json").unwrap()).unwrap();
    value.as_object_mut().unwrap().remove("transfer_provenance");
    lab.memory()
        .set_raw("control/state.json", &serde_json::to_vec(&value).unwrap());
    assert!(
        lab.objects()
            .no_reader_route_history(&plan.tenant, &plan.operation_id, 1)
            .is_err(),
        "a current writer-only route is not an unrouted genesis"
    );
}

#[test]
fn route_takeover_lost_response_must_be_settled_before_publication() {
    for fault in [Fault::Before, Fault::After] {
        let lab = Arc::new(Landed::new());
        let (adapter, mut plan) = adapter(&lab);
        let resource = adapter.binding.as_ref().unwrap();
        let b = lab.claim("route-b").unwrap();
        let owner = ResourceOwner::of(&b);
        lab.memory()
            .fault(Op::Put, "control/state.json", fault, 0, 1);
        assert_eq!(
            resource
                .objects
                .take_over_suffix(&plan.tenant, &owner, 3, || lab
                    .operations()
                    .suffix_holds(&b))
                .is_ok(),
            fault == Fault::After
        );
        if fault == Fault::Before {
            plan.route_generation = lab.objects().read().unwrap().0.generation() + 1;
            assert!(
                resource
                    .objects
                    .publish_suffix_route(&owner, &plan, 4, || lab.operations().suffix_holds(&b))
                    .is_err()
            );
        }
        resource
            .objects
            .take_over_suffix(&plan.tenant, &owner, 3, || {
                lab.operations().suffix_holds(&b)
            })
            .unwrap();
        plan.route_generation = lab.objects().read().unwrap().0.generation() + 1;
        resource
            .objects
            .publish_suffix_route(&owner, &plan, 4, || lab.operations().suffix_holds(&b))
            .unwrap();
        assert!(
            adapter.publish(&plan).is_err(),
            "old owner must not adopt a newer owner's effect"
        );
    }
}

#[test]
#[ignore = "needs local Azurite and VLITE_AZURITE_E7_CONTAINER (pre-created disposable container)"]
fn route_azurite_paused_after_final_owner_check() {
    use crate::server::cloud_backup::Cond;
    let lab = Landed::new();
    let a = lab.claim("route-real-a").unwrap();
    let owner_a = ResourceOwner::of(&a);
    let (store, prefix) = Objects::suffix_azurite_for_test();
    let name = format!("{prefix}control.json");
    let objects = Objects::new(store.clone(), &name);
    let history = lab
        .objects()
        .no_reader_route_history(&lab.intent().tenant_id, a.operation_id(), 1)
        .unwrap();
    let bytes = lab.memory().raw(&history.reservation.name).unwrap();
    store
        .put(
            &format!(
                "{name}.transfer-history/{}.json",
                history.reservation.digest
            ),
            &bytes,
            Cond::Create,
        )
        .unwrap();
    objects.create(lab.objects().read().unwrap().0, 1).unwrap();
    objects
        .take_over_suffix(&lab.intent().tenant_id, &owner_a, 2, || {
            lab.operations().suffix_holds(&a)
        })
        .unwrap();
    let plan = RoutePlan {
        tenant: lab.intent().tenant_id.clone(),
        operation_id: a.operation_id().into(),
        lifecycle_generation: 1,
        expected_route: None,
        route: control_state::Route::dedicated_for_test(
            &lab.intent().tenant_id,
            lab.landed().epoch(),
        ),
        route_generation: objects.read().unwrap().0.generation() + 1,
        proof_digest: "f".repeat(64),
    };
    let result = objects.publish_suffix_route(&owner_a, &plan, 3, || {
        lab.operations().suffix_holds(&a)?;
        // A pauses after its final check; B's actual resource retirement reads back.
        let b = lab.claim("route-real-b")?;
        objects.take_over_suffix(&plan.tenant, &ResourceOwner::of(&b), 4, || {
            lab.operations().suffix_holds(&b)
        })
    });
    assert!(result.is_err(), "Azurite must reject A's retired If-Match");
    assert!(objects.read().unwrap().0.record_for(&plan.tenant).is_none());
    assert!(
        objects
            .no_reader_route_history(&plan.tenant, a.operation_id(), 1)
            .unwrap()
            .links
            .is_empty()
    );
}

/// DD-009 E7 item 9: the R+B pair over R's real E4 history.
#[path = "route_adapter_rb_tests.rs"]
mod rb_composition;
