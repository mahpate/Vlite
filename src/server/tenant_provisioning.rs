//! design-tenant-provisioning EPIC-001: durable operation contract.
//!
//! ITEM-001: one strict, typed intent per `(principal, idempotency key)`,
//! stored create-only under the operation ID with the exact content of every
//! referenced profile, rule and policy, so recovery needs only the operation
//! ID. The plaintext key is never stored. An identical retry returns the
//! same operation; a different request under the same key is refused.
//!
//! ITEM-002 lives in `control_state` (the per-tenant lifecycle slot); the
//! wrappers here run its transitions through the control-state CAS and
//! resolve lost acknowledgements by reading back, never by blind replay.
//!
//! ITEM-003: a journal records each external action before dispatch as
//! `uncertain` and settles it only from an observed result. Winning the
//! journal CAS is not proof that a former actuator stopped: taking over an
//! attempt needs an `ActuatorStopped` proof naming the owner's current
//! fence generation, which no production code can produce yet (OD-002), so
//! takeover fails closed. Platform stop, deletion or elapsed time is never
//! such a proof ([`NonFenceEvidence`]). Each change of owner raises the
//! journal's fence generation; the actuator's fenced record, observe and
//! settle calls name the generation it claimed, so after a takeover the
//! journal CAS refuses every one of them (`actuator_fence_stale`) whatever
//! the former actuator's identity or token lifetime. The fence guards this
//! journal only: a former actuator's direct ARM requests are not fenced by
//! it. A terminal record is sealed before the slot is released, and only
//! after every recorded side effect is settled.
//!
//! EPIC-002 (`admin`): the administrator routes and the `tenant-deployment`
//! CLI over this contract. No cloud action is dispatched (OD-002).
//!
//! EPIC-003: `projection` is the tenant-only, freshness-bound control view a
//! backend could serve a pending validator from (ITEM-006; no production
//! opt-in yet); `guard` is the durable target lifecycle guard checked by
//! manual and automatic failover and by the writer's authority claim
//! (ITEM-007); [`pin_scope_unproven`] keeps reader fleets denied (ITEM-008).
#![cfg_attr(not(test), allow(dead_code))]

use super::cloud_backup::{Cond, ObjectStore, StoreError};
use super::control_state::{self, Objects, Receipt, Route, Slot, Snapshot};
use super::failover::api::{DecimalU64, TargetBinding};
use super::*;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub(super) use super::control_state::OperationKind as Kind;

pub(super) const SCHEMA: &str = "vlite.tenant-operation/1";
/// Same bound as the control-state object.
const MAX_BYTES: u64 = 1024 * 1024;
/// Journal compare-and-swap attempts before reporting contention.
const CAS_ATTEMPTS: usize = 4;
const OPERATION_LIST_OBJECTS: usize = 5000;
const OPERATION_LIST_MAX_OBJECTS: usize = 1_000_000;
const OPERATION_LIST_MAX_PAGES: usize = 4096;
const MAX_OPERATION_CURSOR_LENGTH: usize = 16 * 1024;

// ------------------------------------------------------------- payloads

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Payload {
    Create {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_vectors: Option<u64>,
        /// Content digests (SHA-256 hex) of retained inputs.
        writer_profile: String,
        initialization: String,
        resources: Vec<String>,
        secret_versions: Vec<String>,
        /// The tenant's archive target, bound create-only to the allocated
        /// tenant at acceptance ([`archive_target`]). Absent on earlier
        /// intents, whose consumers refuse `archive_target_unbound`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        archive_target: Option<archive_target::ArchiveTarget>,
    },
    SetReaders {
        tenant_id: String,
        fleet: Fleet,
    },
    Migrate {
        tenant_id: String,
        /// `control_state::route_digest` of the expected source route.
        expected_source_route: String,
        expected_source_lineage: u64,
        target_profile: String,
        resources: Vec<String>,
        migration_profile: String,
        verification_policy: String,
        onboarding_policy: String,
    },
    Retire {
        tenant_id: String,
        expected_receipt: String,
        reason: String,
        data_disposition: DataDisposition,
    },
    /// DD-009 decision 23(a): one managed transfer (T) of `tenant_id`'s
    /// writer authority from E to E+1, on exactly `target`, acknowledging
    /// the loss report `transfer-report` printed. Every field is a binding
    /// the operation checks against the authority it observes, never
    /// evidence. Only the CLI accepts it; no HTTPS route does.
    Transfer {
        tenant_id: String,
        target: TargetBinding,
        acknowledgement: TransferAcknowledgement,
    },
}

/// DD-009 decision 23(a): what the operator acknowledged, from one
/// `transfer-report`: its report ID and the authority epoch and revision
/// it describes. The controller fills in the journal generations itself;
/// they are bindings, not knowledge the operator supplies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TransferAcknowledgement {
    pub(super) report_id: String,
    pub(super) expected_epoch: DecimalU64,
    pub(super) expected_revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Fleet {
    Absent {},
    Present {
        min_replicas: u32,
        max_replicas: u32,
        reader_profile: String,
        scaling_rule: String,
        read_routing: control_state::ReadRouting,
    },
}

/// Only retention is defined; destructive disposition is a later decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DataDisposition {
    Retain,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub(super) fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn text(value: &str) -> bool {
    !value.is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
}

fn invalid(message: &'static str) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "operation_request_invalid",
        message,
    )
}

/// Fresh submissions only: a stored intent or approval naming one still
/// loads, replays and recovers unchanged.
const NIL_CLIENT_ID: &str = "a workload managed identity client ID must not be the all-zero GUID";

impl Payload {
    pub(super) fn kind(&self) -> Kind {
        match self {
            Self::Create { .. } => Kind::Create,
            Self::SetReaders { .. } => Kind::SetReaders,
            Self::Migrate { .. } => Kind::Migrate,
            Self::Retire { .. } => Kind::Retire,
            Self::Transfer { .. } => Kind::Transfer,
        }
    }

    fn tenant_id(&self) -> Option<&str> {
        match self {
            Self::Create { .. } => None,
            Self::SetReaders { tenant_id, .. }
            | Self::Migrate { tenant_id, .. }
            | Self::Retire { tenant_id, .. }
            | Self::Transfer { tenant_id, .. } => Some(tenant_id),
        }
    }

    /// The content digests this payload references, in field order.
    fn references(&self) -> Vec<&str> {
        match self {
            Self::Create {
                writer_profile,
                initialization,
                ..
            } => vec![writer_profile, initialization],
            Self::SetReaders {
                fleet:
                    Fleet::Present {
                        reader_profile,
                        scaling_rule,
                        ..
                    },
                ..
            } => vec![reader_profile, scaling_rule],
            Self::SetReaders { .. } | Self::Retire { .. } | Self::Transfer { .. } => Vec::new(),
            Self::Migrate {
                target_profile,
                migration_profile,
                verification_policy,
                onboarding_policy,
                ..
            } => vec![
                target_profile,
                migration_profile,
                verification_policy,
                onboarding_policy,
            ],
        }
    }

    pub(super) fn validate(&self) -> Result<(), ApiError> {
        let lists = |values: &[String]| values.len() <= 64 && values.iter().all(|v| text(v));
        let ok = self.tenant_id().is_none_or(|id| is_hex(id, 32))
            && self.references().iter().all(|d| is_hex(d, 64))
            && match self {
                Self::Create {
                    name,
                    max_vectors,
                    resources,
                    secret_versions,
                    archive_target,
                    ..
                } => {
                    text(name)
                        && name.len() <= 128
                        && max_vectors.is_none_or(|max| max > 0)
                        && lists(resources)
                        && lists(secret_versions)
                        && archive_target
                            .as_ref()
                            .is_none_or(archive_target::ArchiveTarget::valid)
                }
                Self::SetReaders { fleet, .. } => match fleet {
                    Fleet::Absent {} => true,
                    Fleet::Present {
                        min_replicas,
                        max_replicas,
                        ..
                    } => *max_replicas > 0 && min_replicas <= max_replicas,
                },
                Self::Migrate {
                    expected_source_route,
                    expected_source_lineage,
                    resources,
                    ..
                } => {
                    is_hex(expected_source_route, 64)
                        && *expected_source_lineage != 0
                        && lists(resources)
                }
                Self::Retire {
                    expected_receipt,
                    reason,
                    ..
                } => is_hex(expected_receipt, 64) && text(reason) && reason.len() <= 512,
                // DD-009 decision 23(a): the target's form, and what the
                // operator acknowledged in the authority's own form (a
                // 64-hex report ID, a positive epoch, a 32-hex revision).
                Self::Transfer {
                    target,
                    acknowledgement,
                    ..
                } => {
                    target.valid()
                        && is_hex(&acknowledgement.report_id, 64)
                        && acknowledgement.expected_epoch != DecimalU64::from(0)
                        && is_hex(&acknowledgement.expected_revision, 32)
                }
            };
        if ok {
            Ok(())
        } else {
            Err(invalid("operation request fields are invalid"))
        }
    }
}

// --------------------------------------------------------------- intent

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Intent {
    pub(super) schema: String,
    pub(super) operation_id: String,
    pub(super) principal: String,
    /// SHA-256 of the idempotency key; the key itself is never stored.
    pub(super) idempotency_key_digest: String,
    pub(super) request_digest: String,
    /// The payload's tenant, or for `create` the ID allocated once here.
    pub(super) tenant_id: String,
    pub(super) payload: Payload,
    /// Digests of the retained content, sorted.
    pub(super) contents: Vec<String>,
    pub(super) created_unix_ms: u64,
}

impl Intent {
    pub(super) fn kind(&self) -> Kind {
        self.payload.kind()
    }
}

#[derive(Debug)]
pub(super) struct Accepted {
    pub(super) intent: Intent,
    /// The operation already existed with the same request.
    pub(super) duplicate: bool,
    /// Only a definite successful create of the intent authorizes minting an
    /// original. Exact readback after an unknown outcome is not that proof.
    created_here: bool,
}

#[derive(Debug)]
pub(super) struct Loaded {
    pub(super) intent: Intent,
    pub(super) contents: BTreeMap<String, Vec<u8>>,
}

// -------------------------------------------------------------- journal

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Action {
    pub(super) resource: String,
    pub(super) operation: String,
    pub(super) request_digest: String,
    pub(super) destructive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum StepOutcome {
    /// Recorded before dispatch; whether it took effect is unknown.
    Uncertain {},
    Settled {
        observed: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    pub(super) sequence: u64,
    pub(super) attempt: String,
    pub(super) action: Action,
    pub(super) outcome: StepOutcome,
    /// EPIC-004 ITEM-009: the cloud's asynchronous operation ID, persisted
    /// as soon as a dispatch returns it, so a resumed actuator polls it
    /// instead of dispatching again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) arm_operation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Journal {
    pub(super) schema: String,
    pub(super) operation_id: String,
    pub(super) generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) attempt: Option<String>,
    /// The journal fence generation (not a storage or resource-side fence:
    /// it fences journal mutations by compliant actuators only): every
    /// change of owner raises it by exactly one (the first claim holds 1).
    /// A fenced mutation naming an earlier generation is refused by this
    /// journal's CAS, whatever the caller's identity or token lifetime. A
    /// journal written before the fence existed reads as 0.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(super) fence: u64,
    pub(super) steps: Vec<Step>,
    /// Set by the sealing CAS once no step is uncertain; no further action
    /// may be recorded (so none can be dispatched) after it.
    pub(super) closed: bool,
    /// A linked Create cancellation excludes bootstrap in the same journal
    /// CAS that selects the first writer, before revoking the validator.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    bootstrap_excluded: bool,
    /// DD-009 slice E (decision 23(e), ruling D1): the transfer suffix's
    /// state (`suffix_journal::SuffixState`). The suffix's own claim sets it
    /// and nothing clears it: from then on the operation is owned in
    /// suffix-only mode, so the generic claim, every generic journal
    /// mutation (fenced or by attempt), [`Operations::holds`], the generic
    /// seal (with its terminal replay) and a generic cancellation refuse it
    /// (`operation_suffix_only`; a cancellation that raced the claim is
    /// ruling D5's residual, see `request_cancel`), and only the suffix's
    /// own methods change it. Absent on every other journal, whose bytes
    /// it leaves unchanged. A binary that predates it refuses a journal
    /// that has it (an unknown field), which fails closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) suffix: Option<suffix_journal::SuffixState>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl Journal {
    /// The fence generation `attempt` holds once it claims from this
    /// journal: the current one if it already owns it, else one above
    /// (whether the claim is free or a proven takeover).
    pub(super) fn claim_epoch(&self, attempt: &str) -> u64 {
        if self.attempt.as_deref() == Some(attempt) {
            self.fence
        } else {
            self.fence + 1
        }
    }
}

/// Review R1: the highest fence generation ever claimed for an operation,
/// kept in its own object (`fence.json`) beside the journal. It only rises,
/// so journal bytes restored under a fresh ETag cannot bring back an
/// earlier owner: a journal whose fence is below this mark is refused. A
/// missing mark reads as 0 (an operation never claimed, or one claimed
/// before the mark existed).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FenceMark {
    schema: String,
    operation_id: String,
    fence: u64,
}

/// The owner and fence generation an actuator claimed an operation at.
/// Fenced journal mutations present it; once another attempt takes over,
/// it is stale and every one of them is refused `actuator_fence_stale`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Fence {
    pub(super) attempt: String,
    pub(super) epoch: u64,
}

/// What the actuator may do with an action it is about to dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// Newly recorded as step `n`: dispatch it.
    Dispatch(u64),
    /// Step `n` is the same action with an unknown outcome: read the exact
    /// resource back and settle it; never dispatch it again blindly.
    Reconcile(u64),
    /// Step `n` already settled this action.
    Settled(u64),
}

/// Proof that the former actuator `attempt`, holding fence generation
/// `fence`, cannot admit another ARM mutation and that every mutation it
/// already admitted is terminal and reconciled (OD-002). A takeover must
/// name the current owner and its exact fence generation. Only tests
/// construct this combined proof today, so production takeover fails
/// closed; no [`NonFenceEvidence`] is ever accepted as one.
pub(super) struct ActuatorStopped {
    attempt: String,
    fence: u64,
}

/// Platform signals that live ACA experiments showed do not fence a
/// former actuator (design PRD, option A fence): a write was admitted
/// about 31 s after its app was stopped, a deleted identity's token stayed
/// valid 845 s or more, and RBAC revocation took effect non-monotonically
/// after 304-444 s. No combination of them, and no elapsed time, is proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NonFenceEvidence {
    StoppedStatus,
    ExecutionDeleted,
    PodDeleted,
    IdentityDeleted,
    RoleDeleted,
    Elapsed(std::time::Duration),
}

impl ActuatorStopped {
    /// Always refuses `actuator_fence_unproven`: a takeover is fenced by
    /// the journal's generation, never by platform state or elapsed time.
    pub(super) fn from_evidence(
        _owner: &Fence,
        _evidence: &[NonFenceEvidence],
    ) -> Result<Self, ApiError> {
        Err(fence_unproven())
    }
}

#[cfg(test)]
impl ActuatorStopped {
    /// `attempt` proven stopped while holding fence generation `fence`.
    pub(super) fn proven_for_test(attempt: &str, fence: u64) -> Self {
        Self {
            attempt: attempt.to_owned(),
            fence,
        }
    }
}

#[cfg(test)]
impl Operations {
    /// `attempt`'s fence at the journal's current generation: the one its
    /// owner holds, or a non-owner's at the same generation.
    pub(super) fn fence_now(&self, operation_id: &str, attempt: &str) -> Fence {
        Fence {
            attempt: attempt.to_owned(),
            epoch: self.journal(operation_id).unwrap().fence,
        }
    }
}

// ------------------------------------------------------------- terminal

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum TerminalOutcome {
    Succeeded {
        receipt: Receipt,
    },
    Cancelled,
    /// EPIC-004 ITEM-011: a `retire` operation removed the route and
    /// stopped the tenant's apps. Data is always retained.
    Retired,
    /// DD-009 decision 28: a headless transfer (T moved a record with no
    /// head) of a never-routed tenant ended once T landed.
    /// `transfer_receipt` is the SHA-256 of the exact sealed
    /// `TransferPrepared` bytes of its phase two, read fresh when the
    /// outcome is sealed and read again when the slot is released. Older
    /// binaries refuse this record (an unknown variant), which fails
    /// closed: every control-state reader must be upgraded before any
    /// managed lifecycle record exists.
    Transferred {
        transfer_receipt: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Terminal {
    pub(super) schema: String,
    pub(super) operation_id: String,
    pub(super) tenant_id: String,
    pub(super) request_digest: String,
    pub(super) outcome: TerminalOutcome,
    pub(super) sealed_unix_ms: u64,
}

/// A terminal record known to be durably stored, with the digest of its
/// stored bytes. Only `Operations::seal` creates one.
#[derive(Clone, Debug)]
pub(super) struct Sealed {
    operation_id: String,
    tenant_id: String,
    digest: String,
    outcome: TerminalOutcome,
}

impl Sealed {
    pub(super) fn operation_id(&self) -> &str {
        &self.operation_id
    }
    pub(super) fn tenant_id(&self) -> &str {
        &self.tenant_id
    }
    pub(super) fn digest(&self) -> &str {
        &self.digest
    }
    pub(super) fn outcome(&self) -> &TerminalOutcome {
        &self.outcome
    }
}

// ----------------------------------------------------------- operations

const INDETERMINATE: &str = "operation_indeterminate";

/// Whether `error` leaves an outcome unknown: an operation-store write that
/// may have landed, or a cloud action that may have taken effect. Such an
/// error must be reconciled, never read as a refusal.
pub(super) fn outcome_unknown(error: &ApiError) -> bool {
    matches!(error.code, INDETERMINATE | aca::OUTCOME_UNKNOWN)
}

fn indeterminate() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        INDETERMINATE,
        "operation write outcome is unknown; retry with the same idempotency key or operation ID",
    )
}

fn unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "operation_store_unavailable",
        "operation store could not be reached",
    )
}

fn state_invalid() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "operation_state_invalid",
        "stored operation state is invalid",
    )
}

fn conflict(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn ended() -> ApiError {
    conflict("operation_terminal", "the operation has already ended")
}

/// Whether this payload would run readers, which pin sets (ITEM-008).
fn pins_sets(payload: &Payload) -> bool {
    matches!(
        payload,
        Payload::SetReaders {
            fleet: Fleet::Present { .. },
            ..
        }
    )
}

/// ITEM-008: reader fleets remain denied until production pin-scope proofs
/// and effective grant and mount enforcement are qualified. Isolated reader
/// pin objects and an opt-in runtime path exist, but their scope proofs are
/// test-only; the legacy record-pin path remains the default.
fn pin_scope_unproven() -> ApiError {
    conflict(
        "pin_scope_unproven",
        "reader fleets are denied: isolated reader-pin objects and an opt-in runtime path exist, but production pin-scope proofs and effective grant and mount enforcement are not qualified (ITEM-008); cancel to release the reservation",
    )
}

fn not_owner() -> ApiError {
    conflict(
        "actuator_not_owner",
        "another actuator attempt owns this operation",
    )
}

fn fence_unproven() -> ApiError {
    conflict(
        "actuator_fence_unproven",
        "the current actuator attempt is not proven stopped",
    )
}

fn fence_stale() -> ApiError {
    conflict(
        "actuator_fence_stale",
        "the actuator's fence generation was superseded",
    )
}

fn rolled_back() -> ApiError {
    conflict(
        "operation_journal_rolled_back",
        "the operation journal is older than its fence high-water mark; it was restored or rolled back and is refused",
    )
}

/// Review R1: checks a journal read against the fence high-water `mark`.
/// A caller presenting an epoch below the mark is stale whatever the
/// journal says; otherwise a journal fence below the mark is a rollback.
fn current(journal: &Journal, mark: u64, epoch: Option<u64>) -> Result<(), ApiError> {
    if epoch.is_some_and(|epoch| epoch < mark) {
        return Err(fence_stale());
    }
    if journal.fence < mark {
        return Err(rolled_back());
    }
    Ok(())
}

/// The journal is owned by `attempt` and, for a fenced caller, still at
/// its fence generation `epoch`. A superseded generation is refused first,
/// whoever owns the journal now. An operation its transfer suffix owns is
/// owned by no generic caller (`operation_suffix_only`, ruling D1).
fn owned(journal: &Journal, attempt: &str, epoch: Option<u64>) -> Result<(), ApiError> {
    if journal.suffix.is_some() {
        return Err(suffix_only());
    }
    if epoch.is_some_and(|epoch| epoch != journal.fence) {
        return Err(fence_stale());
    }
    if journal.attempt.as_deref() != Some(attempt) {
        return Err(not_owner());
    }
    Ok(())
}

/// DD-009 slice E (ruling D1): a generic claim, journal change or seal of
/// an operation its transfer suffix owns. Only the suffix's own methods
/// act on it.
fn suffix_only() -> ApiError {
    conflict(
        "operation_suffix_only",
        "the operation is owned by its transfer suffix (T landed), and only the suffix's own steps may claim, change or seal it",
    )
}

fn step_conflict() -> ApiError {
    conflict(
        "operation_step_conflict",
        "the step does not exist or already settled differently",
    )
}

#[cfg(test)]
thread_local! {
    /// The step [`on_journal_checked_for_test`] armed on this thread.
    static JOURNAL_CHECKED: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `step` once, on this thread, in the next
/// [`Operations::update_journal_at`] attempt after its final checks (the
/// fenced read and `change`) and before its write: a takeover landing
/// between the two, deterministically (DD-009 E7 item 9, ruling 1).
#[cfg(test)]
fn on_journal_checked_for_test(step: Option<Box<dyn FnMut()>>) {
    JOURNAL_CHECKED.set(step);
}

#[cfg(test)]
fn journal_checked_for_test() {
    if let Some(mut step) = JOURNAL_CHECKED.take() {
        step();
    }
}

/// Durable operation records under `{prefix}/`.
#[derive(Clone)]
pub(super) struct Operations {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

pub(super) struct OperationCursor {
    marker: Option<String>,
    after: String,
}

impl OperationCursor {
    pub(super) fn parse(value: &str) -> Result<Self, ()> {
        if is_hex(value, 32) {
            return Ok(Self {
                marker: None,
                after: value.to_owned(),
            });
        }
        if value.len() > MAX_OPERATION_CURSOR_LENGTH {
            return Err(());
        }
        let body = value.strip_prefix("v1.").ok_or(())?;
        let (encoded_marker, after) = body.split_once('.').ok_or(())?;
        if !is_hex(after, 32) {
            return Err(());
        }
        let marker = if encoded_marker.is_empty() {
            None
        } else {
            Some(
                String::from_utf8(
                    BASE64_URL_SAFE_NO_PAD
                        .decode(encoded_marker)
                        .map_err(|_| ())?,
                )
                .map_err(|_| ())?,
            )
        };
        if marker.as_deref().is_some_and(str::is_empty) {
            return Err(());
        }
        Ok(Self {
            marker,
            after: after.to_owned(),
        })
    }

    fn encode(marker: Option<&str>, after: &str) -> String {
        let marker = marker.map_or_else(String::new, |marker| {
            BASE64_URL_SAFE_NO_PAD.encode(marker.as_bytes())
        });
        format!("v1.{marker}.{after}")
    }
}

#[derive(Debug)]
pub(super) struct OperationIdPage {
    pub ids: Vec<String>,
    pub next_after: Option<String>,
}

impl Operations {
    pub(super) fn new(store: Arc<dyn ObjectStore>, prefix: impl Into<String>) -> Self {
        Self {
            store,
            prefix: prefix.into(),
        }
    }

    fn name(&self, operation_id: &str, file: &str) -> String {
        format!("{}/operations/{operation_id}/{file}", self.prefix)
    }

    fn content_name(&self, digest: &str) -> String {
        format!("{}/contents/{digest}", self.prefix)
    }

    /// The object, or None when it does not exist.
    fn get(&self, name: &str) -> Result<Option<(Vec<u8>, String)>, ApiError> {
        match self.store.get(name, MAX_BYTES) {
            Ok(blob) => Ok(Some((blob.bytes, blob.etag))),
            Err(StoreError::NotFound) => Ok(None),
            Err(StoreError::TooLarge) => Err(state_invalid()),
            Err(_) => Err(unavailable()),
        }
    }

    fn parse<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<T, ApiError> {
        serde_json::from_slice(bytes).map_err(|_| state_invalid())
    }

    /// Create-only write. `Ok(true)`: written by this call; `Ok(false)`: an
    /// object already exists (written by someone, possibly an earlier
    /// ambiguous attempt); the caller reads it back.
    fn create(&self, name: &str, bytes: &[u8]) -> Result<bool, ApiError> {
        Ok(self.create_version(name, bytes)?.is_some())
    }

    /// Only a direct create response supplies the version this caller wrote.
    /// A successful read after an ambiguous write never conveys that right.
    fn create_version(&self, name: &str, bytes: &[u8]) -> Result<Option<String>, ApiError> {
        match self.store.put(name, bytes, Cond::Create) {
            Ok(version) => Ok(Some(version)),
            Err(StoreError::Conflict) => Ok(None),
            Err(StoreError::Unknown(_)) => match self.get(name)? {
                Some(_) => Ok(None),
                None => Err(indeterminate()),
            },
            Err(_) => Err(unavailable()),
        }
    }

    pub(super) fn operation_id(principal: &str, key: &str) -> String {
        sha256_hex(format!("{SCHEMA}\0{principal}\0{key}").as_bytes())[..32].to_owned()
    }

    /// ITEM-001: accepts or reconciles the operation for `(principal, key)`.
    /// `contents` must be exactly the content the payload references.
    #[cfg(test)]
    fn accept(
        &self,
        principal: &str,
        key: &str,
        payload: &Payload,
        contents: &[Vec<u8>],
        now: u64,
    ) -> Result<Accepted, ApiError> {
        self.accept_with_custody(
            (principal, key),
            payload,
            contents,
            now,
            |_| Ok(()),
            |_, _| Ok(()),
        )
    }

    fn accept_with_custody(
        &self,
        (principal, key): (&str, &str),
        payload: &Payload,
        contents: &[Vec<u8>],
        now: u64,
        require_custody: impl FnOnce(Option<&aca::Profile>) -> Result<(), ApiError>,
        reserve_keys: impl FnOnce(&str, &str) -> Result<(), ApiError>,
    ) -> Result<Accepted, ApiError> {
        if !text(principal) || !text(key) || key.len() > 256 {
            return Err(invalid("principal and idempotency key are required"));
        }
        payload.validate()?;
        let mut supplied = BTreeMap::new();
        for content in contents {
            if content.len() as u64 > MAX_BYTES {
                return Err(invalid("referenced content is too large"));
            }
            if supplied.insert(sha256_hex(content), content).is_some() {
                return Err(invalid("referenced content is duplicated"));
            }
        }
        let mut references: Vec<String> = payload
            .references()
            .into_iter()
            .map(str::to_owned)
            .collect();
        references.sort();
        references.dedup();
        if !supplied.keys().eq(references.iter()) {
            return Err(invalid(
                "supplied content must match the referenced digests exactly",
            ));
        }
        let operation_id = Self::operation_id(principal, key);
        let request_digest = sha256_hex(&serde_json::to_vec(payload).map_err(|_| state_invalid())?);
        let name = self.name(&operation_id, "intent.json");
        let check = |stored: Intent| {
            if stored.principal != principal || stored.request_digest != request_digest {
                return Err(conflict(
                    "operation_request_conflict",
                    "the idempotency key was already used for a different request",
                ));
            }
            if stored.schema != SCHEMA
                || stored.operation_id != operation_id
                || stored.idempotency_key_digest != sha256_hex(key.as_bytes())
                || stored.payload != *payload
                || !is_hex(&stored.tenant_id, 32)
                || payload.tenant_id().is_some_and(|id| id != stored.tenant_id)
                || stored.contents.iter().ne(supplied.keys())
            {
                return Err(state_invalid());
            }
            Ok(stored)
        };
        if let Some((bytes, _)) = self.get(&name)? {
            let intent = check(Self::parse(&bytes)?)?;
            if let Payload::Create { writer_profile, .. } = payload
                && aca::encrypted_retry(supplied[writer_profile])?
            {
                require_custody(None)?;
            }
            // A retry or restart completes (or exactly re-reads) the binding.
            archive_target::bind(self, &intent)?;
            return Ok(Accepted {
                intent,
                duplicate: true,
                created_here: false,
            });
        }
        if let Payload::Create {
            archive_target: Some(target),
            ..
        } = payload
            && target
                .writer_identities
                .iter()
                .any(reader_inputs::Identity::nil_client)
        {
            return Err(invalid(NIL_CLIENT_ID));
        }
        if let Payload::Create {
            writer_profile,
            initialization,
            ..
        } = payload
        {
            let profile = aca::Profile::validate_submission(
                payload,
                &operation_id,
                supplied[writer_profile].as_slice(),
                supplied[initialization].as_slice(),
            )?;
            archive_target::check_submission(payload, supplied[writer_profile].as_slice())?;
            archive_target::check_link(self, payload, &operation_id)?;
            if profile.seed_key_version().is_some() {
                require_custody(Some(&profile))?;
            }
        }
        // Only a fully validated new submission can claim request keys.
        reserve_keys(&operation_id, &request_digest)?;
        for (digest, content) in &supplied {
            let content_name = self.content_name(digest);
            if !self.create(&content_name, content)? {
                let stored = self.get(&content_name)?.ok_or_else(indeterminate)?;
                if sha256_hex(&stored.0) != **digest {
                    return Err(ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "operation_input_unavailable",
                        "retained operation content is corrupt",
                    ));
                }
            }
        }
        let tenant_id = match payload.tenant_id() {
            Some(id) => id.to_owned(),
            None => {
                let mut bytes = [0u8; 16];
                getrandom::fill(&mut bytes).map_err(|_| unavailable())?;
                hex(&bytes)
            }
        };
        let intent = Intent {
            schema: SCHEMA.to_owned(),
            operation_id: operation_id.clone(),
            principal: principal.to_owned(),
            idempotency_key_digest: sha256_hex(key.as_bytes()),
            request_digest: request_digest.clone(),
            tenant_id,
            payload: payload.clone(),
            contents: references,
            created_unix_ms: now,
        };
        let bytes = serde_json::to_vec(&intent).map_err(|_| state_invalid())?;
        if self.create(&name, &bytes)? {
            archive_target::bind(self, &intent)?;
            return Ok(Accepted {
                intent,
                duplicate: false,
                created_here: true,
            });
        }
        let (stored, _) = self.get(&name)?.ok_or_else(indeterminate)?;
        let stored = check(Self::parse(&stored)?)?;
        archive_target::bind(self, &stored)?;
        Ok(Accepted {
            duplicate: stored != intent,
            intent: stored,
            created_here: false,
        })
    }

    fn read_intent(&self, operation_id: &str) -> Result<Option<Intent>, ApiError> {
        let Some((bytes, _)) = self.get(&self.name(operation_id, "intent.json"))? else {
            return Ok(None);
        };
        let intent: Intent = Self::parse(&bytes)?;
        if intent.schema != SCHEMA || intent.operation_id != operation_id {
            return Err(state_invalid());
        }
        Ok(Some(intent))
    }

    /// The intent and its verified retained content, from the ID alone.
    pub(super) fn load(&self, operation_id: &str) -> Result<Loaded, ApiError> {
        let intent = self.read_intent(operation_id)?.ok_or_else(|| {
            ApiError::new(
                StatusCode::NOT_FOUND,
                "operation_not_found",
                "no such operation",
            )
        })?;
        let mut contents = BTreeMap::new();
        for digest in &intent.contents {
            let content = self
                .get(&self.content_name(digest))
                .ok()
                .flatten()
                .map(|(bytes, _)| bytes)
                .filter(|bytes| sha256_hex(bytes) == *digest)
                .ok_or_else(|| {
                    ApiError::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "operation_input_unavailable",
                        "retained operation content is missing or corrupt",
                    )
                })?;
            contents.insert(digest.clone(), content);
        }
        Ok(Loaded { intent, contents })
    }

    /// ITEM-023: up to `count` operation IDs above the cursor, ascending.
    /// The cursor stores the backend's marker from the start of the object
    /// page containing the last returned operation, so a partially consumed
    /// page can be safely revisited without synthesizing a backend marker.
    pub(super) fn ids(
        &self,
        cursor: Option<&OperationCursor>,
        count: usize,
    ) -> Result<OperationIdPage, ApiError> {
        let root = format!("{}/operations/", self.prefix);
        let mut marker = cursor.and_then(|cursor| cursor.marker.clone());
        let mut after = cursor.map(|cursor| cursor.after.as_str());
        let mut ids = Vec::with_capacity(count.min(OPERATION_LIST_OBJECTS));
        let mut last_name: Option<String> = None;
        let mut markers = BTreeSet::new();
        if let Some(marker) = &marker {
            markers.insert(marker.clone());
        }
        let mut scanned = 0usize;
        for _ in 0..OPERATION_LIST_MAX_PAGES {
            let page_marker = marker.clone();
            let page = self
                .store
                .list_page(&root, marker.as_deref(), OPERATION_LIST_OBJECTS)
                .map_err(|_| unavailable())?;
            scanned = scanned.saturating_add(page.names.len());
            if scanned > OPERATION_LIST_MAX_OBJECTS {
                return Err(unavailable());
            }
            for name in page.names {
                if last_name
                    .as_deref()
                    .is_some_and(|previous| name.as_str() <= previous)
                {
                    return Err(unavailable());
                }
                last_name = Some(name.clone());
                let Some(id) = name
                    .strip_prefix(&root)
                    .and_then(|tail| tail.strip_suffix("/intent.json"))
                    .filter(|id| is_hex(id, 32))
                else {
                    continue;
                };
                if after.is_some_and(|after| id <= after) {
                    continue;
                }
                if ids.last().is_some_and(|previous| previous == id) {
                    continue;
                }
                ids.push(id.to_owned());
                after = ids.last().map(String::as_str);
                if ids.len() > count {
                    ids.truncate(count);
                    let last = ids.last().expect("count is nonzero").clone();
                    return Ok(OperationIdPage {
                        ids,
                        next_after: Some(OperationCursor::encode(page_marker.as_deref(), &last)),
                    });
                }
            }
            match page.next_marker {
                None => {
                    return Ok(OperationIdPage {
                        ids,
                        next_after: None,
                    });
                }
                Some(next) if !markers.insert(next.clone()) => return Err(unavailable()),
                Some(next) => marker = Some(next),
            }
        }
        Err(unavailable())
    }

    // ------------------------------------------------------- journal

    fn read_journal(&self, operation_id: &str) -> Result<(Journal, Option<String>), ApiError> {
        self.read_journal_at(operation_id, None)
    }

    /// The journal, refused if it is older than the fence high-water mark
    /// (review R1). `epoch` is a fenced caller's generation: below the mark
    /// it is refused `actuator_fence_stale` first. The mark is read first: a
    /// claim raises it only after its journal write, so a journal read after
    /// it is never below it unless the journal was restored. (Read after the
    /// journal, a claim landing between the two reads looked like one.)
    fn read_journal_at(
        &self,
        operation_id: &str,
        epoch: Option<u64>,
    ) -> Result<(Journal, Option<String>), ApiError> {
        let (mark, _) = self.read_mark(operation_id)?;
        let (journal, etag) = match self.get(&self.name(operation_id, "journal.json"))? {
            Some((bytes, etag)) => {
                let journal: Journal = Self::parse(&bytes)?;
                if journal.schema != SCHEMA || journal.operation_id != operation_id {
                    return Err(state_invalid());
                }
                (journal, Some(etag))
            }
            None => (
                Journal {
                    schema: SCHEMA.to_owned(),
                    operation_id: operation_id.to_owned(),
                    generation: 0,
                    attempt: None,
                    fence: 0,
                    steps: Vec::new(),
                    closed: false,
                    bootstrap_excluded: false,
                    suffix: None,
                },
                None,
            ),
        };
        current(&journal, mark, epoch)?;
        Ok((journal, etag))
    }

    /// The fence high-water mark (0 when absent) and its ETag.
    fn read_mark(&self, operation_id: &str) -> Result<(u64, Option<String>), ApiError> {
        match self.get(&self.name(operation_id, "fence.json"))? {
            Some((bytes, etag)) => {
                let mark: FenceMark = Self::parse(&bytes)?;
                if mark.schema != SCHEMA || mark.operation_id != operation_id {
                    return Err(state_invalid());
                }
                Ok((mark.fence, Some(etag)))
            }
            None => Ok((0, None)),
        }
    }

    /// Raises the fence high-water mark to at least `fence`; it never
    /// lowers. An unknown write outcome is read back on the next attempt.
    fn raise_mark(&self, operation_id: &str, fence: u64) -> Result<(), ApiError> {
        let name = self.name(operation_id, "fence.json");
        for _ in 0..CAS_ATTEMPTS {
            let (mark, etag) = self.read_mark(operation_id)?;
            if mark >= fence {
                return Ok(());
            }
            let bytes = serde_json::to_vec(&FenceMark {
                schema: SCHEMA.to_owned(),
                operation_id: operation_id.to_owned(),
                fence,
            })
            .map_err(|_| state_invalid())?;
            let cond = match &etag {
                Some(etag) => Cond::Match(etag),
                None => Cond::Create,
            };
            match self.store.put(&name, &bytes, cond) {
                Ok(_) => return Ok(()),
                Err(StoreError::Conflict | StoreError::Unknown(_)) => continue,
                Err(_) => return Err(unavailable()),
            }
        }
        Err(indeterminate())
    }

    pub(super) fn journal(&self, operation_id: &str) -> Result<Journal, ApiError> {
        Ok(self.read_journal(operation_id)?.0)
    }

    /// One journal CAS. `change` returns the next journal (or None: nothing
    /// to write) plus its result. An unknown write outcome is reported; the
    /// caller retries the same call, which reads back first.
    fn update_journal<R>(
        &self,
        operation_id: &str,
        change: impl FnMut(&Journal) -> Result<(Option<Journal>, R), ApiError>,
    ) -> Result<R, ApiError> {
        self.update_journal_at(operation_id, None, change)
    }

    /// [`Self::update_journal`] for a fenced caller at generation `epoch`
    /// (see [`Self::read_journal_at`]).
    fn update_journal_at<R>(
        &self,
        operation_id: &str,
        epoch: Option<u64>,
        mut change: impl FnMut(&Journal) -> Result<(Option<Journal>, R), ApiError>,
    ) -> Result<R, ApiError> {
        let name = self.name(operation_id, "journal.json");
        for _ in 0..CAS_ATTEMPTS {
            let (current, etag) = self.read_journal_at(operation_id, epoch)?;
            let (next, result) = change(&current)?;
            let Some(mut next) = next else {
                return Ok(result);
            };
            next.generation = current.generation + 1;
            let bytes = serde_json::to_vec(&next).map_err(|_| state_invalid())?;
            let cond = match &etag {
                Some(etag) => Cond::Match(etag),
                None => Cond::Create,
            };
            #[cfg(test)]
            journal_checked_for_test();
            match self.store.put(&name, &bytes, cond) {
                Ok(_) => return Ok(result),
                Err(StoreError::Conflict) => continue,
                Err(StoreError::Unknown(_)) => return Err(indeterminate()),
                Err(_) => return Err(unavailable()),
            }
        }
        Err(conflict(
            "operation_journal_conflict",
            "the operation journal is changing too often; retry later",
        ))
    }

    /// Claims the operation for actuator `attempt` and returns the fence it
    /// holds. A first claim is free; replacing another attempt needs proof
    /// that it stopped at the journal's current fence generation. Every
    /// change of owner raises the generation, which fences the former
    /// owner's later journal mutations whatever its identity or token. The
    /// fence high-water mark is raised after the journal write (review R1);
    /// if that fails the claim reports an error and a retry by the same
    /// attempt raises it without changing the journal. An operation its
    /// transfer suffix owns is never claimed here, by its owner or with a
    /// proof (`operation_suffix_only`, ruling D1): only the suffix's own
    /// claim takes it over.
    pub(super) fn claim(
        &self,
        operation_id: &str,
        attempt: &str,
        prior: Option<&ActuatorStopped>,
    ) -> Result<Fence, ApiError> {
        if !text(attempt) || attempt.len() > 128 {
            return Err(invalid("actuator attempt is invalid"));
        }
        let fence = |epoch| Fence {
            attempt: attempt.to_owned(),
            epoch,
        };
        let held =
            self.update_journal(operation_id, |journal| match journal.attempt.as_deref() {
                _ if journal.suffix.is_some() => Err(suffix_only()),
                Some(owner) if owner == attempt => Ok((None, fence(journal.claim_epoch(attempt)))),
                Some(owner)
                    if prior.is_none_or(|proof| {
                        proof.attempt != owner || proof.fence != journal.fence
                    }) =>
                {
                    Err(fence_unproven())
                }
                _ => {
                    let epoch = journal.claim_epoch(attempt);
                    let mut next = journal.clone();
                    next.attempt = Some(attempt.to_owned());
                    next.fence = epoch;
                    Ok((Some(next), fence(epoch)))
                }
            })?;
        self.raise_mark(operation_id, held.epoch)?;
        Ok(held)
    }

    /// The operation is open and still held by `fence`: refused
    /// `actuator_fence_stale` once another attempt took it over. A read,
    /// not a conditional write: it admits a write that follows it, so it
    /// fences only create-only effects that a superseded attempt could not
    /// change afterwards (its owner may still race it between the check and
    /// the write); journal mutations stay fenced by their own compare-and-
    /// swap ([`Self::record_fenced`]).
    pub(super) fn holds(&self, operation_id: &str, fence: &Fence) -> Result<(), ApiError> {
        let (journal, _) = self.read_journal_at(operation_id, Some(fence.epoch))?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))
    }

    /// Records `action` before dispatch (ITEM-003), checking ownership by
    /// attempt only. Actuators use [`Self::record_fenced`].
    pub(super) fn record(
        &self,
        operation_id: &str,
        attempt: &str,
        action: &Action,
    ) -> Result<Decision, ApiError> {
        self.record_at(operation_id, attempt, None, action)
    }

    /// [`Self::record`] refused `actuator_fence_stale` once `fence` was
    /// superseded.
    pub(super) fn record_fenced(
        &self,
        operation_id: &str,
        fence: &Fence,
        action: &Action,
    ) -> Result<Decision, ApiError> {
        self.record_at(operation_id, &fence.attempt, Some(fence.epoch), action)
    }

    fn record_at(
        &self,
        operation_id: &str,
        attempt: &str,
        epoch: Option<u64>,
        action: &Action,
    ) -> Result<Decision, ApiError> {
        if !text(&action.resource)
            || !text(&action.operation)
            || !is_hex(&action.request_digest, 64)
        {
            return Err(invalid("action fields are invalid"));
        }
        self.update_journal_at(operation_id, epoch, |journal| {
            if journal.closed {
                return Err(ended());
            }
            owned(journal, attempt, epoch)?;
            seed::custody::first_writer::check_fence(journal, action, epoch, None)?;
            if let Some(step) = journal
                .steps
                .iter()
                .find(|step| step.outcome == StepOutcome::Uncertain {})
            {
                return if step.action == *action {
                    Ok((None, Decision::Reconcile(step.sequence)))
                } else {
                    Err(conflict(
                        "prior_action_unknown",
                        "an earlier action's outcome is unknown; reconcile it first",
                    ))
                };
            }
            if let Some(step) = journal.steps.iter().rev().find(|s| s.action == *action) {
                return Ok((None, Decision::Settled(step.sequence)));
            }
            // Select the first writer once, in the same CAS as the action.
            // A stale installer cannot append after bootstrap (or vice versa).
            seed::custody::first_writer::check_action(journal, action)?;
            // A bound name is created at most once per operation: a stale or
            // changed profile (or a create after a delete) must never PUT a
            // name that a different request already addressed.
            if aca::is_create(&action.operation)
                && journal.steps.iter().any(|s| {
                    s.action.resource == action.resource && aca::is_create(&s.action.operation)
                })
            {
                return Err(conflict(
                    "create_name_spent",
                    "this resource name was already created by this operation",
                ));
            }
            let sequence = journal.steps.len() as u64 + 1;
            let mut next = journal.clone();
            next.steps.push(Step {
                sequence,
                attempt: attempt.to_owned(),
                action: action.clone(),
                outcome: StepOutcome::Uncertain {},
                arm_operation: None,
            });
            Ok((Some(next), Decision::Dispatch(sequence)))
        })
    }

    /// ITEM-009: persists the cloud operation ID a dispatch of step
    /// `sequence` returned. Idempotent; a different ID is refused.
    pub(super) fn observe(
        &self,
        operation_id: &str,
        attempt: &str,
        sequence: u64,
        arm_operation: &str,
    ) -> Result<(), ApiError> {
        self.observe_at(operation_id, attempt, None, sequence, arm_operation)
    }

    /// [`Self::observe`] refused `actuator_fence_stale` once `fence` was
    /// superseded.
    pub(super) fn observe_fenced(
        &self,
        operation_id: &str,
        fence: &Fence,
        sequence: u64,
        arm_operation: &str,
    ) -> Result<(), ApiError> {
        self.observe_at(
            operation_id,
            &fence.attempt,
            Some(fence.epoch),
            sequence,
            arm_operation,
        )
    }

    fn observe_at(
        &self,
        operation_id: &str,
        attempt: &str,
        epoch: Option<u64>,
        sequence: u64,
        arm_operation: &str,
    ) -> Result<(), ApiError> {
        if !text(arm_operation) {
            return Err(invalid("cloud operation ID is invalid"));
        }
        self.update_journal_at(operation_id, epoch, |journal| {
            owned(journal, attempt, epoch)?;
            let index = journal
                .steps
                .iter()
                .position(|step| step.sequence == sequence)
                .ok_or_else(step_conflict)?;
            match journal.steps[index].arm_operation.as_deref() {
                Some(same) if same == arm_operation => Ok((None, ())),
                Some(_) => Err(step_conflict()),
                None if journal.steps[index].outcome != StepOutcome::Uncertain {} => {
                    Err(step_conflict())
                }
                None => {
                    let mut next = journal.clone();
                    next.steps[index].arm_operation = Some(arm_operation.to_owned());
                    Ok((Some(next), ()))
                }
            }
        })
    }

    /// Settles step `sequence` from an observed result. Idempotent for the
    /// same observation; a settled step never changes.
    pub(super) fn settle(
        &self,
        operation_id: &str,
        attempt: &str,
        sequence: u64,
        observed: &str,
    ) -> Result<(), ApiError> {
        self.settle_at(operation_id, attempt, None, sequence, observed)
    }

    /// [`Self::settle`] refused `actuator_fence_stale` once `fence` was
    /// superseded.
    pub(super) fn settle_fenced(
        &self,
        operation_id: &str,
        fence: &Fence,
        sequence: u64,
        observed: &str,
    ) -> Result<(), ApiError> {
        self.settle_at(
            operation_id,
            &fence.attempt,
            Some(fence.epoch),
            sequence,
            observed,
        )
    }

    fn settle_at(
        &self,
        operation_id: &str,
        attempt: &str,
        epoch: Option<u64>,
        sequence: u64,
        observed: &str,
    ) -> Result<(), ApiError> {
        if !text(observed) {
            return Err(invalid("observed result is invalid"));
        }
        self.update_journal_at(operation_id, epoch, |journal| {
            owned(journal, attempt, epoch)?;
            let index = journal
                .steps
                .iter()
                .position(|step| step.sequence == sequence)
                .ok_or_else(step_conflict)?;
            seed::custody::first_writer::check_fence(
                journal,
                &journal.steps[index].action,
                epoch,
                Some(observed),
            )?;
            match &journal.steps[index].outcome {
                StepOutcome::Settled { observed: same } if same == observed => Ok((None, ())),
                StepOutcome::Settled { .. } => Err(step_conflict()),
                StepOutcome::Uncertain {} => {
                    let mut next = journal.clone();
                    next.steps[index].outcome = StepOutcome::Settled {
                        observed: observed.to_owned(),
                    };
                    Ok((Some(next), ()))
                }
            }
        })
    }

    // ------------------------------------------------------ terminal

    pub(super) fn terminal(&self, operation_id: &str) -> Result<Option<Terminal>, ApiError> {
        Ok(self
            .read_terminal(operation_id)?
            .map(|(terminal, _)| terminal))
    }

    fn read_terminal(&self, operation_id: &str) -> Result<Option<(Terminal, String)>, ApiError> {
        let Some((bytes, _)) = self.get(&self.name(operation_id, "terminal.json"))? else {
            return Ok(None);
        };
        let terminal: Terminal = Self::parse(&bytes)?;
        if terminal.schema != SCHEMA || terminal.operation_id != operation_id {
            return Err(state_invalid());
        }
        Ok(Some((terminal, sha256_hex(&bytes))))
    }

    /// Seals the terminal record once from the published lifecycle slot.
    fn seal(&self, intent: &Intent, snapshot: &Snapshot, now: u64) -> Result<Sealed, ApiError> {
        // DD-009 slice E (E0 review A2): a transfer its suffix owns is
        // sealed, and its terminal replayed, by the suffix alone
        // (`suffix_seal`), so its release runs D8's guard step. The generic
        // seal refuses it first: before replaying a stored terminal and
        // before deriving an outcome, whatever the slot, the route or the
        // suffix's own state (closed or not). A journal that cannot be read
        // refuses with its read error. Other kinds keep their order, and the
        // closing compare-and-swap below checks again.
        if intent.kind() == Kind::Transfer && self.journal(&intent.operation_id)?.suffix.is_some() {
            return Err(suffix_only());
        }
        let sealed = |(terminal, digest): (Terminal, String)| {
            if terminal.tenant_id != intent.tenant_id
                || terminal.request_digest != intent.request_digest
            {
                return Err(state_invalid());
            }
            Ok(Sealed {
                operation_id: terminal.operation_id,
                tenant_id: terminal.tenant_id,
                digest,
                outcome: terminal.outcome,
            })
        };
        if let Some(stored) = self.read_terminal(&intent.operation_id)? {
            return sealed(stored);
        }
        let not_terminal = || {
            conflict(
                "operation_not_terminal",
                "the operation has neither activated nor been cancelled",
            )
        };
        let outcome = match snapshot.lifecycle(&intent.tenant_id).map(|e| &e.slot) {
            Some(Slot::Reserved {
                operation_id,
                kind,
                receipt,
                cancellation_requested,
                ..
            }) if *operation_id == intent.operation_id => match receipt {
                Some(receipt) => TerminalOutcome::Succeeded {
                    receipt: receipt.clone(),
                },
                None if *cancellation_requested => TerminalOutcome::Cancelled,
                // ITEM-011: a retirement ends once its route is removed;
                // `aca::terminal_ready` below also requires the stop proof.
                None if *kind == Kind::Retire
                    && snapshot.record_for(&intent.tenant_id).is_none() =>
                {
                    TerminalOutcome::Retired
                }
                // DD-009 decision 28: a headless transfer (T moved a record
                // with no head) of an unrouted tenant ends once T landed,
                // read from its phase two now (`transfer::landed`). A
                // routed tenant's transfer, or one with a head, keeps its
                // slot for the suffix (slice E, decision 23(f)).
                None if *kind == Kind::Transfer
                    && snapshot.record_for(&intent.tenant_id).is_none() =>
                {
                    match transfer::landed(self, intent)? {
                        Some(landed) if landed.headless() => TerminalOutcome::Transferred {
                            transfer_receipt: landed.receipt().to_owned(),
                        },
                        _ => return Err(not_terminal()),
                    }
                }
                None => return Err(not_terminal()),
            },
            // EPIC-005: withdrawn before it ever reserved; it never acted.
            _ if snapshot.withdrawn(&intent.tenant_id, &intent.operation_id) => {
                TerminalOutcome::Cancelled
            }
            _ => return Err(not_terminal()),
        };
        // DD-009 decision 23(a): a transfer seals `Cancelled` only while
        // its phase two never dispatched T, read after its cancellation was
        // requested (or its withdrawal recorded), so no dispatch can follow
        // the read: nothing goes back past T (decision 13).
        if outcome == TerminalOutcome::Cancelled {
            transfer::check_cancellable(self, intent)?;
        }
        // Close the journal by CAS so no action can be recorded (and so
        // dispatched) between this check and the terminal write. A journal
        // its transfer suffix owns is sealed by the suffix alone (ruling
        // D1; slice E's transfer seal): this generic seal refuses it.
        self.update_journal(&intent.operation_id, |journal| {
            if journal.suffix.is_some() {
                return Err(suffix_only());
            }
            if journal
                .steps
                .iter()
                .any(|step| step.outcome == StepOutcome::Uncertain {})
            {
                return Err(conflict(
                    "cleanup_pending",
                    "a recorded side effect is unresolved; reconcile it before ending the operation",
                ));
            }
            // EPIC-004 ITEM-011: a cancel ends only once every app the
            // operation created is deleted. A writer key delivery's create
            // (key-only or a generated installer's), once its intent may
            // exist, may have created a live writer no action of this
            // operation can delete. An offline bootstrap can likewise
            // own a live authority even when its step is settled.
            if outcome == TerminalOutcome::Cancelled
                && seed::custody::first_writer::started(journal)
            {
                return Err(conflict(
                    "cleanup_pending",
                    "the encrypted seed bootstrap retains the create reservation and authority",
                ));
            }
            if outcome == TerminalOutcome::Cancelled
                && seed::custody::delivery::recorded(self, &intent.operation_id)?
            {
                return Err(conflict(
                    "cleanup_pending",
                    "a writer key delivery may have created a live writer this operation has no authority to delete; it is never cancelled",
                ));
            }
            aca::terminal_ready(journal, &intent.payload, &outcome)?;
            if journal.closed {
                return Ok((None, ()));
            }
            let mut next = journal.clone();
            next.closed = true;
            Ok((Some(next), ()))
        })?;
        let terminal = Terminal {
            schema: SCHEMA.to_owned(),
            operation_id: intent.operation_id.clone(),
            tenant_id: intent.tenant_id.clone(),
            request_digest: intent.request_digest.clone(),
            outcome,
            sealed_unix_ms: now,
        };
        let bytes = serde_json::to_vec(&terminal).map_err(|_| state_invalid())?;
        self.create(&self.name(&intent.operation_id, "terminal.json"), &bytes)?;
        let stored = self
            .read_terminal(&intent.operation_id)?
            .ok_or_else(indeterminate)?;
        if stored.0.outcome != terminal.outcome {
            return Err(conflict(
                "operation_terminal_conflict",
                "a different terminal record is already sealed",
            ));
        }
        sealed(stored)
    }

    /// Seals the terminal record, then releases the lifecycle slot. A
    /// withdrawn operation (EPIC-005) holds none: the slot stays as it is.
    /// DD-009 decision 28: a `Transferred` release reads T again on every
    /// compare-and-swap attempt ([`transfer::landed`]), never from the
    /// seal, and the slot must match it (`release_lifecycle`).
    pub(super) fn release(
        &self,
        objects: &Objects,
        intent: &Intent,
        now: u64,
    ) -> Result<Sealed, ApiError> {
        let (snapshot, _) = objects.read()?;
        let released = |snapshot: &Snapshot, sealed: &Sealed| {
            matches!(
                snapshot.lifecycle(&intent.tenant_id).map(|e| &e.slot),
                Some(Slot::Released { operation_id, terminal_digest })
                    if *operation_id == intent.operation_id && terminal_digest == sealed.digest()
            ) || (*sealed.outcome() == TerminalOutcome::Cancelled
                && snapshot.withdrawn(&intent.tenant_id, &intent.operation_id))
        };
        let sealed = self.seal(intent, &snapshot, now)?;
        lifecycle_cas(
            objects,
            now,
            |snapshot| released(snapshot, &sealed),
            |current| {
                let landed = match sealed.outcome() {
                    TerminalOutcome::Transferred { .. } => transfer::landed(self, intent)?,
                    _ => None,
                };
                current.release_lifecycle(&sealed, landed.as_ref(), now)
            },
        )?;
        Ok(sealed)
    }
}

// ------------------------------------------------------- lifecycle CAS

/// Runs one lifecycle transition through the control-state CAS. `done`
/// says whether the published state already reflects it: checked first (no
/// write), and after any failure by reading back, so a lost acknowledgement
/// is resolved even after later, unrelated generations.
fn lifecycle_cas(
    objects: &Objects,
    now: u64,
    done: impl Fn(&Snapshot) -> bool,
    change: impl FnMut(&Snapshot) -> Result<Snapshot, ApiError>,
) -> Result<Snapshot, ApiError> {
    lifecycle_cas_guarded(objects, now, done, change, || Ok(()))
}

/// [`lifecycle_cas`] whose every write attempt is guarded by `guard`
/// ([`Objects::update_guarded`]).
fn lifecycle_cas_guarded(
    objects: &Objects,
    now: u64,
    done: impl Fn(&Snapshot) -> bool,
    change: impl FnMut(&Snapshot) -> Result<Snapshot, ApiError>,
    guard: impl Fn() -> Result<(), ApiError>,
) -> Result<Snapshot, ApiError> {
    let (current, _) = objects.read()?;
    if done(&current) {
        return Ok(current);
    }
    match objects.update_guarded(now, change, guard) {
        Ok(next) => Ok(next),
        Err(error) => {
            if let Ok((current, _)) = objects.read()
                && done(&current)
            {
                return Ok(current);
            }
            Err(match error.code {
                "control_state_indeterminate" => indeterminate(),
                "control_state_conflict" => conflict(
                    "lifecycle_conflict",
                    "control state is changing too often; retry later",
                ),
                _ => error,
            })
        }
    }
}

fn holds<'a>(snapshot: &'a Snapshot, intent: &Intent) -> Option<&'a Slot> {
    snapshot
        .lifecycle(&intent.tenant_id)
        .map(|entry| &entry.slot)
        .filter(|slot| {
            matches!(slot, Slot::Reserved { operation_id, .. } if *operation_id == intent.operation_id)
        })
}

/// ITEM-002: reserves the tenant's slot for the operation, unbound to any
/// plan. An operation that has sealed its terminal record can never reserve
/// again. Test fixture only (R1): production reserves `create` with its
/// tenant metadata in `admin`, and every other kind only through
/// [`reserve_after`], bound to the predecessor and route its plan read.
#[cfg(test)]
pub(super) fn reserve(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    now: u64,
) -> Result<(), ApiError> {
    reserve_with(ops, objects, intent, now, |current| {
        current.reserve(
            &intent.tenant_id,
            &intent.operation_id,
            intent.kind(),
            &intent.request_digest,
        )
    })
}

/// EPIC-005: [`reserve`] bound, in the same CAS, to the released operation
/// (`released`: its ID and terminal digest) and route digest the
/// operation's plan was verified against. A stale plan takes no slot:
/// `lifecycle_anchor_changed`.
pub(super) fn reserve_after(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    released: (&str, &str),
    route: &str,
    now: u64,
) -> Result<(), ApiError> {
    reserve_with(ops, objects, intent, now, |current| {
        current.reserve_after(
            &intent.tenant_id,
            &intent.operation_id,
            intent.kind(),
            &intent.request_digest,
            released,
            route,
        )
    })
}

fn reserve_with(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    now: u64,
    change: impl FnMut(&Snapshot) -> Result<Snapshot, ApiError>,
) -> Result<(), ApiError> {
    if ops.read_terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    lifecycle_cas(
        objects,
        now,
        |snapshot| holds(snapshot, intent).is_some(),
        change,
    )
    .map(drop)
}

/// ITEM-003: requests cancellation. Linearized with `activate` and
/// [`reserve_after`] by the control-state CAS: exactly one of them wins.
/// EPIC-005: a reader change or retirement that holds no slot is withdrawn
/// in that same CAS (it can then never reserve); if its reservation wins,
/// the retried CAS cancels it through that reservation instead. DD-009
/// decision 23(a): so is a transfer, which reserves only when its verb
/// submits it.
pub(super) fn request_cancel(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    now: u64,
) -> Result<(), ApiError> {
    let withdrawable = matches!(
        intent.kind(),
        Kind::SetReaders | Kind::Retire | Kind::Transfer
    );
    // ITEM-013: read before the CAS; the journal only grows, and the
    // update step is recorded before it is sent, after the withdrawal.
    let (endpoint, dispatched) = match intent.kind() {
        Kind::SetReaders => {
            aca::reader_cancel_facts(&ops.journal(&intent.operation_id)?, &intent.payload)
        }
        // DD-009 slice E (E0 review A1): a transfer its suffix owns (T
        // landed) refuses cancellation, and nothing is written. This read
        // precedes the CAS, so it cannot exclude a suffix claimed between
        // the two: that flag is ruling D5's accepted residual. Only
        // settling and Pending follow it, the slot stays held, the flag is
        // never cleared, and the transfer is never sealed `Cancelled`
        // (decision 23(a)'s seal reads its phase two; E6's seal and E4's
        // route refuse a flagged slot).
        Kind::Transfer => {
            if ops.journal(&intent.operation_id)?.suffix.is_some() {
                return Err(suffix_only());
            }
            (None, false)
        }
        _ => (None, false),
    };
    lifecycle_cas(
        objects,
        now,
        |snapshot| {
            matches!(
                holds(snapshot, intent),
                Some(Slot::Reserved {
                    cancellation_requested: true,
                    ..
                })
            ) || (withdrawable && snapshot.withdrawn(&intent.tenant_id, &intent.operation_id))
        },
        |current| {
            if !withdrawable || holds(current, intent).is_some() {
                let cancelled = current.request_cancel_readers(
                    &intent.tenant_id,
                    &intent.operation_id,
                    now,
                    endpoint.as_deref(),
                    dispatched,
                )?;
                if matches!(&intent.payload, Payload::Create { archive_target: Some(target), .. }
                    if target.deployment_id.is_some())
                {
                    // Persist the choice even if the control write is lost.
                    // A retry can finish cancellation but cannot start E1.
                    ops.update_journal(&intent.operation_id, |journal| {
                        if seed::custody::first_writer::started(journal) {
                            return Err(conflict(
                                "cleanup_pending",
                                "the first writer bootstrap is irreversible; retain its reservation and reconcile it",
                            ));
                        }
                        if journal.bootstrap_excluded || journal.closed {
                            return Ok((None, ()));
                        }
                        let mut next = journal.clone();
                        next.bootstrap_excluded = true;
                        Ok((Some(next), ()))
                    })?;
                }
                return Ok(cancelled);
            }
            // Read after `current`: a slot is released only after its
            // holder sealed, so no terminal means this never held it.
            if ops.read_terminal(&intent.operation_id)?.is_some() {
                return Err(ended());
            }
            current.withdraw(&intent.tenant_id, &intent.operation_id)
        },
    )
    .map(drop)
}

/// Fixture setup for tests that start with an activated route.
#[cfg(test)]
fn activate(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    route: &Route,
    proof_digest: &str,
    now: u64,
) -> Result<Receipt, ApiError> {
    activate_checked(ops, objects, intent, route, proof_digest, now, |_| Ok(()))
}

/// The credential checks and the route/receipt write share a CAS generation.
fn activate_checked(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    route: &Route,
    proof_digest: &str,
    now: u64,
    mut validate: impl FnMut(&Snapshot) -> Result<(), ApiError>,
) -> Result<Receipt, ApiError> {
    if ops.read_terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let digest = control_state::route_digest(route);
    let receipt = |snapshot: &Snapshot| match holds(snapshot, intent) {
        Some(Slot::Reserved {
            receipt: Some(receipt),
            ..
        }) if receipt.route_digest == digest && receipt.proof_digest == proof_digest => {
            Some(receipt.clone())
        }
        _ => None,
    };
    let snapshot = lifecycle_cas(
        objects,
        now,
        |snapshot| receipt(snapshot).is_some(),
        |current| {
            validate(current)?;
            current.activate(&intent.tenant_id, &intent.operation_id, route, proof_digest)
        },
    )?;
    receipt(&snapshot).ok_or_else(indeterminate)
}

/// EPIC-005 ITEM-012/013: republishes the reserved route (`planned`) with
/// the reader endpoint `reader` as `target`, writer-only; with `proof`, the
/// receipt in the same generation. Already done when the route is `target`
/// (and, with `proof`, the held receipt is this one). A slot this operation
/// already released is not done here: the caller returns the sealed outcome.
#[allow(clippy::too_many_arguments)]
pub(super) fn publish_readers(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    planned: &str,
    target: &str,
    reader: Option<&str>,
    proof: Option<&str>,
    now: u64,
) -> Result<(), ApiError> {
    publish_readers_validated(
        ops,
        objects,
        intent,
        (planned, target),
        (reader, proof),
        now,
        || Ok(()),
    )
}

/// ITEM-022: [`publish_readers`] that calls `validate` in each CAS attempt
/// as its last local step before the conditional write: after that
/// attempt's control-state read (so after every terminal and control read
/// of the publication), the route change and the complete serialized next
/// snapshot ([`Objects::update_guarded`]); an error refuses that write and
/// the publication. Not called when the publication is already done. The
/// store call that follows it, up to its commit, is not covered.
pub(super) fn publish_readers_validated(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    (planned, target): (&str, &str),
    (reader, proof): (Option<&str>, Option<&str>),
    now: u64,
    validate: impl Fn() -> Result<(), ApiError>,
) -> Result<(), ApiError> {
    if ops.read_terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let done = |snapshot: &Snapshot| match (holds(snapshot, intent), proof) {
        (Some(Slot::Reserved { receipt, .. }), proof) => match (receipt, proof) {
            (Some(receipt), Some(proof)) => {
                receipt.route_digest == target && receipt.proof_digest == proof
            }
            (_, None) => {
                snapshot
                    .record_for(&intent.tenant_id)
                    .map(control_state::route_digest)
                    .as_deref()
                    == Some(target)
            }
            (None, Some(_)) => false,
        },
        _ => false,
    };
    lifecycle_cas_guarded(
        objects,
        now,
        done,
        |current| {
            current.readers_route(
                &intent.tenant_id,
                &intent.operation_id,
                planned,
                target,
                reader,
                proof,
            )
        },
        validate,
    )
    .map(drop)
}

/// EPIC-005 ITEM-013: withdraws the reader endpoint `endpoint` from the
/// reserved route `planned` before the reader app is updated in place
/// (`Snapshot::withdraw_reader`). Already done when this operation still
/// holds its unsealed reservation over the withdrawn route.
pub(super) fn withdraw_readers(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    planned: &str,
    endpoint: &str,
    now: u64,
) -> Result<(), ApiError> {
    if ops.read_terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let done = |snapshot: &Snapshot| {
        matches!(
            holds(snapshot, intent),
            Some(Slot::Reserved {
                receipt: None,
                cancellation_requested: false,
                expected_route: Some(expected),
                ..
            }) if expected == planned
        ) && snapshot
            .record_for(&intent.tenant_id)
            .is_some_and(|route| control_state::reader_withdrawn(route, planned, endpoint))
    };
    lifecycle_cas(objects, now, done, |current| {
        current.withdraw_reader(&intent.tenant_id, &intent.operation_id, planned, endpoint)
    })
    .map(drop)
}

// ---------------------------------------------------- ITEM-010 create

use super::authority::{self, AuthorityError, AuthorityStore};
use guard::Guards;

/// The new tenant's database seed: its nonzero lineage and the digest of
/// the seeded content. Recorded once; never overwritten or re-keyed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Seed {
    pub(super) lineage: u64,
    pub(super) digest: String,
}

const SEED: &str = "seed";

fn seed_action(digest: &str) -> Action {
    Action {
        resource: SEED.to_owned(),
        operation: SEED.to_owned(),
        request_digest: digest.to_owned(),
        destructive: false,
    }
}

fn seed_observed(seed: &Seed) -> String {
    format!("lineage:{:016x} sha256:{}", seed.lineage, seed.digest)
}

/// The settled seed of a journal, if any.
pub(super) fn recorded_seed(journal: &Journal) -> Option<Seed> {
    journal.steps.iter().find_map(|step| match &step.outcome {
        StepOutcome::Settled { observed } if step.action.resource == SEED => {
            let (lineage, digest) = observed.strip_prefix("lineage:")?.split_once(" sha256:")?;
            Some(Seed {
                lineage: u64::from_str_radix(lineage, 16).ok()?,
                digest: digest.to_owned(),
            })
        }
        _ => None,
    })
}

fn seed_unrecorded() -> ApiError {
    conflict(
        "seed_unrecorded",
        "the tenant's database seed is not recorded yet",
    )
}

fn proof_refused() -> ApiError {
    conflict(
        "readiness_unproven",
        "the writer, archive, authority or policy state does not prove readiness",
    )
}

impl Operations {
    /// ITEM-010: records the seed the operation produced, under `fence`
    /// (`actuator_fence_stale` once it is superseded). A different seed
    /// for the same operation is refused: lineage is never re-keyed.
    pub(super) fn record_seed(
        &self,
        operation_id: &str,
        fence: &Fence,
        seed: &Seed,
    ) -> Result<(), ApiError> {
        if seed.lineage == 0 || !is_hex(&seed.digest, 64) {
            return Err(invalid("seed is invalid"));
        }
        let journal = self.journal(operation_id)?;
        if journal
            .steps
            .iter()
            .any(|step| step.action.resource == SEED && step.action != seed_action(&seed.digest))
            || recorded_seed(&journal).is_some_and(|recorded| recorded != *seed)
        {
            return Err(conflict(
                "seed_mismatch",
                "a different seed is already recorded for this operation",
            ));
        }
        match self.record_fenced(operation_id, fence, &seed_action(&seed.digest))? {
            Decision::Dispatch(n) | Decision::Reconcile(n) => self
                .settle_fenced(operation_id, fence, n, &seed_observed(seed))
                .map_err(|error| match error.code {
                    "step_conflict" => conflict(
                        "seed_mismatch",
                        "a different seed is already recorded for this operation",
                    ),
                    _ => error,
                }),
            Decision::Settled(_) => Ok(()),
        }
    }
}

/// ITEM-010: holds the target's lifecycle guard, creates (or finds) its
/// authority record bound to the recorded seed lineage, verifies it and
/// enables the writer's claim. An existing record with any other
/// identity is refused, never reset. DD-009 CR-S5-L5: the writer profile
/// the control state marked at the tenant's create is part of that
/// identity, so the authority record and the control state agree. The
/// route stays absent, so no client write is admitted until
/// [`activate_create`].
pub(super) fn establish_authority(
    ops: &Operations,
    objects: &Objects,
    sets: &cloud_backup::Sets,
    fence: &Fence,
    intent: &Intent,
    installation: &str,
    scope: &str,
) -> Result<authority::Observed, ApiError> {
    let operation = &intent.operation_id;
    ops.holds(operation, fence)?;
    let (seed, snapshot) = candidate_seed(ops, objects, intent)?;
    let lineage = format!("{:016x}", seed.lineage);
    let profile = snapshot.writer_profile(&intent.tenant_id);
    let (store, prefix) = sets.coordination();
    let authority = AuthorityStore::new(store, prefix);
    let guards = Guards::of(&authority);
    let owner = guard::OwnerTransfer {
        target: authority.prefix(),
        tenant: &intent.tenant_id,
        operation_id: operation,
        fence,
    };
    let mismatch = || {
        conflict(
            "authority_identity_mismatch",
            "the target is not this operation's unclaimed initial writer authority",
        )
    };
    let initial = |record: &authority::Record| {
        record.installation_id == installation
            && record.scope_id == scope
            && record.lineage == lineage
            && record.writer_profile == profile
            && record.binding.is_none()
            && record.phase == authority::Phase::Recovering
            && record.epoch == 1
            && record.writer_id.is_none()
            && record.claimed_unix_ms.is_none()
            && record.base.is_none()
            && record.head.is_none()
            && record.maintenance.is_none()
            && record.planned.is_none()
    };
    // Do not run a hold's version-retiring barrier on an unrelated target.
    // A create can only claim absence; a retry can resume only its own hold.
    let existing = sets.read_authority()?;
    let archive_owner = sets.owner()?;
    if archive_owner
        .as_deref()
        .is_some_and(|id| id != installation)
        || existing.as_ref().is_some_and(|seen| !initial(&seen.record))
    {
        return Err(mismatch());
    }
    if existing.is_some() || archive_owner.is_some() {
        guards.check_owner_after_transfer(ops, &owner)?;
        if archive_owner.is_none() {
            return Err(mismatch());
        }
    }
    let recheck = || {
        let (current, state) = candidate_seed(ops, objects, intent)?;
        if current != seed || state.writer_profile(&intent.tenant_id) != profile {
            return Err(mismatch());
        }
        guards.check_owner_after_transfer(ops, &owner)
    };
    let held = guards.hold_bound(&intent.tenant_id, operation, None)?;
    recheck()?;
    if held.state == guard::State::Held {
        sets.ensure_owner(installation, crate::server::admin::now_ms() as u64)?;
        if sets.read_authority()?.is_none() {
            recheck()?;
            guards.check_owner_transfer(ops, &owner)?;
            match authority.create_profiled(installation, scope, &lineage, profile) {
                Ok(_) | Err(AuthorityError::Exists) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
    let observed = authority.read()?;
    if !initial(&observed.record) || sets.owner()?.as_deref() != Some(installation) {
        return Err(mismatch());
    }
    recheck()?;
    guards.enable_writes(&intent.tenant_id, operation)?;
    recheck()?;
    if authority.read()?.etag != observed.etag {
        return Err(mismatch());
    }
    Ok(observed)
}

/// What the operation observed of the new writer and its policy.
struct Readiness {
    /// The archive manifest the writer's first checkpoint published.
    archive_manifest_sha256: String,
    /// The writer app, read back through the ARM port.
    writer: aca::Observed,
    policy_generation_required: u64,
    policy_generation_observed: u64,
    /// The exact writer-only route the readiness observation covered; the
    /// activation may publish only this route.
    route: Route,
    /// What the writer itself answered at the endpoint its readback names.
    served: Served,
    /// The control-state generation of the pending validation admission the
    /// publisher wrote for this operation (0 when none was published).
    projection_generation: u64,
    /// The writer answered 200 to a read the operation's validator
    /// credential made through an envelope signed by a tenant-scoped
    /// validator signer ([`ValidatorSigner`]) at the served FQDN.
    authenticated: bool,
}

/// The tenant-scoped signer of the validator's readiness envelope: an
/// operator-provided file, or else the automatic per-tenant key held in
/// the private admin custody. Its key identity must be `validator-<tenant>`:
/// it is never the gateway's global signing key, and the writer trusts it
/// only once its public key is in that writer's bundle.
pub(super) struct ValidatorSigner {
    pub(super) signer: crate::server::principal_envelope::Signer,
    /// The envelope lifetime, at most the writer's `max_lifetime_ms`.
    pub(super) lifetime_ms: u64,
    /// An operator-configured signer the writer must accept. Files mode
    /// may observe an automatic key before it reaches the writer; installed
    /// readiness always requires successful authentication.
    pub(super) required: bool,
}

impl ValidatorSigner {
    /// The key identity a validator signer of `tenant` must carry.
    pub(super) fn kid_for(tenant: &str) -> String {
        format!("validator-{tenant}")
    }

    fn claims(
        &self,
        grant: &credentials::Grant,
        audience: &str,
        generation: u64,
        now: u64,
    ) -> crate::server::principal_envelope::Claims {
        crate::server::principal_envelope::Claims {
            aud: audience.to_owned(),
            iat: now,
            exp: now.saturating_add(self.lifetime_ms),
            generation,
            principal: credentials::Principal::of(grant),
        }
    }
}

fn validator_signer_unproven() -> ApiError {
    conflict(
        "validator_signer_unproven",
        "no tenant-scoped validator signer is configured, so the writer's \
         authenticated readiness is unobserved",
    )
}

/// The writer's own `/ready` answer, fetched over HTTPS at the internal
/// ingress FQDN its ARM readback reports. Only [`Served::observe`] makes
/// one outside tests. It binds the route's writer URL to the app the
/// operation owns: a route naming any other endpoint proves nothing. It is
/// not process identity: the authority record still has to agree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Served {
    /// `properties.configuration.ingress.fqdn` of the writer app's readback.
    fqdn: String,
    /// The epoch the writer's `/ready` reports serving at (`mode: writer`).
    epoch: u64,
    /// The control generation the writer reports deciding from (0 when it
    /// reports none).
    generation: u64,
    /// The lowest control generation `A` its verifier still accepts an
    /// envelope at (`minimum_generation`, 0 when it reports none): every
    /// envelope minted before it is refused.
    minimum: u64,
    /// The operation of the pending validation admission it reports
    /// deciding from (`"admission":"pending"`), if any.
    pending_operation: Option<String>,
}

impl Served {
    /// Strict: `app` is the readback of the container app `app_id`, with
    /// internal-only ingress that refuses plain HTTP and whose FQDN is
    /// `<app name>.internal.<environment domain>`; `ready` is that app's
    /// `/ready` body reporting `status: ready`, `mode: writer` and a
    /// positive epoch, and, if present, a numeric `generation` and
    /// `minimum_generation` and a pending admission naming a 32-hex
    /// `operation_id`. Anything else is no observation.
    pub(super) fn observe(app_id: &str, app: &Value, ready: &Value) -> Option<Self> {
        let fqdn = Self::fqdn_of(app_id, app)?;
        let epoch = ready.get("epoch")?.as_u64().filter(|e| *e > 0)?;
        let number = |key: &str| match ready.get(key) {
            None => Some(0),
            Some(value) => value.as_u64(),
        };
        let generation = number("generation")?;
        let minimum = number("minimum_generation")?;
        let pending_operation = match (ready.get("admission"), ready.get("operation_id")) {
            (None, None) => None,
            (Some(admission), Some(operation)) => {
                let operation = operation.as_str().filter(|op| is_hex(op, 32))?;
                if admission.as_str()? != "pending" {
                    return None;
                }
                Some(operation.to_owned())
            }
            _ => return None,
        };
        (ready.get("status")?.as_str()? == "ready" && ready.get("mode")?.as_str()? == "writer")
            .then_some(Self {
                fqdn,
                epoch,
                generation,
                minimum,
                pending_operation,
            })
    }

    /// The production observation: one ARM readback of `app_id`
    /// (`read_app`), then, only if its ingress qualifies, one `GET
    /// https://<fqdn>/ready` (`get_ready`) at exactly the FQDN it names.
    /// An absent app, unqualified ingress or any unready answer refuses;
    /// nothing is retried or cached, so each proof attempt observes anew.
    pub(super) fn fetch(
        app_id: &str,
        read_app: impl FnOnce(&str) -> Result<Option<Value>, String>,
        get_ready: impl FnOnce(&reqwest::Url) -> Result<Value, String>,
    ) -> Result<Self, ApiError> {
        let app = read_app(app_id)
            .map_err(|why| {
                ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_unobserved",
                    format!("the writer app could not be read back ({why})"),
                )
            })?
            .ok_or_else(|| conflict("writer_absent", "the writer app does not exist"))?;
        let fqdn = Self::fqdn_of(app_id, &app).ok_or_else(|| {
            conflict(
                "served_endpoint_unproven",
                "the writer app has no internal-only, HTTPS-only ingress at its own name",
            )
        })?;
        let url = reqwest::Url::parse(&format!("https://{fqdn}/ready"))
            .map_err(|_| conflict("served_endpoint_unproven", "the writer FQDN is not a URL"))?;
        let unready = |why: &str| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_unready",
                format!("the writer did not report ready as writer ({why})"),
            )
        };
        let ready = get_ready(&url).map_err(|why| unready(&why))?;
        Self::observe(app_id, &app, &ready).ok_or_else(|| unready("unqualified_body"))
    }

    /// The internal ingress FQDN of `app`, the readback of `app_id`, if it
    /// is internal-only, refuses plain HTTP and is
    /// `<app name>.internal.<environment domain>`.
    fn fqdn_of(app_id: &str, app: &Value) -> Option<String> {
        let (resource_id::Type::ContainerApp, name) = resource_id::parse(app_id)? else {
            return None;
        };
        let name = name.to_ascii_lowercase();
        if !app
            .get("id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.eq_ignore_ascii_case(app_id))
        {
            return None;
        }
        let ingress = app.pointer("/properties/configuration/ingress")?;
        if ingress.get("external") != Some(&Value::Bool(false))
            || ingress.get("allowInsecure") == Some(&Value::Bool(true))
        {
            return None;
        }
        Self::internal_fqdn(&name, ingress.get("fqdn")?.as_str()?)
    }

    fn internal_fqdn(name: &str, fqdn: &str) -> Option<String> {
        let labels: Vec<&str> = fqdn.split('.').collect();
        let label = |l: &&str| {
            (1..=63).contains(&l.len())
                && l.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !l.starts_with('-')
                && !l.ends_with('-')
        };
        if fqdn.len() > 253
            || labels.len() < 4
            || labels[0] != name
            || labels[1] != "internal"
            || !labels.iter().all(label)
        {
            return None;
        }
        Some(fqdn.to_owned())
    }

    /// The production `/ready` read for [`Self::fetch`]: one HTTPS GET of
    /// exactly `url` (never a redirect, nothing retried), 10-second limit,
    /// at most 64 KiB of JSON, and only a 200 counts.
    pub(super) fn ready_get(url: &reqwest::Url) -> Result<Value, String> {
        if url.scheme() != "https" || url.path() != "/ready" || url.query().is_some() {
            return Err("url_invalid".into());
        }
        Self::ready_get_with(
            &crate::server::cloud_backup::azure::client(false).map_err(|_| "client")?,
            url,
        )
    }

    fn ready_get_with(
        http: &reqwest::blocking::Client,
        url: &reqwest::Url,
    ) -> Result<Value, String> {
        Self::ready_get_within(http, url, aca::evidence::https::TIMEOUT)
    }

    fn ready_get_within(
        http: &reqwest::blocking::Client,
        url: &reqwest::Url,
        timeout: std::time::Duration,
    ) -> Result<Value, String> {
        if timeout.is_zero() {
            return Err("unavailable".into());
        }
        let response = http
            .get(url.clone())
            .timeout(timeout.min(aca::evidence::https::TIMEOUT))
            .send()
            .map_err(|_| "unavailable")?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!("http_{status}"));
        }
        let body = crate::server::cloud_backup::azure::read_limited(response, 64 * 1024)
            .map_err(|_| "body_unreadable")?;
        serde_json::from_slice(&body)
            .map(|crate::server::unique_json::UniqueJson(value)| value)
            .map_err(|_| "unparseable".into())
    }

    /// The validator's authenticated read: one envelope for `grant` (the
    /// operation's live candidate) at `audience`, signed by the
    /// tenant-scoped `validation` signer at the higher of the writer's
    /// minimum and the `published` projection generation, presented by
    /// `get` on `GET https://<served fqdn>/v1/collections`. Only a 200
    /// authenticates; any other answer refuses `validator_unauthenticated`.
    fn authenticate(
        &self,
        validation: &ValidatorSigner,
        grant: &credentials::Grant,
        audience: &str,
        published: u64,
        now: u64,
        get: impl FnOnce(&reqwest::Url, &str) -> Result<u16, String>,
    ) -> Result<(), ApiError> {
        let refused = |why: String| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "validator_unauthenticated",
                format!("the writer did not authenticate the validator ({why})"),
            )
        };
        let (url, token) = self
            .envelope(
                validation,
                grant,
                audience,
                published,
                now,
                "/v1/collections",
            )
            .map_err(refused)?;
        match get(&url, &token) {
            Ok(200) => Ok(()),
            Ok(status) => Err(refused(format!("http_{status}"))),
            Err(why) => Err(refused(why)),
        }
    }

    /// One validator envelope for `grant` at `audience` (see
    /// [`Self::authenticate`]) and the served writer's URL of `path`.
    fn envelope(
        &self,
        validation: &ValidatorSigner,
        grant: &credentials::Grant,
        audience: &str,
        published: u64,
        now: u64,
        path: &str,
    ) -> Result<(reqwest::Url, String), String> {
        let token = validation
            .signer
            .sign(&validation.claims(grant, audience, self.minimum.max(published), now))
            .map_err(String::from)?;
        let url = reqwest::Url::parse(&format!("https://{}{path}", self.fqdn))
            .map_err(|_| "fqdn_invalid".to_owned())?;
        Ok((url, token))
    }

    /// Observes the generated installer's completion on the live writer:
    /// the validator's authenticated `GET https://<served fqdn>/v1/collections`
    /// (by `get`, see [`Self::listing_get`]) must answer 200 with a
    /// `seed_install` report whose completion is exactly `expected` (the
    /// journal's authorized install of the delivered bundle) on a database
    /// whose live handle shows `lineage` (the seed's). Anything else refuses
    /// `seed_install_unobserved`. Nothing is recorded: every readiness
    /// observes it anew. The listing is the route a tenant-scoped principal
    /// may read; the legacy `/v1/database` addresses `default`, which no
    /// tenant owns, and stays refused to it.
    #[allow(clippy::too_many_arguments)]
    fn observe_install(
        &self,
        validation: &ValidatorSigner,
        grant: &credentials::Grant,
        audience: &str,
        published: u64,
        now: u64,
        expected: &[u8],
        lineage: u64,
        get: impl FnOnce(&reqwest::Url, &str) -> Result<(u16, Value), String>,
    ) -> Result<(), ApiError> {
        let refused = |why: String| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "seed_install_unobserved",
                format!(
                    "the live writer did not report this operation's authorized seed install completion ({why})"
                ),
            )
        };
        let (url, token) = self
            .envelope(
                validation,
                grant,
                audience,
                published,
                now,
                "/v1/collections",
            )
            .map_err(refused)?;
        let body = match get(&url, &token) {
            Ok((200, body)) => body,
            Ok((status, _)) => return Err(refused(format!("http_{status}"))),
            Err(why) => return Err(refused(why)),
        };
        let report = body
            .get("seed_install")
            .ok_or_else(|| refused("unreported".into()))?;
        let completion = report
            .get("completion_base64")
            .and_then(Value::as_str)
            .and_then(|text| base64::Engine::decode(&base64::prelude::BASE64_STANDARD, text).ok());
        if completion.as_deref() != Some(expected)
            || report.get("database_lineage").and_then(Value::as_u64) != Some(lineage)
        {
            return Err(refused("mismatched".into()));
        }
        Ok(())
    }

    /// The production read for [`Self::observe_install`]: one HTTPS GET of
    /// exactly `url` (`/v1/collections`) with the envelope in
    /// [`principal_envelope::HEADER`] (never a redirect, nothing retried),
    /// 10-second limit; the status and, for a 200, at most 64 KiB of JSON.
    ///
    /// [`principal_envelope::HEADER`]: crate::server::principal_envelope::HEADER
    pub(super) fn listing_get(url: &reqwest::Url, envelope: &str) -> Result<(u16, Value), String> {
        if url.scheme() != "https" || url.path() != "/v1/collections" || url.query().is_some() {
            return Err("url_invalid".into());
        }
        let http = crate::server::cloud_backup::azure::client(false).map_err(|_| "client")?;
        let response = http
            .get(url.clone())
            .header(crate::server::principal_envelope::HEADER, envelope)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .map_err(|_| "unavailable")?;
        let status = response.status().as_u16();
        if status != 200 {
            return Ok((status, Value::Null));
        }
        let body = crate::server::cloud_backup::azure::read_limited(response, 64 * 1024)
            .map_err(|_| "body_unreadable")?;
        Ok((
            200,
            serde_json::from_slice(&body).map_err(|_| "unparseable")?,
        ))
    }

    /// The production read for [`Self::authenticate`]: one HTTPS GET of
    /// exactly `url` with the envelope in [`principal_envelope::HEADER`]
    /// (never a redirect, nothing retried), 10-second limit; the status only.
    ///
    /// [`principal_envelope::HEADER`]: crate::server::principal_envelope::HEADER
    pub(super) fn authenticated_get(url: &reqwest::Url, envelope: &str) -> Result<u16, String> {
        if url.scheme() != "https" || url.path() != "/v1/collections" || url.query().is_some() {
            return Err("url_invalid".into());
        }
        let http = crate::server::cloud_backup::azure::client(false).map_err(|_| "client")?;
        let response = http
            .get(url.clone())
            .header(crate::server::principal_envelope::HEADER, envelope)
            .timeout(std::time::Duration::from_secs(10))
            .send()
            .map_err(|_| "unavailable")?;
        Ok(response.status().as_u16())
    }

    #[cfg(test)]
    pub(super) fn for_test(fqdn: &str, epoch: u64) -> Self {
        Self {
            fqdn: fqdn.to_owned(),
            epoch,
            generation: 0,
            minimum: 0,
            pending_operation: None,
        }
    }

    /// [`Self::for_test`] echoing a pending admission of `operation` at
    /// control generation `generation`.
    #[cfg(test)]
    pub(super) fn pending_for_test(mut self, operation: &str, generation: u64) -> Self {
        self.generation = generation;
        self.pending_operation = Some(operation.to_owned());
        self
    }
}

/// ITEM-010 readiness proof, bound to its operation and exact route. Only
/// [`prove`] creates one.
#[derive(Debug)]
pub(super) struct Proof {
    digest: String,
    successor: Option<Box<seed::custody::first_writer::Candidate>>,
    operation_id: String,
    route_digest: String,
    epoch: u64,
    lineage: u64,
    /// Covered by a qualified clock proof, not only by the writer's echo of
    /// the pending admission. Only a clocked proof can activate a route.
    clocked: bool,
    /// The writer authenticated the validator's signed read
    /// ([`Readiness::authenticated`]); activation requires it.
    authenticated: bool,
}

/// ITEM-010: proves the writer serves the seeded lineage at the current
/// epoch, its first archive checkpoint is the authority head, exactly one
/// revision of the operation's writer is active and the required policy
/// generation is applied. Its freshness is either a qualified clock proof
/// (OD-005, which nothing outside tests supplies) or, for this create's
/// unrouted tenant, causal: the writer itself reports deciding from the
/// pending validation admission of exactly this operation at a control
/// generation at least the one published for it. Anything else refuses
/// first with `projection_freshness_unproven`. A causal proof validates the
/// bootstrap only; [`activate_create`] refuses it.
fn prove(
    ops: &Operations,
    authority: &AuthorityStore,
    intent: &Intent,
    readiness: &Readiness,
    clock: Option<&projection::ClockProof>,
) -> Result<Proof, ApiError> {
    let served = &readiness.served;
    let causal = served.pending_operation.as_deref() == Some(intent.operation_id.as_str())
        && readiness.projection_generation > 0
        && served.generation >= readiness.projection_generation;
    if clock.is_none() && !causal {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "projection_freshness_unproven",
            "neither a qualified clock proof nor the writer's echo of this \
             operation's pending admission covers the readiness observation",
        ));
    }
    let seed = recorded_seed(&ops.journal(&intent.operation_id)?).ok_or_else(seed_unrecorded)?;
    let record = authority.read()?.record;
    let Some(head) = record.head.as_ref() else {
        return Err(proof_refused());
    };
    let writer = &readiness.writer;
    let active: Vec<_> = match &writer.revisions {
        aca::Revisions::Complete(revisions) => revisions.iter().filter(|r| r.active).collect(),
        _ => Vec::new(),
    };
    let owner = format!("{}:{}", aca::OWNER_TAG, intent.tenant_id);
    let route = &readiness.route;
    if record.phase != authority::Phase::Serving
        || record.writer_id.is_none()
        || head.epoch != record.epoch
        || record.lineage != format!("{:016x}", seed.lineage)
        || head.manifest_sha256 != readiness.archive_manifest_sha256
        || writer.owner.as_deref() != Some(owner.as_str())
        || !writer.succeeded
        || active.len() != 1
        || readiness.policy_generation_required == 0
        || readiness.policy_generation_observed < readiness.policy_generation_required
        || !writer_only(route, intent, seed.lineage, record.epoch)
        || readiness.served.epoch != record.epoch
        || route.writer != format!("https://{}", readiness.served.fqdn)
    {
        return Err(proof_refused());
    }
    let route_digest = control_state::route_digest(route);
    let digest = sha256_hex(
        format!(
            "vlite.readiness/5\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}\0{}",
            intent.operation_id,
            record.lineage,
            record.epoch,
            record.revision,
            head.manifest_sha256,
            head.chain_sha256,
            active[0].name,
            readiness.policy_generation_observed,
            route_digest,
            readiness.served.fqdn,
            if clock.is_some() { "clock" } else { "causal" },
            readiness.served.generation,
            if readiness.authenticated {
                "authenticated"
            } else {
                "unauthenticated"
            },
        )
        .as_bytes(),
    );
    Ok(Proof {
        digest,
        successor: None,
        operation_id: intent.operation_id.clone(),
        route_digest,
        epoch: record.epoch,
        lineage: seed.lineage,
        clocked: clock.is_some(),
        authenticated: readiness.authenticated,
    })
}

/// A route publication would make the tenant routed, and a routed tenant's
/// writer serves only under a qualified clock proof (OD-005): a causal proof
/// validates the bootstrap, never the serving.
fn serving_freshness_unproven() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "serving_freshness_unproven",
        "the readiness proof is causal only: activation needs a qualified clock \
         proof (a measured control-to-writer clock uncertainty below the \
         projection's staleness bound) so the routed writer can serve",
    )
}

/// The writer-only dedicated route of `intent`'s tenant, seeded lineage
/// and `epoch` (no reader, no authority-mode override).
fn writer_only(route: &Route, intent: &Intent, lineage: u64, epoch: u64) -> bool {
    route.tenant == intent.tenant_id
        && route.kind == control_state::Kind::Dedicated
        && route.read_routing == control_state::ReadRouting::WriterOnly
        && route.reader.is_none()
        && route.authority_mode.is_none()
        && route.lineage == lineage
        && epoch > 0
        && route.epoch == Some(epoch)
}

/// The production readiness composition of a create: publishes this
/// operation's pending validation admission for its unrouted tenant
/// (`publisher`, read-only for `validator` at `audience`; `validator` must be
/// the operation's live published candidate, see [`validator_bound`]), then observes the
/// writer anew (`read_app`/`get_ready` through [`Served::fetch`], then
/// `read_writer`), resolves the verified archive manifest of the authority
/// head (`archive_manifest`) and proves readiness for the exact writer-only
/// route at the served FQDN. The writer must be this operation's own
/// [`aca::bound_app_name`] app. Its policy generation is the projection
/// generation published here, observed as the writer verifier's
/// `minimum_generation`. Without `clock` the proof is causal: it validates
/// the bootstrap, and [`activate_create`] still refuses it. Nothing here
/// writes the route, the guard or the authority.
#[allow(clippy::too_many_arguments)]
fn ready_create(
    ops: &Operations,
    authority: &AuthorityStore,
    intent: &Intent,
    publisher: &projection::Publisher,
    audience: &str,
    validator: &str,
    wall: impl Fn() -> u64,
    writer_app_id: &str,
    mut read_app: impl FnMut(&str) -> Result<Option<Value>, String>,
    get_ready: impl FnOnce(&reqwest::Url) -> Result<Value, String>,
    read_writer: impl FnOnce(&str, &str) -> Result<Option<aca::Observed>, ApiError>,
    archive_manifest: impl FnOnce(&authority::Record) -> Result<String, ApiError>,
    clock: Option<&projection::ClockProof>,
    validation: Option<&ValidatorSigner>,
    get_authenticated: impl FnOnce(&reqwest::Url, &str) -> Result<u16, String>,
    provenance: Option<&seed::custody::delivery::KeyProvenance>,
    get_listing: impl FnOnce(&reqwest::Url, &str) -> Result<(u16, Value), String>,
) -> Result<(Proof, Route), ApiError> {
    if intent.kind() != Kind::Create {
        return Err(invalid("only a create operation proves readiness"));
    }
    let profile = aca::Profile::resolve(&ops.load(&intent.operation_id)?)?;
    let encrypted = profile.seed_key_version().is_some();
    let bound = match resource_id::parse(writer_app_id) {
        Some((resource_id::Type::ContainerApp, name)) => {
            aca::is_bound_app_name(&intent.operation_id, name)
        }
        _ => false,
    };
    if !bound {
        return Err(conflict(
            "writer_unbound",
            "the writer app is not this operation's own bound app",
        ));
    }
    let seed = recorded_seed(&ops.journal(&intent.operation_id)?).ok_or_else(seed_unrecorded)?;
    // An encrypted writer is served only on the key delivered for this
    // operation's own published seed; an unencrypted one carries none.
    let provenance = match (encrypted, provenance) {
        (false, None) => None,
        (true, Some(p)) if p.binds(&intent.operation_id, writer_app_id, &seed) => Some(p),
        _ => return Err(seed::custody::delivery::provenance_unproven()),
    };
    let installer = provenance.filter(|p| p.completion().is_some());
    let validate = |snapshot: &Snapshot| {
        if let Some(p) = installer {
            p.check_ready_claim(ops, snapshot, intent)?;
        }
        let grant = validator_bound(ops, snapshot, intent, validator, seed.lineage, wall())?;
        if installer.is_some() {
            seed::custody::delivery::check_installer_grant(snapshot, intent, &grant)?;
        }
        Ok::<_, ApiError>(grant)
    };
    let (initial, source_etag) = publisher.source().read()?;
    let grant = validate(&initial)?;
    let check = |state: &Snapshot| {
        let current = validate(state)?;
        if installer.is_some()
            && credentials::Principal::of(&current) != credentials::Principal::of(&grant)
        {
            return Err(proof_refused());
        }
        Ok(())
    };
    let archive = || seed::install::archive_witness(authority, intent, seed.lineage);
    let before = installer.is_some().then(archive).transpose()?;
    if let Some(validation) = validation
        && validation.signer.metadata().active_kid != ValidatorSigner::kid_for(&intent.tenant_id)
    {
        return Err(conflict(
            "validator_signer_unscoped",
            "the validator signer's key identity is not this tenant's validator key",
        ));
    }
    let pending = projection::Pending {
        operation_id: intent.operation_id.clone(),
        audience: audience.to_owned(),
        lineage: seed.lineage,
        validator: validator.to_owned(),
    };
    let installed = installer.is_some_and(|p| p.installed_readiness());
    let mut projection = if installed {
        publisher.renew_pending(&intent.tenant_id, &pending, &wall, check)?
    } else {
        publisher.publish_checked(&intent.tenant_id, Some(&pending), &wall, check)?
    };
    let projection_generation = projection.source_generation();
    let mut launched = provenance.is_none();
    let served = Served::fetch(
        writer_app_id,
        |id| {
            let app = read_app(id)?;
            launched |= matches!((&app, provenance), (Some(app), Some(p)) if p.observed(app));
            Ok(app)
        },
        get_ready,
    )?;
    if !launched {
        return Err(seed::custody::delivery::provenance_unproven());
    }
    let mut confirm = |served: &Served| {
        // Never send a validator envelope on the strength of an earlier
        // /ready observation. Check the same origin again after inventory.
        if installed {
            let app = read_app(writer_app_id)
                .ok()
                .flatten()
                .ok_or_else(proof_refused)?;
            if Served::fqdn_of(writer_app_id, &app).as_ref() != Some(&served.fqdn)
                || !installer.is_some_and(|p| p.observed(&app))
            {
                return Err(proof_refused());
            }
        }
        check(&initial)?;
        publisher.confirm_pending(&mut projection)?;
        if source_etag.trim().is_empty() || publisher.source().read()?.1 != source_etag {
            return Err(proof_refused());
        }
        Ok(())
    };
    // A writer installed by the generated init container is ready only once
    // the live writer reports that operation's exact authorized completion
    // on the database it opened; ARM delivery alone never proves it.
    if let Some((expected, lineage)) = provenance.and_then(|p| p.completion()) {
        let validation = validation.ok_or_else(|| {
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "seed_install_unobserved",
                "observing the seed install completion needs the tenant's validator signer",
            )
        })?;
        confirm(&served)?;
        served.observe_install(
            validation,
            &grant,
            audience,
            projection_generation,
            wall(),
            expected,
            lineage,
            get_listing,
        )?;
        confirm(&served)?;
    }
    let authenticated = match validation {
        None => false,
        Some(validation) => match served.authenticate(
            validation,
            &grant,
            audience,
            projection_generation,
            wall(),
            get_authenticated,
        ) {
            Ok(()) => true,
            Err(error) if installed || validation.required => return Err(error),
            Err(_) => false,
        },
    };
    let writer = read_writer(writer_app_id, &served.fqdn)?
        .ok_or_else(|| conflict("writer_absent", "the writer app does not exist"))?;
    seed::storage::verify(ops, &profile, intent)?;
    // The signed probe may have reached a revision replaced since the initial app GET.
    if encrypted
        && (writer.mounts
            || !profile.resources().iter().any(|desired| {
                desired.ownership == aca::Ownership::Owned
                    && desired.resource.eq_ignore_ascii_case(writer_app_id)
                    && aca::exact(desired, &writer)
            }))
    {
        return Err(proof_refused());
    }
    let record = authority.read()?.record;
    if record.head.is_none() {
        return Err(proof_refused());
    }
    let archive_manifest_sha256 = archive_manifest(&record)?;
    let route = served.writer_route(intent, audience, seed.lineage, record.epoch);
    let readiness = Readiness {
        archive_manifest_sha256,
        writer,
        policy_generation_required: projection_generation,
        policy_generation_observed: served.minimum,
        route,
        served,
        projection_generation,
        authenticated,
    };
    let proof = prove(ops, authority, intent, &readiness, clock)?;
    if let Some(before) = before {
        if archive()? != before {
            return Err(proof_refused());
        }
        confirm(&readiness.served)?;
    }
    Ok((proof, readiness.route))
}

impl Served {
    fn writer_route(&self, intent: &Intent, audience: &str, lineage: u64, epoch: u64) -> Route {
        Route {
            tenant: intent.tenant_id.clone(),
            kind: control_state::Kind::Dedicated,
            writer: format!("https://{}", self.fqdn),
            reader: None,
            audience: audience.to_owned(),
            lineage,
            epoch: Some(epoch),
            authority_mode: None,
            binding_generation: 0,
            read_routing: control_state::ReadRouting::WriterOnly,
        }
    }
}

/// The pending admission names only this operation's current candidate:
/// the one its delivery record names, whose publication the shared view
/// records exactly and still holds live for the tenant at the seeded
/// lineage. Anything else (another ID, an unpublished, replaced, revoked or
/// expired candidate, or one bound elsewhere) is refused before any
/// projection is written.
fn validator_bound(
    ops: &Operations,
    snapshot: &Snapshot,
    intent: &Intent,
    validator: &str,
    lineage: u64,
    now: u64,
) -> Result<credentials::Grant, ApiError> {
    let unbound = || {
        conflict(
            "validator_unbound",
            "the validator is not this operation's published, live candidate credential",
        )
    };
    let delivery = ops
        .delivery(&intent.operation_id)?
        .filter(|delivery| delivery.credential_id == validator)
        .ok_or_else(unbound)?;
    let bound = snapshot.records_publication(
        &intent.tenant_id,
        &intent.operation_id,
        delivery.generation,
        &delivery.credential_id,
        &delivery.revoked,
    ) && snapshot.live_credential(validator, now)
        == Some((Some(intent.tenant_id.clone()), lineage));
    if !bound {
        return Err(unbound());
    }
    snapshot.live_grant(validator, now).ok_or_else(unbound)
}

/// ITEM-010 credential delivery: one candidate at a time, replaced only
/// before acknowledgement (the old one is recorded as revoked).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Delivery {
    schema: String,
    operation_id: String,
    pub(super) generation: u64,
    pub(super) credential_id: String,
    pub(super) acknowledged: bool,
    pub(super) revoked: Vec<String>,
}

/// An acknowledged delivery. Only [`Operations::delivered`] creates one.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Delivered {
    operation_id: String,
    generation: u64,
    credential_id: String,
    revoked: Vec<String>,
}

const DELIVERY_SCHEMA: &str = "vlite.credential-delivery/1";

fn credential_id_valid(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Operations {
    fn update_delivery<R>(
        &self,
        operation_id: &str,
        mut change: impl FnMut(Option<&Delivery>) -> Result<(Option<Delivery>, R), ApiError>,
    ) -> Result<R, ApiError> {
        let name = self.name(operation_id, "delivery.json");
        for _ in 0..CAS_ATTEMPTS {
            let current = self.get(&name)?;
            let delivery = match &current {
                Some((bytes, _)) => {
                    let delivery: Delivery = Self::parse(bytes)?;
                    if delivery.schema != DELIVERY_SCHEMA || delivery.operation_id != operation_id {
                        return Err(state_invalid());
                    }
                    Some(delivery)
                }
                None => None,
            };
            let (next, result) = change(delivery.as_ref())?;
            let Some(next) = next else {
                return Ok(result);
            };
            let bytes = serde_json::to_vec(&next).map_err(|_| state_invalid())?;
            let cond = match &current {
                Some((_, etag)) => Cond::Match(etag),
                None => Cond::Create,
            };
            match self.store.put(&name, &bytes, cond) {
                Ok(_) => return Ok(result),
                Err(StoreError::Conflict) => continue,
                Err(StoreError::Unknown(_)) => return Err(indeterminate()),
                Err(_) => return Err(unavailable()),
            }
        }
        Err(conflict(
            "delivery_conflict",
            "the credential delivery record is changing too often; retry later",
        ))
    }

    pub(super) fn delivery(&self, operation_id: &str) -> Result<Option<Delivery>, ApiError> {
        self.update_delivery(operation_id, |current| Ok((None, current.cloned())))
    }

    /// Records the first candidate credential (idempotent for the same ID).
    pub(super) fn issue_candidate(
        &self,
        operation_id: &str,
        credential_id: &str,
    ) -> Result<Delivery, ApiError> {
        if !credential_id_valid(credential_id) {
            return Err(invalid("credential ID is invalid"));
        }
        self.update_delivery(operation_id, |current| match current {
            Some(delivery) if delivery.credential_id == credential_id => {
                Ok((None, delivery.clone()))
            }
            Some(_) => Err(conflict(
                "delivery_candidate_exists",
                "another candidate credential is already being delivered",
            )),
            None => {
                let delivery = Delivery {
                    schema: DELIVERY_SCHEMA.to_owned(),
                    operation_id: operation_id.to_owned(),
                    generation: 1,
                    credential_id: credential_id.to_owned(),
                    acknowledged: false,
                    revoked: Vec::new(),
                };
                Ok((Some(delivery.clone()), delivery))
            }
        })
    }

    /// Replaces an unacknowledged candidate: the old ID is recorded as
    /// revoked (activation verifies it is not live). Idempotent.
    pub(super) fn replace_candidate(
        &self,
        operation_id: &str,
        expected_generation: u64,
        credential_id: &str,
    ) -> Result<Delivery, ApiError> {
        if !credential_id_valid(credential_id) {
            return Err(invalid("credential ID is invalid"));
        }
        self.update_delivery(operation_id, |current| {
            let Some(delivery) = current else {
                return Err(conflict(
                    "delivery_stale",
                    "no candidate is being delivered",
                ));
            };
            if delivery.generation == expected_generation + 1
                && delivery.credential_id == credential_id
            {
                return Ok((None, delivery.clone()));
            }
            if delivery.generation != expected_generation
                || delivery.acknowledged
                || delivery.credential_id == credential_id
                || delivery.revoked.iter().any(|id| id == credential_id)
            {
                return Err(conflict(
                    "delivery_stale",
                    "the candidate changed, was acknowledged or the ID was used before",
                ));
            }
            let mut next = delivery.clone();
            next.revoked.push(delivery.credential_id.clone());
            next.credential_id = credential_id.to_owned();
            next.generation += 1;
            Ok((Some(next.clone()), next))
        })
    }

    /// The administrator confirms receipt of exactly this candidate.
    pub(super) fn acknowledge_delivery(
        &self,
        operation_id: &str,
        generation: u64,
        credential_id: &str,
    ) -> Result<Delivery, ApiError> {
        self.update_delivery(operation_id, |current| match current {
            Some(delivery)
                if delivery.generation == generation && delivery.credential_id == credential_id =>
            {
                if delivery.acknowledged {
                    return Ok((None, delivery.clone()));
                }
                let mut next = delivery.clone();
                next.acknowledged = true;
                Ok((Some(next.clone()), next))
            }
            _ => Err(conflict(
                "delivery_stale",
                "the acknowledged candidate is not the current one",
            )),
        })
    }

    /// The acknowledged delivery, or 409 `credential_delivery_unacknowledged`.
    pub(super) fn delivered(&self, operation_id: &str) -> Result<Delivered, ApiError> {
        match self.delivery(operation_id)? {
            Some(delivery) if delivery.acknowledged => Ok(Delivered {
                operation_id: delivery.operation_id,
                generation: delivery.generation,
                credential_id: delivery.credential_id,
                revoked: delivery.revoked,
            }),
            _ => Err(conflict(
                "credential_delivery_unacknowledged",
                "the tenant credential's delivery is not acknowledged",
            )),
        }
    }
}

/// The policy of a create's first tenant credential (OD-004/OD-006 decide
/// it): what `credentials::candidate` mints, bound to the tenant's every
/// collection and seeded lineage.
#[derive(Clone, Debug)]
pub(super) struct CandidateGrant {
    pub(super) name: String,
    pub(super) operations: Vec<String>,
    pub(super) graphs: Option<Vec<String>>,
    pub(super) expires_unix_ms: u64,
}

/// The recorded seed of a create that may publish a candidate, with the
/// published state that admitted it.
fn candidate_seed(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
) -> Result<(Seed, Snapshot), ApiError> {
    if intent.kind() != Kind::Create {
        return Err(invalid(
            "only a create operation issues a candidate credential",
        ));
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        return Err(ended());
    }
    let (snapshot, _) = objects.read()?;
    if !matches!(
        holds(&snapshot, intent),
        Some(Slot::Reserved {
            cancellation_requested: false,
            receipt: None,
            ..
        })
    ) || snapshot.record_for(&intent.tenant_id).is_some()
    {
        return Err(conflict(
            "operation_not_provisionable",
            "the operation does not hold an uncancelled reservation of an unrouted tenant",
        ));
    }
    let seed = recorded_seed(&ops.journal(&intent.operation_id)?).ok_or_else(seed_unrecorded)?;
    Ok((seed, snapshot))
}

/// Mints a candidate for the seeded tenant at the delivery generation after
/// `expected` (the first when `None`), returning it with its token, that
/// generation and every candidate it replaces: the expected generation's
/// whole revoked list and its current ID. The delivery record is checked
/// before anything is minted, and the published state must take exactly
/// this publication, so a knowable refusal records nothing.
fn mint_candidate(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    grant: &CandidateGrant,
    expected: Option<u64>,
    now: u64,
) -> Result<(super::credentials::Candidate, String, u64, Vec<String>, u64), ApiError> {
    let (seed, snapshot) = candidate_seed(ops, objects, intent)?;
    let revoked = match (ops.delivery(&intent.operation_id)?, expected) {
        (None, None) => Vec::new(),
        (Some(_), None) => return Err(candidate_recorded()),
        (Some(delivery), Some(expected))
            if delivery.generation == expected && !delivery.acknowledged =>
        {
            let mut revoked = delivery.revoked;
            revoked.push(delivery.credential_id);
            revoked
        }
        _ => return Err(delivery_stale()),
    };
    let generation = expected
        .map_or(Some(1), |expected| expected.checked_add(1))
        .ok_or_else(delivery_stale)?;
    let (candidate, token) = super::credentials::candidate(
        &intent.tenant_id,
        seed.lineage,
        &grant.name,
        &grant.operations,
        grant.graphs.as_deref(),
        grant.expires_unix_ms,
        now,
    )?;
    snapshot.with_candidate(
        &intent.tenant_id,
        &intent.operation_id,
        generation,
        &candidate,
        &revoked,
        now,
    )?;
    Ok((candidate, token, generation, revoked, seed.lineage))
}

/// ITEM-010: a token as minted, bound to the exact delivery generation,
/// credential ID and replaced candidates it was recorded and published as.
/// The token leaves the server only through [`Minted::deliver`], which
/// re-checks that binding, so it is never paired with another candidate's
/// delivery record. A concurrent replacement or cancellation can still
/// supersede the candidate after its corresponding check.
pub(super) struct Minted {
    token: String,
    generation: u64,
    credential_id: String,
    revoked: Vec<String>,
    lineage: u64,
}

impl std::fmt::Debug for Minted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Minted")
            .field("token", &"<redacted>")
            .field("generation", &self.generation)
            .field("credential_id", &self.credential_id)
            .field("revoked", &self.revoked)
            .finish()
    }
}

impl Minted {
    /// The token with the delivery record that names exactly this candidate.
    /// The delivery record is read first and must still be this generation
    /// and ID with the same replaced candidates (it may be acknowledged).
    /// The control-state view is read last, and that read is the final
    /// validation: the view must still publish the token live for the tenant
    /// and seeded lineage as this operation's candidate at its generation,
    /// with the reservation uncancelled and unreleased. Cancellation and
    /// revocation happen only in the view, and a replacement is recorded in
    /// the delivery record before it is published there. A cancellation or
    /// published replacement visible in the final view is refused (409
    /// `candidate_superseded`).
    ///
    /// Nothing is checked after that read. A cancellation, or a
    /// replacement's publication, that lands later still revokes the token
    /// in the view; the client may receive a token that no longer
    /// authenticates, and receiving it never prevents that revocation. A
    /// replacement recorded after the delivery read but published after the
    /// view read is the same race: the returned delivery then names a
    /// superseded generation, so acknowledging it is refused
    /// (`delivery_stale`).
    pub(super) fn deliver(
        self,
        ops: &Operations,
        objects: &Objects,
        intent: &Intent,
        now: u64,
    ) -> Result<(String, Delivery), ApiError> {
        let superseded = || {
            conflict(
                "candidate_superseded",
                "the minted candidate was replaced, revoked or cancelled when checked; the token was discarded",
            )
        };
        let delivery = match ops.delivery(&intent.operation_id)? {
            Some(delivery)
                if delivery.generation == self.generation
                    && delivery.credential_id == self.credential_id
                    && delivery.revoked == self.revoked =>
            {
                delivery
            }
            _ => return Err(superseded()),
        };
        // The final validation: read after the delivery record.
        let (snapshot, _) = objects.read()?;
        let live = matches!(
            holds(&snapshot, intent),
            Some(Slot::Reserved {
                cancellation_requested: false,
                receipt: None,
                ..
            })
        ) && snapshot.records_publication(
            &intent.tenant_id,
            &intent.operation_id,
            self.generation,
            &self.credential_id,
            &self.revoked,
        ) && snapshot.live_credential(&self.credential_id, now)
            == Some((Some(intent.tenant_id.clone()), self.lineage));
        if !live {
            return Err(superseded());
        }
        Ok((self.token, delivery))
    }

    #[cfg(test)]
    pub(super) fn token(&self) -> &str {
        &self.token
    }
}

fn candidate_recorded() -> ApiError {
    conflict(
        "delivery_candidate_exists",
        "another candidate credential is already being delivered",
    )
}

fn delivery_stale() -> ApiError {
    conflict(
        "delivery_stale",
        "the candidate changed, was acknowledged or the ID was used before",
    )
}

/// Records the minted candidate in the delivery record through `record`
/// (an idempotent `issue_candidate` or `replace_candidate`), which must
/// leave exactly delivery `generation` naming `credential_id` with
/// `revoked` replaced. An uncertain write is reconciled while the caller
/// still holds the token, by re-running `record` until it confirms that
/// state or a settled refusal. The token is never reissued: if the outcome
/// stays unknown it is dropped (`operation_indeterminate`), and only a
/// replacement issues another.
fn record_delivery(
    mut record: impl FnMut() -> Result<Delivery, ApiError>,
    generation: u64,
    credential_id: &str,
    revoked: &[String],
) -> Result<(), ApiError> {
    let mut uncertain = false;
    for _ in 0..CAS_ATTEMPTS {
        match record() {
            Ok(delivery) => {
                return if delivery.generation == generation
                    && delivery.credential_id == credential_id
                    && delivery.revoked == revoked
                {
                    Ok(())
                } else {
                    Err(delivery_stale())
                };
            }
            Err(error) if matches!(error.code, "delivery_candidate_exists" | "delivery_stale") => {
                return Err(error);
            }
            Err(error) if !uncertain && !outcome_unknown(&error) => return Err(error),
            Err(_) => uncertain = true,
        }
    }
    Err(indeterminate())
}

/// Publishes candidate `generation`, hash-only, revokes the replaced ones
/// in the control-state view and records the publication, in one CAS that
/// refuses a superseded generation. Done only when the view publishes
/// exactly this candidate as that generation; a lost acknowledgement is
/// resolved by reading back.
fn publish_view(
    objects: &Objects,
    intent: &Intent,
    generation: u64,
    candidate: &super::credentials::Candidate,
    revoked: &[String],
    now: u64,
) -> Result<(), ApiError> {
    let (tenant, operation_id) = (&intent.tenant_id, &intent.operation_id);
    lifecycle_cas(
        objects,
        now,
        |snapshot| {
            snapshot.publishes_candidate(tenant, operation_id, generation, candidate, revoked, now)
        },
        |current| current.with_candidate(tenant, operation_id, generation, candidate, revoked, now),
    )
    .map(drop)
}

/// ITEM-010 (PRD §3.4 step 7): issues a reserved, seeded create's first
/// candidate credential once. Its ID is recorded in the delivery record
/// first, then the credential is published hash-only into the control-state
/// view, bound to the tenant and seeded lineage; the tenant stays unrouted.
/// Returns the token, the only copy of its secret, bound to its delivery
/// ([`Minted::deliver`] releases it for the private delivery, OD-004). A
/// retry never mints silently: once a candidate is recorded it
/// is refused (`delivery_candidate_exists`) before anything is minted, and
/// only [`replace_published_candidate`] issues another. Its production
/// caller is the `issue-credentials` operation action; activation still
/// needs a clocked readiness proof (OD-005).
pub(super) fn publish_candidate(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    grant: &CandidateGrant,
    now: u64,
) -> Result<Minted, ApiError> {
    let (candidate, token, generation, revoked, lineage) =
        mint_candidate(ops, objects, intent, grant, None, now)?;
    record_delivery(
        || ops.issue_candidate(&intent.operation_id, candidate.id()),
        generation,
        candidate.id(),
        &revoked,
    )?;
    publish_view(objects, intent, generation, &candidate, &revoked, now)?;
    Ok(Minted {
        token,
        generation,
        credential_id: candidate.id().to_owned(),
        revoked,
        lineage,
    })
}

/// ITEM-010: replaces the unacknowledged candidate at `expected_generation`
/// (a lost or unpublished one included) with a newly minted one, and
/// revokes every replaced candidate in the view in the same publication.
pub(super) fn replace_published_candidate(
    ops: &Operations,
    objects: &Objects,
    intent: &Intent,
    expected_generation: u64,
    grant: &CandidateGrant,
    now: u64,
) -> Result<Minted, ApiError> {
    let (candidate, token, generation, revoked, lineage) =
        mint_candidate(ops, objects, intent, grant, Some(expected_generation), now)?;
    record_delivery(
        || ops.replace_candidate(&intent.operation_id, expected_generation, candidate.id()),
        generation,
        candidate.id(),
        &revoked,
    )?;
    publish_view(objects, intent, generation, &candidate, &revoked, now)?;
    Ok(Minted {
        token,
        generation,
        credential_id: candidate.id().to_owned(),
        revoked,
        lineage,
    })
}

/// ITEM-010: activates a create once readiness is proven and the credential
/// delivery acknowledged: publishes the writer-only route (no reader is
/// ever started here; EPIC-005), releases the guard and seals `succeeded`.
/// The acknowledged credential must already be live in the published view,
/// bound to the tenant and seeded lineage, recorded there as this
/// operation's candidate at the acknowledged delivery generation with
/// exactly the delivery's replaced candidates, and every replaced candidate
/// revoked there; only [`publish_candidate`] (the `issue-credentials`
/// action) publishes it for a reserved tenant. The proof must be clocked:
/// a causal one is refused (`serving_freshness_unproven`) before any
/// route write, since the routed writer could not serve without a clock
/// proof. Nothing outside tests supplies one yet, so production fails
/// closed here.
/// `now` timestamps bookkeeping; only a new route write needs a fresh
/// credential observation from `clock`. A committed receipt needs none.
#[allow(clippy::too_many_arguments)]
pub(super) fn activate_create(
    ops: &Operations,
    objects: &Objects,
    guards: &Guards,
    intent: &Intent,
    route: &Route,
    proof: &Proof,
    delivered: &Delivered,
    now: u64,
    mut clock: impl FnMut() -> Result<u64, ApiError>,
) -> Result<Sealed, ApiError> {
    if intent.kind() != Kind::Create || delivered.operation_id != intent.operation_id {
        return Err(invalid("not this create operation's proof or delivery"));
    }
    if ops.terminal(&intent.operation_id)?.is_some() {
        // A retry after the seal: report the same sealed outcome.
        return ops.release(objects, intent, now);
    }
    let route_invalid = || {
        conflict(
            "activation_route_invalid",
            "the route is not the proven writer-only route of the seeded lineage and epoch",
        )
    };
    // A crash after the route CAS: the durable receipt is the proof that
    // ran; a later checkpoint (another readiness digest) or an expired or
    // revoked credential must not strand it. Only this operation's exact
    // committed route is accepted.
    let (snapshot, _) = objects.read()?;
    if let Some(Slot::Reserved {
        receipt: Some(receipt),
        ..
    }) = holds(&snapshot, intent)
        && receipt.operation_id == intent.operation_id
    {
        let committed = snapshot
            .record_for(&intent.tenant_id)
            .map(control_state::route_digest);
        if committed.as_deref() != Some(receipt.route_digest.as_str())
            || control_state::route_digest(route) != receipt.route_digest
        {
            return Err(route_invalid());
        }
        guards.release(&intent.tenant_id, &intent.operation_id)?;
        return ops.release(objects, intent, now);
    }
    if !proof.clocked {
        return Err(serving_freshness_unproven());
    }
    if !proof.authenticated {
        return Err(validator_signer_unproven());
    }
    let journal = ops.journal(&intent.operation_id)?;
    let seed = recorded_seed(&journal).ok_or_else(seed_unrecorded)?;
    if proof.operation_id != intent.operation_id
        || control_state::route_digest(route) != proof.route_digest
        || !writer_only(route, intent, seed.lineage, proof.epoch)
        || route.lineage != proof.lineage
        || seed::custody::first_writer::started(&journal) != proof.successor.is_some()
    {
        return Err(route_invalid());
    }
    let mut previous = now;
    activate_checked(ops, objects, intent, route, &proof.digest, now, |current| {
        if let Some(successor) = &proof.successor {
            successor.retain(ops, guards, current, intent, &proof.digest)?;
        }
        let at = clock()?;
        if at < previous {
            return Err(conflict(
                "activation_clock_regressed",
                "the clock moved backwards during activation",
            ));
        }
        previous = at;
        if current.live_credential(&delivered.credential_id, at)
            != Some((Some(intent.tenant_id.clone()), seed.lineage))
        {
            return Err(conflict(
                "credential_view_unpublished",
                "the acknowledged credential is not live in the published view for this tenant and lineage",
            ));
        }
        if delivered
            .revoked
            .iter()
            .any(|id| current.live_credential(id, at).is_some())
        {
            return Err(conflict(
                "candidate_revocation_unconfirmed",
                "a replaced candidate credential is still live",
            ));
        }
        if !current.records_publication(
            &intent.tenant_id,
            &intent.operation_id,
            delivered.generation,
            &delivered.credential_id,
            &delivered.revoked,
        ) {
            return Err(conflict(
                "credential_view_unpublished",
                "the published view does not record the acknowledged credential as this operation's candidate at its delivery generation",
            ));
        }
        Ok(())
    })?;
    guards.release(&intent.tenant_id, &intent.operation_id)?;
    ops.release(objects, intent, previous)
}

pub(super) fn writer_app(operation: &str) -> Option<String> {
    aca::bound_app_name(operation, "writer")
}

pub(super) fn writer_projection(tenant: &str, audience: &str, object: &str, s_ctl_ms: u64) -> bool {
    use seed::custody::runtime;
    audience == runtime::audience(tenant)
        && object == runtime::CONTROL_OBJECT
        && s_ctl_ms == runtime::S_CTL_MS
}

// ---------------------------------------------------------------- routes

// DD-009 E7 lane I (item 8): K's ABSENT plan inputs over a claimed invocation.
mod absent_inputs;
mod aca;
mod admin;
mod archive_target;
mod arm;
mod binding;
// DD-009 E7 item 0 amendment 2: the S8 campaign binding's product half.
mod campaign_binding;
// DD-009 decision 41: the D9 v1 readers behind G's `LiveBindings`.
mod d9_readers;
mod digest;
// DD-009 decision 41 W6: post-checkpoint drv requests at fixed locators.
mod drv_request;
// DD-009 decision 41 (P5): the D9 acceptance verb's core over a W6 request.
mod d9_accept;
pub(super) mod guard;
// DD-009 E7 packet B: the production no-reader sources (K3's `Sources`).
pub(super) mod no_reader_sources;
// DD-009 E7: the frozen B→K seam (lane I's item-0 amendment).
pub(super) mod no_readers_seam;
pub(super) mod projection;
mod reader_inputs;
mod ready;
mod resource_id;
mod seed;
// DD-009 E7 lane I (CR-I8-2): the successor route's decode and checks.
mod successor_route;
// DD-009 E7 lane I: the suffix's invocation context and qualified runner.
mod suffix_context;
// DD-009 E7 lane I (item 8): V's custody view over a claimed invocation.
mod suffix_custody;
// DD-009 slice E: the transfer suffix's journal methods. The file sits with
// the suffix's other files, but the module is this one's child, so it
// shares the journal's private compare-and-swap, fence and high-water
// helpers instead of keeping a second owner store (ruling D1).
#[path = "failover_suffix/journal.rs"]
mod suffix_journal;
// DD-009 slice E, E6: the seal and the release of a transfer whose suffix
// completed.
mod suffix_seal;
mod transfer;
// DD-009 E7 item 0 amendment 3 (lane I): one invocation's trusted inputs,
// of which G's `LiveBindings`, B's campaign, K's ABSENT plan inputs and
// V's suffix custody are views.
pub(super) mod trusted_invocation;
mod worker;

pub(super) use admin::{Deployments, refuse_managed_tenant};
pub use admin::{TenantDeployments, TenantDeploymentsConfig, tenant_deployment_command};
#[cfg(test)]
pub(in crate::server) use binding::Binding;
pub(in crate::server) use suffix_journal::SuffixOwned;
pub(in crate::server) use transfer::TransferLanded;
#[cfg(test)]
pub(in crate::server) mod landed_fixture;

pub(in crate::server) use seed::install::{
    Interlock, InterlockGuard, is_opened_file, maintenance_interlock,
};
pub(in crate::server) use seed::no_readers_authorization::AbsentSeedApproval;

/// What the writer reports on its authenticated collection listing of a
/// generated seed install into the database `db` it serves: only while that
/// open file is the entry at the installer's fixed path (which the admitted
/// writer argument pins); see [`seed::install::served_install_report`].
/// `None` reports nothing.
pub(in crate::server) fn seed_install_report(db: &crate::Database) -> Option<Value> {
    seed::install::served_install_report(std::path::Path::new(seed::install::DATABASE_PATH), db)
}

/// DD-009 S5 23(c): one publication of `vlite-server authority seed-publish`,
/// over the private seed types (S2 owns its parsing and policy admission).
/// The seed is always unencrypted and initialized from the empty manifest.
pub(super) struct SeedPublication {
    installation: String,
    scope: String,
    staging: std::path::PathBuf,
    seed_id: String,
    config: seed::SeedConfig,
}

impl SeedPublication {
    /// Refuses unsupported dimensions before any effect.
    pub(super) fn new(
        installation: String,
        scope: String,
        staging: std::path::PathBuf,
        seed_id: String,
        dimensions: usize,
    ) -> Result<Self, ApiError> {
        let config =
            seed::SeedConfig::new(dimensions, seed::Encryption::None, br#"{"mode":"empty"}"#)?;
        Ok(Self {
            installation,
            scope,
            staging,
            seed_id,
            config,
        })
    }

    /// Runs the facade and returns its serialized receipt.
    pub(super) fn publish(
        &self,
        authority: &AuthorityStore,
        sets: &super::cloud_backup::Sets,
        guards: &Guards,
        policy: &super::cloud_backup::PolicyCapture,
    ) -> Result<serde_json::Value, ApiError> {
        let receipt = seed::bootstrap::seed_publish(&seed::bootstrap::Publish {
            authority,
            sets,
            guards,
            policy,
            installation: &self.installation,
            scope: &self.scope,
            staging: &self.staging,
            seed_id: &self.seed_id,
            config: &self.config,
        })?;
        serde_json::to_value(receipt).map_err(internal)
    }

    pub(super) fn publish_approved(
        &self,
        authority: &AuthorityStore,
        sets: &super::cloud_backup::Sets,
        guards: &Guards,
        policy: &super::cloud_backup::PolicyCapture,
        approval: &AbsentSeedApproval,
        target_bytes: &[u8],
    ) -> Result<serde_json::Value, ApiError> {
        seed::no_readers_authorization::approved_publish(
            &seed::bootstrap::Publish {
                authority,
                sets,
                guards,
                policy,
                installation: &self.installation,
                scope: &self.scope,
                staging: &self.staging,
                seed_id: &self.seed_id,
                config: &self.config,
            },
            approval,
            target_bytes,
        )
        .map_err(seed::no_readers_authorization::api)
    }
}

/// design-tenant-provisioning ITEM-004: the managed tenant-deployment routes.
pub(super) fn routes() -> Router<Service> {
    Router::new()
        .route("/v1/admin/tenant-deployments", post(admin::create))
        .route(
            "/v1/admin/tenant-deployments/{tenant}/readers",
            post(admin::readers),
        )
        .route(
            "/v1/admin/tenant-deployments/{tenant}/migrations",
            post(admin::migrate),
        )
        .route(
            "/v1/admin/tenant-deployments/{tenant}/retire",
            post(admin::retire),
        )
        .route(
            "/v1/admin/tenant-deployment-operations",
            get(admin::operation_list),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}",
            get(admin::operation_status),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/reader-plan",
            post(admin::operation_reader_plan),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/approve-readers",
            post(admin::operation_approve_readers),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/ready",
            post(admin::operation_ready),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/seed-writer",
            post(admin::operation_seed_writer),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/deliver-writer-key",
            post(admin::operation_deliver_writer_key),
        )
        .route(
            "/v1/admin/tenant-deployment-operations/{operation}/{action}",
            post(admin::operation_action),
        )
}

#[cfg(test)]
mod candidate_tests;
#[cfg(test)]
mod seed_tests;
#[cfg(test)]
mod tests;
