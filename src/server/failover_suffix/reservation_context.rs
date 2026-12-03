//! DD-009 E7, lane I: a read-only observation of the phase-two
//! reservation a landed T ran under, for the suffix's identity context.
//!
//! This module is the phase-two module's child (declared there with an
//! explicit path). It reuses that module's private reservation types and
//! validation; it adds no decoder of its own. Its result is history, never
//! a grant: no dispatch, reservation or authority-mutation capability.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): the resolver refuses until lane I
//! implements it.
#![allow(dead_code)]

use super::*;
use crate::server::{ApiError, cloud_backup::ObjectStore};
use std::sync::Arc;

/// The reservation T ran under, observed read-only. Only
/// [`resolve_suffix_reservation`] makes one.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::server) struct SuffixReservation {
    reservation_id: String,
    generation: u64,
}

impl SuffixReservation {
    /// The reservation's authentic reference: its retained claim's name.
    pub(in crate::server) fn reservation_id(&self) -> &str {
        &self.reservation_id
    }

    /// The reservation's generation.
    pub(in crate::server) fn generation(&self) -> u64 {
        self.generation
    }
}

/// Lane I's reservation resolver (frozen by item 0). It reads, from the
/// phase-two journal `journal` (its store and prefix, as E2's `Settle`
/// takes them), the sealed `TransferPrepared` of phase two `phase_two_id`.
/// - Its sealed record must name `expected_target`, and its digest must
///   equal `exact_landed_digest`, T's receipt.
/// - Its retained reservation claim must be exactly the sealed
///   reservation, and no newer generation may exist in the target's
///   reservation directory.
///
/// Returns the reservation, or refuses. Refuses until lane I implements
/// it.
pub(in crate::server) fn resolve_suffix_reservation(
    journal: (Arc<dyn ObjectStore>, String),
    phase_two_id: &str,
    expected_target: &TargetBinding,
    exact_landed_digest: &str,
) -> Result<SuffixReservation, ApiError> {
    let _ = (journal, phase_two_id, expected_target, exact_landed_digest);
    Err(ApiError::new(
        axum::http::StatusCode::CONFLICT,
        "qualification_missing",
        "DD-009 E7 lane I: the suffix reservation resolver is not implemented yet, so the steps after T do not run",
    ))
}
