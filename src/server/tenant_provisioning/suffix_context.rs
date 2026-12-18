//! DD-009 E7, lane I: the suffix's invocation-owned context and the
//! qualified runner `work` will inject.
//!
//! - `Operations::suffix_context` resolves E5's `IdentityContext` fresh for
//!   one invocation:
//!   - the reservation T ran under (`resolve_suffix_reservation`);
//!   - the measurement profile of G's verified qualification;
//!   - the digest of the successor's expected startup context
//!     ([`startup_context`]), which the startup adapter requires the
//!     successor to have registered.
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
//! - [`RequestedSuffix`] is `work --suffix-request <n>` (decision 41 W6):
//!   the same run, whose stage, binding, C4 pair and successor route come
//!   from its request in the run's evidence store, and whose single-use
//!   marker is written before B's C4 ([`qualify_stage`]).
//!
//! Item 8 wires the context and `run` (`dd009-e7-scope.md`, section 16). A
//! staged run connects its invocation, checks its transfer, verifies B's
//! C4 for its stage and runs G's `verify`, which refuses until G's live
//! readers authenticate every input: in production a staged run still
//! claims nothing until they land (P5, after `run` per the coordinator's
//! ruling on CR-I8-3). Without the suffix flags `work` injects
//! `transfer::Unqualified`.

use super::admin::Deployments;
use super::drv_request::{self, SuffixValues};
use super::no_reader_sources::{C4Expected, C4Stage, VerifiedCampaignC4};
use super::trusted_invocation::{
    Control, DrvConnected, DrvFiles, InvocationFiles, TrustedInvocation,
};
use super::*;
use crate::server::cloud_backup::ObjectStore;
use crate::server::failover::operations::phase_two::{
    lifecycle::suffix::{
        SuffixResult,
        driver::IdentityContext,
        production,
        qualification::{self, Invocation, LiveBindings, VerifiedSuffixQualification},
    },
    reservation_context::{SuffixReservation, resolve_suffix_reservation},
};
use crate::server::image_quarantine;
use crate::server::reader_apply::no_readers;
use std::path::PathBuf;
use std::sync::Arc;

impl Operations {
    /// Lane I's context (frozen by item 0): E5's `IdentityContext` for the
    /// suffix of the transfer `intent`, whose T `landed`.
    /// - It binds `reservation`, the reservation T ran under, resolved by
    ///   `resolve_suffix_reservation`.
    /// - It binds the measurement profile that `qualification` carries.
    /// - `context_digest` is the SHA-256 of the JSON encoding of the
    ///   successor's expected startup context ([`startup_context`]), the
    ///   one value the startup adapter compares with the successor's
    ///   registered context.
    /// - Every value is resolved for this invocation.
    pub(in crate::server) fn suffix_context(
        &self,
        intent: &Intent,
        landed: &TransferLanded,
        reservation: &SuffixReservation,
        qualification: &VerifiedSuffixQualification,
    ) -> Result<IdentityContext, ApiError> {
        let startup = startup_context(intent, landed, qualification)?;
        let bytes = serde_json::to_vec(&startup).map_err(|_| {
            context_mismatch("the successor's startup context could not be encoded")
        })?;
        Ok(IdentityContext {
            reservation_id: reservation.reservation_id().into(),
            reservation_generation: reservation.generation(),
            context_digest: crate::server::cloud_backup::sha_hex(&bytes),
            measurement_profile: qualification.measurement_profile().into(),
        })
    }
}

/// The successor's expected startup context (S2's `Context`) for the
/// transfer `intent`, whose T `landed`, under G's `qualification`
/// (section 16):
/// - the disposable-v1 profile;
/// - T's record's installation (as `incarnation`), scope and lineage;
/// - the transfer target's authority prefix;
/// - the measurement of the capacity file G verified.
///
/// The startup adapter requires the successor's registered context to be
/// exactly this, and the identity binds its digest. T must be this
/// transfer's, at its L, over the target's installation, scope and
/// lineage.
pub(in crate::server) fn startup_context(
    intent: &Intent,
    landed: &TransferLanded,
    qualification: &VerifiedSuffixQualification,
) -> Result<image_quarantine::Context, ApiError> {
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(context_mismatch("the held operation is not a transfer"));
    };
    let record = landed.record();
    if landed.operation_id() != intent.operation_id
        || landed.lifecycle_generation() != target.lifecycle_generation
        || record.installation_id != target.installation_id
        || record.scope_id != target.scope_id
        || record.lineage != target.lineage
    {
        return Err(context_mismatch("T is not this transfer's"));
    }
    Ok(image_quarantine::Context {
        writer_profile: "disposable-v1".into(),
        incarnation: record.installation_id.clone(),
        scope: record.scope_id.clone(),
        lineage: record.lineage.clone(),
        store_prefix: target.authority_prefix.clone(),
        measurement: Some(qualification.measurement().clone()),
    })
}

/// The suffix context cannot be resolved from this transfer and its T.
fn context_mismatch(message: &'static str) -> ApiError {
    conflict("operation_state_invalid", message)
}

/// The production `SuffixRunner` (lane I). Only built from G's verified
/// qualification, so it cannot exist until G qualifies an invocation. It
/// keeps that invocation, and always claims the stage B's C4 verified for
/// it: its live C4 packet is bound to that attempt and fence. It keeps the
/// successor route the run was given, frozen (CR-I8-2): checked before the
/// claim and again once claimed ([`check_route`]).
pub(super) struct QualifiedSuffixRunner {
    qualification: VerifiedSuffixQualification,
    claim: transfer::StagedClaim,
    invocation: Arc<TrustedInvocation>,
    route: control_state::Route,
    intent: Intent,
    control: Control,
}

impl QualifiedSuffixRunner {
    /// The runner of the stage `claim` of the transfer `intent`, which B's
    /// C4 verified ([`stage_claim`]), over the invocation G verified, with
    /// its frozen successor `route`, connected with the control target
    /// `control`.
    pub(super) fn new(
        qualification: VerifiedSuffixQualification,
        claim: transfer::StagedClaim,
        invocation: TrustedInvocation,
        route: control_state::Route,
        intent: Intent,
        control: Control,
    ) -> Self {
        Self {
            qualification,
            claim,
            invocation: Arc::new(invocation),
            route,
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
    /// (`TrustedInvocation::claimed_shared`), then checks the frozen
    /// successor route again over that binding and the control state read
    /// now (CR-I8-2, [`check_route`]). It then resolves the reservation T
    /// ran under, the invocation's identity context and the successor's
    /// expected startup context, and runs the production suffix
    /// (`production::run`, section 16). Any refusal leaves the grant, the
    /// slot, the reservation and the guard held.
    fn run(
        &self,
        ops: &Operations,
        owned: &Arc<SuffixOwned>,
        landed: &Arc<TransferLanded>,
    ) -> Result<SuffixResult, ApiError> {
        let claimed = TrustedInvocation::claimed_shared(
            &self.invocation,
            self.control.objects(),
            self.intent.clone(),
            landed.clone(),
            owned.clone(),
        )?;
        let held = claimed.held();
        let (snapshot, _) = held.objects().read()?;
        check_route(
            &self.route,
            &snapshot,
            held.intent(),
            held.landed().epoch(),
            claimed.invocation().binding(),
        )?;
        let (intent, landed) = (held.intent(), held.landed());
        let Payload::Transfer { target, .. } = &intent.payload else {
            return Err(context_mismatch("the held operation is not a transfer"));
        };
        let reservation = resolve_suffix_reservation(
            transfer::journal(ops),
            landed.phase_two_id(),
            target,
            landed.receipt(),
        )?;
        let context = ops.suffix_context(intent, landed, &reservation, &self.qualification)?;
        let startup = startup_context(intent, landed, &self.qualification)?;
        production::run(
            ops,
            &claimed,
            &context,
            &startup,
            &self.qualification,
            &self.route,
        )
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
    /// `--successor-route-file` (CR-I8-2): the successor's route, which
    /// `runner` reads first, once.
    pub successor_route: PathBuf,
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
    /// 1. the successor route, read once from `--successor-route-file`,
    ///    bounded and strictly decoded ([`successor_route::read`], CR-I8-2
    ///    addition 1), before any other file is read;
    /// 2. the invocation, connected from these files
    ///    ([`TrustedInvocation::connect`]), which only reads. Its one read
    ///    of the control target names the control state and operation
    ///    records `work` runs over ([`Control`], the slices 3-4 review's
    ///    finding 4);
    /// 3. [`Self::qualify`]: the held transfer and the route's checks, B's
    ///    C4 for this stage, and G's `verify` over the live readers.
    ///
    /// Until G's live readers authenticate every input, G refuses
    /// `qualification_missing`, so in production a staged run claims
    /// nothing.
    pub(super) fn runner(
        &self,
        operation: &str,
    ) -> Result<(Deployments, QualifiedSuffixRunner), ApiError> {
        let route = successor_route::read(&self.successor_route, "--successor-route-file")?;
        let (control, invocation) = TrustedInvocation::connect(&self.files())?;
        let deployments = control.deployments();
        let runner = self.qualify(
            deployments.ops(),
            deployments.objects(),
            operation,
            invocation,
            route,
            control,
            &|invocation, intent, claim| verify_stage(deployments.ops(), invocation, intent, claim),
        )?;
        Ok((deployments, runner))
    }

    /// The qualification of this stage over the connected `invocation`
    /// ([`qualify_stage`] for the flags' claim, with no request).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn qualify(
        &self,
        ops: &Operations,
        objects: &Objects,
        operation: &str,
        invocation: TrustedInvocation,
        route: control_state::Route,
        control: Control,
        c4: StagedC4<'_>,
    ) -> Result<QualifiedSuffixRunner, ApiError> {
        qualify_stage(
            &self.claim,
            None,
            ops,
            objects,
            operation,
            invocation,
            route,
            control,
            c4,
        )
    }
}

/// The qualification of the stage `claim` over the connected `invocation`,
/// before any claim or fencing effect (CR-I8-1), in this order:
/// 1. the held transfer and its successor `route` ([`staged_transfer`]):
///    checked first, so a refused run consumes no C4 invocation. A bootstrap
///    transfer's `route_receipt_digest` marks the invocation, for G's WP-B1
///    reader to bind to the seed receipt (R-AUDIT-F5, decision 23(d));
/// 2. a requested run's single-use marker (`gate`, decision 41 W6): written
///    once those reads pass and before B's C4, whose consumption record is
///    otherwise the run's first write (the section 1.8 addendum, section
///    E);
/// 3. B's C4 for this stage (`c4`, `C4Expected::StagedSuffix` in
///    production). Its create-only consumption record is the only other
///    pre-claim write. It stays if a later check refuses, and the same
///    stage adopts it on a retry;
/// 4. a requested run's binding digest, which must be the one B verified
///    (`gate`, section D);
/// 5. the stage B verified, which must be this transfer's at `claim`'s
///    attempt and fence ([`stage_claim`]): the runner claims it;
/// 6. G: the acceptance read back from the invocation's operations pair,
///    and `verify` of it, B's C4 and the live readers.
///
/// The runner keeps `invocation`, `route` and `control`, the control target
/// it was connected with.
#[allow(clippy::too_many_arguments)]
fn qualify_stage(
    claim: &transfer::StagedClaim,
    gate: Option<&SuffixGate<'_>>,
    ops: &Operations,
    objects: &Objects,
    operation: &str,
    invocation: TrustedInvocation,
    route: control_state::Route,
    control: Control,
    c4: StagedC4<'_>,
) -> Result<QualifiedSuffixRunner, ApiError> {
    let (intent, not_activated) = staged_transfer(ops, objects, operation, &invocation, &route)?;
    let invocation = invocation.staged_transfer(not_activated);
    if let Some(gate) = gate {
        gate.consume(&invocation)?;
    }
    let verified = c4(&invocation, &intent, claim).map_err(c4_refused)?;
    if let Some(gate) = gate {
        gate.verified(&verified)?;
    }
    let claim = stage_claim(&verified, &intent, claim)?;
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
        route,
        intent,
        control,
    ))
}

/// The bound of the campaign binding a staged run's request references:
/// the addendum's `ArtifactRef` bound (1 MiB), as P6's form check applies
/// it.
const MAX_BINDING_BYTES: u64 = 1024 * 1024;

/// What a requested staged run connects (decision 41 W6, step `suffix`):
/// production's [`DrvConnected`], from the fixed args' target files.
pub(super) trait SuffixConnection {
    /// The evidence pair: the store and scope prefix that hold the request
    /// and the artifacts it references.
    fn evidence_pair(&self) -> (&dyn ObjectStore, &str);
    /// The invocation of `binding` and the C4 pair `foundation` and `live`,
    /// checked against the live product half, at `work`'s call point, and
    /// the control target the connection read ([`Control`]). Reads only.
    fn staged(
        &self,
        binding: qualification::CampaignBinding,
        foundation: &qualification::ArtifactRef,
        live: &qualification::ArtifactRef,
    ) -> Result<(Control, TrustedInvocation), ApiError>;
}

/// B's C4 for a requested staged run's stage, over the operation records
/// the run connected: [`verify_stage`] in production.
pub(super) type RequestedC4<'a> = &'a dyn Fn(
    &Operations,
    &TrustedInvocation,
    &Intent,
    &transfer::StagedClaim,
) -> no_readers::Result<VerifiedCampaignC4>;

/// `work --suffix-request <n>` (decision 41 W6, step `suffix`; the section
/// 1.8 addendum, `dd009-d9-v1-values.md`): the staged run its request
/// names. The job's fixed args name `--tenant` and the target files. The
/// request names the transfer, the stage `transfer-stage` printed, and the
/// campaign binding, C4 pair and successor route, each retained in the
/// run's evidence store. They replace `--operation` and the suffix flags.
pub(super) struct RequestedSuffix {
    /// `--tenant`, fixed in the job template.
    pub tenant: String,
    /// `--suffix-request`'s `n`.
    pub n: u64,
    /// The fixed args' target files.
    pub files: DrvFiles,
}

impl RequestedSuffix {
    /// The transfer this staged run names, its runner, and the control
    /// state and operation records `work` runs it over, decided before
    /// `work` sweeps, claims or writes anything (ruling 5(c)):
    /// [`Self::runner_over`] the connection [`DrvConnected`] makes from the
    /// fixed args' files, with B's [`verify_stage`].
    pub(super) fn runner(&self) -> Result<(String, Deployments, QualifiedSuffixRunner), ApiError> {
        self.runner_over(&DrvConnected::connect(&self.files)?, &verify_stage)
    }

    /// [`Self::runner`] over `connection`, with B's C4 `c4`, in the section
    /// 1.8 addendum's order (section E), then section 13's:
    /// 1. the request, `--tenant`'s at step `suffix` and this `n`, read
    ///    through the connection's evidence pair (P6's `read`, which checks
    ///    every value's form);
    /// 2. the successor route it references, bounded and strictly decoded
    ///    (CR-I8-2 addition 1, as amendment 1 moves it into the request);
    /// 3. the campaign binding it references, which must be `--tenant`'s
    ///    and the request's run (section D);
    /// 4. the invocation of that binding and the request's C4 pair, which
    ///    the connection checks against the live product half, at `work`'s
    ///    call point;
    /// 5. [`qualify_stage`] for the request's stage, with its
    ///    [`SuffixGate`].
    ///
    /// Every refusal before the gate's marker writes nothing, so its `n` is
    /// not spent.
    pub(super) fn runner_over(
        &self,
        connection: &dyn SuffixConnection,
        c4: RequestedC4<'_>,
    ) -> Result<(String, Deployments, QualifiedSuffixRunner), ApiError> {
        let (evidence, prefix) = connection.evidence_pair();
        let request = drv_request::read::<SuffixValues>(
            evidence,
            prefix,
            &drv_request::Expected {
                run_id: None,
                tenant_id: &self.tenant,
                binding_digest: None,
                step: "suffix",
                n: self.n,
            },
        )?;
        let values = &request.values;
        let route = drv_request::read_artifact(
            evidence,
            prefix,
            "successor_route",
            &values.successor_route,
            successor_route::MAX_ROUTE_BYTES as u64,
        )
        .and_then(|bytes| {
            successor_route::decode(&bytes, "the suffix request's successor_route")
        })?;
        let binding = drv_request::read_artifact(
            evidence,
            prefix,
            "campaign_binding",
            &values.campaign_binding,
            MAX_BINDING_BYTES,
        )?;
        let binding: qualification::CampaignBinding =
            serde_json::from_slice(&binding).map_err(|_| {
                drv_request::invalid(
                    "suffix",
                    self.n,
                    "campaign_binding is not a campaign binding",
                )
            })?;
        if binding.scope.tenant_id != self.tenant {
            return Err(drv_request::mismatch(
                "suffix",
                self.n,
                "the campaign binding's tenant",
            ));
        }
        if binding.run_id != request.run_id {
            return Err(drv_request::mismatch("suffix", self.n, "run_id"));
        }
        let (control, invocation) =
            connection.staged(binding, &values.c4_foundation, &values.c4_live)?;
        let deployments = control.deployments();
        let claim = transfer::StagedClaim {
            attempt: values.suffix_attempt.clone(),
            fence: values.suffix_fence,
        };
        let runner = qualify_stage(
            &claim,
            Some(&SuffixGate { request: &request }),
            deployments.ops(),
            deployments.objects(),
            &values.operation_id,
            invocation,
            route,
            control,
            &|invocation, intent, claim| c4(deployments.ops(), invocation, intent, claim),
        )?;
        Ok((values.operation_id.clone(), deployments, runner))
    }
}

/// A requested staged run's request, in [`qualify_stage`]'s order (decision
/// 41 W6, step `suffix`; the section 1.8 addendum, sections D and E).
struct SuffixGate<'a> {
    request: &'a drv_request::Request<SuffixValues>,
}

impl SuffixGate<'_> {
    /// Writes the request's single-use marker under the invocation's
    /// operations root, where every drv step's marker is (P6).
    fn consume(&self, invocation: &TrustedInvocation) -> Result<(), ApiError> {
        let (store, root) = LiveBindings::operations_store(invocation)?;
        drv_request::consume(store, root, self.request).map(drop)
    }

    /// The binding digest B verified must be the request's.
    fn verified(&self, verified: &VerifiedCampaignC4) -> Result<(), ApiError> {
        if verified.binding_digest() != &self.request.binding_digest {
            return Err(drv_request::mismatch(
                "suffix",
                self.request.n,
                "binding_digest",
            ));
        }
        Ok(())
    }
}

/// B's C4 for a stage, which [`qualify_stage`] calls once, after the
/// held-transfer checks (and a requested run's marker) and before G.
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
/// settling the cancellation keeps its grant). Its T has landed (else 409
/// `transfer_not_landed`), and the run's successor `route` passes
/// CR-I8-2's checks against it ([`check_route`]). Writes nothing.
///
/// R-AUDIT-F5 (decision 23(d)): with the intent, it returns the transfer's
/// `route_receipt_digest` when the slot was reserved with no predecessor
/// (`expected_route` None: the bootstrap of a tenant never activated),
/// even once its route is published, else None.
fn staged_transfer(
    ops: &Operations,
    objects: &Objects,
    operation: &str,
    invocation: &TrustedInvocation,
    route: &control_state::Route,
) -> Result<(Intent, Option<String>), ApiError> {
    let intent = ops.load(operation)?.intent;
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(transfer::not_a_transfer());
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
        expected_route,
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
    let landed = transfer::landed(ops, &intent)?.ok_or_else(transfer::not_landed)?;
    check_route(
        route,
        &snapshot,
        &intent,
        landed.epoch(),
        invocation.binding(),
    )?;
    let not_activated = expected_route
        .is_none()
        .then(|| target.route_receipt_digest.clone());
    Ok((intent, not_activated))
}

/// The memory-binding generation of the successor's route: disposable-v1's
/// dedicated writer has no reader memory binding, so it is 0. This one
/// value is what CR-I8-2's check requires of the route ([`check_route`]),
/// and what the production suffix gives the admission adapter
/// (`writer_admission::Adapter::new`'s `route_binding_generation`,
/// addition 3).
pub(super) const ROUTE_BINDING_GENERATION: u64 = 0;

/// CR-I8-2: the frozen successor `route` of the transfer `intent`, whose T
/// landed at `landed_epoch`, against the control state `snapshot`, where
/// the transfer's slot must be reserved (else `operation_terminal`). It
/// runs [`successor_route::check`] (checks 1-3 and the URL rules) with:
/// - the tenant, and the lineage, of the campaign `binding`, whose product
///   half `connect` resolved from the live authority record;
/// - T's landed epoch, the transfer target's `app_resource_id`, and
///   [`ROUTE_BINDING_GENERATION`];
/// - as the predecessor of a routed tenant (the slot's `expected_route`),
///   the directory's record for the tenant, which must be there.
///
/// Once the transfer published its route (the slot's receipt), the
/// predecessor's record is gone, so the published route must be exactly
/// this one: check 3 held when it was published, through these checks.
/// Another route refuses (check 3, published). Every refusal is 409
/// `invocation_binding_mismatch`, naming the check, never a value.
fn check_route(
    route: &control_state::Route,
    snapshot: &Snapshot,
    intent: &Intent,
    landed_epoch: u64,
    binding: &qualification::CampaignBinding,
) -> Result<(), ApiError> {
    let Payload::Transfer { target, .. } = &intent.payload else {
        return Err(transfer::not_a_transfer());
    };
    let Some(Slot::Reserved {
        expected_route,
        receipt,
        ..
    }) = snapshot
        .lifecycle(&intent.tenant_id)
        .map(|entry| &entry.slot)
    else {
        return Err(slot_ended());
    };
    let record = snapshot.record_for(&intent.tenant_id);
    let predecessor = match (receipt, expected_route) {
        (Some(receipt), _) => {
            if receipt.route_digest != control_state::route_digest(route) || record != Some(route) {
                return Err(successor_route::mismatch(
                    "check 3 (published): this transfer published another route",
                ));
            }
            None
        }
        (None, None) => None,
        (None, Some(expected_route)) => Some(successor_route::Predecessor {
            route: record.ok_or_else(|| {
                successor_route::mismatch(
                    "check 3 (expected_route): the slot's anchored route is not in the directory",
                )
            })?,
            expected_route,
        }),
    };
    successor_route::check(
        route,
        &successor_route::Expected {
            tenant: &binding.scope.tenant_id,
            landed_epoch,
            lineage: &binding.scope.lineage,
            app_resource_id: &target.app_resource_id,
            binding_generation: ROUTE_BINDING_GENERATION,
            predecessor,
        },
    )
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

/// B's refusal of the stage's C4, before any claim: a staged run's, and
/// d9-accept's seed-preflight C4 (`trusted_invocation::D9Assembled`).
pub(super) fn c4_refused(outcome: no_readers::Outcome) -> ApiError {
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

/// DD-009 E7 item 8: the offline world that `production::run`'s end-to-end
/// tests run over (S2's, `suffix_world.rs`): a seeded ABSENT tenant whose T
/// landed and whose successor started at T's epoch.
#[cfg(test)]
#[path = "suffix_world.rs"]
pub(super) mod world;

/// DD-009 E7 item 8 (D3): `production::run` end to end over the world.
#[cfg(test)]
#[path = "suffix_context_tests.rs"]
mod tests;
