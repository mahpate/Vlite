//! DD-009 E7, lane I: the suffix's invocation-owned context and the
//! qualified runner `work` will inject.
//!
//! - `Operations::suffix_context` resolves E5's `IdentityContext` fresh for
//!   one invocation:
//!   - the trusted stores, the loaded intent and target;
//!   - the reservation T ran under (`resolve_suffix_reservation`);
//!   - the measurement binding of G's verified qualification.
//!
//!   It never manufactures an identity from the operation.
//! - [`QualifiedSuffixRunner`] is the one production `SuffixRunner`. It is
//!   built per invocation from a `VerifiedSuffixQualification`, which only
//!   G's verifier makes.
//!   - `ready` re-checks the qualification before any claim.
//!   - `run` binds the claimed `SuffixOwned` and runs E5's driver over the
//!     production ports (`failover_suffix/production.rs`).
//!   - A Pending result keeps custody, and only E5's resolved completion
//!     reaches E6.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): everything refuses
//! `qualification_missing`. `work` still injects `transfer::Unqualified`.
#![allow(dead_code)]

use super::*;
use crate::server::failover::operations::phase_two::{
    lifecycle::suffix::{
        SuffixResult, driver::IdentityContext, qualification::VerifiedSuffixQualification,
    },
    reservation_context::SuffixReservation,
};

fn unwired(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!(
            "DD-009 E7 lane I: the production {what} is not implemented yet, so the steps after T do not run: the slot, the reservation and the guard stay held"
        ),
    )
}

impl Operations {
    /// Lane I's context (frozen by item 0): E5's `IdentityContext` for the
    /// suffix of the transfer `intent`, whose T `landed`.
    /// - It binds `reservation`, the reservation T ran under, resolved by
    ///   `resolve_suffix_reservation`.
    /// - It binds the measurement profile and evidence references that
    ///   `qualification` carries.
    /// - Every value is resolved for this invocation.
    ///
    /// Refuses until lane I implements it.
    pub(in crate::server) fn suffix_context(
        &self,
        intent: &Intent,
        landed: &TransferLanded,
        reservation: &SuffixReservation,
        qualification: &VerifiedSuffixQualification,
    ) -> Result<IdentityContext, ApiError> {
        let _ = (intent, landed, reservation, qualification);
        Err(unwired("suffix context"))
    }
}

/// The production `SuffixRunner` (lane I). Only built from G's verified
/// qualification, so it cannot exist until G qualifies an invocation.
pub(super) struct QualifiedSuffixRunner {
    qualification: VerifiedSuffixQualification,
}

impl QualifiedSuffixRunner {
    pub(super) fn new(qualification: VerifiedSuffixQualification) -> Self {
        Self { qualification }
    }
}

impl transfer::SuffixRunner for QualifiedSuffixRunner {
    fn ready(&self) -> Result<(), ApiError> {
        Err(unwired("suffix runner"))
    }

    fn run(
        &self,
        _: &Operations,
        _: &SuffixOwned,
        _: &TransferLanded,
    ) -> Result<SuffixResult, ApiError> {
        Err(unwired("suffix runner"))
    }
}
