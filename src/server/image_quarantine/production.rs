//! DD-009 E7 packet V: the missing production inputs remain explicit Pending.
//! Authoritative closed fleet membership and live round producers are not
//! exposed on this base. A local history scan cannot replace them, and no
//! complete classification or empty fleet is manufactured here. Resource
//! fencing and exact indexed readback live in `records`.
#![allow(dead_code)]

use super::*;
use crate::server::{
    failover::operations::phase_two::lifecycle::suffix::{
        contract,
        driver::{ClassificationPort, PortError, VolumeOutcome},
    },
    reader_apply::closure,
};

fn pending(reason: Unknown, subject: &str) -> contract::PendingReason {
    let (category, detail) = match reason {
        Unknown::Missing(detail) => ("Missing", detail),
        Unknown::Unreadable(detail) => ("Unreadable", detail),
        Unknown::Invalid(detail) => ("Invalid", detail),
        Unknown::Changed => ("Changed", "round boundary changed"),
        Unknown::Persistence => (
            "Persistence",
            "indexed classification could not be resolved",
        ),
        Unknown::Capacity => ("Capacity", "capacity evidence could not be resolved"),
    };
    contract::PendingReason {
        category: category.into(),
        subject: format!("{subject}: {detail}"),
    }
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
        Err(PortError::Pending(pending(
            Unknown::Missing("authoritative closed operation volume membership"),
            "volume roster",
        )))
    }

    fn assess(
        &self,
        _: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        Ok(VolumeOutcome::Pending(vec![pending(
            Unknown::Missing(
                "trusted current lifecycle, inventory, protections and process evidence",
            ),
            &format!("volume {} round {}", round.volume, round.round),
        )]))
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
        Err(Unknown::Missing(
            "authoritative closed operation attempt inventory",
        ))
    }
}

impl AuthorityView for RoundSources {
    fn authority(&self) -> Evidence<Authority> {
        Err(Unknown::Missing("current successor authority and base"))
    }

    fn dependencies(&self) -> Evidence<Dependencies> {
        Err(Unknown::Missing(
            "current full lifecycle and durable dependency counters",
        ))
    }
}

impl ProtectionView for RoundSources {
    fn protections(&self) -> Evidence<Vec<Protection>> {
        Err(Unknown::Missing(
            "complete native head, base and protection object tuples",
        ))
    }
}

impl ProcessWitness for RoundSources {
    fn owner(&self, _: &AttemptKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing(
            "qualified exact process and volume lifetime witness",
        ))
    }

    fn provisional_owner(&self, _: &ProvisionalKey) -> Evidence<OwnerWitness> {
        Err(Unknown::Missing(
            "qualified provisional process and volume lifetime witness",
        ))
    }
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
