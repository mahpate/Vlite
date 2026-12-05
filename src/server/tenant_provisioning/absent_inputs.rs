//! DD-009 E7 lane I (item 8, PB): K's ABSENT plan inputs over a claimed
//! invocation, reached through `ClaimedInvocation::absent_plan_inputs`.

use super::trusted_invocation::{
    AbsentPlanInputs, AbsentRoster, ClaimedInvocation, NoReadersCampaign,
};
use super::{DecimalU64, Kind, Operations, Payload};
use crate::server::{
    control_state,
    failover::operations::phase_two::lifecycle::suffix::contract,
    reader_apply::closure::{self, ClosureError},
};
use std::sync::Arc;

/// K's ABSENT plan inputs (AB1) for one claimed invocation. `route` is the
/// successor's route, which S5 decodes and checks (CR-I8-2) before the
/// staged claim.
pub(in crate::server) fn absent_inputs(
    claimed: &ClaimedInvocation,
    route: control_state::Route,
) -> Arc<dyn AbsentPlanInputs> {
    Arc::new(Inputs {
        campaign: claimed.no_readers_campaign(),
        route,
    })
}

struct Inputs {
    // This view retains the claimed invocation's same two Arcs.
    campaign: NoReadersCampaign,
    route: control_state::Route,
}

impl Inputs {
    fn snapshot(&self) -> Result<control_state::Snapshot, ClosureError> {
        self.campaign
            .held()
            .objects()
            .read()
            .map(|(snapshot, _)| snapshot)
            .map_err(|_| ClosureError::Unavailable("control state could not be read"))
    }

    fn slot_holds(&self, snapshot: &control_state::Snapshot) -> bool {
        let intent = self.campaign.held().intent();
        let Payload::Transfer { target, .. } = &intent.payload else {
            return false;
        };
        snapshot.lifecycle(&intent.tenant_id).is_some_and(|entry| {
            matches!(
                &entry.slot,
                control_state::Slot::Reserved {
                    operation_id,
                    kind: Kind::Transfer,
                    request_digest,
                    ..
                } if operation_id == &intent.operation_id
                    && request_digest == &intent.request_digest
                    && DecimalU64::from(entry.generation) == target.lifecycle_generation
            )
        })
    }
}

impl AbsentPlanInputs for Inputs {
    fn roster(&self) -> Result<AbsentRoster, ClosureError> {
        let pair = self.campaign.invocation().operations();
        let root = pair
            .scope()
            .prefix
            .strip_suffix('/')
            .ok_or(ClosureError::Invalid(
                "operations scope has no trailing slash",
            ))?;
        Operations::new(pair.store().clone(), root).no_reader_roster(&self.campaign)
    }

    fn target_route(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<control_state::Route, ClosureError> {
        if self.route.epoch != Some(startup.epoch) {
            return Err(ClosureError::Changed("successor route epoch changed"));
        }
        Ok(self.route.clone())
    }

    fn control_generation(&self) -> Result<u64, ClosureError> {
        let snapshot = self.snapshot()?;
        if !self.slot_holds(&snapshot) {
            return Err(ClosureError::Changed("transfer slot changed"));
        }
        Ok(snapshot.generation())
    }

    fn live_route(&self) -> Result<closure::Route, ClosureError> {
        let snapshot = self.snapshot()?;
        if !self.slot_holds(&snapshot) {
            return Err(ClosureError::Changed("published transfer slot changed"));
        }
        let intent = self.campaign.held().intent();
        let receipt = match snapshot
            .lifecycle(&intent.tenant_id)
            .map(|entry| &entry.slot)
        {
            Some(control_state::Slot::Reserved {
                receipt: Some(receipt),
                ..
            }) => receipt,
            _ => return Err(ClosureError::Changed("transfer route is not published")),
        };
        let record = snapshot
            .record_for(&intent.tenant_id)
            .ok_or(ClosureError::Changed("published route record disappeared"))?;
        if receipt.operation_id != intent.operation_id
            || receipt.request_digest != intent.request_digest
            || control_state::route_digest(record) != receipt.route_digest
        {
            return Err(ClosureError::Changed("published route receipt changed"));
        }
        if record.reader.is_some() || record.read_routing != control_state::ReadRouting::WriterOnly
        {
            return Err(ClosureError::Changed("published route has readers"));
        }
        Ok(closure::Route {
            generation: receipt.generation,
            sha256: receipt.route_digest.clone(),
            readers: vec![],
            binding_generation: record.binding_generation,
        })
    }
}

#[cfg(test)]
#[path = "absent_inputs_tests.rs"]
mod tests;
