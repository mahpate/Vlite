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
//!   G's verifier makes, and the staged claim its C4 packet is bound to.
//!   - `ready` re-checks the qualification before any claim.
//!   - `run` binds the claimed `SuffixOwned` and runs E5's driver over the
//!     production ports (`failover_suffix/production.rs`).
//!   - A Pending result keeps custody, and only E5's resolved completion
//!     reaches E6.
//! - [`StagedSuffix`] is `work`'s suffix flags (amendment 3 P3). Its
//!   runner is decided before `work` sweeps, claims or writes anything
//!   (ruling 5(c)).
//!
//! Item 0 scaffold (`dd009-e7-scope.md`): everything refuses
//! `qualification_missing`. A staged run connects its invocation and then
//! refuses; without the suffix flags `work` injects `transfer::Unqualified`.
#![allow(dead_code)]

use super::trusted_invocation::{InvocationFiles, TrustedInvocation};
use super::*;
use crate::server::failover::operations::phase_two::{
    lifecycle::suffix::{
        SuffixResult, driver::IdentityContext, qualification::VerifiedSuffixQualification,
    },
    reservation_context::SuffixReservation,
};
use std::path::PathBuf;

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
/// qualification, so it cannot exist until G qualifies an invocation. It
/// always claims its stage: its live C4 packet is bound to that attempt and
/// fence.
pub(super) struct QualifiedSuffixRunner {
    qualification: VerifiedSuffixQualification,
    claim: transfer::StagedClaim,
}

impl QualifiedSuffixRunner {
    pub(super) fn new(
        qualification: VerifiedSuffixQualification,
        claim: transfer::StagedClaim,
    ) -> Self {
        Self {
            qualification,
            claim,
        }
    }
}

impl transfer::SuffixRunner for QualifiedSuffixRunner {
    fn ready(&self) -> Result<(), ApiError> {
        Err(unwired("suffix runner"))
    }

    fn staged(&self) -> Option<&transfer::StagedClaim> {
        Some(&self.claim)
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

/// `work`'s suffix flags (item 0 amendment 3 P3), which come all together
/// or not at all, for the work of one transfer: the claim `transfer-stage`
/// printed, and the files of the invocation that runs it.
pub(super) struct StagedSuffix {
    /// `--suffix-attempt` and `--suffix-fence`.
    pub claim: transfer::StagedClaim,
    /// `--target-file`.
    pub control_target: PathBuf,
    /// `--authority-target-file`.
    pub authority_target: PathBuf,
    /// `--authority-shared-key-file`.
    pub authority_key: Option<PathBuf>,
    /// `--campaign-binding-file`.
    pub campaign_binding: PathBuf,
    /// `--evidence-target-file`.
    pub evidence_target: PathBuf,
    /// `--evidence-shared-key-file`.
    pub evidence_key: Option<PathBuf>,
    /// `--c4-foundation-file`.
    pub c4_foundation: PathBuf,
    /// `--c4-live-file`.
    pub c4_live: PathBuf,
}

impl StagedSuffix {
    fn files(&self) -> InvocationFiles<'_> {
        InvocationFiles {
            control_target: &self.control_target,
            authority_target: &self.authority_target,
            authority_key: self.authority_key.as_deref(),
            evidence_target: &self.evidence_target,
            evidence_key: self.evidence_key.as_deref(),
            campaign_binding: &self.campaign_binding,
            c4_foundation: &self.c4_foundation,
            c4_live: &self.c4_live,
        }
    }

    /// The runner of this staged run over the operation records `ops`,
    /// decided before `work` sweeps, claims or writes anything (ruling
    /// 5(c)), in this order:
    /// 1. the invocation, connected from these files
    ///    ([`TrustedInvocation::connect`]), which only reads;
    /// 2. its qualification: B's C4 for this stage before the claim, then
    ///    G's `verify` over the live readers.
    ///
    /// Until B's pre-claim C4 (CR-I8-1) and G's live readers exist, step 2
    /// refuses `qualification_missing`, so a staged run claims nothing.
    pub(super) fn runner(&self, ops: &Operations) -> Result<QualifiedSuffixRunner, ApiError> {
        let _connected = TrustedInvocation::connect(ops, &self.files())?;
        Err(unwired(
            "pre-claim qualification of a staged suffix run (B's C4 for the stage, CR-I8-1, and G's live readers)",
        ))
    }
}
