//! E5 route and handoff adapters. Construction does not waive D9.
#![allow(dead_code)]

use super::{
    contract,
    driver::{HandoffPort, PortError, RoutePlan, RoutePort, RouteTarget},
};
use crate::server::{
    ApiError,
    control_state::{self, Objects, ResourceOwner, Slot},
    reader_apply::closure,
    tenant_provisioning::{TransferLanded, guard::Guards},
};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) type OwnerCheck = Arc<dyn Fn() -> Result<(), ApiError> + Send + Sync>;
/// Verifies the complete incoming plan/proof against fresh authentic K3,
/// startup and admission evidence, then returns K3's retained plan digest.
/// Like any port's, its error is E5's: evidence that is pending or changed
/// keeps the suffix Pending, and only a refusal refuses.
pub(super) type PlanDigest = Arc<dyn Fn(&RoutePlan) -> Result<String, PortError> + Send + Sync>;

fn refused(code: &'static str, message: &'static str) -> PortError {
    PortError::Refused(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        code,
        message,
    ))
}

fn unwired() -> PortError {
    refused(
        "qualification_missing",
        "the suffix resource adapter is not constructed",
    )
}

fn changed() -> PortError {
    refused(
        "suffix_resource_changed",
        "the live resource differs from the frozen suffix plan",
    )
}

fn hash(value: &impl serde::Serialize) -> Result<String, PortError> {
    let bytes = serde_json::to_vec(value).map_err(|_| changed())?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn route_slot<'a>(
    snapshot: &'a control_state::Snapshot,
    plan: &RoutePlan,
) -> Result<(&'a str, Option<&'a control_state::Receipt>), PortError> {
    let entry = snapshot.lifecycle(&plan.tenant).ok_or_else(changed)?;
    let Slot::Reserved {
        operation_id,
        kind: control_state::OperationKind::Transfer,
        request_digest,
        cancellation_requested: false,
        receipt,
        ..
    } = &entry.slot
    else {
        return Err(changed());
    };
    if operation_id != &plan.operation_id || entry.generation != plan.lifecycle_generation {
        return Err(changed());
    }
    Ok((request_digest, receipt.as_ref()))
}

fn expected_receipt(
    plan: &RoutePlan,
    request_digest: &str,
) -> Result<control_state::Receipt, PortError> {
    Ok(control_state::Receipt {
        operation_id: plan.operation_id.clone(),
        request_digest: request_digest.into(),
        generation: plan.route_generation,
        route_digest: control_state::route_digest(&plan.route),
        lineage: plan.route.lineage,
        epoch: plan.route.epoch.ok_or_else(changed)?,
        proof_digest: plan.proof_digest.clone(),
    })
}

fn receipt_ref(
    tenant: &str,
    receipt: &control_state::Receipt,
) -> Result<contract::ReceiptRef, PortError> {
    Ok(contract::ReceiptRef {
        locator: format!("control-state/lifecycle/{tenant}"),
        digest: hash(receipt)?,
        revision: receipt.generation.to_string(),
    })
}

pub(super) struct RouteAdapter {
    binding: Option<RouteResource>,
}

struct RouteResource {
    objects: Arc<Objects>,
    owner: ResourceOwner,
    route: control_state::Route,
    plan_digest: PlanDigest,
    check_owner: OwnerCheck,
}

impl RouteAdapter {
    pub(super) fn unwired() -> Self {
        Self { binding: None }
    }

    /// `route` comes from trusted endpoint/profile evidence; it stays frozen.
    pub(super) fn new(
        objects: Arc<Objects>,
        owner: ResourceOwner,
        route: control_state::Route,
        plan_digest: PlanDigest,
        check_owner: OwnerCheck,
    ) -> Self {
        Self {
            binding: Some(RouteResource {
                objects,
                owner,
                route,
                plan_digest,
                check_owner,
            }),
        }
    }

    pub(super) fn take_over(&self, now: u64) -> Result<(), PortError> {
        let resource = self.binding.as_ref().ok_or_else(unwired)?;
        resource
            .objects
            .take_over_suffix(&resource.route.tenant, &resource.owner, now, || {
                (resource.check_owner)()
            })
            .map_err(PortError::Refused)
    }

    fn validate<'a>(&'a self, plan: &RoutePlan) -> Result<(&'a RouteResource, String), PortError> {
        let resource = self.binding.as_ref().ok_or_else(unwired)?;
        if plan.tenant != resource.route.tenant
            || plan.route != resource.route
            || plan.operation_id != resource.owner.operation_id
            || plan.lifecycle_generation != resource.owner.lifecycle_generation
            || plan.route_generation == 0
            || plan.proof_digest.len() != 64
            || !plan
                .proof_digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(changed());
        }
        let digest = (resource.plan_digest)(plan)?;
        if digest.len() != 64
            || !digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(changed());
        }
        Ok((resource, digest))
    }
}

impl RoutePort for RouteAdapter {
    fn target(
        &self,
        landed: &TransferLanded,
        startup: &contract::StartupBinding,
        planned: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        let resource = self.binding.as_ref().ok_or_else(unwired)?;
        if landed.operation_id() != resource.owner.operation_id
            || landed.lifecycle_generation() != resource.owner.lifecycle_generation.into()
            || startup.epoch != landed.epoch()
            || resource.route.epoch != Some(startup.epoch)
            || planned.sha256 != control_state::route_digest(&resource.route)
            || planned.binding_generation != resource.route.binding_generation
            || planned.generation == 0
        {
            return Err(changed());
        }
        let (snapshot, _) = resource.objects.read().map_err(PortError::Refused)?;
        let entry = snapshot
            .lifecycle(&resource.route.tenant)
            .ok_or_else(changed)?;
        let Slot::Reserved {
            operation_id,
            kind: control_state::OperationKind::Transfer,
            expected_route,
            cancellation_requested: false,
            receipt,
            ..
        } = &entry.slot
        else {
            return Err(changed());
        };
        if operation_id != &resource.owner.operation_id
            || entry.generation != resource.owner.lifecycle_generation
        {
            return Err(changed());
        }
        (resource.check_owner)().map_err(PortError::Refused)?;
        Ok(RouteTarget {
            expected_route: receipt
                .as_ref()
                .filter(|receipt| receipt.route_digest != planned.sha256)
                .map(|receipt| receipt.route_digest.clone())
                .or_else(|| expected_route.clone()),
            route: resource.route.clone(),
        })
    }

    fn publish(&self, plan: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        let (resource, _) = self.validate(plan)?;
        // An applied lost response is adopted; no second write or new A.
        if let Some(binding) = self.read(plan)? {
            return Ok(binding);
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| changed())?
            .as_millis()
            .try_into()
            .map_err(|_| changed())?;
        let result = resource
            .objects
            .publish_suffix_route(&resource.owner, plan, now, || (resource.check_owner)());
        match result {
            Ok(()) => {}
            Err(error) if error.code == "control_state_indeterminate" => {
                if let Some(binding) = self.read(plan)? {
                    return Ok(binding);
                }
                let (snapshot, _) = resource.objects.read().map_err(PortError::Refused)?;
                let (request_digest, _) = route_slot(&snapshot, plan)?;
                return Err(PortError::Unresolved(receipt_ref(
                    &plan.tenant,
                    &expected_receipt(plan, request_digest)?,
                )?));
            }
            Err(error) => return Err(PortError::Refused(error)),
        }
        self.read(plan)?.ok_or_else(changed)
    }

    fn read(&self, plan: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        let (resource, plan_digest) = self.validate(plan)?;
        let (snapshot, _) = resource.objects.read().map_err(PortError::Refused)?;
        let (request_digest, receipt) = route_slot(&snapshot, plan)?;
        (resource.check_owner)().map_err(PortError::Refused)?;
        let Some(receipt) = receipt else {
            return Ok(None);
        };
        let expected = expected_receipt(plan, request_digest)?;
        if receipt != &expected || snapshot.record_for(&plan.tenant) != Some(&plan.route) {
            return Err(changed());
        }
        Ok(Some(contract::RouteBinding {
            receipt: receipt_ref(&plan.tenant, receipt)?,
            generation: plan.route_generation,
            route_digest: expected.route_digest,
            plan_digest,
        }))
    }
}

pub(super) struct HandoffAdapter {
    binding: Option<HandoffResource>,
}

struct HandoffResource {
    guards: Guards,
    tenant: String,
    owner: ResourceOwner,
    check_owner: OwnerCheck,
}

impl HandoffAdapter {
    pub(super) fn unwired() -> Self {
        Self { binding: None }
    }

    pub(super) fn new(
        guards: Guards,
        tenant: String,
        owner: ResourceOwner,
        check_owner: OwnerCheck,
    ) -> Self {
        Self {
            binding: Some(HandoffResource {
                guards,
                tenant,
                owner,
                check_owner,
            }),
        }
    }

    pub(super) fn take_over(&self) -> Result<(), PortError> {
        let resource = self.binding.as_ref().ok_or_else(unwired)?;
        resource
            .guards
            .take_over_suffix(&resource.tenant, &resource.owner, || {
                (resource.check_owner)()
            })
            .map_err(PortError::Refused)
    }
}

impl HandoffPort for HandoffAdapter {
    fn hand_over(&self, landed: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        let resource = self.binding.as_ref().ok_or_else(unwired)?;
        if landed.operation_id() != resource.owner.operation_id
            || landed.lifecycle_generation() != resource.owner.lifecycle_generation.into()
        {
            return Err(changed());
        }
        let (guard, version) = resource
            .guards
            .handoff_suffix(&resource.tenant, &resource.owner, || {
                (resource.check_owner)()
            })
            .map_err(PortError::Refused)?;
        Ok(contract::ReceiptRef {
            locator: format!("lifecycle-guard/{}", resource.tenant),
            digest: hash(&guard)?,
            revision: version,
        })
    }
}

#[cfg(test)]
#[path = "route_adapter_tests.rs"]
mod tests;
