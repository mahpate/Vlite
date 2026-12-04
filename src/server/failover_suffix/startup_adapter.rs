//! DD-009 E7, packet S (S2 C): E5's startup port.
//!
//! [`StartupAdapter`] is E5's `StartupPort`. It resolves the successor's
//! canonical E+1 `claim.json` read-only and validates S2's full typed
//! receipt: writer, nonce, target, store, prefix and context, T's original
//! revision and base, and the current authority. It never restores, spawns,
//! re-claims or reconstructs a prepared image; a missing claim is Pending
//! or a definite fencing refusal, never a new attempt.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): its method refuses
//! `qualification_missing` until packet S implements it. Production never
//! constructs it before G's qualification (ruling D9).
#![allow(dead_code)]

use super::{
    contract,
    driver::{PortError, StartupPort},
};
use crate::server::{ApiError, tenant_provisioning::TransferLanded};

/// E5's `StartupPort` for one suffix-owned transfer (packet S).
pub(super) struct StartupAdapter {
    _unwired: (),
}

impl StartupAdapter {
    /// The scaffold. Packet S replaces it with the constructor its tests
    /// need.
    pub(super) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl StartupPort for StartupAdapter {
    fn claim(&self, _: &TransferLanded) -> Result<contract::StartupBinding, PortError> {
        Err(PortError::Refused(ApiError::new(
            axum::http::StatusCode::CONFLICT,
            "qualification_missing",
            "DD-009 E7 packet S: the production successor-claim observer is not implemented yet, so the steps after T do not run",
        )))
    }
}

#[cfg(test)]
#[path = "startup_adapter_tests.rs"]
mod tests;
