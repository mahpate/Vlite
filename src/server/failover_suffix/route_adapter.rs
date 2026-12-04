//! DD-009 E7, packet R: E5's route and handoff ports.
//!
//! - [`RouteAdapter`] is E5's `RoutePort` over the control state's
//!   conditional update and E4's `Snapshot::transfer_route`.
//! - [`HandoffAdapter`] is E5's `HandoffPort` over the target's lifecycle
//!   guard (`Held -> WriteEnabled`, read first, adopted when applied).
//! - Each effect is fenced at its own resource (ruling D2): the guard's
//!   version and the control state's compare-and-swap, read before the
//!   last owner check, with every older owner's version retired at
//!   takeover.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): every method refuses
//! `qualification_missing` until packet R implements it. Production never
//! constructs either adapter before G's qualification (ruling D9), so
//! nothing calls them yet.
#![allow(dead_code)]

use super::{
    contract,
    driver::{HandoffPort, PortError, RoutePlan, RoutePort, RouteTarget},
};
use crate::server::{ApiError, reader_apply::closure, tenant_provisioning::TransferLanded};

fn unwired(port: &str) -> PortError {
    PortError::Refused(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!(
            "DD-009 E7 packet R: the production {port} is not implemented yet, so the steps after T do not run"
        ),
    ))
}

/// E5's `RoutePort` for one suffix-owned transfer (packet R).
pub(super) struct RouteAdapter {
    _unwired: (),
}

impl RouteAdapter {
    /// The scaffold. Packet R replaces it with the constructor its tests
    /// need.
    pub(super) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl RoutePort for RouteAdapter {
    fn target(
        &self,
        _: &TransferLanded,
        _: &contract::StartupBinding,
        _: &closure::Route,
    ) -> Result<RouteTarget, PortError> {
        Err(unwired("route target"))
    }

    fn publish(&self, _: &RoutePlan) -> Result<contract::RouteBinding, PortError> {
        Err(unwired("route publication"))
    }

    fn read(&self, _: &RoutePlan) -> Result<Option<contract::RouteBinding>, PortError> {
        Err(unwired("route readback"))
    }
}

/// E5's `HandoffPort` for one suffix-owned transfer (packet R).
pub(super) struct HandoffAdapter {
    _unwired: (),
}

impl HandoffAdapter {
    /// The scaffold. Packet R replaces it with the constructor its tests
    /// need.
    pub(super) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl HandoffPort for HandoffAdapter {
    fn hand_over(&self, _: &TransferLanded) -> Result<contract::ReceiptRef, PortError> {
        Err(unwired("guard handoff"))
    }
}

#[cfg(test)]
#[path = "route_adapter_tests.rs"]
mod tests;
