//! DD-009 E7 item 0 amendment 3 (lane I): the trusted invocation inputs.
//!
//! One invocation of a D9 or transfer verb owns one [`TrustedInvocation`].
//! Only lane I's construction path makes one (item 8,
//! [`TrustedInvocation::connect`]), from the operator's target files
//! through amendment 2's resolvers. It is never deserialized and has no
//! `Clone` or `Default`, and no packet or request field selects any part
//! of it. It holds:
//! - the trusted clock;
//! - the campaign binding;
//! - the archive target file's exact bytes;
//! - the connected archive `Sets`;
//! - the connected store pairs ([`StorePair`]) for the authority, the
//!   operation records, the archive and the C4 evidence;
//! - the C4 packets the operator named, which select a packet, never a
//!   store.
//!
//! Once the transfer's suffix is claimed, [`TrustedInvocation::claimed`]
//! binds it to the held Transfer and its grant ([`ClaimedInvocation`]).
//! The lanes read views of that one context:
//! - G's `LiveBindings`: the clock, the binding, the operations pair and
//!   the evidence pair (item 8 implements the trait over them);
//! - B's [`NoReadersCampaign`], the owned view B's authorizer keeps;
//! - K's [`AbsentPlanInputs`] (S5 review AB1), which I composes from R
//!   and B;
//! - V's [`SuffixCustody`] (lane V request 2): each classification
//!   round's expected lifecycle, the live ownership check S6's ledger
//!   runs around every effect, and the ownership of epoch E's membership
//!   seal (decision 39).
//!
//! Item 0 scaffold: `connect` refuses `qualification_missing`, and K's and
//! V's views refuse. See `dd009-e7-scope.md`, section 4, "Item 0
//! amendment 3".
#![allow(dead_code)]

use std::sync::Arc;

use axum::http::StatusCode;

use super::{ApiError, Intent, Operations, Payload, SuffixOwned, TransferLanded};
use crate::server::{
    cloud_backup::{ObjectStore, Sets},
    control_state::{self, Objects},
    failover::operations::phase_two::lifecycle::suffix::{
        contract,
        qualification::{ArtifactRef, CampaignBinding, TrustedStoreScope},
    },
    image_quarantine::{self, Evidence, Unknown, records::RecordOwnership},
    reader_apply::closure::{self, ClosureError},
    writer_authority::image::membership::{MembershipOwnership, Seal},
};

/// The trusted clock: the server's own, never a request's.
type Clock = Arc<dyn Fn() -> Result<u64, ApiError> + Send + Sync>;

fn missing(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "qualification_missing",
        format!("DD-009 E7 amendment 3: {what}; nothing was read or written"),
    )
}

fn invalid(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "invocation_binding_mismatch",
        format!("DD-009 E7 amendment 3: {what}"),
    )
}

/// One connected store and the scope the product resolved it to, through
/// amendment 2's resolvers. Only [`TrustedInvocation::connect`] pairs a
/// store with a scope. A clone shares the same connected store.
#[derive(Clone)]
pub(in crate::server) struct StorePair {
    store: Arc<dyn ObjectStore>,
    scope: TrustedStoreScope,
}

impl StorePair {
    pub(in crate::server) fn store(&self) -> &Arc<dyn ObjectStore> {
        &self.store
    }

    pub(in crate::server) fn scope(&self) -> &TrustedStoreScope {
        &self.scope
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(
        store: Arc<dyn ObjectStore>,
        scope: TrustedStoreScope,
    ) -> Self {
        Self { store, scope }
    }
}

/// The C4 packets the operator named for this invocation
/// (`--c4-foundation-file`, `--c4-live-file`): which packets, never which
/// store. B reads them only through the evidence pair, with `If-Match:
/// retention_revision`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct C4Refs {
    foundation: ArtifactRef,
    live: ArtifactRef,
}

impl C4Refs {
    pub(in crate::server) fn foundation(&self) -> &ArtifactRef {
        &self.foundation
    }

    pub(in crate::server) fn live(&self) -> &ArtifactRef {
        &self.live
    }

    #[cfg(test)]
    pub(in crate::server) fn for_test(foundation: ArtifactRef, live: ArtifactRef) -> Self {
        Self { foundation, live }
    }
}

/// The files one verb invocation was given (frozen CLI, amendment 3 P0,
/// P3 and P4). Item 8 reads them.
pub(in crate::server) struct InvocationFiles<'a> {
    /// `--target-file`: the control target, whose coordination store holds
    /// the control state and the operation records.
    pub control_target: &'a std::path::Path,
    /// `--authority-target-file`: drv's one byte-exact archive target file.
    pub authority_target: &'a std::path::Path,
    /// `--authority-shared-key-file`.
    pub authority_key: Option<&'a std::path::Path>,
    /// `--evidence-target-file`: the protected C4 evidence store (P4).
    pub evidence_target: &'a std::path::Path,
    /// `--campaign-binding-file`: the campaign binding the harness
    /// assembled. Its product half must equal the live product half.
    pub campaign_binding: &'a std::path::Path,
    /// `--c4-foundation-file`: the foundation packet's `ArtifactRef`.
    pub c4_foundation: &'a std::path::Path,
    /// `--c4-live-file`: the live packet's `ArtifactRef`.
    pub c4_live: &'a std::path::Path,
}

/// One verb invocation's trusted inputs (P0). No serde, `Clone` or
/// `Default`.
pub(in crate::server) struct TrustedInvocation {
    clock: Clock,
    binding: CampaignBinding,
    archive_target_bytes: Vec<u8>,
    sets: Sets,
    authority: StorePair,
    operations: StorePair,
    archive: StorePair,
    evidence: StorePair,
    c4: C4Refs,
}

impl TrustedInvocation {
    /// Item 8: connects every store the `files` name through amendment 2's
    /// resolvers, the operations store through `ops`, and assembles the
    /// binding (P0). Refuses `qualification_missing` until item 8.
    pub(in crate::server) fn connect(
        ops: &Operations,
        files: &InvocationFiles<'_>,
    ) -> Result<Self, ApiError> {
        let _ = (ops, files);
        Err(missing(
            "the trusted invocation is constructed only by item 8's verb path",
        ))
    }

    /// The invariants every invocation holds (P1):
    /// - each pair's scope is the binding's;
    /// - the archive sets read the authority pair's store and prefix;
    /// - the operations pair is `ops`'s own store under its exact root
    ///   `{prefix}/`;
    /// - the archive and the authority are one archive target's: one
    ///   endpoint, account and prefix (amendment 2's resolvers);
    /// - the evidence store is a container of its own in the archive's
    ///   account: not the archive's, the authority's or the operation
    ///   records' container (P4, and the C4 v1 collector contract).
    ///
    /// `Sets` does not expose its data store, so `connect` must build the
    /// sets from the authority and archive pairs it connected.
    #[allow(clippy::too_many_arguments)]
    fn new(
        ops: &Operations,
        clock: Clock,
        binding: CampaignBinding,
        archive_target_bytes: Vec<u8>,
        sets: Sets,
        authority: StorePair,
        operations: StorePair,
        archive: StorePair,
        evidence: StorePair,
        c4: C4Refs,
    ) -> Result<Self, ApiError> {
        if authority.scope != binding.scope.authority {
            return Err(invalid(
                "the authority store is not the binding's authority scope",
            ));
        }
        let (coordination, prefix) = sets.coordination();
        if !Arc::ptr_eq(&coordination, &authority.store) || prefix != authority.scope.prefix {
            return Err(invalid(
                "the archive sets do not read the authority pair's store and prefix",
            ));
        }
        if operations.scope != binding.scope.operations {
            return Err(invalid(
                "the operations store is not the binding's operations scope",
            ));
        }
        if !Arc::ptr_eq(&operations.store, &ops.store)
            || operations.scope.prefix != format!("{}/", ops.prefix)
        {
            return Err(invalid(
                "the operations pair is not the operation records' own store and root",
            ));
        }
        if archive.scope != binding.archive {
            return Err(invalid(
                "the archive store is not the binding's archive scope",
            ));
        }
        if archive.scope.endpoint != authority.scope.endpoint
            || archive.scope.account != authority.scope.account
            || archive.scope.prefix != authority.scope.prefix
        {
            return Err(invalid(
                "the archive and the authority are not one archive target's",
            ));
        }
        let shared = [&archive.scope, &authority.scope, &operations.scope]
            .into_iter()
            .any(|scope| {
                scope.endpoint == evidence.scope.endpoint
                    && scope.container == evidence.scope.container
            });
        if evidence.scope.endpoint != archive.scope.endpoint
            || evidence.scope.account != archive.scope.account
            || shared
        {
            return Err(invalid(
                "the evidence store is not a container of its own in the archive's account",
            ));
        }
        Ok(Self {
            clock,
            binding,
            archive_target_bytes,
            sets,
            authority,
            operations,
            archive,
            evidence,
            c4,
        })
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(in crate::server) fn for_test(
        ops: &Operations,
        now_unix_ms: u64,
        binding: CampaignBinding,
        archive_target_bytes: Vec<u8>,
        sets: Sets,
        authority: StorePair,
        operations: StorePair,
        archive: StorePair,
        evidence: StorePair,
        c4: C4Refs,
    ) -> Result<Self, ApiError> {
        Self::new(
            ops,
            Arc::new(move || Ok(now_unix_ms)),
            binding,
            archive_target_bytes,
            sets,
            authority,
            operations,
            archive,
            evidence,
            c4,
        )
    }

    /// The trusted clock, in Unix milliseconds, read on every call.
    pub(in crate::server) fn now_unix_ms(&self) -> Result<u64, ApiError> {
        (self.clock)()
    }

    pub(in crate::server) fn binding(&self) -> &CampaignBinding {
        &self.binding
    }

    /// The exact bytes of the archive target file the verb connected with:
    /// their SHA-256 is the binding's `archive_target_digest`.
    pub(in crate::server) fn archive_target_bytes(&self) -> &[u8] {
        &self.archive_target_bytes
    }

    pub(in crate::server) fn sets(&self) -> &Sets {
        &self.sets
    }

    pub(in crate::server) fn authority(&self) -> &StorePair {
        &self.authority
    }

    /// P1: its scope is `binding().scope.operations`, its store is the
    /// operation records' own, and its prefix their root.
    pub(in crate::server) fn operations(&self) -> &StorePair {
        &self.operations
    }

    pub(in crate::server) fn archive(&self) -> &StorePair {
        &self.archive
    }

    /// P4: the protected C4 evidence store, from `--evidence-target-file`.
    pub(in crate::server) fn evidence(&self) -> &StorePair {
        &self.evidence
    }

    pub(in crate::server) fn c4(&self) -> &C4Refs {
        &self.c4
    }

    /// Binds this invocation to the transfer `intent` whose T `landed` and
    /// whose suffix grant is `owned` (P0, P1). They must name this
    /// binding's tenant. The Transfer's target must name the authority
    /// pair's store and prefix, and the binding's installation, scope and
    /// lineage.
    pub(in crate::server) fn claimed(
        self,
        objects: Objects,
        intent: Intent,
        landed: TransferLanded,
        owned: SuffixOwned,
    ) -> Result<ClaimedInvocation, ApiError> {
        let Payload::Transfer {
            target, tenant_id, ..
        } = &intent.payload
        else {
            return Err(invalid("the held operation is not a transfer"));
        };
        if owned.operation_id() != intent.operation_id
            || landed.operation_id() != intent.operation_id
        {
            return Err(invalid("the grant or T is not the held transfer's"));
        }
        if *tenant_id != intent.tenant_id || intent.tenant_id != self.binding.scope.tenant_id {
            return Err(invalid("the held transfer is not the binding's tenant"));
        }
        let authority = &self.authority.scope;
        if target.authority_store_id != format!("{}/{}", authority.endpoint, authority.container)
            || target.authority_prefix != authority.prefix
        {
            return Err(invalid(
                "the held transfer's target is not the authority pair's store and prefix",
            ));
        }
        let scope = &self.binding.scope;
        if target.installation_id != scope.installation_id
            || target.scope_id != scope.scope_id
            || target.lineage != scope.lineage
        {
            return Err(invalid(
                "the held transfer's target is not the binding's installation, scope and lineage",
            ));
        }
        Ok(ClaimedInvocation {
            invocation: Arc::new(self),
            held: Arc::new(Held {
                objects,
                intent,
                landed,
                owned,
            }),
        })
    }
}

/// The held Transfer and its suffix grant.
pub(in crate::server) struct Held {
    objects: Objects,
    intent: Intent,
    landed: TransferLanded,
    owned: SuffixOwned,
}

impl Held {
    pub(in crate::server) fn objects(&self) -> &Objects {
        &self.objects
    }

    pub(in crate::server) fn intent(&self) -> &Intent {
        &self.intent
    }

    pub(in crate::server) fn landed(&self) -> &TransferLanded {
        &self.landed
    }

    pub(in crate::server) fn owned(&self) -> &SuffixOwned {
        &self.owned
    }
}

/// A trusted invocation bound to its held Transfer and grant. The views
/// share it; it is not `Clone`.
pub(in crate::server) struct ClaimedInvocation {
    invocation: Arc<TrustedInvocation>,
    held: Arc<Held>,
}

impl ClaimedInvocation {
    pub(in crate::server) fn invocation(&self) -> &TrustedInvocation {
        &self.invocation
    }

    pub(in crate::server) fn held(&self) -> &Held {
        &self.held
    }

    /// B's view, which B's authorizer keeps (`Send + Sync + 'static`).
    pub(in crate::server) fn no_readers_campaign(&self) -> NoReadersCampaign {
        NoReadersCampaign {
            invocation: self.invocation.clone(),
            held: self.held.clone(),
        }
    }

    /// K's ABSENT plan inputs (AB1), composed by I from R and B. Refuses
    /// until item 8.
    pub(in crate::server) fn absent_plan_inputs(&self) -> Arc<dyn AbsentPlanInputs> {
        Arc::new(Unwired)
    }

    /// V's custody view (lane V request 2), implemented by I over this
    /// claimed invocation. Refuses until item 8.
    pub(in crate::server) fn suffix_custody(&self) -> Arc<dyn SuffixCustody> {
        Arc::new(Unwired)
    }
}

/// B's owned view of one claimed invocation (replaces B round 1's
/// `NoReadersCampaign` fields): only [`ClaimedInvocation::no_readers_campaign`]
/// makes one.
#[derive(Clone)]
pub(in crate::server) struct NoReadersCampaign {
    invocation: Arc<TrustedInvocation>,
    held: Arc<Held>,
}

impl NoReadersCampaign {
    pub(in crate::server) fn invocation(&self) -> &TrustedInvocation {
        &self.invocation
    }

    pub(in crate::server) fn held(&self) -> &Held {
        &self.held
    }
}

/// The ABSENT roster K's plan names (AB1): WP-B1's approval digest, and
/// the revision of the approved-empty roster (stable for the transfer).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct AbsentRoster {
    configuration_sha256: String,
    revision: String,
}

impl AbsentRoster {
    /// Both are lower-case SHA-256 hex digests.
    pub(in crate::server) fn new(
        configuration_sha256: String,
        revision: String,
    ) -> Result<Self, ClosureError> {
        let digest = |value: &str| {
            value.len() == 64
                && value
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if !digest(&configuration_sha256) || !digest(&revision) {
            return Err(ClosureError::Invalid("ABSENT roster digests"));
        }
        Ok(Self {
            configuration_sha256,
            revision,
        })
    }

    pub(in crate::server) fn configuration_sha256(&self) -> &str {
        &self.configuration_sha256
    }

    pub(in crate::server) fn revision(&self) -> &str {
        &self.revision
    }
}

/// What K's backend needs for an ABSENT plan that `(sets, verified,
/// binding)` cannot give it (S5 review AB1). I implements it over R and B;
/// every method reads afresh, and any error keeps custody (K3 refuses).
pub(in crate::server) trait AbsentPlanInputs: Send + Sync {
    /// B: WP-B1's approval digest and the approved-empty roster's revision.
    fn roster(&self) -> Result<AbsentRoster, ClosureError>;
    /// R: the frozen E4 target route this transfer publishes for the
    /// successor `startup` that the driver observed in this run, which is
    /// what `RoutePort::target` builds. K's plan names its
    /// `control_state::route_digest`.
    fn target_route(
        &self,
        startup: &contract::StartupBinding,
    ) -> Result<control_state::Route, ClosureError>;
    /// R: the control state's generation now. A fresh planned A is one more.
    fn control_generation(&self) -> Result<u64, ClosureError>;
    /// R: the route published at this transfer's slot receipt, as K3's
    /// `Route`. `Changed` before it is published.
    fn live_route(&self) -> Result<closure::Route, ClosureError>;
}

const UNWIRED: &str = "DD-009 E7 amendment 3: K's ABSENT plan inputs are wired by item 8";
const UNWIRED_CUSTODY: &str = "DD-009 E7 amendment 3: V's suffix custody is wired by item 8";

/// V's view of the held transfer (lane V request 2): each round's exact
/// expected lifecycle, and, as its [`RecordOwnership`], the live ownership
/// check S6's ledger runs around every effect
/// (`ObjectRecordStore::fenced(.., ownership)`). I implements it over the
/// claimed invocation (item 8), reading live custody afresh on every call;
/// any error is Pending, and custody stays held.
///
/// `check` accepts exactly a lifecycle that `expected_lifecycle` returned
/// in this invocation, field for field, and only while the held grant
/// still owns the suffix (`Operations::suffix_holds`), the tenant's slot is
/// still the transfer's at L, and the reservation is still retained.
///
/// It is also the ownership under which the retiring transfer seals epoch
/// E's attempt membership (`Membership::seal`; decision 39, S2's V2-1):
/// [`MembershipOwnership::check`] accepts exactly a [`Seal`] whose
/// `operation_id`, `lifecycle_generation` (L), `fence` and
/// `transfer_digest` (T) are the held grant's, and whose `successor_epoch`
/// is T's landed epoch (E+1), under the same live custody. The seal is per
/// epoch, so no round is involved; `sealed_unix_ms` is the ledger's and is
/// not an ownership fact. A direct call names its trait:
/// `RecordOwnership::check(&*custody, ..)` or
/// `MembershipOwnership::check(&*custody, ..)`.
pub(in crate::server) trait SuffixCustody:
    RecordOwnership + MembershipOwnership + Send + Sync
{
    /// The lifecycle `round` of this transfer's suffix records:
    /// - `context`: the binding's installation (as `incarnation`), scope
    ///   and lineage, the disposable-v1 profile, the authority prefix, and
    ///   `identity`'s measurement profile;
    /// - `operation`, `generation` (L), `owner`, `fence` and
    ///   `transfer_digest` (T): the held grant's, which `identity` must
    ///   name;
    /// - `reservation` and `reservation_generation`: the retained
    ///   reservation (`resolve_suffix_reservation`), which `identity` must
    ///   name;
    /// - `successor` and `successor_head`: the successor's claim and first
    ///   head as the authority pair reads them now, which must be the
    ///   startup this run observed;
    /// - `reader`: `readers`' requirement;
    /// - `round`: `round.round`.
    fn expected_lifecycle(
        &self,
        identity: &contract::SuffixIdentity,
        round: &contract::VolumeRoundRef,
        readers: &closure::ResolvedClosure,
    ) -> Evidence<image_quarantine::Lifecycle>;
}

struct Unwired;

impl AbsentPlanInputs for Unwired {
    fn roster(&self) -> Result<AbsentRoster, ClosureError> {
        Err(ClosureError::Unavailable(UNWIRED))
    }

    fn target_route(
        &self,
        _: &contract::StartupBinding,
    ) -> Result<control_state::Route, ClosureError> {
        Err(ClosureError::Unavailable(UNWIRED))
    }

    fn control_generation(&self) -> Result<u64, ClosureError> {
        Err(ClosureError::Unavailable(UNWIRED))
    }

    fn live_route(&self) -> Result<closure::Route, ClosureError> {
        Err(ClosureError::Unavailable(UNWIRED))
    }
}

impl RecordOwnership for Unwired {
    fn check(&self, _: &image_quarantine::Lifecycle) -> Evidence<()> {
        Err(Unknown::Missing(UNWIRED_CUSTODY))
    }
}

impl MembershipOwnership for Unwired {
    fn check(&self, _: &Seal) -> Evidence<()> {
        Err(Unknown::Missing(UNWIRED_CUSTODY))
    }
}

impl SuffixCustody for Unwired {
    fn expected_lifecycle(
        &self,
        _: &contract::SuffixIdentity,
        _: &contract::VolumeRoundRef,
        _: &closure::ResolvedClosure,
    ) -> Evidence<image_quarantine::Lifecycle> {
        Err(Unknown::Missing(UNWIRED_CUSTODY))
    }
}

#[cfg(test)]
#[path = "trusted_invocation_tests.rs"]
mod tests;
