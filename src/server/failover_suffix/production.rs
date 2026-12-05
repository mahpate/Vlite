//! DD-009 E7, lane I: the production composition of the transfer suffix.
//!
//! - [`ProductionPorts`] is E5's `SuffixPorts`, one adapter per port:
//!   - packet R's handoff and route;
//!   - packet S's startup;
//!   - S3's existing admission adapter (`writer_fence::admission_record`);
//!   - packet K's closure replay ([`Replay`]);
//!   - packet V's classification ([`Classification`]).
//!
//!   The adapters share one expected boundary, never one cached
//!   observation. K's and V's adapters bind the successor startup E5
//!   observed, so each is built when E5 first reaches it.
//! - [`run`] is the production run of one claimed invocation.
//!   - It installs every resource fence before dispatch: the guard's and
//!     the control state's suffix owner. A cancelled suffix installs none
//!     and only settles.
//!   - It runs E5's driver.
//!   - It returns E5's own `SuffixResult`: Pending keeps custody, and only
//!     E5's resolved completion reaches E6.
//!
//! See `dd009-e7-scope.md`, section 16.

use std::sync::{Arc, OnceLock};

use axum::http::StatusCode;

use super::{
    SuffixResult,
    closure_adapter::ClosureAdapter,
    contract,
    driver::{
        self, AdmissionPort, ClassificationPort, ClosureReplayPort, IdentityContext, PortError,
        RoutePlan, StartupPort, SuffixPorts, VolumeOutcome,
    },
    qualification::VerifiedSuffixQualification,
    route_adapter::{HandoffAdapter, OwnerCheck, PlanDigest, RouteAdapter},
    startup_adapter::{MembershipClaimHistory, StartupAdapter},
};
use crate::server::{
    ApiError, authority,
    cloud_backup::{self as cloud, ObjectStore},
    control_state::{self, ResourceOwner},
    image_quarantine::{
        self, Evidence, Unknown,
        production::{ClassificationAdapter, MembershipSource},
    },
    reader_apply::{closure, enrollment},
    tenant_provisioning::{
        Operations,
        guard::Guards,
        no_readers_seam::NoReadersAuthorizer,
        trusted_invocation::{AbsentPlanInputs, ClaimedInvocation, NoReadersCampaign},
    },
    writer_authority::image::membership::Membership,
    writer_fence::admission_record::Adapter as AdmissionAdapter,
};

fn pending(category: &str, subject: &str) -> PortError {
    PortError::Pending(contract::PendingReason {
        category: category.into(),
        subject: subject.into(),
    })
}

fn changed(subject: &str) -> PortError {
    pending("Changed", subject)
}

/// K's error as K's own adapter reports one.
fn k_pending(error: closure::ClosureError) -> PortError {
    let (category, subject) = match error {
        closure::ClosureError::Invalid(subject) => ("Invalid", subject),
        closure::ClosureError::Changed(subject) => ("Changed", subject),
        closure::ClosureError::Unavailable(subject) => ("Unreadable", subject),
    };
    pending(category, &format!("K3: {subject}"))
}

/// The successor's strict enrollment refused, as K's Pending (S3's review
/// L5). Custody is kept in every case, and the category tells a definitive
/// refusal from a wait:
/// - a stale enrollment is `Changed`;
/// - one that cannot be read now is `Unreadable`: a 503, or a receipt the
///   enrollment could not read (`reader_enrollment_unproven`, "... receipt
///   unavailable");
/// - any other refusal is definitive: `Invalid`, which E5 logs at warn.
fn enrollment_pending(error: &ApiError) -> PortError {
    let category = if error.code == "reader_enrollment_stale" {
        "Changed"
    } else if error.status == StatusCode::SERVICE_UNAVAILABLE
        || (error.code == "reader_enrollment_unproven"
            && error.message.ends_with(" receipt unavailable"))
    {
        "Unreadable"
    } else {
        "Invalid"
    };
    pending(
        category,
        &format!(
            "K: the successor's enrollment ({}: {})",
            error.code, error.message
        ),
    )
}

fn mismatch(message: &'static str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "operation_state_invalid", message)
}

/// A port's error where only an `ApiError` can carry it (the take-overs):
/// a refusal as itself, and evidence that is pending or an effect that is
/// unresolved as 503.
fn refusal(error: PortError) -> ApiError {
    match error {
        PortError::Refused(error) => error,
        PortError::Pending(reason) => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "suffix_evidence_pending",
            format!("{}: {}", reason.category, reason.subject),
        ),
        PortError::Unresolved(receipt) => ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "suffix_effect_unresolved",
            format!("{} at {}", receipt.locator, receipt.revision),
        ),
    }
}

/// E5's evidence digest (the driver's `hash`).
fn sha(value: &impl serde::Serialize) -> Result<String, PortError> {
    serde_json::to_vec(value)
        .map(|bytes| cloud::sha_hex(&bytes))
        .map_err(|_| PortError::Refused(mismatch("suffix evidence encoding failed")))
}

/// E5's ports in production for one claimed invocation (lane I).
pub(super) struct ProductionPorts<'a> {
    handoff: HandoffAdapter,
    startup: Arc<StartupAdapter>,
    admission: Arc<AdmissionAdapter>,
    route: RouteAdapter,
    closure: Arc<Replay>,
    classification: Classification<'a>,
}

impl<'a> SuffixPorts for ProductionPorts<'a> {
    type Handoff = HandoffAdapter;
    type Startup = StartupAdapter;
    type Admission = AdmissionAdapter;
    type Route = RouteAdapter;
    type Closure = Replay;
    type Classification = Classification<'a>;
    fn handoff(&self) -> &HandoffAdapter {
        &self.handoff
    }
    fn startup(&self) -> &StartupAdapter {
        &self.startup
    }
    fn admission(&self) -> &AdmissionAdapter {
        &self.admission
    }
    fn route(&self) -> &RouteAdapter {
        &self.route
    }
    fn closure(&self) -> &Replay {
        &self.closure
    }
    fn classification(&self) -> &Classification<'a> {
        &self.classification
    }
}

impl<'a> ProductionPorts<'a> {
    /// One run's ports over the `claimed` invocation (section 16):
    /// - R's handoff over the guard beside the authority pair's record, and
    ///   R's route over the held control state, toward the frozen `route`.
    ///   Both fence the grant's resource owner, and their owner check is
    ///   the grant's live journal check;
    /// - S's startup over the invocation's sets, its archive target, the
    ///   transfer target's store, the expected `startup` context and E+1's
    ///   attempt membership;
    /// - A's admission over T's record at the route's binding generation;
    /// - K's replay and V's classification, built when E5 reaches them.
    fn new(
        ops: &Operations,
        claimed: &'a ClaimedInvocation,
        context: &IdentityContext,
        startup: &image_quarantine::Context,
        route: &control_state::Route,
    ) -> Result<Self, ApiError> {
        let invocation = claimed.invocation();
        let held = claimed.held();
        let (owned, landed) = (held.owned(), held.landed());
        let identity = owned.identity(landed, context)?;
        let campaign = claimed.no_readers_campaign();
        let check_owner: OwnerCheck = {
            let (ops, campaign) = (ops.clone(), campaign.clone());
            Arc::new(move || ops.suffix_holds(campaign.held().owned()))
        };
        let owner = ResourceOwner::of(owned);
        let authority = invocation.authority();
        let handoff = HandoffAdapter::new(
            Guards::new(authority.store().clone(), &authority.scope().prefix),
            identity.tenant.clone(),
            owner.clone(),
            check_owner.clone(),
        );
        let sets = invocation.sets().clone();
        let archive_target_bytes = invocation.archive_target_bytes();
        let archive: cloud::Target = serde_json::from_slice(archive_target_bytes)
            .map_err(|_| mismatch("the invocation's archive target is not a target"))?;
        let startup = Arc::new(StartupAdapter::new(
            sets.clone(),
            archive,
            identity.authority_store_id.clone(),
            startup.clone(),
            Arc::new(MembershipClaimHistory::new(sets.clone(), landed.epoch())),
        ));
        let admission = Arc::new(AdmissionAdapter::new(
            sets.clone(),
            archive_target_bytes.to_vec(),
            landed.record().clone(),
            route.binding_generation,
        ));
        let replay = Arc::new(Replay {
            sets,
            archive_target_bytes: archive_target_bytes.to_vec(),
            lifecycle: landed.record().clone(),
            binding_generation: route.binding_generation,
            campaign: campaign.clone(),
            absent: claimed.absent_plan_inputs(route.clone()),
            no_readers: ops.no_readers_authorizer(campaign.clone()),
            connected: OnceLock::new(),
            observed: OnceLock::new(),
        });
        let fresh = Fresh {
            campaign,
            startup: startup.clone(),
            admission: admission.clone(),
            replay: replay.clone(),
            owner: closure::Owner {
                owner_digest: sha(&(&identity.operation_id, &identity.attempt)).map_err(refusal)?,
                fence: owned.fence_generation(),
            },
        };
        let plan_digest: PlanDigest = Arc::new(move |plan| fresh.digest(plan));
        let route = RouteAdapter::new(
            held.shared_objects(),
            owner,
            route.clone(),
            plan_digest,
            check_owner,
        );
        let classification = Classification {
            claimed,
            replay: replay.clone(),
            sealed_unix_ms: invocation.now_unix_ms()?,
            adapter: OnceLock::new(),
        };
        Ok(Self {
            handoff,
            startup,
            admission,
            route,
            closure: replay,
            classification,
        })
    }
}

/// The evidence R's plan digest re-reads for every route read and
/// publication: S's startup and A's admission, fresh, and K3's current
/// plan for the binding E5 replays, resumed under E5's own owner (the
/// driver's `owner`).
struct Fresh {
    campaign: NoReadersCampaign,
    startup: Arc<StartupAdapter>,
    admission: Arc<AdmissionAdapter>,
    replay: Arc<Replay>,
    owner: closure::Owner,
}

impl Fresh {
    /// R's `PlanDigest`: `plan`'s proof must be the digest E5 derives from
    /// this fresh startup, admission and K3 checkpoint, and its route K3's
    /// planned route. Then K3's retained plan digest.
    fn digest(&self, plan: &RoutePlan) -> Result<String, PortError> {
        let landed = self.campaign.held().landed();
        let claim = self.startup.claim(landed)?;
        let startup = self.admission.first_head(landed, &claim)?;
        let admitted = self.admission.admitted(&startup)?;
        let (binding, _) = self.replay.bound()?;
        let (prepared, planned, digest) = match self.replay.resume(binding, &self.owner)? {
            closure::Resumed::Prepared(held) => (
                held.checkpoint().to_owned(),
                held.route().clone(),
                held.plan_digest().map_err(k_pending)?,
            ),
            closure::Resumed::Closed(readers) | closure::Resumed::Drained(readers) => (
                readers.prepared_checkpoint().to_owned(),
                readers.route().clone(),
                readers.plan_digest().to_owned(),
            ),
            closure::Resumed::NotStarted => return Err(changed("K3 has no reader plan")),
        };
        if plan.proof_digest != sha(&(&startup, &admitted, prepared.as_str()))?
            || control_state::route_digest(&plan.route) != planned.sha256
            || plan.route_generation != planned.generation
            || plan.route.binding_generation != planned.binding_generation
        {
            return Err(changed(
                "the route plan is not fresh startup, admission and K3 evidence",
            ));
        }
        Ok(digest)
    }
}

/// K's replay port for one run: packet K's [`ClosureAdapter`], built when
/// E5 first binds it, from the startup E5 observed. It verifies the
/// successor's strict enrollment at T's record and the route's binding
/// generation (as A does), and binds the closure to that enrollment and
/// to the seed's ABSENT authorization the held transfer names. Every later
/// call requires that one binding.
pub(super) struct Replay {
    sets: cloud::Sets,
    archive_target_bytes: Vec<u8>,
    lifecycle: authority::Record,
    binding_generation: u64,
    campaign: NoReadersCampaign,
    absent: Arc<dyn AbsentPlanInputs>,
    no_readers: Arc<dyn NoReadersAuthorizer>,
    connected: OnceLock<(closure::Binding, ClosureAdapter)>,
    observed: OnceLock<contract::StartupBinding>,
}

impl Replay {
    fn connect(
        &self,
        identity: &contract::SuffixIdentity,
    ) -> Result<&(closure::Binding, ClosureAdapter), PortError> {
        if let Some(connected) = self.connected.get() {
            return Ok(connected);
        }
        let (_, prefix) = self.sets.coordination();
        let verified = enrollment::verify(
            &self.sets,
            &prefix,
            &self.archive_target_bytes,
            enrollment::Expect {
                lifecycle: Some(self.lifecycle.clone()),
                route_binding_generation: self.binding_generation,
            },
        )
        .map_err(|error| enrollment_pending(&error))?;
        let authorization = self.campaign.no_readers_authorization()?;
        let target = verified.target();
        let binding = closure::Binding {
            operation: identity.operation_id.clone(),
            lifecycle_generation: identity.lifecycle_generation,
            epoch: target.epoch,
            writer: target.writer_id.clone(),
            nonce: target.startup_attempt_nonce.clone(),
            binding_generation: target.memory_binding_generation,
            authority: closure::Authority::NoReadersAuthorization(authorization),
        };
        let adapter = ClosureAdapter::verified(self.sets.clone(), verified, &binding)?
            .with_absent(self.absent.clone())
            .with_no_readers(self.no_readers.clone());
        Ok(self.connected.get_or_init(|| (binding, adapter)))
    }

    /// The binding E5 bound and its adapter; Changed before E5 bound one.
    fn bound(&self) -> Result<(&closure::Binding, &ClosureAdapter), PortError> {
        let (binding, adapter) = self
            .connected
            .get()
            .ok_or_else(|| changed("K: replay before its binding"))?;
        Ok((binding, adapter))
    }
}

impl ClosureReplayPort for Replay {
    fn binding(
        &self,
        identity: &contract::SuffixIdentity,
        startup: &contract::StartupBinding,
    ) -> Result<closure::Binding, PortError> {
        let (_, adapter) = self.connect(identity)?;
        let binding = adapter.binding(identity, startup)?;
        self.observed.get_or_init(|| startup.clone());
        Ok(binding)
    }

    /// K's resume takes K3 over: it creates the ledger, or commits it again
    /// under `owner`. A cancelled grant never reaches it, so it writes
    /// nothing to K3 (S3's review L3). No settlement is lost: K drains only
    /// after R published the route, R never publishes a slot whose
    /// cancellation was requested, and the slot refuses a cancellation once
    /// the route is activated. A cancelled grant meets K3 absent or
    /// Prepared, never Drained or Closed. E5 begins, supersedes and
    /// finishes only after `acting` or an observed route.
    fn resume(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::Resumed, PortError> {
        if self.campaign.held().owned().cancellation_requested() {
            return Err(changed("K: the operation is cancelled"));
        }
        self.bound()?.1.resume(binding, owner)
    }

    fn begin(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
    ) -> Result<closure::ParentHeld, PortError> {
        self.bound()?.1.begin(binding, owner)
    }

    fn supersede(&self, held: closure::ParentHeld) -> Result<closure::ParentHeld, PortError> {
        self.bound()?.1.supersede(held)
    }

    fn finish(&self, held: closure::ParentHeld) -> Result<closure::ResolvedClosure, PortError> {
        self.bound()?.1.finish(held)
    }

    fn reresolve(
        &self,
        binding: &closure::Binding,
        owner: &closure::Owner,
        digest: &str,
    ) -> Result<closure::ResolvedClosure, PortError> {
        self.bound()?.1.reresolve(binding, owner, digest)
    }
}

/// V's classification port for one run: packet V's
/// [`ClassificationAdapter`], built when E5 first reaches it, over the
/// startup E5 bound K's replay to. It reads E's membership (the epoch
/// before the successor's) in the authority pair and the claimed
/// invocation's custody of that startup (PC's view), and seals at the
/// invocation's clock. Before E5 bound a startup it is Pending.
pub(super) struct Classification<'a> {
    claimed: &'a ClaimedInvocation,
    replay: Arc<Replay>,
    sealed_unix_ms: u64,
    adapter: OnceLock<ClassificationAdapter>,
}

impl Classification<'_> {
    fn adapter(&self) -> Result<&ClassificationAdapter, PortError> {
        if let Some(adapter) = self.adapter.get() {
            return Ok(adapter);
        }
        let startup = self
            .replay
            .observed
            .get()
            .ok_or_else(|| pending("Missing", "V: no successor startup is bound"))?;
        let epoch = startup
            .epoch
            .checked_sub(1)
            .ok_or_else(|| pending("Invalid", "V: the successor's epoch"))?;
        let (store, prefix) = self.claimed.invocation().sets().coordination();
        let adapter = ClassificationAdapter::new(
            Arc::new(EpochMembership {
                store,
                prefix,
                epoch,
            }),
            self.claimed.suffix_custody(startup.clone()),
            startup.clone(),
            self.sealed_unix_ms,
        );
        Ok(self.adapter.get_or_init(|| adapter))
    }
}

impl ClassificationPort for Classification<'_> {
    fn rounds(
        &self,
        identity: &contract::SuffixIdentity,
    ) -> Result<Vec<contract::VolumeRoundRef>, PortError> {
        self.adapter()?.rounds(identity)
    }

    fn assess(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Result<VolumeOutcome, PortError> {
        self.adapter()?.assess(identity, round, readers)
    }
}

/// One epoch's attempt membership in the authority pair (V's
/// `MembershipSource`).
struct EpochMembership {
    store: Arc<dyn ObjectStore>,
    prefix: String,
    epoch: u64,
}

impl MembershipSource for EpochMembership {
    fn membership(&self) -> Evidence<Membership<'_>> {
        Membership::open(self.store.as_ref(), &self.prefix, self.epoch)
            .map_err(|_| Unknown::Invalid("E's attempt membership"))
    }
}

/// Lane I's production run (section 16): the suffix of the transfer
/// `claimed` holds, run by E5's driver over [`ProductionPorts`] with the
/// invocation's identity `context`, the successor's expected `startup`
/// context, under G's `qualification`, toward the frozen successor `route`
/// (CR-I8-2).
///
/// `startup` must be the context `context` binds (its digest), carrying
/// G's verified measurement, and `context` must name G's measurement
/// profile, which V's custody compares with the successor's. Unless
/// cancellation was requested, the run then installs the guard's and the
/// control state's suffix owner before E5 dispatches anything; a cancelled
/// suffix installs none and only settles. Every refusal leaves the grant,
/// the slot, the reservation and the guard held.
pub(in crate::server) fn run(
    ops: &Operations,
    claimed: &ClaimedInvocation,
    context: &IdentityContext,
    startup: &image_quarantine::Context,
    qualification: &VerifiedSuffixQualification,
    route: &control_state::Route,
) -> Result<SuffixResult, ApiError> {
    if sha(startup).map_err(refusal)? != context.context_digest
        || startup.measurement.as_ref() != Some(qualification.measurement())
        || context.measurement_profile != qualification.measurement_profile()
    {
        return Err(mismatch(
            "the successor's startup context is not the one the suffix identity binds",
        ));
    }
    let ports = ProductionPorts::new(ops, claimed, context, startup, route)?;
    let held = claimed.held();
    if !held.owned().cancellation_requested() {
        ports.handoff.take_over().map_err(refusal)?;
        ports
            .route
            .take_over(claimed.invocation().now_unix_ms()?)
            .map_err(refusal)?;
    }
    driver::run_suffix(ops, held.owned(), held.landed(), context, &ports)
}

/// K's replay port's binding in one run of `claimed`, as E5's driver asks
/// for it at `ReaderPlanPrepared`, for the successor's `observed` startup
/// (test-only). FU-D3-1 asks K's port directly: in a full run, A's
/// admission checks T's record before E5 reaches K.
#[cfg(test)]
pub(in crate::server) fn k_binding(
    ops: &Operations,
    claimed: &ClaimedInvocation,
    context: &IdentityContext,
    startup: &image_quarantine::Context,
    route: &control_state::Route,
    observed: &contract::StartupBinding,
) -> Result<closure::Binding, PortError> {
    let ports =
        ProductionPorts::new(ops, claimed, context, startup, route).map_err(PortError::Refused)?;
    let held = claimed.held();
    let identity = held
        .owned()
        .identity(held.landed(), context)
        .map_err(PortError::Refused)?;
    ports.closure().binding(&identity, observed)
}

#[cfg(test)]
#[path = "production_tests.rs"]
mod tests;
