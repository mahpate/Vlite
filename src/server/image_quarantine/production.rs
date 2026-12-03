//! DD-009 E7, packet V (S2/S6): S6's production round adapters and E5's
//! classification port.
//!
//! - [`ClassificationAdapter`] is E5's `ClassificationPort`.
//!   - Its roster is the closed operation volume membership, with every
//!     registered and retained attempt. An inaccessible known member stays
//!     in the roster.
//!   - Each round is assessed through S6's `assess` over fresh producers.
//!   - Every `Unknown` maps to Pending with its member refs and reasons.
//!     `Committed` is returned only after S6's opaque receipt is read back
//!     from the indexed ledger and its full lifecycle is validated.
//!   - An empty roster never completes.
//! - [`RoundSources`] holds S6's production inventory, authority,
//!   protection and process views for one round.
//!   - Every call revalidates the full expected round.
//!   - Native revision strings are bound unchanged (D7).
//!   - Durable counters are used, never hashes or truncations.
//!   - The capacity ledger and `ObjectRecordStore` are reused, with the
//!     ledger head fenced at takeover.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): every method refuses until
//! packet V implements it. Nothing deletes, renames, truncates, reuses or
//! refunds anything.
#![allow(dead_code)]

use super::*;
use crate::server::{
    ApiError,
    failover::operations::phase_two::lifecycle::suffix::{
        contract,
        driver::{ClassificationPort, PortError, VolumeOutcome},
    },
    reader_apply::closure,
};

const UNWIRED: &str = "DD-009 E7 packet V: production S6 sources are not implemented yet";

fn unwired(verb: &str) -> PortError {
    PortError::Refused(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        format!(
            "DD-009 E7 packet V: the production {verb} is not implemented yet, so the steps after T do not run"
        ),
    ))
}

/// E5's `ClassificationPort` for one suffix-owned transfer (packet V).
pub(in crate::server) struct ClassificationAdapter {
    _unwired: (),
}

impl ClassificationAdapter {
    /// The scaffold. Packet V replaces it with the constructor its tests
    /// need.
    pub(in crate::server) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl ClassificationPort for ClassificationAdapter {
    fn rounds(
        &self,
        _: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        Err(unwired("volume roster"))
    }

    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        Err(unwired("volume classification"))
    }
}

/// S6's production views for one round (packet V).
pub(super) struct RoundSources {
    _unwired: (),
}

impl RoundSources {
    /// The scaffold. Packet V replaces it with the constructor its tests
    /// need.
    pub(super) fn unwired() -> Self {
        Self { _unwired: () }
    }
}

impl AttemptInventory for RoundSources {
    fn roster(&self) -> Evidence<Roster> {
        Err(Unknown::Missing(UNWIRED))
    }
}

impl AuthorityView for RoundSources {
    fn authority(&self) -> Evidence<Authority> {
        Err(Unknown::Missing(UNWIRED))
    }

    fn dependencies(&self) -> Evidence<Dependencies> {
        Err(Unknown::Missing(UNWIRED))
    }
}

impl ProtectionView for RoundSources {
    fn protections(&self) -> Evidence<Vec<Protection>> {
        Err(Unknown::Missing(UNWIRED))
    }
}

impl ProcessWitness for RoundSources {
    fn owner(&self, _: &AttemptKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing(UNWIRED))
    }
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
