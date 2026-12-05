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
//!   G's verifier makes, the invocation G verified, and the stage B's C4
//!   verified, whose claim its live packet is bound to.
//!   - `ready` passes: the runner exists only once qualified, so `work`
//!     claims exactly its stage.
//!   - `run` binds the invocation to the held transfer, its T and the grant
//!     `work` claimed (`TrustedInvocation::claimed_shared`), then runs E5's
//!     driver over the production ports (`failover_suffix/production.rs`).
//!   - A Pending result keeps custody, and only E5's resolved completion
//!     reaches E6.
//! - [`StagedSuffix`] is `work`'s suffix flags (amendment 3 P3). Its
//!   runner is decided before `work` sweeps, claims or writes anything
//!   (ruling 5(c)), over the control state and operation records its
//!   invocation connected from one read of the control target.
//!
//! Item 0 scaffold (`dd009-e7-scope.md`), as item 8 fills it: the context
//! and `run`, after the binding, refuse `qualification_missing`. A staged
//! run connects its invocation, checks its transfer, verifies B's C4 for
//! its stage and runs G's `verify`, which refuses until G's live readers
//! authenticate every input. No port that lets G pass in production lands
//! before `run` is wired (the coordinator's ruling on CR-I8-3). Without the
//! suffix flags `work` injects `transfer::Unqualified`.
#![allow(dead_code)]

use super::admin::Deployments;
use super::no_reader_sources::{C4Expected, C4Stage, VerifiedCampaignC4};
use super::trusted_invocation::{Control, InvocationFiles, TrustedInvocation};
use super::*;
use crate::server::failover::operations::phase_two::{
    lifecycle::suffix::{
        SuffixResult,
        driver::IdentityContext,
        qualification::{self, Invocation, LiveBindings, VerifiedSuffixQualification},
    },
    reservation_context::SuffixReservation,
};
use crate::server::reader_apply::no_readers;
use std::path::PathBuf;
use std::sync::Arc;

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
/// keeps that invocation, and always claims the stage B's C4 verified for
/// it: its live C4 packet is bound to that attempt and fence.
pub(super) struct QualifiedSuffixRunner {
    qualification: VerifiedSuffixQualification,
    claim: transfer::StagedClaim,
    invocation: Arc<TrustedInvocation>,
    intent: Intent,
    control: Control,
}

impl QualifiedSuffixRunner {
    /// The runner of the stage `claim` of the transfer `intent`, which B's
    /// C4 verified ([`stage_claim`]), over the invocation G verified,
    /// connected with the control target `control`.
    pub(super) fn new(
        qualification: VerifiedSuffixQualification,
        claim: transfer::StagedClaim,
        invocation: TrustedInvocation,
        intent: Intent,
        control: Control,
    ) -> Self {
        Self {
            qualification,
            claim,
            invocation: Arc::new(invocation),
            intent,
            control,
        }
    }
}

impl transfer::SuffixRunner for QualifiedSuffixRunner {
    /// A qualified run may run its suffix (the slices 3-4 review's finding
    /// 2): `work` claims its stage ([`Self::staged`]), then runs it.
    fn ready(&self) -> Result<(), ApiError> {
        Ok(())
    }

    fn staged(&self) -> Option<&transfer::StagedClaim> {
        Some(&self.claim)
    }

    /// Binds the invocation to the held transfer, its T and the grant
    /// `work` claimed for this stage, shared
    /// (`TrustedInvocation::claimed_shared`). Until lane I wires the ports
    /// after that, it then refuses `qualification_missing`, and the grant,
    /// the slot, the reservation and the guard stay held.
    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        let _claimed = TrustedInvocation::claimed_shared(
            &self.invocation,
            self.control.objects(),
            self.intent.clone(),
            landed.clone(),
            owned.clone(),
        )?;
        let _ = (ops, &self.qualification);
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
    /// `--shared-key-file`: the control target's key, explicit only.
    pub control_key: Option<PathBuf>,
    /// `--object`.
    pub object: String,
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
            control_key: self.control_key.as_deref(),
            object: &self.object,
            authority_target: &self.authority_target,
            authority_key: self.authority_key.as_deref(),
            evidence_target: &self.evidence_target,
            evidence_key: self.evidence_key.as_deref(),
            campaign_binding: &self.campaign_binding,
            c4_foundation: &self.c4_foundation,
            c4_live: &self.c4_live,
        }
    }

    /// The runner of this staged run of the transfer `operation`, and the
    /// control state and operation records `work` runs it over, decided
    /// before `work` sweeps, claims or writes anything (ruling 5(c), as
    /// CR-I8-1 amends it), in this order:
    /// 1. the invocation, connected from these files
    ///    ([`TrustedInvocation::connect`]), which only reads. Its one read
    ///    of the control target names the control state and operation
    ///    records `work` runs over ([`Control`], the slices 3-4 review's
    ///    finding 4);
    /// 2. [`Self::qualify`]: the held transfer, B's C4 for this stage, and
    ///    G's `verify` over the live readers.
    ///
    /// Until G's live readers authenticate every input, G refuses
    /// `qualification_missing`, so in production a staged run claims
    /// nothing.
    pub(super) fn runner(
        &self,
        operation: &str,
    ) -> Result<(Deployments, QualifiedSuffixRunner), ApiError> {
        let (control, invocation) = TrustedInvocation::connect(&self.files())?;
        let deployments = control.deployments();
        let runner = self.qualify(
            deployments.ops(),
            deployments.objects(),
            operation,
            invocation,
            control,
            &|invocation, intent, claim| verify_stage(deployments.ops(), invocation, intent, claim),
        )?;
        Ok((deployments, runner))
    }

    /// The qualification of this stage over the connected `invocation`,
    /// before any claim or fencing effect (CR-I8-1), in this order:
    /// 1. the held transfer ([`staged_transfer`]): checked first, so a
    ///    refused run consumes no C4 invocation;
    /// 2. B's C4 for this stage (`c4`, `C4Expected::StagedSuffix` in
    ///    production). Its create-only consumption record is the only
    ///    pre-claim write. It stays if a later check refuses, and the same
    ///    stage adopts it on a retry;
    /// 3. the stage B verified, which must be this transfer's at the flags'
    ///    attempt and fence ([`stage_claim`]): the runner claims it;
    /// 4. G: the acceptance read back from the invocation's operations
    ///    pair, and `verify` of it, B's C4 and the live readers.
    ///
    /// The runner keeps `invocation` and `control`, the control target it
    /// was connected with.
    pub(super) fn qualify(
        &self,
        ops: &Operations,
        objects: &Objects,
        operation: &str,
        invocation: TrustedInvocation,
        control: Control,
        c4: StagedC4<'_>,
    ) -> Result<QualifiedSuffixRunner, ApiError> {
        let intent = staged_transfer(ops, objects, operation, &invocation)?;
        let verified = c4(&invocation, &intent, &self.claim).map_err(c4_refused)?;
        let claim = stage_claim(&verified, &intent, &self.claim)?;
        let (store, root) = LiveBindings::operations_store(&invocation)?;
        let acceptance = qualification::read_acceptance(store, root, invocation.binding())?;
        let qualification = qualification::verify(
            &acceptance,
            &Invocation {
                binding: invocation.binding(),
            },
            &verified,
            &invocation,
        )?;
        Ok(QualifiedSuffixRunner::new(
            qualification,
            claim,
            invocation,
            intent,
            control,
        ))
    }
}

/// B's C4 for a stage, which [`StagedSuffix::qualify`] calls once, after
/// the held-transfer checks and before G.
pub(super) type StagedC4<'a> = &'a dyn Fn(
    &TrustedInvocation,
    &Intent,
    &transfer::StagedClaim,
) -> no_readers::Result<VerifiedCampaignC4>;

/// B's C4 for the stage `claim` of the transfer `intent` (CR-I8-1): the
/// invocation's own packets, read through its evidence pair, against its
/// binding and the stage's trusted attempt and fence.
pub(super) fn verify_stage(
    ops: &Operations,
    invocation: &TrustedInvocation,
    intent: &Intent,
    claim: &transfer::StagedClaim,
) -> no_readers::Result<VerifiedCampaignC4> {
    ops.verify_campaign_c4(
        invocation.evidence().store().as_ref(),
        invocation.binding(),
        invocation.c4().foundation(),
        invocation.c4().live(),
        C4Expected::StagedSuffix {
            invocation,
            intent,
            attempt_id: &claim.attempt,
            fence: claim.fence,
        },
    )
}

/// The transfer a staged run names, read before B's C4 for the stage, so
/// a run that cannot act consumes no C4 invocation (ruling (a) on S3's B4
/// review F1, and the slice 2 review's F1). The operation `work` names is
/// a transfer (else 422 `not_a_transfer`) of the campaign binding's tenant
/// (else `invocation_binding_mismatch`) that has not ended, and its
/// tenant's slot is still its reservation at its L (else
/// `operation_terminal`), with no cancellation requested (else
/// `operation_cancelled`: a staged run is for acting, and the attempt
/// settling the cancellation keeps its grant). Writes nothing.
fn staged_transfer(
    ops: &Operations,
    objects: &Objects,
    operation: &str,
    invocation: &TrustedInvocation,
) -> Result<Intent, ApiError> {
    let intent = ops.load(operation)?.intent;
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_a_transfer",
            "the operation is not a transfer, so it has no suffix to stage",
        ));
    };
    if intent.tenant_id != invocation.binding().scope.tenant_id {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "invocation_binding_mismatch",
            "DD-009 E7 amendment 3: the staged transfer is not the campaign binding's tenant",
        ));
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let (snapshot, _) = objects.read()?;
    let Some(entry) = snapshot.lifecycle(&intent.tenant_id) else {
        return Err(slot_ended());
    };
    let Slot::Reserved {
        operation_id,
        kind: Kind::Transfer,
        request_digest,
        cancellation_requested,
        ..
    } = &entry.slot
    else {
        return Err(slot_ended());
    };
    if operation_id != &intent.operation_id
        || request_digest != &intent.request_digest
        || DecimalU64::from(entry.generation) != target.lifecycle_generation
    {
        return Err(slot_ended());
    }
    if *cancellation_requested {
        return Err(conflict(
            "operation_cancelled",
            "cancellation was requested, so a staged suffix run claims nothing; the attempt settling it keeps its grant",
        ));
    }
    Ok(intent)
}

/// The claim of the stage B's C4 verified (the slices 3-4 review's finding
/// 1): a live stage of the transfer `intent` at the attempt and fence the
/// flags named (`flags`), or 409 `qualification_missing` before G and
/// before any claim.
fn stage_claim(
    verified: &VerifiedCampaignC4,
    intent: &Intent,
    flags: &transfer::StagedClaim,
) -> Result<transfer::StagedClaim, ApiError> {
    let other = || {
        ApiError::new(
            StatusCode::CONFLICT,
            "qualification_missing",
            "DD-009 E7 lane I: B's C4 verified another stage than the one this run claims; nothing was claimed",
        )
    };
    let C4Stage::SuffixLive(stage) = verified.stage() else {
        return Err(other());
    };
    let claim = transfer::StagedClaim {
        attempt: stage.attempt_id.clone(),
        fence: stage.fence,
    };
    if stage.operation_id != intent.operation_id || claim != *flags {
        return Err(other());
    }
    Ok(claim)
}

/// Ruling (a) on S3's B4 review F1: a tenant slot that is no longer this
/// transfer's reservation at its L, so the transfer cannot act. The
/// claim's own slot check, which runs later, keeps `actuator_not_owner`.
fn slot_ended() -> ApiError {
    conflict(
        "operation_terminal",
        "the tenant's lifecycle slot is no longer this transfer's reservation at its L; nothing was claimed",
    )
}

/// B's refusal of the stage's C4, before any claim.
fn c4_refused(outcome: no_readers::Outcome) -> ApiError {
    let (status, code, detail) = match outcome {
        no_readers::Outcome::Pending {
            category: no_readers::Category::Unreadable,
            reason,
        } => (
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_store_unavailable",
            format!("could not be read: {reason}"),
        ),
        no_readers::Outcome::Pending { category, reason } => (
            StatusCode::CONFLICT,
            "qualification_missing",
            format!("is pending ({category:?}): {reason}"),
        ),
        no_readers::Outcome::Refused { code, reason } => (
            StatusCode::CONFLICT,
            "qualification_missing",
            format!("is refused ({code:?}): {reason}"),
        ),
        no_readers::Outcome::Unsupported { reason } => (
            StatusCode::CONFLICT,
            "qualification_missing",
            format!("is unsupported: {reason}"),
        ),
    };
    ApiError::new(
        status,
        code,
        format!("DD-009 E7 lane I: B's C4 for this stage {detail}; nothing was claimed"),
    )
}
