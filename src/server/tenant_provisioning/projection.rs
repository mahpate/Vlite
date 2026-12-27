//! design-tenant-provisioning ITEM-006: the tenant-only backend control
//! projection and its upstream freshness witness (PRD section 3.4).
//!
//! The control worker (`Publisher`) derives one tenant's view from a new
//! read of the shared control state: the tenant record, either its
//! directory route (`active`) or an operation-bound read-only validation
//! admission on a tenant reserved for `create` and still unrouted
//! (`pending`), the source generation `A` and digest, and a witness: a
//! revision, the wall time taken *before* the source read and a deadline of
//! that time plus the existing S_ctl, so a slow read consumes the budget.
//! No credential (hash or otherwise) and no other tenant is ever in it.
//! Publishing writes nothing to the control state, so the public gateway,
//! which routes by the control-state directory, never sees a pending
//! tenant. Publication is a compare-and-swap against the projection ETag
//! (or absence) pinned before the source read starts, so a write during that
//! read is a conflict, not a predecessor; it refuses a source,
//! read-start or revision regression, and other source content at the same
//! generation (a fork, as `control_state::Poller` refuses); the publisher
//! keeps no cache, so a restarted or resumed worker publishes only from a
//! new source read.
//!
//! A backend (`Reader`) accepts an active (routed) or revoked witness only
//! with a `ClockProof`, the approved pairwise clock uncertainty backed by
//! qualified evidence; without one every such decision is 503
//! `projection_freshness_unproven` (OD-005), and there is no production
//! constructor. Without a proof a backend decides causally, and only for a
//! pending validation admission: that witness is valid for its own budget
//! (at most S_ctl) on the backend's monotonic clock from the start of the
//! first read that returned its revision (so the read and the wait for the
//! lock consume the budget), never renewed by rereads, and withdrawn by the
//! first non-pending witness. A monotonic clock that goes backwards is a
//! sticky `projection_clock_regressed`. No wall clock is compared and no
//! proof is implied.
//! The monotonic clock is the local freshness clock (feature-aca-ha
//! ITEM-020): on Linux `CLOCK_BOOTTIME`, so a system suspend the kernel
//! reports consumes a budget. When it cannot be read, a poll or decision
//! is 503 `projection_clock_unavailable` and changes nothing.
//! With a proof, a new revision's remaining validity,
//! `deadline - wall - uncertainty`, is anchored to the monotonic clock and
//! never extended by rereading the same witness, however healthy the
//! projection reads are. A wall clock that falls behind the monotonic one by
//! more than the uncertainty is a sticky `projection_clock_regressed`.
//! A source-read start ahead of the consumer by more than that same proven
//! uncertainty is `projection_freshness_unproven`, including on a first read
//! after restart; it cannot grant an extra freshness budget.
//! Once either clock expires an accepted witness, wall-clock motion within
//! the allowance cannot make that witness fresh again.
//!
//! Pending publication does not qualify Active serving (see the PRD,
//! section 15). A backend opts in only by its
//! `--gateway-trust-file`'s `control_projection` (exclusive with
//! `control_state`, so there is no full-feed fallback); without a clock
//! proof it serves only a pending validation and refuses a routed tenant.
//! Only a `create`
//! reservation can carry a pending admission.
#![cfg_attr(not(test), allow(dead_code))]

use super::*;
use crate::server::control_state::PollThread;
use crate::server::credentials::{Grant, Op};
use crate::server::principal_envelope::Refusal;
use std::sync::{Mutex, PoisonError, Weak};
use std::time::Duration;

pub(in crate::server) const SCHEMA: &str = "vlite.control-projection/1";
const MAX_PROJECTION_BYTES: u64 = 64 * 1024;
/// The only operations a pending validator's grant may allow.
pub(super) const READ_ONLY: &[Op] = &[Op::Read, Op::Search, Op::GraphRead];

/// An operation-bound validation admission: only the control worker's
/// validator credential for `operation_id`, read-only, at one backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Pending {
    pub(in crate::server) operation_id: String,
    pub(in crate::server) audience: String,
    pub(in crate::server) lineage: u64,
    /// The credential ID of the operation's validator.
    pub(in crate::server) validator: String,
}

impl Pending {
    fn valid(&self) -> bool {
        is_hex(&self.operation_id, 32)
            && text(&self.audience)
            && self.lineage != 0
            && text(&self.validator)
            && self.validator.len() <= 64
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
enum Admission {
    Active { route: Route },
    Pending { pending: Pending },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Projection {
    schema: String,
    tenant_id: String,
    /// Absent when the source no longer has a live tenant record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tenant: Option<tenants::Tenant>,
    /// Absent when nothing admits the tenant here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admission: Option<Admission>,
    source_generation: u64,
    source_digest: String,
    witness_revision: u64,
    read_start_unix_ms: u64,
    deadline_unix_ms: u64,
}

fn text(value: &str) -> bool {
    !value.is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
}

fn unavailable(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
}

fn conflict(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn invalid() -> ApiError {
    unavailable("projection_invalid", "the control projection is invalid")
}

fn stale() -> ApiError {
    unavailable(
        "projection_stale",
        "the control projection's freshness deadline has passed",
    )
}

fn clock_unavailable() -> ApiError {
    unavailable(
        "projection_clock_unavailable",
        "the local clock cannot be read",
    )
}

pub(super) fn source_digest(snapshot: &Snapshot) -> String {
    sha256_hex(&serde_json::to_vec(snapshot).expect("a snapshot always serializes"))
}

/// A Pending response to the same nonce cannot stand in for this Active view.
pub(super) fn active_challenge(
    challenge: &str,
    generation: u64,
    source: &str,
    route: &Route,
    validator: &str,
) -> String {
    let fields = (
        "vlite.active-reader-probe/1",
        challenge,
        generation,
        source,
        control_state::route_digest(route),
        validator,
    );
    sha256_hex(&serde_json::to_vec(&fields).expect("probe fields always serialize"))
}

/// Bind the *answer* to what this replica mounted. The signed request
/// carries no expected file digest for the replica to echo.
pub(super) fn mounted_challenge(challenge: &str, report: &Value) -> Result<String, ApiError> {
    let digest = report["projection_sha256"]
        .as_str()
        .filter(|digest| report["role"] == "reader" && is_hex(digest, 64))
        .ok_or_else(invalid)?;
    Ok(sha256_hex(
        format!("vlite.reader-mount/1\0{challenge}\0{digest}").as_bytes(),
    ))
}

impl Projection {
    pub(super) fn check_window(&self, now: u64) -> Result<(), ApiError> {
        if !(self.read_start_unix_ms..self.deadline_unix_ms).contains(&now) {
            return Err(stale());
        }
        Ok(())
    }

    pub(super) fn remaining_window(&self, now: u64) -> Result<Duration, ApiError> {
        self.check_window(now)?;
        Ok(Duration::from_millis(self.deadline_unix_ms - now))
    }

    fn valid(&self, tenant: &str, s_ctl_ms: u64) -> bool {
        self.schema == SCHEMA
            && self.tenant_id == tenant
            && self
                .tenant
                .as_ref()
                .is_none_or(|record| record.id == tenant)
            && self.source_generation > 0
            && self.witness_revision > 0
            && is_hex(&self.source_digest, 64)
            && self.deadline_unix_ms > self.read_start_unix_ms
            && self.deadline_unix_ms - self.read_start_unix_ms <= s_ctl_ms
            && match &self.admission {
                None => true,
                Some(Admission::Active { route }) => {
                    route.tenant == tenant && text(&route.audience)
                }
                Some(Admission::Pending { pending }) => pending.valid() && self.tenant.is_some(),
            }
    }

    pub(in crate::server) fn source_generation(&self) -> u64 {
        self.source_generation
    }

    pub(in crate::server) fn witness_revision(&self) -> u64 {
        self.witness_revision
    }

    /// The operation of a pending validation admission, if this is one.
    pub(in crate::server) fn pending_operation(&self) -> Option<&str> {
        match &self.admission {
            Some(Admission::Pending { pending }) => Some(&pending.operation_id),
            _ => None,
        }
    }

    /// Whether `next` only renews this pending witness: the next revision
    /// of the same source read, admitting the same validation of the same
    /// tenant record, so it authorizes exactly what this one did.
    fn renewed_by(&self, next: &Projection) -> bool {
        let record = |projection: &Projection| serde_json::to_value(&projection.tenant).ok();
        self.pending_operation().is_some()
            && self.witness_revision.checked_add(1) == Some(next.witness_revision)
            && self.tenant_id == next.tenant_id
            && self.admission == next.admission
            && self.source_generation == next.source_generation
            && self.source_digest == next.source_digest
            && record(self).is_some_and(|this| Some(this) == record(next))
    }

    /// Whether an envelope for `tenant` naming `audience` is served by this
    /// backend of database `lineage`.
    pub(in crate::server) fn serves(
        &self,
        tenant: Option<&str>,
        audience: &str,
        lineage: Option<u64>,
    ) -> bool {
        tenant == Some(self.tenant_id.as_str())
            && match &self.admission {
                Some(Admission::Active { route }) => {
                    route.audience == audience && lineage == Some(route.lineage)
                }
                Some(Admission::Pending { pending }) => {
                    pending.audience == audience && lineage == Some(pending.lineage)
                }
                None => false,
            }
    }

    /// Admits a verified envelope grant for the projected tenant. Under a
    /// pending admission only the operation's validator is admitted: its API
    /// credential (not a signed-in session) bound to the pending lineage,
    /// and only with a read-only grant; the request is then still checked
    /// by the usual permission rules.
    pub(in crate::server) fn admit_grant(&self, grant: &Grant) -> Result<(), ApiError> {
        if let Some(Admission::Pending { pending }) = &self.admission {
            if grant.id != pending.validator
                || !grant.api_credential
                || grant.lineage != pending.lineage
            {
                return Err(Refusal::Tenant.error());
            }
            if !grant.allows_only(READ_ONLY) {
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "pending_validation_read_only",
                    "a pending validation admits only read-only operations",
                ));
            }
        }
        self.admit(&self.tenant_id)
    }

    /// Tenant admission (unknown or deleted: 503, suspended: 403).
    pub(in crate::server) fn admit(&self, tenant: &str) -> Result<(), ApiError> {
        tenants::admit(self.tenant.as_slice(), tenant).map(drop)
    }

    pub(in crate::server) fn tenant_quota(
        &self,
        tenant: &str,
    ) -> Result<Option<tenants::Tenant>, ApiError> {
        tenants::quota_in(self.tenant.as_slice(), tenant)
    }
}

/// The tenant's record and admission in `snapshot`. A pending admission
/// needs the tenant unrouted and its slot reserved for `create` by
/// `pending.operation_id`, not cancelled and without a receipt.
fn derive(
    snapshot: &Snapshot,
    tenant: &str,
    pending: Option<&Pending>,
) -> Result<(Option<tenants::Tenant>, Option<Admission>), ApiError> {
    let record = snapshot.tenant_quota(tenant).ok().flatten();
    let admission = match (snapshot.record_for(tenant), pending) {
        (Some(route), None) => Some(Admission::Active {
            route: route.clone(),
        }),
        (None, None) => None,
        (None, Some(pending))
            if pending.valid()
                && record.is_some()
                && matches!(
                    snapshot.lifecycle(tenant).map(|entry| &entry.slot),
                    Some(Slot::Reserved {
                        operation_id,
                        kind: Kind::Create,
                        cancellation_requested: false,
                        receipt: None,
                        ..
                    }) if *operation_id == pending.operation_id
                ) =>
        {
            Some(Admission::Pending {
                pending: pending.clone(),
            })
        }
        _ => {
            return Err(conflict(
                "projection_pending_unbound",
                "a pending admission needs the tenant unrouted and reserved for create by this operation",
            ));
        }
    };
    Ok((record, admission))
}

/// The published projection, its byte digest and ETag.
fn read(
    store: &dyn ObjectStore,
    name: &str,
    tenant: &str,
    s_ctl_ms: u64,
) -> Result<Option<(Projection, String, String)>, ApiError> {
    let blob = match store.get(name, MAX_PROJECTION_BYTES) {
        Ok(blob) => blob,
        Err(StoreError::NotFound) => return Ok(None),
        Err(StoreError::TooLarge) => return Err(invalid()),
        Err(_) => {
            return Err(unavailable(
                "projection_unavailable",
                "the control projection could not be read",
            ));
        }
    };
    let projection = serde_json::from_slice::<Projection>(&blob.bytes)
        .ok()
        .filter(|projection| projection.valid(tenant, s_ctl_ms))
        .ok_or_else(invalid)?;
    Ok(Some((projection, sha256_hex(&blob.bytes), blob.etag)))
}

enum Publication {
    Explicit,
    Bootstrap,
    Initial,
    Renewal,
}

/// The control worker's side: one tenant's projection object.
#[derive(Clone)]
pub(in crate::server) struct Publisher {
    source: Objects,
    store: Arc<dyn ObjectStore>,
    name: String,
    s_ctl_ms: u64,
}

impl Publisher {
    pub(in crate::server) fn new(
        source: Objects,
        store: Arc<dyn ObjectStore>,
        name: impl Into<String>,
        s_ctl_ms: u64,
    ) -> Result<Self, &'static str> {
        if s_ctl_ms == 0 {
            return Err("S_ctl must be positive");
        }
        Ok(Self {
            source,
            store,
            name: name.into(),
            s_ctl_ms,
        })
    }

    /// The shared control state this publisher reads.
    pub(in crate::server) fn source(&self) -> &Objects {
        &self.source
    }

    /// Observe only. A probe cannot publish, renew or reinstate admission.
    pub(super) fn observe_pending(
        &self,
        tenant: &str,
        pending: &Pending,
        snapshot: &Snapshot,
        wall: impl FnOnce() -> u64,
    ) -> Result<(Projection, String), ApiError> {
        let (current, _, etag) =
            read(&*self.store, &self.name, tenant, self.s_ctl_ms)?.ok_or_else(missing)?;
        let (record, admission) = derive(snapshot, tenant, Some(pending))?;
        if etag.trim().is_empty()
            || current.source_generation != snapshot.generation()
            || current.source_digest != source_digest(snapshot)
            || current.admission != admission
            || serde_json::to_value(&current.tenant).map_err(internal)?
                != serde_json::to_value(record).map_err(internal)?
        {
            return Err(super::proof_refused());
        }
        current.check_window(wall())?;
        Ok((current, etag))
    }

    /// A readiness check can follow a witnessed renewal, but not skip an
    /// intervening revision that might have withdrawn the admission.
    pub(super) fn confirm_pending(&self, previous: &mut Projection) -> Result<(), ApiError> {
        let (current, digest, _) =
            read(&*self.store, &self.name, &previous.tenant_id, self.s_ctl_ms)?
                .ok_or_else(super::proof_refused)?;
        if previous.pending_operation().is_none()
            || current.read_start_unix_ms < previous.read_start_unix_ms
            || !(previous.renewed_by(&current)
                || digest
                    == sha256_hex(
                        &serde_json::to_vec(previous).expect("a projection always serializes"),
                    ))
        {
            return Err(super::proof_refused());
        }
        *previous = current;
        Ok(())
    }

    /// Issues a new witness for `tenant` from a new source read; `wall`
    /// (Unix ms) is read before it. Nothing is written on any refusal.
    pub(in crate::server) fn publish(
        &self,
        tenant: &str,
        pending: Option<&Pending>,
        wall: impl Fn() -> u64,
    ) -> Result<Projection, ApiError> {
        self.publish_checked(tenant, pending, wall, |_| Ok(()))
    }

    /// Check the operation against the very snapshot that supplies the witness.
    pub(super) fn publish_checked(
        &self,
        tenant: &str,
        pending: Option<&Pending>,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        self.update(tenant, pending, Publication::Explicit, wall, check, || {
            Ok(())
        })
    }

    /// Automated bootstrap may start a new witness, not undo a withdrawal.
    pub(super) fn bootstrap_pending(
        &self,
        tenant: &str,
        pending: &Pending,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        self.update(
            tenant,
            Some(pending),
            Publication::Bootstrap,
            wall,
            check,
            || Ok(()),
        )
    }

    /// A one-shot grant can create only the very first witness.
    #[cfg(test)]
    pub(super) fn initialize_pending(
        &self,
        tenant: &str,
        pending: &Pending,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        self.controller_pending(tenant, pending, true, wall, check, || Ok(()))
    }

    /// A periodic refresh has no authority to start or restore admission.
    pub(super) fn renew_pending(
        &self,
        tenant: &str,
        pending: &Pending,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        self.controller_pending(tenant, pending, false, wall, check, || Ok(()))
    }

    pub(super) fn controller_pending(
        &self,
        tenant: &str,
        pending: &Pending,
        initial: bool,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
        before_write: impl FnOnce() -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        let mode = if initial {
            Publication::Initial
        } else {
            Publication::Renewal
        };
        self.update(tenant, Some(pending), mode, wall, check, before_write)
    }

    fn update(
        &self,
        tenant: &str,
        pending: Option<&Pending>,
        publication: Publication,
        wall: impl Fn() -> u64,
        check: impl FnOnce(&Snapshot) -> Result<(), ApiError>,
        before_write: impl FnOnce() -> Result<(), ApiError>,
    ) -> Result<Projection, ApiError> {
        if !is_hex(tenant, 32) {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "projection_request_invalid",
                "the tenant ID must be 32 lowercase hex",
            ));
        }
        // Pin the predecessor (ETag or absence) before the source read starts:
        // a write during that read is then a CAS conflict, never a
        // predecessor to rebase on.
        let current = read(&*self.store, &self.name, tenant, self.s_ctl_ms)?;
        let read_start = wall();
        let (snapshot, source_etag) = self.source.read()?;
        let (record, admission) = derive(&snapshot, tenant, pending)?;
        let source_digest = source_digest(&snapshot);
        if !matches!(publication, Publication::Explicit)
            && match &current {
                None => matches!(publication, Publication::Renewal),
                Some((old, _, _)) => {
                    matches!(publication, Publication::Initial) || old.admission != admission
                }
            }
        {
            return Err(conflict(
                "projection_pending_changed",
                "the existing projection does not admit this pending validator",
            ));
        }
        // Other content at the same `A` is a fork, not a newer source.
        if let Some((current, _, _)) = &current
            && (current.source_generation > snapshot.generation()
                || (current.source_generation == snapshot.generation()
                    && current.source_digest != source_digest)
                || current.read_start_unix_ms > read_start)
        {
            return Err(conflict(
                "projection_regressed",
                "a newer witness is already published; nothing was written",
            ));
        }
        let projection = Projection {
            schema: SCHEMA.to_owned(),
            tenant_id: tenant.to_owned(),
            tenant: record,
            admission,
            source_generation: snapshot.generation(),
            source_digest,
            witness_revision: current
                .as_ref()
                .map_or(Some(1), |(current, _, _)| {
                    current.witness_revision.checked_add(1)
                })
                .ok_or_else(invalid)?,
            read_start_unix_ms: read_start,
            deadline_unix_ms: read_start.checked_add(self.s_ctl_ms).ok_or_else(invalid)?,
        };
        let bytes = serde_json::to_vec(&projection).expect("a projection always serializes");
        let cond = match &current {
            Some((_, _, etag)) => Cond::Match(etag),
            None => Cond::Create,
        };
        check(&snapshot)?;
        // Any pending validation, explicit included, holds only on that source.
        if pending.is_some() {
            if source_etag.trim().is_empty() || self.source.read()?.1 != source_etag {
                return Err(conflict(
                    "projection_source_changed",
                    "control state changed during pending validation",
                ));
            }
            // The final source read can block after local consent was checked.
            before_write()?;
            if !(read_start..projection.deadline_unix_ms).contains(&wall()) {
                return Err(stale());
            }
        }
        match self.store.put(&self.name, &bytes, cond) {
            Ok(_) => Ok(projection),
            Err(StoreError::Conflict) => Err(conflict(
                "projection_conflict",
                "another publisher wrote the projection first; nothing was written",
            )),
            Err(StoreError::Unknown(_)) => Err(unavailable(
                "projection_indeterminate",
                "the projection write outcome is unknown; read it before retrying",
            )),
            Err(_) => Err(unavailable(
                "projection_unavailable",
                "the control projection could not be written",
            )),
        }
    }
}

/// The approved pairwise clock uncertainty, backed by qualified clock
/// evidence (OD-005). Nothing can produce one outside tests yet: no
/// configured number, flag, file or caller assertion is clock evidence.
/// The missing prerequisite is separately acquired run-wide calibration
/// covering the source/publisher/consumer clocks and their exact process
/// lifetimes, from the source read through the unchanged witness deadline.
/// Endpoint samples without an independent continuity envelope cannot supply
/// it, nor can a proof from a process lifetime before a restart.
pub(in crate::server) struct ClockProof {
    uncertainty_ms: u64,
}

impl ClockProof {
    #[cfg(test)]
    pub(in crate::server) fn for_test(uncertainty_ms: u64) -> Self {
        Self { uncertainty_ms }
    }
}

fn unproven() -> ApiError {
    unavailable(
        "projection_freshness_unproven",
        "no qualified clock proof covers the projection's freshness",
    )
}

struct Accepted {
    projection: Arc<Projection>,
    digest: String,
    /// Monotonic ms at which the witness expires here.
    expires: u64,
}

fn missing() -> ApiError {
    unavailable(
        "projection_missing",
        "the control projection is not published",
    )
}

fn not_read() -> ApiError {
    unavailable(
        "projection_unavailable",
        "the control projection has not been read",
    )
}

impl Accepted {
    /// Refuses a witness that does not succeed this one: an older revision,
    /// source generation or read start, other content at the same source
    /// generation (a fork) or at the same revision.
    fn check_succession(&self, projection: &Projection, digest: &str) -> Result<(), ApiError> {
        let old = &self.projection;
        if projection.witness_revision < old.witness_revision
            || projection.source_generation < old.source_generation
            || (projection.source_generation == old.source_generation
                && projection.source_digest != old.source_digest)
            || projection.read_start_unix_ms < old.read_start_unix_ms
            || (projection.witness_revision == old.witness_revision && digest != self.digest)
        {
            return Err(unavailable(
                "projection_regressed",
                "the control projection went backwards",
            ));
        }
        Ok(())
    }

    /// Causal mode's decision on this witness at monotonic `mono`.
    fn causal(&self, mono: u64) -> Result<u64, ApiError> {
        if self.projection.pending_operation().is_none() {
            return Err(unproven());
        }
        if mono >= self.expires {
            return Err(stale());
        }
        Ok(self.projection.source_generation)
    }

    fn expired(&mut self, wall: u64, mono: u64, uncertainty: u64) -> bool {
        if wall.saturating_add(uncertainty) >= self.projection.deadline_unix_ms {
            // Remember wall expiry on the monotonic clock too; a later wall
            // correction within the allowance must not revive this witness.
            self.expires = self.expires.min(mono);
        }
        mono >= self.expires
    }
}

#[derive(Default)]
struct State {
    accepted: Option<Accepted>,
    /// Causal mode: the unexpired earlier pending witnesses `accepted` only
    /// renews (`Projection::renewed_by`, unbroken) that a response they
    /// admitted still holds, each with its own expiry, so that such a
    /// response is judged by its own (`Reader::confirm_with`).
    renewed: Vec<Renewed>,
    /// (wall, monotonic) ms of the latest clock check.
    anchor: Option<(u64, u64)>,
    /// A clock went backwards (the wall clock with a proof, the monotonic
    /// clock without one); sticky until a restart.
    regressed: bool,
    /// Causal mode: the latest monotonic ms sampled under the lock.
    mono: u64,
}

/// A renewed causal witness. Weak, so that only an outstanding decision
/// (`Witness`) keeps it, and each poll forgets it once dropped or expired.
struct Renewed {
    projection: Weak<Projection>,
    digest: String,
    /// Monotonic ms at which the witness expires here.
    expires: u64,
}

impl State {
    /// Serialize causal clock samples, not the store read between them.
    /// A backwards step could revive a witness, so refusal is sticky.
    fn monotonic(&mut self, mono: u64) -> Result<u64, ApiError> {
        self.regressed |= self.mono > mono;
        self.mono = mono;
        if self.regressed {
            return Err(unavailable(
                "projection_clock_regressed",
                "the monotonic clock went backwards; restart",
            ));
        }
        Ok(mono)
    }

    /// Forgets the renewed witnesses no decision holds or that have expired.
    fn trim(&mut self, mono: u64) {
        self.renewed
            .retain(|renewed| mono < renewed.expires && renewed.projection.strong_count() > 0);
    }
}

/// A backend's view of its tenant's projection.
pub(in crate::server) struct Reader {
    store: Arc<dyn ObjectStore>,
    name: String,
    tenant: String,
    s_ctl_ms: u64,
    clock: Option<ClockProof>,
    /// The local freshness clock in ms (ITEM-020); `None` when unreadable.
    elapsed: fn() -> Option<u64>,
    state: Mutex<State>,
    worker: PollThread,
}

impl Reader {
    pub(in crate::server) fn new(
        store: Arc<dyn ObjectStore>,
        name: impl Into<String>,
        tenant: &str,
        s_ctl_ms: u64,
        clock: Option<ClockProof>,
    ) -> Result<Self, &'static str> {
        if s_ctl_ms == 0 || !is_hex(tenant, 32) {
            return Err("S_ctl must be positive and the tenant 32 lowercase hex");
        }
        Ok(Self {
            store,
            name: name.into(),
            tenant: tenant.to_owned(),
            s_ctl_ms,
            clock,
            elapsed: crate::server::freshness_clock::now_ms,
            state: Mutex::new(State::default()),
            worker: PollThread::default(),
        })
    }

    /// Starts the poll thread; `on_poll` sees each poll's outcome (the
    /// source generation or the refusal).
    pub(in crate::server) fn start(
        self: &Arc<Self>,
        interval: Duration,
        on_poll: impl Fn(Result<u64, ApiError>) + Send + 'static,
    ) -> std::io::Result<()> {
        let reader = self.clone();
        self.worker
            .start("control-projection-poll", interval, move || {
                on_poll(reader.poll())
            })
    }

    /// Stops and joins the poll thread (at most one in-flight read).
    pub(in crate::server) fn stop(&self) {
        self.worker.stop();
    }

    /// (wall, monotonic) now, in ms; `None` when the monotonic (local
    /// freshness) clock cannot be read.
    fn now(&self) -> Option<(u64, u64)> {
        Some((crate::server::admin::now_ms() as u64, (self.elapsed)()?))
    }

    pub(in crate::server) fn poll(&self) -> Result<u64, ApiError> {
        self.poll_with(|| self.now())
    }

    pub(in crate::server) fn current(&self) -> Result<Arc<Projection>, ApiError> {
        self.current_with(|| self.now())
    }

    /// The uncertainty, or a refusal without a clock proof or after a wall
    /// clock regression (sticky until a restart with a proven clock). The
    /// wall clock is checked against the monotonic clock, so drift between
    /// them beyond the proven uncertainty also trips it: a qualified clock
    /// proof must bound that drift over the backend's lifetime (OD-005).
    fn check_clock(&self, state: &mut State, wall: u64, mono: u64) -> Result<u64, ApiError> {
        let Some(proof) = &self.clock else {
            return Err(unproven());
        };
        if !state.regressed {
            match state
                .anchor
                .map(|(w, m)| mono.checked_sub(m).map(|elapsed| w.saturating_add(elapsed)))
            {
                None => state.anchor = Some((wall, mono)),
                Some(Some(expected)) if wall.saturating_add(proof.uncertainty_ms) >= expected => {
                    state.anchor = Some((wall.max(expected), mono));
                }
                Some(_) => state.regressed = true,
            }
        }
        if state.regressed {
            return Err(unavailable(
                "projection_clock_regressed",
                "the wall clock went backwards; restart with a proven clock",
            ));
        }
        Ok(proof.uncertainty_ms)
    }

    /// One projection read at (`wall`, `mono`) ms. A new witness revision
    /// is anchored to `mono`; a reread of the same one changes nothing.
    /// Returns the source generation.
    #[cfg(test)]
    pub(in crate::server) fn poll_at(&self, wall: u64, mono: u64) -> Result<u64, ApiError> {
        self.poll_with(|| Some((wall, mono)))
    }

    /// The clocks are sampled under the lock, after the read, so that
    /// concurrent callers present nondecreasing monotonic times. Without a
    /// clock proof only a pending admission is decided (`poll_causal`),
    /// which also samples the monotonic clock before the read.
    fn poll_with(&self, now: impl Fn() -> Option<(u64, u64)>) -> Result<u64, ApiError> {
        if self.clock.is_none() {
            return self.poll_causal(now);
        }
        let read = read(&*self.store, &self.name, &self.tenant, self.s_ctl_ms);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (wall, mono) = now().ok_or_else(clock_unavailable)?;
        let uncertainty = self.check_clock(&mut state, wall, mono)?;
        let (projection, digest, _) = read?.ok_or_else(missing)?;
        if let Some(accepted) = &state.accepted {
            accepted.check_succession(&projection, &digest)?;
        }
        // A causally completed source read cannot start beyond the proven
        // pairwise allowance. In particular, restart must not accept a future
        // witness and turn its clock mismatch into more than S_ctl of validity.
        if projection.read_start_unix_ms > wall.saturating_add(uncertainty) {
            return Err(unproven());
        }
        if let Some(accepted) = &mut state.accepted
            && projection.witness_revision == accepted.projection.witness_revision
        {
            // A reread never renews the witness; past its expiry the
            // poll reports the same staleness `current` refuses with.
            if accepted.expired(wall, mono, uncertainty) {
                return Err(stale());
            }
            return Ok(accepted.projection.source_generation);
        }
        let remaining = projection
            .deadline_unix_ms
            .checked_sub(wall)
            .and_then(|left| left.checked_sub(uncertainty))
            .filter(|left| *left > 0)
            .ok_or_else(stale)?;
        let generation = projection.source_generation;
        state.accepted = Some(Accepted {
            projection: Arc::new(projection),
            digest,
            expires: mono.saturating_add(remaining),
        });
        Ok(generation)
    }

    /// The projection to decide with at (`wall`, `mono`) ms.
    #[cfg(test)]
    pub(in crate::server) fn current_at(
        &self,
        wall: u64,
        mono: u64,
    ) -> Result<Arc<Projection>, ApiError> {
        self.current_with(|| Some((wall, mono)))
    }

    /// Causal mode, without a clock proof: only a pending admission is
    /// usable. Its validity is the witness's own budget (`deadline -
    /// read_start`, at most S_ctl) on this backend's monotonic clock from
    /// the start of the first read that returned that revision. The read
    /// (even if publication raced with it) and the wait for the lock
    /// consume the budget instead of adding to it, and a first response at
    /// or past its end is stale at once but still the regression floor. No
    /// wall clock is compared and no clock proof is implied. A reread never
    /// renews it (one that started earlier only shortens it); any
    /// non-pending witness (activation, revocation, cancellation) withdraws
    /// it at once and stays the regression floor. Only the operation's own
    /// validator, read-only, at an unrouted tenant can be admitted this way,
    /// so a stalled publisher can extend that validator's reads by at most
    /// S_ctl after the start of this backend's read that first returned a
    /// newer pending witness. An unreadable clock, before or after the
    /// read, refuses this poll and changes nothing. A next revision that
    /// only renews the witness admits new requests with its own budget; a
    /// response the earlier one admitted keeps that one's (`confirm_with`),
    /// which a late read of that revision still shortens, though refused as
    /// a regression.
    fn poll_causal(&self, now: impl Fn() -> Option<(u64, u64)>) -> Result<u64, ApiError> {
        let sample = || now().map(|(_, mono)| mono).ok_or_else(clock_unavailable);
        let start = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.monotonic(sample()?)?
        };
        let read = read(&*self.store, &self.name, &self.tenant, self.s_ctl_ms);
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mono = state.monotonic(sample()?)?;
        state.trim(mono);
        let (projection, digest, _) = read?.ok_or_else(missing)?;
        let expires = match projection.pending_operation() {
            Some(_) => {
                start.saturating_add(projection.deadline_unix_ms - projection.read_start_unix_ms)
            }
            None => start,
        };
        if let Some(accepted) = &mut state.accepted {
            if let Err(error) = accepted.check_succession(&projection, &digest) {
                // A late read of a renewed revision (the same bytes) still
                // shortens its expiry; it never adds or revives one.
                for renewed in state.renewed.iter_mut().filter(|r| r.digest == digest) {
                    renewed.expires = renewed.expires.min(expires);
                }
                return Err(error);
            }
            if projection.witness_revision == accepted.projection.witness_revision {
                accepted.expires = accepted.expires.min(expires);
                return accepted.causal(mono);
            }
        }
        let projection = Arc::new(projection);
        match state.accepted.take() {
            Some(old) if old.projection.renewed_by(&projection) => {
                state.renewed.push(Renewed {
                    projection: Arc::downgrade(&old.projection),
                    digest: old.digest,
                    expires: old.expires,
                });
            }
            _ => state.renewed.clear(),
        }
        state.trim(mono);
        state
            .accepted
            .insert(Accepted {
                projection,
                digest,
                expires,
            })
            .causal(mono)
    }

    /// The projection to decide with, or the fail-closed 503.
    fn current_with(
        &self,
        now: impl FnOnce() -> Option<(u64, u64)>,
    ) -> Result<Arc<Projection>, ApiError> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (wall, mono) = now().ok_or_else(clock_unavailable)?;
        if self.clock.is_none() {
            state.monotonic(mono)?;
            let accepted = state.accepted.as_mut().ok_or_else(not_read)?;
            accepted.causal(mono)?;
            return Ok(accepted.projection.clone());
        }
        let uncertainty = self.check_clock(&mut state, wall, mono)?;
        let accepted = state.accepted.as_mut().ok_or_else(not_read)?;
        if accepted.expired(wall, mono, uncertainty) {
            return Err(stale());
        }
        Ok(accepted.projection.clone())
    }

    /// `current`, and in causal mode (without a clock proof) the witness a
    /// response decided with it must still hold when complete.
    pub(in crate::server) fn witnessed(
        self: &Arc<Self>,
    ) -> Result<(Arc<Projection>, Option<Witness>), ApiError> {
        let projection = self.current()?;
        let witness = self.clock.is_none().then(|| Witness {
            reader: self.clone(),
            projection: projection.clone(),
        });
        Ok((projection, witness))
    }

    /// Only an already authenticated tenant validator can request private
    /// evidence on a clock-qualified, dedicated writer-only projection.
    pub(in crate::server) fn active_probe(
        self: &Arc<Self>,
        projection: &Arc<Projection>,
        grant: &Grant,
        kid: &str,
        generation: u64,
    ) -> Option<Witness> {
        let Admission::Active { route } = projection.admission.as_ref()? else {
            return None;
        };
        (self.clock.is_some()
            && projection.source_generation == generation
            && kid == ValidatorSigner::kid_for(&projection.tenant_id)
            && projection.admit_grant(grant).is_ok()
            && grant.api_credential
            && grant.tenant_id.as_deref() == Some(&projection.tenant_id)
            && grant.lineage == route.lineage
            && grant.allows(Op::Read)
            && grant.allows_only(READ_ONLY)
            && route.kind == control_state::Kind::Dedicated
            && route.authority_mode.is_none()
            && route.epoch.is_some_and(|epoch| epoch > 0)
            && route.read_routing == control_state::ReadRouting::WriterOnly
            && route.reader.is_none())
        .then(|| Witness {
            reader: self.clone(),
            projection: projection.clone(),
        })
    }

    /// Causal mode: whether a response decided with `projection` (from
    /// `witnessed`) may be sent now. Only while the current witness still
    /// admits (`current`) and `projection` is it, or one it only renews, and
    /// before `projection`'s own expiry: a renewal never extends it, and a
    /// withdrawal, other witness or broken clock refuses it.
    fn confirm_with(
        &self,
        projection: &Arc<Projection>,
        now: impl FnOnce() -> Option<(u64, u64)>,
    ) -> Result<(), ApiError> {
        if self.clock.is_some() {
            // Active diagnostics must finish on the very same unexpired
            // witness. Even a renewal is a reason to retry the sweep.
            return Arc::ptr_eq(&self.current_with(now)?, projection)
                .then_some(())
                .ok_or_else(stale);
        }
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, mono) = now().ok_or_else(clock_unavailable)?;
        state.monotonic(mono)?;
        let accepted = state.accepted.as_ref().ok_or_else(not_read)?;
        accepted.causal(mono)?;
        let expires = if Arc::ptr_eq(&accepted.projection, projection) {
            Some(accepted.expires)
        } else {
            // The witness holds `projection`, so its address is not reused.
            state
                .renewed
                .iter()
                .find(|renewed| std::ptr::eq(renewed.projection.as_ptr(), Arc::as_ptr(projection)))
                .map(|renewed| renewed.expires)
        };
        match expires {
            Some(expires) if mono < expires => Ok(()),
            _ => Err(stale()),
        }
    }
}

/// A causal Pending admission or a clocked Active validator observation,
/// rechecked once its response is complete.
#[derive(Clone)]
pub(in crate::server) struct Witness {
    reader: Arc<Reader>,
    projection: Arc<Projection>,
}

impl Witness {
    pub(in crate::server) fn probe_challenge(&self, raw: &str, grant: &Grant) -> Option<String> {
        match self.projection.admission.as_ref()? {
            Admission::Pending { .. } => Some(raw.to_owned()),
            Admission::Active { route } => Some(active_challenge(
                raw,
                self.projection.source_generation,
                &self.projection.source_digest,
                route,
                &grant.id,
            )),
        }
    }

    pub(in crate::server) async fn bind_reader_mount(
        &self,
        challenge: &mut String,
        mount: Option<Arc<crate::server::secret_projection::SecretProjection>>,
    ) -> Result<(), ApiError> {
        if self.projection.pending_operation().is_some() {
            return Ok(());
        }
        let mount = mount.ok_or_else(|| {
            unavailable(
                "secret_projection_unavailable",
                "missing reader projection binding",
            )
        })?;
        let report = tokio::task::spawn_blocking(move || mount.report())
            .await
            .map_err(internal)??;
        *challenge = mounted_challenge(challenge, &report)?;
        Ok(())
    }

    /// Whether the response decided with this witness may still be sent.
    pub(in crate::server) fn confirm(&self) -> Result<(), ApiError> {
        self.reader
            .confirm_with(&self.projection, || self.reader.now())
    }

    /// `confirm` at monotonic `mono` ms.
    #[cfg(test)]
    fn confirm_at(&self, mono: u64) -> Result<(), ApiError> {
        self.reader
            .confirm_with(&self.projection, || Some((0, mono)))
    }
}

#[cfg(test)]
pub(in crate::server) mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op as StoreOp};
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(in crate::server) const T: &str = "00112233445566778899aabbccddeeff";
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    pub(in crate::server) const OP: &str = "0123456789abcdef0123456789abcdef";
    pub(in crate::server) const SOURCE: &str = "control/state.json";
    pub(in crate::server) const NAME: &str = "control/projection-t.json";
    pub(in crate::server) const VALIDATOR: &str = "vvvvvvvvvvvv";
    pub(in crate::server) const S_CTL: u64 = 10_000;
    const U: u64 = 500;

    /// The source control state: T and OTHER with tenant-bound credentials,
    /// OTHER routed; T routed to `backend-t` (`routed`) or reserved for
    /// `create` by `OP` and unrouted.
    pub(in crate::server) fn world(routed: bool, lineage: u64) -> Arc<Memory> {
        let (credentials, _) = credentials::tests::issued(
            &[("aaaaaaaaaaaa", Some(T)), ("bbbbbbbbbbbb", Some(OTHER))],
            lineage,
        );
        let tenants = tenants::Store::for_test(vec![
            tenants::Tenant::for_test(T, None),
            tenants::Tenant::for_test(OTHER, None),
        ]);
        let mut directory = vec![Route::shared_for_test(OTHER)];
        if routed {
            directory.push(Route {
                audience: "backend-t".into(),
                lineage,
                ..Route::dedicated_for_test(T, 1)
            });
        }
        let snapshot = Snapshot::import(&credentials, Some(&tenants))
            .unwrap()
            .with_directory(directory);
        let memory = Arc::new(Memory::default());
        let objects = Objects::new(memory.clone(), SOURCE);
        objects.create(snapshot, 1).unwrap();
        if !routed {
            objects
                .update(1, |c| c.reserve(T, OP, Kind::Create, &"4".repeat(64)))
                .unwrap();
        }
        memory
    }

    pub(in crate::server) fn pending(audience: &str, lineage: u64) -> Pending {
        Pending {
            operation_id: OP.into(),
            audience: audience.into(),
            lineage,
            validator: VALIDATOR.into(),
        }
    }

    pub(in crate::server) fn publisher(memory: &Arc<Memory>) -> Publisher {
        Publisher::new(
            Objects::new(memory.clone(), SOURCE),
            memory.clone(),
            NAME,
            S_CTL,
        )
        .unwrap()
    }

    fn reader(memory: &Arc<Memory>) -> Reader {
        Reader::new(
            memory.clone(),
            NAME,
            T,
            S_CTL,
            Some(ClockProof::for_test(U)),
        )
        .unwrap()
    }

    /// An API credential's grant for T at lineage 0x1234, as an envelope
    /// principal that is not a `user:` session yields it.
    fn grant(id: &str, ops: &[Op]) -> Grant {
        let mut grant = Grant::for_user(
            id.into(),
            "v".into(),
            Some(T.into()),
            ops,
            0x1234,
            u64::MAX / 2,
        );
        grant.api_credential = true;
        grant
    }

    fn revision(memory: &Memory) -> u64 {
        serde_json::from_slice::<Value>(&memory.raw(NAME).unwrap()).unwrap()["witness_revision"]
            .as_u64()
            .unwrap()
    }

    fn code<R>(result: Result<R, ApiError>) -> &'static str {
        result.err().unwrap().code
    }

    #[test]
    fn the_projection_is_tenant_only_and_never_written_to_the_control_state() {
        let memory = world(true, 0x1234);
        let source = memory.raw(SOURCE).unwrap();
        let projection = publisher(&memory).publish(T, None, || 1_000).unwrap();
        assert_eq!(memory.raw(SOURCE).unwrap(), source);
        let bytes = String::from_utf8(memory.raw(NAME).unwrap()).unwrap();
        for absent in [
            OTHER,
            "aaaaaaaaaaaa",
            "bbbbbbbbbbbb",
            "secret",
            "credentials",
            "lifecycle",
        ] {
            assert!(!bytes.contains(absent), "{absent} leaked: {bytes}");
        }
        assert!(bytes.contains("backend-t"));
        assert_eq!(projection.source_generation(), 1);
        assert_eq!(
            (projection.read_start_unix_ms, projection.deadline_unix_ms),
            (1_000, 1_000 + S_CTL)
        );
        assert!(projection.serves(Some(T), "backend-t", Some(0x1234)));
        for (tenant, audience, lineage) in [
            (Some(OTHER), "backend-t", Some(0x1234)),
            (None, "backend-t", Some(0x1234)),
            (Some(T), "shared-pool", Some(0x1234)),
            (Some(T), "backend-t", Some(7)),
            (Some(T), "backend-t", None),
        ] {
            assert!(!projection.serves(tenant, audience, lineage));
        }
        // A routed tenant takes any of its credentials; no pending rules.
        assert!(projection.admit_grant(&grant("x", &[Op::Write])).is_ok());
        assert_eq!(
            code(publisher(&memory).publish(T, Some(&pending("backend-t", 1)), || 2_000)),
            "projection_pending_unbound"
        );
        assert_eq!(
            code(publisher(&memory).publish("T", None, || 2_000)),
            "projection_request_invalid"
        );
    }

    #[test]
    fn a_pending_admission_is_operation_bound_read_only_and_never_routed() {
        let memory = world(false, 0x1234);
        let objects = Objects::new(memory.clone(), SOURCE);
        let pending = pending("backend-t", 0x1234);
        let projection = publisher(&memory)
            .publish(T, Some(&pending), || 1_000)
            .unwrap();
        // The gateway's directory still has no route for T.
        assert!(objects.read().unwrap().0.record_for(T).is_none());
        assert!(projection.serves(Some(T), "backend-t", Some(0x1234)));
        assert!(!projection.serves(Some(T), "backend-t", Some(7)));
        assert!(
            projection
                .admit_grant(&grant(VALIDATOR, &[Op::Read, Op::Search, Op::GraphRead]))
                .is_ok()
        );
        for ops in [
            &[Op::Read, Op::Write][..],
            &[Op::Collections],
            &[Op::Import],
            &[Op::Index],
            &[Op::SearchBuild],
            &[Op::GraphWrite],
            &[Op::Backup],
            &[Op::Diagnostics],
        ] {
            assert_eq!(
                code(projection.admit_grant(&grant(VALIDATOR, ops))),
                "pending_validation_read_only"
            );
        }
        assert_eq!(
            code(projection.admit_grant(&grant("aaaaaaaaaaaa", &[Op::Read]))),
            "envelope_invalid"
        );
        // Bound to this operation and a live create reservation.
        let other_op = Pending {
            operation_id: "f".repeat(32),
            ..pending.clone()
        };
        let malformed = Pending {
            validator: String::new(),
            ..pending.clone()
        };
        for wrong in [&other_op, &malformed] {
            assert_eq!(
                code(publisher(&memory).publish(T, Some(wrong), || 2_000)),
                "projection_pending_unbound"
            );
        }
        objects.update(2, |c| c.request_cancel(T, OP, 1)).unwrap();
        assert_eq!(
            code(publisher(&memory).publish(T, Some(&pending), || 2_000)),
            "projection_pending_unbound"
        );
        // Revocation: the next witness carries no admission.
        let revoked = publisher(&memory).publish(T, None, || 3_000).unwrap();
        assert!(!revoked.serves(Some(T), "backend-t", Some(0x1234)));
        assert_eq!(revision(&memory), 2);
    }

    /// The validator is admitted only as the API credential bound to the
    /// pending lineage: the same ID bound to another database lineage, or a
    /// signed-in session principal, is refused before any handler runs.
    #[test]
    fn a_pending_validator_is_admitted_only_as_the_lineage_bound_credential() {
        let memory = world(false, 0x1234);
        let projection = publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        assert!(
            projection
                .admit_grant(&grant(VALIDATOR, &[Op::Read]))
                .is_ok()
        );
        let mut other_lineage = grant(VALIDATOR, &[Op::Read]);
        other_lineage.lineage = 0x5678;
        let mut session = grant(VALIDATOR, &[Op::Read]);
        session.api_credential = false;
        for refused in [other_lineage, session] {
            assert_eq!(code(projection.admit_grant(&refused)), "envelope_invalid");
        }
        // An active route keeps its existing rules.
        let memory = world(true, 0x1234);
        let active = publisher(&memory).publish(T, None, || 1_000).unwrap();
        let mut session = grant("x", &[Op::Read]);
        session.api_credential = false;
        assert!(active.admit_grant(&session).is_ok());
    }

    #[test]
    fn publication_refuses_regression_lost_races_and_resumed_workers() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 5_000).unwrap();
        let first = memory.raw(NAME).unwrap();
        // An older read start (clock went back, or an old worker): refused.
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 4_999)),
            "projection_regressed"
        );
        assert_eq!(memory.raw(NAME).unwrap(), first);
        // Another worker published from a read at 7_000 just before this one
        // pinned the projection; this one's clock then reads 6_000: refused.
        let other = memory.clone();
        memory.hook(StoreOp::Get, "projection", move || {
            publisher(&other).publish(T, None, || 7_000).unwrap();
        });
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 6_000)),
            "projection_regressed"
        );
        assert_eq!(revision(&memory), 2);
        // A worker that started its source read at 7_500 resumes after
        // another published from a read at 7_600: its pinned predecessor is
        // gone, so the CAS refuses it and nothing is written.
        let other = memory.clone();
        memory.hook(StoreOp::Get, SOURCE, move || {
            publisher(&other).publish(T, None, || 7_600).unwrap();
        });
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 7_500)),
            "projection_conflict"
        );
        assert_eq!(revision(&memory), 3);
        // A write between its read and its put: the CAS refuses it.
        let other = memory.clone();
        let winner = memory.raw(NAME).unwrap();
        memory.hook(StoreOp::Put, "projection", move || {
            other.set_raw(NAME, &winner);
        });
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 8_000)),
            "projection_conflict"
        );
        memory.fault(StoreOp::Put, "projection", Fault::Before, 0, 1);
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 8_000)),
            "projection_indeterminate"
        );
        memory.fault(StoreOp::Put, "projection", Fault::Refuse, 0, 1);
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 8_000)),
            "projection_unavailable"
        );
        assert_eq!(revision(&memory), 3);
        publisher(&memory).publish(T, None, || 8_000).unwrap();
        assert_eq!(revision(&memory), 4);
    }

    /// Each publisher pins the projection's absence or exact ETag before its
    /// source read starts, so a same-ms explicit withdrawal at the same
    /// generation, written during an explicit pending publisher's source
    /// read, is never its predecessor: the withdrawal's bytes win, with no
    /// further revision.
    #[test]
    fn a_withdrawal_during_a_pending_source_read_is_never_overwritten() {
        for existing in [false, true] {
            let memory = world(false, 0x1234);
            let pending = pending("backend-t", 0x1234);
            if existing {
                publisher(&memory)
                    .publish(T, Some(&pending), || 1_000)
                    .unwrap();
            }
            let won = Arc::new(Mutex::new(None));
            let (other, slot) = (memory.clone(), won.clone());
            memory.hook(StoreOp::Get, SOURCE, move || {
                let withdrawn = publisher(&other).publish(T, None, || 2_000).unwrap();
                assert!(withdrawn.admission.is_none());
                *slot.lock().unwrap() = other.raw(NAME);
            });
            let refused = publisher(&memory)
                .publish(T, Some(&pending), || 2_000)
                .err()
                .map(|error| error.code);
            let winner = won.lock().unwrap().take().unwrap();
            assert_eq!(
                (refused, revision(&memory), memory.raw(NAME) == Some(winner)),
                (Some("projection_conflict"), 1 + u64::from(existing), true),
                "existing witness: {existing}"
            );
        }
    }

    /// A source rewritten at the same generation `A` with other content (a
    /// fork, or a restore replayed to the same number) is a regression, as
    /// for `control_state::Poller`: neither the publisher nor a backend
    /// takes it as a new witness of `A`.
    #[test]
    fn a_forked_source_at_the_same_generation_is_refused() {
        let memory = world(true, 0x1234);
        let first = publisher(&memory).publish(T, None, || 1_000).unwrap();
        let reader = reader(&memory);
        assert_eq!(reader.poll_at(1_000, 0).unwrap(), 1);
        let published = memory.raw(NAME).unwrap();
        // Another generation-1 state: T is routed to another lineage.
        let fork = world(true, 0x5678).raw(SOURCE).unwrap();
        memory.set_raw(SOURCE, &fork);
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 2_000)),
            "projection_regressed"
        );
        assert_eq!(memory.raw(NAME).unwrap(), published);
        // A non-compliant writer publishes the fork anyway: refused, and
        // the accepted witness stays the first one.
        let mut forked: Value = serde_json::from_slice(&published).unwrap();
        forked["witness_revision"] = json!(2);
        forked["source_digest"] = json!("b".repeat(64));
        forked["read_start_unix_ms"] = json!(2_000);
        forked["deadline_unix_ms"] = json!(2_000 + S_CTL);
        memory.set_raw(NAME, &serde_json::to_vec(&forked).unwrap());
        assert_eq!(code(reader.poll_at(2_000, 1_000)), "projection_regressed");
        let current = reader.current_at(2_000, 1_000).unwrap();
        assert_eq!(current.source_digest, first.source_digest);
        assert_eq!(current.witness_revision, 1);
    }

    #[test]
    fn a_restarted_publisher_needs_a_new_source_read() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let published = memory.raw(NAME).unwrap();
        memory.fault(StoreOp::Get, "state", Fault::Refuse, 0, 1);
        assert_eq!(
            code(publisher(&memory).publish(T, None, || 2_000)),
            "control_state_unavailable"
        );
        assert_eq!(memory.raw(NAME).unwrap(), published);
    }

    #[test]
    fn a_routed_decision_needs_a_clock_proof() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let unproven = Reader::new(memory.clone(), NAME, T, S_CTL, None).unwrap();
        assert_eq!(
            code(unproven.current_at(1_000, 0)),
            "projection_unavailable"
        );
        assert_eq!(
            code(unproven.poll_at(1_000, 0)),
            "projection_freshness_unproven"
        );
        assert_eq!(
            code(unproven.current_at(1_000, 0)),
            "projection_freshness_unproven"
        );
        assert_eq!(code(unproven.poll()), "projection_freshness_unproven");
    }

    fn causal(memory: &Arc<Memory>) -> Reader {
        Reader::new(memory.clone(), NAME, T, S_CTL, None).unwrap()
    }

    /// A causal reader of `NAME` on this thread's fake kernel clock, polled
    /// only by the test.
    #[cfg(target_os = "linux")]
    pub(in crate::server) fn causal_on_fake_clock(memory: &Arc<Memory>) -> Arc<Reader> {
        let mut reader = causal(memory);
        reader.elapsed = crate::server::freshness_clock::fake::now_ms;
        Arc::new(reader)
    }

    /// Without a clock proof a pending validation admission is decided by
    /// the backend's monotonic clock alone: its own budget from the first
    /// read of its revision, whatever the wall clocks say, never renewed by
    /// a reread; a new pending witness carries a new budget.
    #[test]
    fn a_pending_admission_is_decided_causally_without_a_clock_proof() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending), || 1_000)
            .unwrap();
        let reader = causal(&memory);
        // Wall time is ignored: a far-past or far-future wall changes nothing.
        assert_eq!(reader.poll_at(u64::MAX, 100).unwrap(), 2);
        let projection = reader.current_at(0, 100).unwrap();
        assert_eq!(projection.pending_operation(), Some(OP));
        assert_eq!(reader.poll_at(0, 100 + S_CTL - 1).unwrap(), 2);
        assert!(reader.current_at(0, 100 + S_CTL - 1).is_ok());
        assert_eq!(code(reader.poll_at(0, 100 + S_CTL)), "projection_stale");
        assert_eq!(code(reader.current_at(0, 100 + S_CTL)), "projection_stale");
        // A republished pending witness (a new source read) renews it.
        publisher(&memory)
            .renew_pending(T, &pending, || 2_000, |_| Ok(()))
            .unwrap();
        assert_eq!(reader.poll_at(0, 200 + S_CTL).unwrap(), 2);
        assert!(reader.current_at(0, 199 + 2 * S_CTL).is_ok());
        assert_eq!(
            code(reader.current_at(0, 200 + 2 * S_CTL)),
            "projection_stale"
        );
    }

    #[test]
    fn pending_observation_requires_the_exact_live_source_and_never_renews_it() {
        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let expected = pending("backend-t", 0x1234);
        let (source, version) = p.source().read().unwrap();
        let observe = |wall| p.observe_pending(T, &expected, &source, || wall);
        assert_eq!(code(observe(1_000)), "projection_missing");
        assert!(memory.raw(NAME).is_none());
        let witness = p
            .bootstrap_pending(T, &expected, || 1_000, |_| Ok(()))
            .unwrap();
        let original = memory.get(NAME, MAX_PROJECTION_BYTES).unwrap();
        for now in [1_000, 1_000 + S_CTL - 1] {
            let (seen, etag) = observe(now).unwrap();
            assert_eq!(etag, original.etag);
            assert_eq!(seen.witness_revision(), witness.witness_revision());
            assert_eq!(
                seen.remaining_window(now).unwrap(),
                Duration::from_millis(1_000 + S_CTL - now)
            );
        }
        for now in [999, 1_000 + S_CTL] {
            assert_eq!(code(observe(now)), "projection_stale");
            assert_eq!(code(witness.remaining_window(now)), "projection_stale");
        }
        assert_eq!(
            code(p.observe_pending(T, &pending("other", 0x1234), &source, || 1_000)),
            "readiness_unproven"
        );
        assert_eq!(
            memory.get(NAME, MAX_PROJECTION_BYTES).unwrap().etag,
            original.etag
        );
        for mutation in ["generation", "digest", "withdrawn", "record"] {
            let mut changed = witness.clone();
            match mutation {
                "generation" => changed.source_generation += 1,
                "digest" => changed.source_digest = "0".repeat(64),
                "withdrawn" => changed.admission = None,
                "record" => changed.tenant = Some(tenants::Tenant::for_test(T, Some(1))),
                _ => unreachable!(),
            }
            let bytes = serde_json::to_vec(&changed).unwrap();
            memory.set_raw(NAME, &bytes);
            assert_eq!(code(observe(1_000)), "readiness_unproven", "{mutation}");
            assert_eq!(memory.raw(NAME).unwrap(), bytes);
        }
        assert_eq!(p.source().read().unwrap().1, version);
    }

    #[test]
    fn renewal_never_creates_or_replaces_a_different_or_withdrawn_admission() {
        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let pending = pending("backend-t", 0x1234);
        let renew = || p.renew_pending(T, &pending, || 2_000, |_| Ok(()));
        assert_eq!(code(renew()), "projection_pending_changed");
        assert!(memory.raw(NAME).is_none());
        let bootstrap = || p.bootstrap_pending(T, &pending, || 1_000, |_| Ok(()));
        let initial = || p.initialize_pending(T, &pending, || 1_000, |_| Ok(()));
        assert_eq!(initial().unwrap().witness_revision(), 1);
        assert_eq!(code(initial()), "projection_pending_changed");
        bootstrap().unwrap();
        let mut other = pending.clone();
        other.validator = "aaaaaaaaaaaa".into();
        p.publish(T, Some(&other), || 1_000).unwrap();
        assert_eq!(code(renew()), "projection_pending_changed");
        assert_eq!(code(bootstrap()), "projection_pending_changed");
        p.publish(T, Some(&pending), || 1_001).unwrap();
        let raced = p.renew_pending(
            T,
            &pending,
            || 2_000,
            |_| p.publish(T, None, || 2_000).map(drop),
        );
        assert_eq!(code(raced), "projection_conflict");
        let withdrawn = memory.raw(NAME).unwrap();
        assert_eq!(code(initial()), "projection_pending_changed");
        assert_eq!(code(renew()), "projection_pending_changed");
        assert_eq!(code(bootstrap()), "projection_pending_changed");
        assert_eq!(memory.raw(NAME).unwrap(), withdrawn);
        let active = world(true, 0x1234);
        publisher(&active).publish(T, None, || 1_000).unwrap();
        memory.set_raw(NAME, &active.raw(NAME).unwrap());
        assert_eq!(code(renew()), "projection_pending_changed");
    }

    #[test]
    fn pending_validation_cannot_publish_after_its_deadline_or_a_clock_regression() {
        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let pending = pending("backend-t", 0x1234);
        let time = std::cell::Cell::new(1_000);
        let wall = || time.get();
        let check = |_: &Snapshot| {
            time.set(1_000 + S_CTL);
            Ok(())
        };
        assert_eq!(
            code(p.initialize_pending(T, &pending, wall, check)),
            "projection_stale"
        );
        assert!(memory.raw(NAME).is_none());
        time.set(1_000);
        assert_eq!(
            code(p.bootstrap_pending(T, &pending, wall, check)),
            "projection_stale"
        );
        assert!(memory.raw(NAME).is_none());
        time.set(1_000);
        p.bootstrap_pending(T, &pending, wall, |_| Ok(())).unwrap();
        let original = memory.raw(NAME);
        for end in [999, 1_000 + S_CTL] {
            time.set(1_000);
            let result = p.renew_pending(T, &pending, wall, |_| {
                time.set(end);
                Ok(())
            });
            assert_eq!(code(result), "projection_stale");
            assert_eq!(memory.raw(NAME), original);
        }
    }

    #[test]
    fn initial_publication_pins_absence_and_rechecks_the_source() {
        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let pending = pending("backend-t", 0x1234);
        let raced = p.initialize_pending(
            T,
            &pending,
            || 1_000,
            |_| p.publish(T, None, || 1_000).map(drop),
        );
        assert_eq!(code(raced), "projection_conflict");
        let withdrawn = memory.raw(NAME).unwrap();
        assert_eq!(
            code(p.initialize_pending(T, &pending, || 1_001, |_| Ok(()))),
            "projection_pending_changed"
        );
        assert_eq!(memory.raw(NAME).unwrap(), withdrawn);

        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let raced = p.initialize_pending(
            T,
            &pending,
            || 1_000,
            |_| {
                p.source()
                    .update(2, |c| c.request_cancel(T, OP, 1))
                    .map(drop)
            },
        );
        assert_eq!(code(raced), "projection_source_changed");
        assert!(memory.raw(NAME).is_none());
    }

    #[test]
    fn renewal_rechecks_the_control_source_after_validating_the_claim() {
        let memory = world(false, 0x1234);
        let p = publisher(&memory);
        let pending = pending("backend-t", 0x1234);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let before = memory.raw(NAME);
        let raced = p.renew_pending(
            T,
            &pending,
            || 2_000,
            |_| {
                p.source()
                    .update(2, |c| c.request_cancel(T, OP, 1))
                    .map(drop)
            },
        );
        assert_eq!(code(raced), "projection_source_changed");
        assert_eq!(memory.raw(NAME), before);
        assert_eq!(
            code(p.renew_pending(T, &pending, || 2_001, |_| Ok(()))),
            "projection_pending_unbound"
        );
    }

    /// An explicit pending publication (`ready_create`'s) rechecks the
    /// source after its validation too: a cancellation during the validation
    /// closure refuses it without writing.
    #[test]
    fn explicit_pending_validation_rechecks_the_control_source() {
        for existing in [false, true] {
            let memory = world(false, 0x1234);
            let p = publisher(&memory);
            let pending = pending("backend-t", 0x1234);
            if existing {
                p.publish(T, Some(&pending), || 1_000).unwrap();
            }
            let before = memory.raw(NAME);
            let raced = p.publish_checked(
                T,
                Some(&pending),
                || 2_000,
                |_| {
                    p.source()
                        .update(2, |c| c.request_cancel(T, OP, 1))
                        .map(drop)
                },
            );
            assert_eq!(
                (
                    raced.err().map(|error| error.code),
                    memory.raw(NAME) == before
                ),
                (Some("projection_source_changed"), true),
                "existing witness: {existing}"
            );
            assert_eq!(
                code(p.publish(T, Some(&pending), || 2_001)),
                "projection_pending_unbound"
            );
        }
    }

    /// Cancellation or revocation withdraws a causal pending admission at
    /// the first poll that sees it, and that witness stays the regression
    /// floor: a replayed pending witness cannot bring the admission back.
    #[test]
    fn a_non_pending_witness_withdraws_a_causal_admission_for_good() {
        let memory = world(false, 0x1234);
        let objects = Objects::new(memory.clone(), SOURCE);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let replay = memory.raw(NAME).unwrap();
        let reader = causal(&memory);
        reader.poll_at(0, 0).unwrap();
        objects.update(2, |c| c.request_cancel(T, OP, 1)).unwrap();
        publisher(&memory).publish(T, None, || 2_000).unwrap();
        assert_eq!(code(reader.poll_at(0, 1)), "projection_freshness_unproven");
        assert_eq!(
            code(reader.current_at(0, 1)),
            "projection_freshness_unproven"
        );
        assert_eq!(code(reader.poll_at(0, 2)), "projection_freshness_unproven");
        memory.set_raw(NAME, &replay);
        assert_eq!(code(reader.poll_at(0, 3)), "projection_regressed");
        assert_eq!(
            code(reader.current_at(0, 3)),
            "projection_freshness_unproven"
        );
        // An altered witness at the accepted revision is also refused.
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let reader = causal(&memory);
        reader.poll_at(0, 0).unwrap();
        let mut altered: Value = serde_json::from_slice(&memory.raw(NAME).unwrap()).unwrap();
        altered["deadline_unix_ms"] = json!(1_000 + S_CTL - 1);
        memory.set_raw(NAME, &serde_json::to_vec(&altered).unwrap());
        assert_eq!(code(reader.poll_at(0, 1)), "projection_regressed");
        // A missing or unreadable projection never extends the old witness.
        memory.fault(StoreOp::Get, "projection", Fault::Refuse, 0, 1);
        assert_eq!(code(reader.poll_at(0, 2)), "projection_unavailable");
        assert!(reader.current_at(0, S_CTL - 1).is_ok());
        assert_eq!(code(reader.current_at(0, S_CTL)), "projection_stale");
    }

    /// ITEM-020 (OD-005, C-06/C-07): on Linux a pending budget runs on the
    /// kernel's `CLOCK_BOOTTIME` from the read's start, so a system suspend
    /// the kernel reports consumes it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_causal_budget_runs_on_boottime() {
        use crate::server::freshness_clock::kernel_boottime_ms;
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let reader = causal(&memory);
        let before = kernel_boottime_ms();
        assert_eq!(reader.poll().unwrap(), 2);
        let after = kernel_boottime_ms();
        let state = reader.state.lock().unwrap();
        let start = state.accepted.as_ref().unwrap().expires - S_CTL;
        assert!(
            (before..=after).contains(&start),
            "{before} <= {start} <= {after}"
        );
    }

    /// ITEM-020: a suspend the kernel reports consumes a pending budget as
    /// running time does; the budget still ends at S_ctl, exclusive.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reported_suspend_consumes_a_causal_budget() {
        use crate::server::freshness_clock::fake;
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        fake::boot();
        let mut reader = causal(&memory);
        reader.elapsed = fake::now_ms;
        assert_eq!(reader.poll().unwrap(), 2);
        fake::run(1_000);
        fake::suspend(S_CTL - 1_001);
        assert!(reader.current().is_ok());
        assert_eq!(reader.poll().unwrap(), 2);
        fake::suspend(1);
        assert_eq!(code(reader.current()), "projection_stale");
        assert_eq!(code(reader.poll()), "projection_stale");
    }

    /// ITEM-020: an unreadable clock, before or after the read, refuses the
    /// decision with 503 `projection_clock_unavailable` and changes nothing,
    /// so once the clock reads again the witness keeps its old budget.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_clock_refuses_and_changes_nothing() {
        use crate::server::freshness_clock::fake;
        fake::boot();
        // With a (test) clock proof.
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let mut proven = reader(&memory);
        proven.elapsed = fake::now_ms;
        fake::break_clock();
        assert_eq!(code(proven.poll()), "projection_clock_unavailable");
        assert_eq!(code(proven.current()), "projection_clock_unavailable");
        // Without one, deciding causally.
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        fake::boot();
        let mut reader = causal(&memory);
        reader.elapsed = fake::now_ms;
        assert_eq!(reader.poll().unwrap(), 2);
        fake::break_clock();
        let refused = reader.poll().err().unwrap();
        assert_eq!(
            (refused.status, refused.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "projection_clock_unavailable"
            )
        );
        assert_eq!(code(reader.current()), "projection_clock_unavailable");
        fake::boot();
        memory.hook(StoreOp::Get, "projection", fake::break_clock);
        assert_eq!(code(reader.poll()), "projection_clock_unavailable");
        fake::boot();
        fake::run(S_CTL - 1);
        assert!(reader.current().is_ok());
        fake::run(1);
        assert_eq!(code(reader.current()), "projection_stale");
    }

    /// A causal poll at deterministic monotonic times: `clock` is sampled
    /// before the projection read and again under the lock after it.
    fn causal_poll(reader: &Reader, clock: &AtomicU64) -> Result<u64, ApiError> {
        reader.poll_with(|| Some((0, clock.load(Ordering::SeqCst))))
    }

    /// The next projection read takes `by` ms.
    fn slow_read(memory: &Memory, clock: &Arc<AtomicU64>, by: u64) {
        let clock = clock.clone();
        memory.hook(StoreOp::Get, "projection", move || {
            clock.fetch_add(by, Ordering::SeqCst);
        });
    }

    /// Without a clock proof a newly seen pending revision's budget runs
    /// from the start of the read that returned it, so the GET (and the wait
    /// for the lock, sampled after it) consumes that budget instead of
    /// adding to it. A non-pending witness read slowly still withdraws at once.
    #[test]
    fn a_slow_causal_read_consumes_the_pending_budget_from_its_start() {
        let memory = world(false, 0x1234);
        let objects = Objects::new(memory.clone(), SOURCE);
        let pending = pending("backend-t", 0x1234);
        let p = publisher(&memory);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let reader = causal(&memory);
        let clock = Arc::new(AtomicU64::new(100));
        // Read from 100 to 4_100: valid until 100 + S_CTL, not 4_100 + S_CTL.
        slow_read(&memory, &clock, 4_000);
        assert_eq!(causal_poll(&reader, &clock).unwrap(), 2);
        assert!(reader.current_at(0, 99 + S_CTL).is_ok());
        assert_eq!(code(reader.current_at(0, 100 + S_CTL)), "projection_stale");
        // A renewed pending witness, then its withdrawal read slowly while
        // the renewal still has budget: refused at once.
        p.renew_pending(T, &pending, || 2_000, |_| Ok(())).unwrap();
        clock.store(100 + S_CTL, Ordering::SeqCst);
        assert_eq!(causal_poll(&reader, &clock).unwrap(), 2);
        objects.update(2, |c| c.request_cancel(T, OP, 1)).unwrap();
        p.publish(T, None, || 3_000).unwrap();
        slow_read(&memory, &clock, 1_000);
        assert_eq!(
            code(causal_poll(&reader, &clock)),
            "projection_freshness_unproven"
        );
        assert_eq!(
            code(reader.current_at(0, 1_100 + S_CTL)),
            "projection_freshness_unproven"
        );
    }

    /// A first response at or past the end of its budget, measured from the
    /// read's start, is stale at once and stays so on reread, yet it is
    /// still the regression floor: the older revision cannot be replayed.
    #[test]
    fn a_first_causal_read_at_or_past_its_budget_stays_stale_and_is_the_floor() {
        for late in [S_CTL, S_CTL + 1] {
            let memory = world(false, 0x1234);
            let pending = pending("backend-t", 0x1234);
            let p = publisher(&memory);
            p.publish(T, Some(&pending), || 1_000).unwrap();
            let replay = memory.raw(NAME).unwrap();
            let reader = causal(&memory);
            assert_eq!(reader.poll_at(0, 0).unwrap(), 2);
            p.renew_pending(T, &pending, || 2_000, |_| Ok(())).unwrap();
            let clock = Arc::new(AtomicU64::new(100));
            slow_read(&memory, &clock, late);
            assert_eq!(code(causal_poll(&reader, &clock)), "projection_stale");
            assert_eq!(code(reader.current_at(0, 100 + late)), "projection_stale");
            // A prompt reread of that revision does not start its budget.
            assert_eq!(code(causal_poll(&reader, &clock)), "projection_stale");
            assert_eq!(code(reader.current_at(0, 100 + late)), "projection_stale");
            memory.set_raw(NAME, &replay);
            assert_eq!(code(causal_poll(&reader, &clock)), "projection_regressed");
        }
    }

    /// Reads may take the lock out of order. An older read that returns the
    /// revision a newer read accepted first never renews it, and its earlier
    /// start bounds the budget: the budget runs from the earliest read start.
    #[test]
    fn a_causal_budget_runs_from_the_earliest_read_that_returned_it() {
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let reader = Arc::new(causal(&memory));
        let clock = Arc::new(AtomicU64::new(100));
        // During the read from 100, a newer read from 3_100 accepts the
        // same revision first.
        let (newer, at) = (reader.clone(), clock.clone());
        memory.hook(StoreOp::Get, "projection", move || {
            at.store(3_100, Ordering::SeqCst);
            assert_eq!(causal_poll(&newer, &at).unwrap(), 2);
        });
        assert_eq!(causal_poll(&reader, &clock).unwrap(), 2);
        assert!(reader.current_at(0, 99 + S_CTL).is_ok());
        assert_eq!(code(reader.current_at(0, 100 + S_CTL)), "projection_stale");
    }

    /// design-tenant-provisioning ITEM-006 (PRD 3.4): the witness a causal
    /// decision used confirms its response only within that witness's own
    /// budget. Renewals seen meanwhile keep it confirming (no spurious
    /// refusal) and keep the reader serving, but never extend it.
    #[test]
    fn a_witness_confirms_only_within_its_own_budget_across_renewals() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        let p = publisher(&memory);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let decided = Arc::new(causal(&memory));
        assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
        let witness = |at| Witness {
            reader: decided.clone(),
            projection: decided.current_at(0, at).unwrap(),
        };
        let first = witness(100);
        assert!(first.confirm_at(99 + S_CTL).is_ok());
        assert_eq!(code(first.confirm_at(100 + S_CTL)), "projection_stale");
        assert_eq!(code(decided.current_at(0, 100 + S_CTL)), "projection_stale");

        let decided = Arc::new(causal(&memory));
        let witness = |at| Witness {
            reader: decided.clone(),
            projection: decided.current_at(0, at).unwrap(),
        };
        assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
        let first = witness(100);
        p.renew_pending(T, &pending, || 2_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 5_000).unwrap(), 2);
        let second = witness(5_000);
        p.renew_pending(T, &pending, || 3_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 6_000).unwrap(), 2);
        assert!(first.confirm_at(99 + S_CTL).is_ok());
        assert!(second.confirm_at(99 + S_CTL).is_ok());
        assert_eq!(code(first.confirm_at(100 + S_CTL)), "projection_stale");
        assert!(second.confirm_at(100 + S_CTL).is_ok());
        assert!(decided.current_at(0, 100 + S_CTL).is_ok());
        assert!(second.confirm_at(4_999 + S_CTL).is_ok());
        assert_eq!(code(second.confirm_at(5_000 + S_CTL)), "projection_stale");
        let third = witness(5_000 + S_CTL);
        assert!(third.confirm_at(5_999 + S_CTL).is_ok());
        assert_eq!(code(third.confirm_at(6_000 + S_CTL)), "projection_stale");
    }

    /// ITEM-006: a witness keeps its revision's deadline as shortened by an
    /// older read of that revision that took the lock later, even once a
    /// renewal replaced it.
    #[test]
    fn a_renewed_witness_keeps_its_shortened_deadline() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        let p = publisher(&memory);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let decided = Arc::new(causal(&memory));
        let clock = Arc::new(AtomicU64::new(100));
        // During the read from 100, a newer read from 3_100 accepts the
        // same revision first, and a request is decided with it.
        let seen = Arc::new(Mutex::new(None));
        let (newer, at, witness) = (decided.clone(), clock.clone(), seen.clone());
        memory.hook(StoreOp::Get, "projection", move || {
            at.store(3_100, Ordering::SeqCst);
            assert_eq!(causal_poll(&newer, &at).unwrap(), 2);
            *witness.lock().unwrap() = Some(Witness {
                reader: newer.clone(),
                projection: newer.current_at(0, 3_100).unwrap(),
            });
        });
        assert_eq!(causal_poll(&decided, &clock).unwrap(), 2);
        let witness = seen.lock().unwrap().take().unwrap();
        p.renew_pending(T, &pending, || 2_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 3_200).unwrap(), 2);
        assert!(witness.confirm_at(99 + S_CTL).is_ok());
        assert_eq!(code(witness.confirm_at(100 + S_CTL)), "projection_stale");
        assert!(decided.current_at(0, 100 + S_CTL).is_ok());
    }

    /// ITEM-006: an older read of a revision that returns only after its
    /// renewal was accepted is refused as a regression, keeps the renewal as
    /// the floor, and still shortens the deadline of the responses that
    /// revision admitted.
    #[test]
    fn a_late_read_of_a_renewed_revision_still_shortens_it() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending), || 1_000)
            .unwrap();
        let decided = Arc::new(causal(&memory));
        let first = memory.raw(&decided.name).unwrap();
        let clock = Arc::new(AtomicU64::new(100));
        // During the read from 100, a newer read from 3_100 accepts the
        // revision, a request is decided with it, its renewal is accepted
        // at 3_200, and then the older read returns the first revision.
        let seen = Arc::new(Mutex::new(None));
        let (newer, at, witness) = (decided.clone(), clock.clone(), seen.clone());
        let (store, renew, name) = (memory.clone(), publisher(&memory), decided.name.clone());
        memory.hook(StoreOp::Get, "projection", move || {
            at.store(3_100, Ordering::SeqCst);
            assert_eq!(causal_poll(&newer, &at).unwrap(), 2);
            *witness.lock().unwrap() = Some(Witness {
                reader: newer.clone(),
                projection: newer.current_at(0, 3_100).unwrap(),
            });
            renew
                .renew_pending(T, &pending, || 2_000, |_| Ok(()))
                .unwrap();
            at.store(3_200, Ordering::SeqCst);
            assert_eq!(causal_poll(&newer, &at).unwrap(), 2);
            store.set_raw(&name, &first);
        });
        assert_eq!(code(causal_poll(&decided, &clock)), "projection_regressed");
        let witness = seen.lock().unwrap().take().unwrap();
        assert!(witness.confirm_at(99 + S_CTL).is_ok());
        assert_eq!(code(witness.confirm_at(100 + S_CTL)), "projection_stale");
        assert!(decided.current_at(0, 3_199 + S_CTL).is_ok());
    }

    /// ITEM-006: an earlier pending witness is kept only while a response it
    /// admitted is outstanding: renewals no request was decided with are not
    /// retained, and a dropped decision is forgotten by the next poll, even
    /// one that fails.
    #[test]
    fn renewals_no_response_holds_are_not_retained() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        let p = publisher(&memory);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let decided = Arc::new(causal(&memory));
        let kept = || decided.state.lock().unwrap().renewed.len();
        assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
        for at in 1..=5 {
            p.renew_pending(T, &pending, || 1_000 + 1_000 * at, |_| Ok(()))
                .unwrap();
            assert_eq!(decided.poll_at(0, 100 + at).unwrap(), 2);
        }
        assert_eq!(kept(), 0);
        let held = Witness {
            reader: decided.clone(),
            projection: decided.current_at(0, 200).unwrap(),
        };
        let projection = Arc::downgrade(&held.projection);
        p.renew_pending(T, &pending, || 7_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 300).unwrap(), 2);
        assert_eq!(kept(), 1);
        assert!(held.confirm_at(400).is_ok());
        drop(held);
        memory.fault(StoreOp::Get, "projection", Fault::Refuse, 0, 1);
        assert_eq!(code(decided.poll_at(0, 500)), "projection_unavailable");
        assert_eq!(kept(), 0);
        assert!(projection.upgrade().is_none());
    }

    /// ITEM-006: every poll, of an unchanged revision too, forgets a renewed
    /// witness once expired, even while a response still holds it; another
    /// admission forgets every one, and no late read brings one back.
    #[test]
    fn every_poll_forgets_expired_renewed_witnesses() {
        let memory = world(false, 0x1234);
        let pending = pending("backend-t", 0x1234);
        let p = publisher(&memory);
        p.publish(T, Some(&pending), || 1_000).unwrap();
        let decided = Arc::new(causal(&memory));
        let kept = || decided.state.lock().unwrap().renewed.len();
        let witness = |at| Witness {
            reader: decided.clone(),
            projection: decided.current_at(0, at).unwrap(),
        };
        assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
        let held = witness(200);
        p.renew_pending(T, &pending, || 2_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 300).unwrap(), 2);
        assert_eq!(kept(), 1);
        assert!(held.confirm_at(99 + S_CTL).is_ok());
        assert_eq!(decided.poll_at(0, 100 + S_CTL).unwrap(), 2);
        assert_eq!(kept(), 0);
        assert_eq!(code(held.confirm_at(100 + S_CTL)), "projection_stale");
        let late = memory.raw(&decided.name).unwrap();
        let held = witness(200 + S_CTL);
        p.renew_pending(T, &pending, || 3_000, |_| Ok(())).unwrap();
        assert_eq!(decided.poll_at(0, 210 + S_CTL).unwrap(), 2);
        assert_eq!(kept(), 1);
        let mut other = pending.clone();
        other.validator = "aaaaaaaaaaaa".into();
        p.publish(T, Some(&other), || 4_000).unwrap();
        assert_eq!(decided.poll_at(0, 220 + S_CTL).unwrap(), 2);
        assert_eq!(kept(), 0);
        memory.set_raw(&decided.name, &late);
        assert_eq!(
            code(decided.poll_at(0, 230 + S_CTL)),
            "projection_regressed"
        );
        assert_eq!(kept(), 0);
        assert_eq!(code(held.confirm_at(240 + S_CTL)), "projection_stale");
    }

    /// ITEM-006: a witness withdrawn (seen or not), replaced by any other
    /// admission or source, or checked on an unreadable or regressed clock
    /// never confirms, whatever the current witness allows.
    #[test]
    fn a_withdrawn_replaced_or_unclocked_witness_never_confirms() {
        let pending = pending("backend-t", 0x1234);
        let admitted = || {
            let memory = world(false, 0x1234);
            publisher(&memory)
                .publish(T, Some(&pending), || 1_000)
                .unwrap();
            let decided = Arc::new(causal(&memory));
            assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
            let projection = decided.current_at(0, 100).unwrap();
            let witness = Witness {
                reader: decided,
                projection,
            };
            (publisher(&memory), memory, witness)
        };
        // A withdrawal seen, then a re-admission of the same operation.
        let (p, _, witness) = admitted();
        p.publish(T, None, || 2_000).unwrap();
        assert_eq!(
            code(witness.reader.poll_at(0, 200)),
            "projection_freshness_unproven"
        );
        assert_eq!(
            code(witness.confirm_at(300)),
            "projection_freshness_unproven"
        );
        p.publish(T, Some(&pending), || 3_000).unwrap();
        assert_eq!(witness.reader.poll_at(0, 400).unwrap(), 2);
        assert!(witness.reader.current_at(0, 500).is_ok());
        assert_eq!(code(witness.confirm_at(500)), "projection_stale");
        // A withdrawal never seen: the revision gap breaks the renewal chain.
        let (p, _, witness) = admitted();
        p.publish(T, None, || 2_000).unwrap();
        p.publish(T, Some(&pending), || 3_000).unwrap();
        assert_eq!(witness.reader.poll_at(0, 200).unwrap(), 2);
        assert_eq!(code(witness.confirm_at(300)), "projection_stale");
        // Another validator's admission.
        let (p, _, witness) = admitted();
        let mut other = pending.clone();
        other.validator = "aaaaaaaaaaaa".into();
        p.publish(T, Some(&other), || 2_000).unwrap();
        assert_eq!(witness.reader.poll_at(0, 200).unwrap(), 2);
        assert_eq!(code(witness.confirm_at(300)), "projection_stale");
        // The same admission from a new source generation.
        let (p, memory, witness) = admitted();
        Objects::new(memory, SOURCE)
            .update(2, |c| Ok(c.clone()))
            .unwrap();
        p.publish(T, Some(&pending), || 2_000).unwrap();
        assert_eq!(witness.reader.poll_at(0, 200).unwrap(), 3);
        assert_eq!(code(witness.confirm_at(300)), "projection_stale");
        // An unreadable clock, then one that went backwards (for good).
        let (_, _, witness) = admitted();
        assert_eq!(
            code(witness.reader.confirm_with(&witness.projection, || None)),
            "projection_clock_unavailable"
        );
        assert!(witness.confirm_at(200).is_ok());
        assert_eq!(code(witness.confirm_at(199)), "projection_clock_regressed");
        assert_eq!(code(witness.confirm_at(300)), "projection_clock_regressed");
    }

    /// ITEM-006: only a causal decision (no clock proof) carries a witness.
    #[test]
    fn only_a_causal_decision_carries_a_witness() {
        let wall = || crate::server::admin::now_ms() as u64;
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), wall)
            .unwrap();
        let decided = Arc::new(causal(&memory));
        decided.poll().unwrap();
        let (projection, witness) = decided.witnessed().unwrap();
        let witness = witness.unwrap();
        assert!(Arc::ptr_eq(&witness.projection, &projection));
        assert!(witness.confirm().is_ok());
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, wall).unwrap();
        let proven = Arc::new(reader(&memory));
        proven.poll().unwrap();
        assert!(proven.witnessed().unwrap().1.is_none());
    }

    /// Every causal expiry is on the backend's monotonic clock, so its
    /// regression, within one read or between decisions, refuses every
    /// causal decision until a restart; it never revives a witness.
    #[test]
    fn a_causal_monotonic_regression_is_refused_until_restart() {
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        // The sample under the lock precedes the read's start.
        let reader = causal(&memory);
        let clock = Arc::new(AtomicU64::new(5_000));
        let back = clock.clone();
        memory.hook(StoreOp::Get, "projection", move || {
            back.fetch_sub(1, Ordering::SeqCst);
        });
        assert_eq!(
            code(causal_poll(&reader, &clock)),
            "projection_clock_regressed"
        );
        for mono in [4_999, 6_000] {
            assert_eq!(code(reader.poll_at(0, mono)), "projection_clock_regressed");
            assert_eq!(
                code(reader.current_at(0, mono)),
                "projection_clock_regressed"
            );
        }
        // Between decisions: an expired witness is not revived.
        let reader = causal(&memory);
        assert_eq!(reader.poll_at(0, 0).unwrap(), 2);
        assert_eq!(code(reader.current_at(0, S_CTL)), "projection_stale");
        assert_eq!(
            code(reader.current_at(0, S_CTL - 1)),
            "projection_clock_regressed"
        );
        for mono in [S_CTL, S_CTL + 1] {
            assert_eq!(code(reader.poll_at(0, mono)), "projection_clock_regressed");
            assert_eq!(
                code(reader.current_at(0, mono)),
                "projection_clock_regressed"
            );
        }

        // An observed regression at GET start must not be hidden by time
        // spent waiting for the store to return.
        let reader = causal(&memory);
        assert_eq!(reader.poll_at(0, 500).unwrap(), 2);
        let clock = AtomicU64::new(499);
        assert_eq!(
            code(reader.poll_with(|| Some((0, clock.fetch_add(2, Ordering::SeqCst))))),
            "projection_clock_regressed"
        );
        assert_eq!(
            code(reader.current_at(0, 501)),
            "projection_clock_regressed"
        );
    }

    #[test]
    fn a_future_source_witness_is_unproven_including_after_restart() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let reader = reader(&memory);
        reader.poll_at(1_000, 0).unwrap();
        publisher(&memory).publish(T, None, || 2_000).unwrap();
        let published = memory.raw(NAME).unwrap();

        assert_eq!(
            code(reader.poll_at(1_499, 499)),
            "projection_freshness_unproven"
        );
        // Refusing a newer witness cannot renew or replace the accepted one.
        assert_eq!(reader.current_at(1_499, 499).unwrap().witness_revision, 1);
        let restarted = super::tests::reader(&memory);
        assert_eq!(
            code(restarted.poll_at(1_499, 0)),
            "projection_freshness_unproven"
        );
        assert_eq!(
            code(restarted.current_at(1_499, 0)),
            "projection_unavailable"
        );
        assert_eq!(memory.raw(NAME).unwrap(), published);

        // Exactly the existing allowance is valid, but leaves at most the
        // original S_ctl, not S_ctl plus an ahead-of-consumer source clock.
        restarted.poll_at(1_500, 1).unwrap();
        assert!(restarted.current_at(1_500 + S_CTL - 1, S_CTL).is_ok());
        assert_eq!(
            code(restarted.current_at(1_500 + S_CTL, 1 + S_CTL)),
            "projection_stale"
        );
        // The rejected poll also did not extend the older reader's deadline.
        assert_eq!(code(reader.current_at(10_500, 9_500)), "projection_stale");
    }

    #[test]
    fn a_future_source_witness_cannot_borrow_validity_from_a_large_timestamp() {
        let memory = world(true, 0x1234);
        publisher(&memory)
            .publish(T, None, || u64::MAX - S_CTL)
            .unwrap();
        let reader = reader(&memory);
        assert_eq!(
            code(reader.poll_at(1_000, 0)),
            "projection_freshness_unproven"
        );
        assert_eq!(code(reader.current_at(1_000, 0)), "projection_unavailable");
    }

    #[test]
    fn a_stalled_publisher_expires_at_the_original_deadline_despite_healthy_reads() {
        let memory = world(true, 0x1234);
        let objects = Objects::new(memory.clone(), SOURCE);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let reader = reader(&memory);
        // Received at wall 1_200: 11_000 - 1_200 - 500 = 9_300 ms left.
        assert_eq!(reader.poll_at(1_200, 0).unwrap(), 1);
        // The source suspends T; the publisher has stalled.
        objects
            .apply(2, &control_state::Edit::Suspend(T.into(), true), None, None)
            .unwrap();
        for mono in [1_000, 5_000, 9_299] {
            reader.poll_at(1_200 + mono, mono).unwrap();
            assert!(reader.current_at(1_200 + mono, mono).is_ok());
        }
        // Healthy rereads of the same witness never extend it.
        assert_eq!(code(reader.poll_at(10_500, 9_300)), "projection_stale");
        assert_eq!(code(reader.current_at(10_500, 9_300)), "projection_stale");
        // A new witness from a new source read carries the suspension.
        publisher(&memory).publish(T, None, || 10_600).unwrap();
        assert_eq!(reader.poll_at(10_700, 9_500).unwrap(), 2);
        let projection = reader.current_at(10_700, 9_500).unwrap();
        assert_eq!(code(projection.admit(T)), "tenant_suspended");
        assert_eq!(
            code(projection.admit_grant(&grant("aaaaaaaaaaaa", &[Op::Read]))),
            "tenant_suspended"
        );
    }

    #[test]
    fn rereading_an_expired_witness_is_a_stale_poll() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let published = memory.raw(NAME).unwrap();
        // Received at wall 1_200: 11_000 - 1_200 - 500 = 9_300 ms left.
        let mono = reader(&memory);
        assert_eq!(mono.poll_at(1_200, 0).unwrap(), 1);
        // Just before the monotonic expiry the reread is healthy.
        assert_eq!(mono.poll_at(10_499, 9_299).unwrap(), 1);
        // At it, with the wall clock lagging by the uncertainty (still
        // inside the wall deadline), the reread is stale, and stays so.
        assert_eq!(code(mono.poll_at(10_000, 9_300)), "projection_stale");
        assert_eq!(code(mono.poll_at(10_100, 9_400)), "projection_stale");
        assert_eq!(code(mono.current_at(10_100, 9_400)), "projection_stale");
        // A rolled-back or altered witness is still a regression.
        let mut altered: Value = serde_json::from_slice(&published).unwrap();
        altered["deadline_unix_ms"] = json!(1_000 + S_CTL - 1);
        memory.set_raw(NAME, &serde_json::to_vec(&altered).unwrap());
        assert_eq!(code(mono.poll_at(10_200, 9_500)), "projection_regressed");
        memory.set_raw(NAME, &published);

        // Wall expiry alone (wall ahead, monotonic budget left).
        let wall = reader(&memory);
        assert_eq!(wall.poll_at(1_200, 0).unwrap(), 1);
        assert_eq!(wall.poll_at(10_499, 4_999).unwrap(), 1);
        assert!(wall.current_at(10_499, 4_999).is_ok());
        assert_eq!(code(wall.poll_at(10_500, 5_000)), "projection_stale");
        assert_eq!(code(wall.current_at(10_500, 5_000)), "projection_stale");
    }

    #[test]
    fn wall_expiry_cannot_be_undone_by_a_clock_correction_within_the_allowance() {
        for expire_by_poll in [false, true] {
            let memory = world(true, 0x1234);
            publisher(&memory).publish(T, None, || 1_000).unwrap();
            let reader = reader(&memory);
            reader.poll_at(1_200, 0).unwrap();
            assert!(reader.current_at(10_499, 4_999).is_ok());
            if expire_by_poll {
                assert_eq!(code(reader.poll_at(10_500, 5_000)), "projection_stale");
            } else {
                assert_eq!(code(reader.current_at(10_500, 5_000)), "projection_stale");
            }
            // Only 2 ms behind the monotonic expectation: not a clock-proof
            // regression, but the original witness has already expired.
            assert_eq!(code(reader.current_at(10_499, 5_001)), "projection_stale");
            assert_eq!(code(reader.poll_at(10_499, 5_001)), "projection_stale");
            // A genuinely new source read may renew validity as before.
            publisher(&memory).publish(T, None, || 10_500).unwrap();
            assert_eq!(reader.poll_at(10_500, 5_002).unwrap(), 1);
            assert_eq!(
                reader.current_at(10_500, 5_002).unwrap().witness_revision,
                2
            );
        }
    }

    #[test]
    fn a_slow_source_read_consumes_the_same_budget() {
        let memory = world(true, 0x1234);
        let wall = Arc::new(AtomicU64::new(1_000));
        let clock = wall.clone();
        memory.hook(StoreOp::Get, "state", move || {
            clock.fetch_add(9_000, Ordering::SeqCst);
        });
        let projection = publisher(&memory)
            .publish(T, None, || wall.load(Ordering::SeqCst))
            .unwrap();
        assert_eq!(projection.deadline_unix_ms, 1_000 + S_CTL);
        let reader = reader(&memory);
        // At 10_000: 11_000 - 10_000 - 500 = 500 ms left, not a new S_ctl.
        reader.poll_at(10_000, 0).unwrap();
        assert!(reader.current_at(10_499, 499).is_ok());
        assert_eq!(code(reader.current_at(10_500, 500)), "projection_stale");
        // Received too late to be inside the budget at all.
        assert_eq!(
            code(super::tests::reader(&memory).poll_at(10_500, 0)),
            "projection_stale"
        );
    }

    #[test]
    fn replayed_or_altered_witnesses_are_refused() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let first = memory.raw(NAME).unwrap();
        let reader = reader(&memory);
        reader.poll_at(1_000, 0).unwrap();
        publisher(&memory).publish(T, None, || 2_000).unwrap();
        let second = memory.raw(NAME).unwrap();
        assert_eq!(reader.poll_at(2_000, 1_000).unwrap(), 1);
        memory.set_raw(NAME, &first);
        assert_eq!(code(reader.poll_at(2_100, 1_100)), "projection_regressed");
        // Same revision, different bytes.
        let mut altered: Value = serde_json::from_slice(&second).unwrap();
        altered["deadline_unix_ms"] = json!(2_000 + S_CTL - 1);
        memory.set_raw(NAME, &serde_json::to_vec(&altered).unwrap());
        assert_eq!(code(reader.poll_at(2_200, 1_200)), "projection_regressed");
        // The accepted witness is still the second one, to its own deadline.
        memory.set_raw(NAME, &second);
        reader.poll_at(2_300, 1_300).unwrap();
        let left = 2_000 + S_CTL - 2_000 - U;
        assert!(
            reader
                .current_at(2_000 + left - 1, 1_000 + left - 1)
                .is_ok()
        );
        assert_eq!(
            code(reader.current_at(2_000 + left, 1_000 + left)),
            "projection_stale"
        );
    }

    #[test]
    fn a_wall_clock_regression_is_refused_until_restart() {
        let memory = world(true, 0x1234);
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let reader = reader(&memory);
        reader.poll_at(1_000, 0).unwrap();
        // Behind the monotonic clock by exactly the uncertainty: accepted.
        assert!(reader.current_at(1_500, 1_000).is_ok());
        // By more: refused, and it sticks once the clock looks right again.
        assert_eq!(
            code(reader.current_at(1_900, 2_001)),
            "projection_clock_regressed"
        );
        assert_eq!(
            code(reader.current_at(5_000, 3_000)),
            "projection_clock_regressed"
        );
        assert_eq!(
            code(reader.poll_at(5_000, 3_000)),
            "projection_clock_regressed"
        );
        // A restarted reader needs the witness to still be inside its
        // deadline by its own (proven) clock.
        let restarted = super::tests::reader(&memory);
        restarted.poll_at(5_000, 0).unwrap();
        assert!(restarted.current_at(5_000, 0).is_ok());
        let late = super::tests::reader(&memory);
        assert_eq!(code(late.poll_at(1_000 + S_CTL - U, 0)), "projection_stale");
        assert_eq!(
            code(late.current_at(1_000 + S_CTL - U, 0)),
            "projection_unavailable"
        );
    }

    #[test]
    fn foreign_unbounded_or_unreadable_projections_are_refused() {
        let memory = world(true, 0x1234);
        let reader = reader(&memory);
        assert_eq!(code(reader.poll_at(1_000, 0)), "projection_missing");
        publisher(&memory).publish(T, None, || 1_000).unwrap();
        let good: Value = serde_json::from_slice(&memory.raw(NAME).unwrap()).unwrap();
        let mut cases = Vec::new();
        for (field, value) in [
            ("tenant_id", json!(OTHER)),
            ("deadline_unix_ms", json!(1_000 + S_CTL + 1)),
            ("deadline_unix_ms", json!(1_000)),
            ("schema", json!("vlite.control-projection/2")),
            ("source_generation", json!(0)),
            ("credentials", json!({})),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            cases.push(serde_json::to_vec(&bad).unwrap());
        }
        cases.push(vec![b'x'; MAX_PROJECTION_BYTES as usize + 1]);
        for bad in cases {
            memory.set_raw(NAME, &bad);
            assert_eq!(code(reader.poll_at(1_000, 0)), "projection_invalid");
        }
        memory.set_raw(NAME, &serde_json::to_vec(&good).unwrap());
        memory.fault(StoreOp::Get, "projection", Fault::Refuse, 0, 1);
        assert_eq!(code(reader.poll_at(1_000, 0)), "projection_unavailable");
        assert_eq!(code(reader.current_at(1_000, 0)), "projection_unavailable");
        reader.poll_at(1_000, 0).unwrap();
        assert!(reader.current_at(1_000, 0).is_ok());
    }

    /// ITEM-012 / OD-002: T routed only to its dedicated writer at epoch 1,
    /// with no reader endpoint published: the one route shape on which an
    /// installed reader may be diagnosed while Active.
    fn writer_only_world() -> Arc<Memory> {
        let (credentials, _) = credentials::tests::issued(&[("aaaaaaaaaaaa", Some(T))], 0x1234);
        let tenants = tenants::Store::for_test(vec![tenants::Tenant::for_test(T, None)]);
        let route = Route {
            audience: "backend-t".into(),
            reader: None,
            ..Route::dedicated_for_test(T, 1)
        };
        let snapshot = Snapshot::import(&credentials, Some(&tenants))
            .unwrap()
            .with_directory(vec![route]);
        let memory = Arc::new(Memory::default());
        Objects::new(memory.clone(), SOURCE)
            .create(snapshot, 1)
            .unwrap();
        memory
    }

    /// A clocked reader of T's Active witness, published from a source read
    /// at wall 1_000 and first read at wall 1_200 (monotonic 0): it expires
    /// here at monotonic 9_300 (11_000 - 1_200 - 500) or at wall 10_500.
    fn accepted_active(memory: &Arc<Memory>) -> (Arc<Reader>, Arc<Projection>) {
        publisher(memory).publish(T, None, || 1_000).unwrap();
        let reader = Arc::new(reader(memory));
        assert_eq!(reader.poll_at(1_200, 0).unwrap(), 1);
        let projection = reader.current_at(1_200, 0).unwrap();
        (reader, projection)
    }

    /// The tenant validator's read-only probe of `accepted_active`'s witness.
    fn validator_probe(memory: &Arc<Memory>) -> Witness {
        let (reader, projection) = accepted_active(memory);
        reader
            .active_probe(
                &projection,
                &grant(VALIDATOR, &[Op::Read]),
                &ValidatorSigner::kid_for(T),
                1,
            )
            .unwrap()
    }

    /// A clocked confirmation at (`wall`, `mono`) ms. `Witness::confirm_at`
    /// fixes the wall clock at 0, which only a causal reader ignores.
    fn confirm_clocked(witness: &Witness, wall: u64, mono: u64) -> Result<(), ApiError> {
        witness
            .reader
            .confirm_with(&witness.projection, || Some((wall, mono)))
    }

    /// ITEM-012 / OD-002: on a clocked reader an Active witness authorizes a
    /// diagnostic probe only for an envelope signed with T's validator key
    /// at the witness's exact source generation, carrying a read-capable,
    /// read-only API credential of T at the route's lineage. Neither a
    /// refusal nor an authorization changes an ordinary decision.
    #[test]
    fn an_active_probe_needs_the_validator_key_generation_and_a_read_only_credential() {
        let memory = writer_only_world();
        let (reader, projection) = accepted_active(&memory);
        let kid = ValidatorSigner::kid_for(T);
        let probe = |grant: &Grant, kid: &str, generation: u64| {
            reader.active_probe(&projection, grant, kid, generation)
        };
        for ops in [&[Op::Read][..], READ_ONLY] {
            let witness = probe(&grant(VALIDATOR, ops), &kid, 1).unwrap();
            assert!(Arc::ptr_eq(&witness.reader, &reader));
            assert!(Arc::ptr_eq(&witness.projection, &projection));
        }
        let validator = grant(VALIDATOR, &[Op::Read]);
        for other in [
            ValidatorSigner::kid_for(OTHER),
            format!("validator-{}", T.to_uppercase()),
            format!("{kid}0"),
            "validator-".to_owned(),
            String::new(),
        ] {
            assert!(probe(&validator, &other, 1).is_none(), "kid {other:?}");
        }
        for generation in [0, 2, u64::MAX] {
            assert!(
                probe(&validator, &kid, generation).is_none(),
                "generation {generation}"
            );
        }
        let altered = |change: fn(&mut Grant)| {
            let mut grant = grant(VALIDATOR, &[Op::Read]);
            change(&mut grant);
            grant
        };
        let mut refused = vec![
            ("session".to_owned(), altered(|g| g.api_credential = false)),
            ("untenanted".to_owned(), altered(|g| g.tenant_id = None)),
            (
                "other tenant".to_owned(),
                altered(|g| g.tenant_id = Some(OTHER.into())),
            ),
            ("other lineage".to_owned(), altered(|g| g.lineage = 0x5678)),
        ];
        for ops in [
            &[Op::Search, Op::GraphRead][..],
            &[],
            &[Op::Read, Op::Write],
            &[Op::Read, Op::Collections],
            &[Op::Read, Op::Diagnostics],
            &[Op::Read, Op::Backup],
        ] {
            refused.push((format!("{ops:?}"), grant(VALIDATOR, ops)));
        }
        for (case, grant) in &refused {
            assert!(probe(grant, &kid, 1).is_none(), "{case}");
        }
        // Only on a reader with a clock proof.
        let unclocked = Arc::new(causal(&memory));
        assert!(
            unclocked
                .active_probe(&projection, &validator, &kid, 1)
                .is_none()
        );
        // Ordinary decisions are unchanged: the same accepted witness, and
        // T's other credentials keep the usual Active rules.
        assert!(Arc::ptr_eq(
            &reader.current_at(1_300, 100).unwrap(),
            &projection
        ));
        assert!(
            projection
                .admit_grant(&grant("aaaaaaaaaaaa", &[Op::Read, Op::Write]))
                .is_ok()
        );
    }

    /// ITEM-012 / OD-002: only an Active dedicated route at a positive epoch,
    /// without an authority mode, routed writer-only with no reader endpoint
    /// published, at the credential's lineage, admits the probe. A Pending
    /// or withdrawn admission never does, on a clocked reader either.
    #[test]
    fn an_active_probe_needs_a_dedicated_writer_only_route_without_a_reader() {
        let memory = writer_only_world();
        let (decided, projection) = accepted_active(&memory);
        let (kid, validator) = (ValidatorSigner::kid_for(T), grant(VALIDATOR, &[Op::Read]));
        let routed = |change: fn(&mut Route)| {
            let mut altered = Projection::clone(&projection);
            let Some(Admission::Active { route }) = altered.admission.as_mut() else {
                unreachable!("an Active projection");
            };
            change(route);
            Arc::new(altered)
        };
        assert!(
            decided
                .active_probe(&routed(|_| {}), &validator, &kid, 1)
                .is_some()
        );
        for (case, changed) in [
            (
                "reader endpoint",
                routed(|r| r.reader = Some("https://reader-t.internal".into())),
            ),
            (
                "reader routing",
                routed(|r| r.read_routing = control_state::ReadRouting::Readers),
            ),
            (
                "shared pool",
                routed(|r| r.kind = control_state::Kind::SharedPool),
            ),
            (
                "authority mode",
                routed(|r| r.authority_mode = Some(control_state::AuthorityMode::Off)),
            ),
            ("no epoch", routed(|r| r.epoch = None)),
            ("epoch zero", routed(|r| r.epoch = Some(0))),
            ("other lineage", routed(|r| r.lineage = 0x5678)),
        ] {
            assert!(
                decided
                    .active_probe(&changed, &validator, &kid, 1)
                    .is_none(),
                "{case}"
            );
        }
        let mut withdrawn = Projection::clone(&projection);
        withdrawn.admission = None;
        assert!(
            decided
                .active_probe(&Arc::new(withdrawn), &validator, &kid, 1)
                .is_none()
        );
        // An ordinary routed tenant publishing its reader endpoint.
        let memory = world(true, 0x1234);
        let (published, projection) = accepted_active(&memory);
        assert!(
            published
                .active_probe(&projection, &validator, &kid, 1)
                .is_none()
        );
        // A Pending admission read by a clocked reader.
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let clocked = Arc::new(reader(&memory));
        assert_eq!(clocked.poll_at(1_200, 0).unwrap(), 2);
        let admitted = clocked.current_at(1_200, 0).unwrap();
        assert_eq!(admitted.pending_operation(), Some(OP));
        assert!(
            clocked
                .active_probe(&admitted, &validator, &kid, 2)
                .is_none()
        );
    }

    /// ITEM-012 / OD-002: the Active answer binds the authorized view (the
    /// source generation and digest, the route and the authenticated
    /// validator) exactly as the control worker derives it from its own
    /// source read, so a Pending answer to the same nonce, still the raw
    /// nonce, can never stand in for it.
    #[test]
    fn an_active_challenge_binds_the_source_route_and_validator() {
        let memory = writer_only_world();
        let witness = validator_probe(&memory);
        let validator = grant(VALIDATOR, &[Op::Read]);
        let raw = "c".repeat(64);
        let (snapshot, _) = Objects::new(memory.clone(), SOURCE).read().unwrap();
        let (digest, route) = (source_digest(&snapshot), snapshot.record_for(T).unwrap());
        assert_eq!(snapshot.generation(), 1);
        let expected = active_challenge(&raw, 1, &digest, route, VALIDATOR);
        assert!(is_hex(&expected, 64) && expected != raw);
        assert_eq!(
            witness.probe_challenge(&raw, &validator).as_deref(),
            Some(expected.as_str())
        );
        let moved = Route {
            epoch: Some(2),
            ..route.clone()
        };
        for other in [
            active_challenge(&"d".repeat(64), 1, &digest, route, VALIDATOR),
            active_challenge(&raw, 2, &digest, route, VALIDATOR),
            active_challenge(&raw, 1, &"e".repeat(64), route, VALIDATOR),
            active_challenge(&raw, 1, &digest, &moved, VALIDATOR),
            active_challenge(&raw, 1, &digest, route, "aaaaaaaaaaaa"),
        ] {
            assert_ne!(other, expected);
        }
        assert_ne!(
            witness.probe_challenge(&raw, &grant("aaaaaaaaaaaa", &[Op::Read])),
            Some(expected)
        );
        // A causal Pending witness answers the raw nonce, as before.
        let memory = world(false, 0x1234);
        publisher(&memory)
            .publish(T, Some(&pending("backend-t", 0x1234)), || 1_000)
            .unwrap();
        let decided = Arc::new(causal(&memory));
        assert_eq!(decided.poll_at(0, 100).unwrap(), 2);
        let pending = Witness {
            reader: decided.clone(),
            projection: decided.current_at(0, 100).unwrap(),
        };
        assert_eq!(pending.probe_challenge(&raw, &validator), Some(raw.clone()));
    }

    /// ITEM-012 / OD-002: an Active diagnostic response is confirmed only
    /// before its witness's own expiry here, monotonic or wall, whichever is
    /// first; a healthy reread of the same revision keeps but never extends
    /// it, and a wall correction within the allowance does not revive it.
    #[test]
    fn an_active_probe_confirms_only_before_its_witness_expires() {
        // Monotonic expiry, with the wall clock lagging by the uncertainty.
        let witness = validator_probe(&writer_only_world());
        assert!(confirm_clocked(&witness, 1_300, 100).is_ok());
        assert_eq!(witness.reader.poll_at(5_200, 4_000).unwrap(), 1);
        assert!(confirm_clocked(&witness, 10_499, 9_299).is_ok());
        assert_eq!(
            code(confirm_clocked(&witness, 10_000, 9_300)),
            "projection_stale"
        );
        assert_eq!(
            code(witness.reader.current_at(10_100, 9_400)),
            "projection_stale"
        );
        // Wall expiry alone, with monotonic budget left, and it sticks.
        let witness = validator_probe(&writer_only_world());
        assert!(confirm_clocked(&witness, 10_499, 4_999).is_ok());
        assert_eq!(
            code(confirm_clocked(&witness, 10_500, 5_000)),
            "projection_stale"
        );
        assert_eq!(
            code(confirm_clocked(&witness, 10_499, 5_001)),
            "projection_stale"
        );
    }

    /// ITEM-012 / OD-002: an unreadable clock refuses a confirmation and
    /// changes nothing; a wall clock behind the monotonic one by more than
    /// the proven uncertainty refuses it and every later decision until a
    /// restart.
    #[test]
    fn an_active_probe_confirmation_needs_a_readable_unregressed_clock() {
        let witness = validator_probe(&writer_only_world());
        assert_eq!(
            code(witness.reader.confirm_with(&witness.projection, || None)),
            "projection_clock_unavailable"
        );
        assert!(confirm_clocked(&witness, 1_300, 100).is_ok());
        // Behind by exactly the uncertainty: still confirmed.
        assert!(confirm_clocked(&witness, 1_700, 1_000).is_ok());
        for (wall, mono) in [(1_900, 1_501), (5_000, 3_000)] {
            assert_eq!(
                code(confirm_clocked(&witness, wall, mono)),
                "projection_clock_regressed"
            );
        }
        assert_eq!(
            code(witness.reader.current_at(5_000, 3_000)),
            "projection_clock_regressed"
        );
        assert_eq!(
            code(witness.reader.poll_at(5_000, 3_000)),
            "projection_clock_regressed"
        );
    }

    /// ITEM-012 / OD-002: unlike a causal Pending witness, an Active one is
    /// never carried across a renewal. A newer accepted witness, the next
    /// revision of the same source read or a new source generation, refuses
    /// the response (stale), and the probe is retried on it at its exact
    /// generation. A projection the reader never accepted never confirms,
    /// and a refused replay or alteration replaces nothing.
    #[test]
    fn an_active_probe_confirms_only_on_its_unreplaced_witness() {
        let memory = writer_only_world();
        let (decided, projection) = accepted_active(&memory);
        let (kid, validator) = (ValidatorSigner::kid_for(T), grant(VALIDATOR, &[Op::Read]));
        let probe = |projection: &Arc<Projection>, generation| {
            decided
                .active_probe(projection, &validator, &kid, generation)
                .unwrap()
        };
        let first = probe(&projection, 1);
        let copy = probe(&Arc::new(Projection::clone(&projection)), 1);
        assert_eq!(code(confirm_clocked(&copy, 1_300, 100)), "projection_stale");
        assert!(confirm_clocked(&first, 1_300, 100).is_ok());
        let replay = memory.raw(NAME).unwrap();
        let mut altered: Value = serde_json::from_slice(&replay).unwrap();
        altered["deadline_unix_ms"] = json!(1_000 + S_CTL - 1);
        memory.set_raw(NAME, &serde_json::to_vec(&altered).unwrap());
        assert_eq!(code(decided.poll_at(1_300, 100)), "projection_regressed");
        assert!(confirm_clocked(&first, 1_300, 100).is_ok());
        memory.set_raw(NAME, &replay);
        // A renewal: the next revision of the same source read.
        publisher(&memory).publish(T, None, || 2_000).unwrap();
        let renewal = memory.raw(NAME).unwrap();
        assert_eq!(decided.poll_at(2_200, 1_000).unwrap(), 1);
        let renewed = decided.current_at(2_200, 1_000).unwrap();
        assert_eq!(
            (renewed.witness_revision, renewed.source_generation),
            (2, 1)
        );
        assert_eq!(renewed.source_digest, projection.source_digest);
        assert_eq!(
            code(confirm_clocked(&first, 2_200, 1_000)),
            "projection_stale"
        );
        let second = probe(&renewed, 1);
        assert!(confirm_clocked(&second, 2_300, 1_100).is_ok());
        // The first revision replayed: refused, and it confirms nothing.
        memory.set_raw(NAME, &replay);
        assert_eq!(code(decided.poll_at(2_300, 1_100)), "projection_regressed");
        assert_eq!(
            code(confirm_clocked(&first, 2_300, 1_100)),
            "projection_stale"
        );
        assert!(confirm_clocked(&second, 2_300, 1_100).is_ok());
        memory.set_raw(NAME, &renewal);
        // A new source generation: retried only at that exact generation.
        Objects::new(memory.clone(), SOURCE)
            .update(2, |c| Ok(c.clone()))
            .unwrap();
        publisher(&memory).publish(T, None, || 3_000).unwrap();
        assert_eq!(decided.poll_at(3_200, 2_000).unwrap(), 2);
        let replaced = decided.current_at(3_200, 2_000).unwrap();
        assert_eq!(
            code(confirm_clocked(&second, 3_200, 2_000)),
            "projection_stale"
        );
        assert!(
            decided
                .active_probe(&replaced, &validator, &kid, 1)
                .is_none()
        );
        let third = probe(&replaced, 2);
        assert!(confirm_clocked(&third, 3_300, 2_100).is_ok());
    }
}
