//! DD-009 E7, lane I's tests. Item 0 pins the scaffold: the reservation
//! resolver refuses. Lane I adds the reservation context's missing, corrupt,
//! foreign and superseded claim cases, the wrong sealed digest, and its
//! composition and interleaving tests here (`dd009-e7-scope.md`).

use crate::server::{
    cloud_backup::{ObjectStore, fake::Memory},
    failover::{
        api::TargetBinding, operations::phase_two::reservation_context::resolve_suffix_reservation,
    },
};
use std::sync::Arc;

#[test]
fn item0_the_reservation_resolver_refuses() {
    let target: TargetBinding = serde_json::from_value(serde_json::json!({
        "app_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/containerApps/writer",
        "authority_prefix": "authority/",
        "authority_store_id": "https://vlitetarget.blob.core.windows.net/vlite-coordination",
        "environment_resource_id": "/subscriptions/sub/resourceGroups/rg/providers/Microsoft.App/managedEnvironments/env",
        "installation_id": "installation",
        "lifecycle_generation": "1",
        "lineage": "0123456789abcdef",
        "route_receipt_digest": "a".repeat(64),
        "scope_id": "scope",
        "target_id": "dedicated",
    }))
    .unwrap();
    let store: Arc<dyn ObjectStore> = Arc::new(Memory::default());
    assert!(matches!(
        resolve_suffix_reservation(
            (store, "ops/failover/".into()),
            &"2".repeat(64),
            &target,
            &"3".repeat(64),
        ),
        Err(error) if error.code == "qualification_missing"
    ));
}
