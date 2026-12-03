//! DD-009 E7, packet R's tests. Item 0 pins the scaffold: every method
//! refuses `qualification_missing`. Packet R replaces this with its
//! red-first tests and mutants (`dd009-e7-scope.md`).

use super::*;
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
