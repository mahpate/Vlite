//! DD-009 E7, lane I: a read-only observation of the phase-two
//! reservation a landed T ran under, for the suffix's identity context.
//!
//! This module is the phase-two module's child (declared there with an
//! explicit path). It reuses that module's private reservation types and
//! validation; it adds no decoder of its own. Its result is history, never
//! a grant: no dispatch, reservation or authority-mutation capability.
//!
//! It has no production caller yet: lane I's runner composes it.
#![allow(dead_code)]

use super::*;
use crate::server::{ApiError, cloud_backup::ObjectStore};
use axum::http::StatusCode;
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
/// Returns the reservation, or refuses: `transfer_indeterminate` (503)
/// when a read cannot settle now, otherwise `transfer_refused` (409).
/// Either way the suffix takes no step and custody stays held.
pub(in crate::server) fn resolve_suffix_reservation(
    journal: (Arc<dyn ObjectStore>, String),
    phase_two_id: &str,
    expected_target: &TargetBinding,
    exact_landed_digest: &str,
) -> Result<SuffixReservation, ApiError> {
    let (store, prefix) = journal;
    let journal = OperationJournal::new(store, prefix).map_err(|error| unresolved(error.into()))?;
    resolve(&journal, phase_two_id, expected_target, exact_landed_digest).map_err(unresolved)
}

fn resolve(
    journal: &OperationJournal,
    id: &str,
    expected_target: &TargetBinding,
    receipt: &str,
) -> Result<SuffixReservation, Error> {
    let name = journal.object_name(id)?;
    let blob = journal
        .store
        .get(&name, super::super::MAX_RECORD_BYTES)
        .map_err(|error| match error {
            StoreError::NotFound => Error::MissingProof,
            StoreError::Unknown(_) => Error::Indeterminate,
            _ => Error::Journal(OperationError::Unavailable),
        })?;
    // T's receipt is the digest of these exact sealed bytes.
    if format!("{:x}", Sha256::digest(&blob.bytes)) != receipt {
        return Err(Error::Binding);
    }
    let record = super::super::decode_record(&blob.bytes)?;
    validate_record(&record, id)?;
    let (Some(TerminalOutcome::TransferPrepared { .. }), Some(execution)) =
        (&record.status.terminal, &record.execution)
    else {
        return Err(Error::Invalid);
    };
    let reservation = &execution.reservation;
    if reservation.target != *expected_target {
        return Err(Error::Binding);
    }
    claim_holds(journal, reservation)?;
    Ok(SuffixReservation {
        reservation_id: reservation_name(&journal.prefix, reservation)?,
        generation: reservation.generation,
    })
}

fn unresolved(error: Error) -> ApiError {
    match error {
        Error::Indeterminate
        | Error::Journal(OperationError::Indeterminate | OperationError::Unavailable) => {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "transfer_indeterminate",
                "the reservation T ran under could not be read now; the suffix takes no step and custody stays held",
            )
        }
        _ => ApiError::new(
            StatusCode::CONFLICT,
            "transfer_refused",
            "the sealed record and its retained reservation claim do not name the reservation T ran under (missing, unsealed, foreign or superseded); the suffix takes no step and custody stays held",
        ),
    }
}
