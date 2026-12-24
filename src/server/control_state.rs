//! Shared control state (feature-aca-ha ITEM-008/011, FR-003, FR-012).
//!
//! One small versioned JSON object in the coordination store carries the
//! credential and tenant state every gateway replica authorizes from, with a
//! monotonically increasing generation `A`. Writers change it only by
//! compare-and-swap on the object's ETag (`If-Match`, or `If-None-Match: *`
//! for the first generation); a lost race re-reads and retries a bounded
//! number of times, and an unknown outcome is reported, never retried
//! blindly. Readers poll it into a disposable cache that is served for at
//! most S_ctl after the last confirmed read and refused after that (FM-004:
//! fail closed, never allow by default). S_ctl is injected (OD-005).
//!
//! The snapshot holds secret hashes, so it is as sensitive as
//! `credentials.json` (SEC-004). It never holds signing keys or plaintext
//! secrets: unknown fields are refused, and credentials are only imported
//! from a live store, never from a recovery inventory (rekey-only).
//!
//! It also carries the tenant directory the gateway routes by (ITEM-014,
//! PRD section 3.11): one record per tenant naming its deployment kind,
//! backend endpoints, envelope audience, lineage, epoch `E`, binding
//! generation and read-routing policy. Tenant status is not repeated there;
//! it is the tenant list of the same snapshot.
//
// Served by `vlite-server gateway` (gateway_mode) and gateway-trusted
// backends (gateway_trust) through a `Feed`; written by
// `vlite-server control-state publish|update`.
use super::authority::WriterProfile;
use super::cloud_backup::{Cond, ObjectStore, StoreError};
use super::failover::api::DecimalU64;
use super::*;
use serde::Serialize;
use std::io::Read as _;
use std::path::PathBuf;
use std::sync::{PoisonError, mpsc};
use std::time::Duration;

pub(super) const SCHEMA: &str = "vlite.control-state/1";
/// Same bound as `credentials.json` and `tenants.json`.
const MAX_BYTES: u64 = 1024 * 1024;
/// Compare-and-swap attempts before a write reports contention.
const CAS_ATTEMPTS: usize = 4;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    schema: String,
    /// `A`: 1 for the first published snapshot, +1 per accepted write.
    generation: u64,
    written_unix_ms: u64,
    tenants: Vec<tenants::Tenant>,
    credentials: credentials::Snapshot,
    /// Absent in objects written before the directory existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    directory: Vec<Route>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    migrations: Vec<Migration>,
    /// design-tenant-provisioning ITEM-002: one lifecycle slot per tenant.
    /// Absent (and so byte-identical) until the first reservation; an older
    /// consumer refuses a snapshot that carries it (`deny_unknown_fields`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lifecycle: Vec<Lifecycle>,
    /// design-tenant-provisioning EPIC-005: reader changes and retirements
    /// cancelled before they ever reserved. Permanent, so such an operation
    /// can never reserve. Absent (byte-identical) until the first; an older
    /// consumer refuses a snapshot that carries it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    withdrawn: Vec<Withdrawal>,
    /// design-tenant-provisioning ITEM-010: the candidate credential each
    /// create last published, so an older generation is refused in the same
    /// CAS. Absent (byte-identical) until the first; an older consumer
    /// refuses a snapshot that carries it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<Publication>,
    /// G9: authority epochs survive route removal and lifecycle release.
    /// Absent (byte-identical) until authority has first been published.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    route_epoch_floors: Vec<RouteEpochFloor>,
    /// DD-009 CR-S5-L5: the writer profile each DD-009 tenant was created
    /// with ([`Snapshot::mark_writer_profile`]), the twin of its authority
    /// record's marker. Absent (byte-identical) until the first; an older
    /// consumer refuses a snapshot that carries it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    writer_profiles: Vec<ProfileMark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    transfer_provenance: Vec<suffix::TransferHead>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    suffix_fences: Vec<suffix::RouteFence>,
}

/// DD-009 CR-S5-L5: one tenant's creation-time writer profile.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileMark {
    tenant: String,
    profile: WriterProfile,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RouteEpochFloor {
    tenant: String,
    lineage: u64,
    epoch: u64,
}

impl RouteEpochFloor {
    fn of(route: &Route) -> Option<Self> {
        (route.kind == Kind::Dedicated && route.authority_mode.is_none())
            .then_some(route.epoch)
            .flatten()
            .filter(|epoch| *epoch > 0)
            .map(|epoch| Self {
                tenant: route.tenant.clone(),
                lineage: route.lineage,
                epoch,
            })
    }

    fn allows(&self, route: &Route) -> bool {
        route.tenant != self.tenant
            || route.lineage != self.lineage
            || (route.kind == Kind::Dedicated
                && route.authority_mode.is_none()
                && route.epoch.is_some_and(|epoch| epoch >= self.epoch))
    }
}

/// ITEM-010: the candidate credential a create published at its delivery
/// `generation`, and the candidates that generation replaced (its revoked
/// list, so `generation - 1` of them). One per tenant, never pruned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Publication {
    tenant: String,
    operation_id: String,
    generation: u64,
    credential_id: String,
    superseded: Vec<String>,
    /// Issued only after activation. Oldest first; only the last may be live.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    application_keys: Vec<String>,
}

/// A credential ID as a delivery record may name it.
fn delivery_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A provisioning operation's kind (design-tenant-provisioning §3.3).
/// DD-009 decision 23(a): `Transfer` moves a managed tenant's writer
/// authority from E to E+1 (one T), through `tenant-deployment
/// transfer-report|transfer|work` only; no HTTPS route accepts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) enum OperationKind {
    Create,
    SetReaders,
    Migrate,
    Retire,
    Transfer,
}

/// The per-tenant operation slot. `generation` is the slot's own counter:
/// 1 for the first reservation, +1 for each later one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lifecycle {
    pub(super) tenant: String,
    pub(super) generation: u64,
    pub(super) slot: Slot,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Slot {
    /// Held by one operation. Non-routable until `receipt` is published with
    /// the route in the same generation.
    Reserved {
        operation_id: String,
        kind: OperationKind,
        request_digest: String,
        /// `route_digest` of the route the operation expects (None: the
        /// tenant must be unrouted, as for `create`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_route: Option<String>,
        cancellation_requested: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        receipt: Option<Receipt>,
    },
    /// The holder's terminal record is sealed; the slot may be reserved
    /// again.
    Released {
        operation_id: String,
        terminal_digest: String,
    },
}

/// Authoritative activation receipt: the route became routable at
/// control-state generation `generation`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Receipt {
    pub(super) operation_id: String,
    pub(super) request_digest: String,
    pub(super) generation: u64,
    pub(super) route_digest: String,
    pub(super) lineage: u64,
    pub(super) epoch: u64,
    pub(super) proof_digest: String,
}

/// At most one lifecycle slot per tenant; same bound as the tenant list.
const MAX_LIFECYCLE: usize = 1024;

/// EPIC-005: an operation withdrawn before it reserved (it never held the
/// tenant's slot, and never will).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdrawal {
    tenant: String,
    operation_id: String,
}

/// Withdrawals are never pruned: past this, a withdrawal is refused (409
/// `withdrawal_capacity`) and nothing is written.
const MAX_WITHDRAWN: usize = 1024;

fn hex_id(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// SHA-256 (lowercase hex) of a route's canonical JSON.
pub(super) fn route_digest(route: &Route) -> String {
    hex(&Sha256::digest(
        serde_json::to_vec(route).expect("a route always serializes"),
    ))
}

fn lifecycle_error(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn reader_unavailable() -> ApiError {
    lifecycle_error(
        "lifecycle_transition_unavailable",
        "the route or slot does not allow this reader change",
    )
}

/// EPIC-005 ITEM-013: `route` is the reserved route `planned` with its
/// reader endpoint withdrawn: no reader, and `planned` itself (it had none)
/// or exactly `planned` once `endpoint` is restored.
pub(super) fn reader_withdrawn(route: &Route, planned: &str, endpoint: &str) -> bool {
    if route.reader.is_some() {
        return false;
    }
    let mut restored = route.clone();
    restored.reader = Some(endpoint.to_owned());
    route_digest(route) == planned || route_digest(&restored) == planned
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AuthorityMode {
    Off,
}

/// How a tenant is deployed (PRD section 3.11; which tenants get which is
/// OD-011).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Kind {
    /// Today's single standalone database, fronted unchanged: no reader and
    /// no epoch, because it has no failover to fence.
    SharedPool,
    /// The tenant's own writer app and optional reader app, fenced by `E`.
    Dedicated,
}

/// Where a tenant's staleness-tolerant reads may go (RD-007, FR-010).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ReadRouting {
    /// Every request goes to the writer (the default).
    #[default]
    WriterOnly,
    /// Opt-in reader routing; not acted on until ITEM-021.
    Readers,
}

/// One tenant directory record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Route {
    pub(super) tenant: String,
    pub(super) kind: Kind,
    /// Base URL of the writer app (`shared-pool`: the standalone server).
    pub(super) writer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) reader: Option<String>,
    /// The envelope audience the tenant's backends verify.
    pub(super) audience: String,
    pub(super) lineage: u64,
    /// `E`: required for `dedicated`, absent for `shared-pool`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) authority_mode: Option<AuthorityMode>,
    /// The writer's memory-binding generation; a reader is eligible only at
    /// the same value (FM-009).
    #[serde(default)]
    pub(super) binding_generation: u64,
    #[serde(default)]
    pub(super) read_routing: ReadRouting,
}

impl Route {
    fn valid(&self, tenants: &[tenants::Tenant]) -> bool {
        fn text(value: &str) -> bool {
            !value.is_empty() && value.len() <= 2048 && !value.chars().any(char::is_control)
        }
        let shape = match self.kind {
            Kind::SharedPool => {
                self.authority_mode.is_none()
                    && self.reader.is_none()
                    && self.epoch.is_none()
                    && self.read_routing == ReadRouting::WriterOnly
            }
            Kind::Dedicated if self.authority_mode == Some(AuthorityMode::Off) => {
                self.epoch.is_none()
                    && self.reader.is_none()
                    && self.read_routing == ReadRouting::WriterOnly
            }
            Kind::Dedicated => {
                self.epoch.is_some_and(|epoch| epoch > 0)
                    && (self.read_routing == ReadRouting::WriterOnly || self.reader.is_some())
            }
        };
        shape
            && tenants::routable(tenants, &self.tenant)
            && text(&self.writer)
            && text(&self.audience)
            && self.reader.as_deref().is_none_or(text)
    }
}

#[cfg(test)]
impl Route {
    pub(super) fn dedicated_for_test(tenant: &str, epoch: u64) -> Self {
        Self {
            tenant: tenant.to_owned(),
            kind: Kind::Dedicated,
            writer: format!("https://writer-{tenant}.internal"),
            reader: Some(format!("https://reader-{tenant}.internal")),
            audience: format!("backend-{tenant}"),
            lineage: 0x1234,
            epoch: Some(epoch),
            authority_mode: None,
            binding_generation: 3,
            read_routing: ReadRouting::WriterOnly,
        }
    }

    pub(super) fn shared_for_test(tenant: &str) -> Self {
        Self {
            tenant: tenant.to_owned(),
            kind: Kind::SharedPool,
            writer: "https://shared-pool.internal".to_owned(),
            reader: None,
            audience: "shared-pool".to_owned(),
            lineage: 0x1234,
            epoch: None,
            authority_mode: None,
            binding_generation: 0,
            read_routing: ReadRouting::WriterOnly,
        }
    }
}

/// At most one record per tenant, each valid against `tenants`.
fn valid_directory(directory: &[Route], tenants: &[tenants::Tenant]) -> bool {
    let mut routed = std::collections::HashSet::new();
    directory
        .iter()
        .all(|route| routed.insert(route.tenant.as_str()) && route.valid(tenants))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) enum Phase {
    Prepared,
    Frozen,
    TargetVerified,
    Validating,
    Released,
    RolledBack,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Phase {
    fn terminal(self) -> bool {
        matches!(self, Self::Released | Self::RolledBack)
    }

    pub(super) fn can_follow(self, previous: Self) -> bool {
        matches!(
            (previous, self),
            (Self::Prepared, Self::Frozen)
                | (Self::Frozen, Self::TargetVerified)
                | (Self::TargetVerified, Self::Validating)
                | (Self::Validating, Self::Released)
                | (
                    Self::Frozen | Self::TargetVerified | Self::Validating,
                    Self::RolledBack
                )
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Migration {
    pub(super) id: String,
    pub(super) tenant: String,
    pub(super) phase: Phase,
    pub(super) source: Route,
    pub(super) target: Route,
    pub(super) source_lineage: u64,
    pub(super) target_lineage: u64,
    pub(super) updated_unix_ms: u64,
}

#[cfg_attr(not(test), allow(dead_code))]
impl Migration {
    fn valid(&self, tenants: &[tenants::Tenant]) -> bool {
        (1..=64).contains(&self.id.len())
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && self.source.tenant == self.tenant
            && self.target.tenant == self.tenant
            && self.source.kind == Kind::SharedPool
            && self.target.kind == Kind::Dedicated
            && self.target.authority_mode == Some(AuthorityMode::Off)
            && self.source.valid(tenants)
            && self.target.valid(tenants)
            && self.source_lineage != 0
            && self.target_lineage != 0
            && self.source_lineage != self.target_lineage
            && self.source.lineage == self.source_lineage
            && self.target.lineage == self.target_lineage
    }

    fn same_identity(&self, other: &Self) -> bool {
        self.id == other.id
            && self.tenant == other.tenant
            && self.source == other.source
            && self.target == other.target
            && self.source_lineage == other.source_lineage
            && self.target_lineage == other.target_lineage
    }
}

fn unavailable(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
}

impl Snapshot {
    /// The current local credentials and tenants, hashes and revocation and
    /// suspension state verbatim. Not yet published (generation 0).
    pub(super) fn import(
        credentials: &credentials::Store,
        tenants: Option<&tenants::Store>,
    ) -> Result<Self, ApiError> {
        Ok(Self {
            schema: SCHEMA.to_owned(),
            generation: 0,
            written_unix_ms: 0,
            tenants: match tenants {
                Some(tenants) => tenants.snapshot()?,
                None => Vec::new(),
            },
            credentials: credentials.snapshot()?,
            directory: Vec::new(),
            migrations: Vec::new(),
            lifecycle: Vec::new(),
            withdrawn: Vec::new(),
            candidates: Vec::new(),
            route_epoch_floors: Vec::new(),
            writer_profiles: Vec::new(),
            transfer_provenance: Vec::new(),
            suffix_fences: Vec::new(),
        })
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    /// `self` with its tenant directory replaced.
    pub(super) fn with_directory(mut self, directory: Vec<Route>) -> Self {
        self.directory = directory;
        self
    }

    /// A fresh import of `credentials` and `tenants` that keeps this
    /// snapshot's directory. A bare `import` starts with no directory, so
    /// refreshing through it would silently unroute every tenant. Deleting a
    /// tenant that still has a route makes the result fail validation when
    /// published (`control_state_invalid`): unroute it first.
    ///
    /// Restrictions already published stay (security review, finding 1): a
    /// revoked credential stays revoked, the earlier expiry wins, and a
    /// deleted or suspended tenant stays so, even when the admin directory
    /// is an older copy. Resuming a tenant needs `with_suspended`.
    /// Migration records and activated credential views also stay: a local
    /// file may add restrictions but cannot restore retired secret hashes.
    /// So does every credential a create published (`candidates`), even
    /// after its slot is released: the local file never holds them. So do
    /// the writer profile marks (DD-009 CR-S5-L5).
    pub(super) fn reimport(
        &self,
        credentials: &credentials::Store,
        tenants: Option<&tenants::Store>,
    ) -> Result<Self, ApiError> {
        let mut next = Self::import(credentials, tenants)?.with_directory(self.directory.clone());
        next.migrations = self.migrations.clone();
        next.lifecycle = self.lifecycle.clone();
        next.withdrawn = self.withdrawn.clone();
        next.candidates = self.candidates.clone();
        next.route_epoch_floors = self.route_epoch_floors.clone();
        next.writer_profiles = self.writer_profiles.clone();
        next.transfer_provenance = self.transfer_provenance.clone();
        next.suffix_fences = self.suffix_fences.clone();
        let imported_restrictions = next.credentials.clone();
        for migration in &self.migrations {
            if matches!(
                migration.phase,
                Phase::Validating | Phase::Released | Phase::RolledBack
            ) {
                next.credentials
                    .keep_migration_tenant(&self.credentials, &migration.tenant);
            }
        }
        next.credentials.keep_ids(
            &self.credentials,
            self.candidates.iter().flat_map(|publication| {
                std::iter::once(publication.credential_id.as_str())
                    .chain(publication.superseded.iter().map(String::as_str))
                    .chain(publication.application_keys.iter().map(String::as_str))
            }),
        );
        next.credentials.keep_restrictions(&imported_restrictions);
        next.credentials.keep_restrictions(&self.credentials);
        tenants::keep_restrictions(&mut next.tenants, &self.tenants);
        Ok(next)
    }

    /// `self` with credential `id` revoked; nothing else changes, so a
    /// stale admin directory cannot republish older state with it.
    pub(super) fn with_revoked(mut self, id: &str, now: u64) -> Result<Self, ApiError> {
        self.credentials.revoke(id, now)?;
        Ok(self)
    }

    /// `self` with live tenant `id` suspended or resumed; nothing else
    /// changes.
    pub(super) fn with_suspended(
        mut self,
        id: &str,
        suspend: bool,
        now: u64,
    ) -> Result<Self, ApiError> {
        tenants::set_suspended_in(&mut self.tenants, id, suspend, now)?;
        Ok(self)
    }

    /// design-tenant-provisioning EPIC-002: `self` with `tenant` added and
    /// left unrouted (idempotent, see `tenants::insert_in`); nothing else
    /// changes.
    pub(super) fn with_tenant(&self, tenant: &tenants::Tenant) -> Result<Self, ApiError> {
        let mut next = self.clone();
        tenants::insert_in(&mut next.tenants, tenant)?;
        Ok(next)
    }

    /// design-tenant-provisioning ITEM-010 (PRD §3.4 step 7): `self` with
    /// the candidate credential of delivery `generation` of the tenant
    /// `operation_id` is creating published, each replaced candidate in
    /// `revoked` (that generation's whole revoked list) that is bound to the
    /// tenant revoked, and the publication recorded; nothing else changes.
    /// Only an uncancelled, unreceipted `create` reservation of an unrouted,
    /// admitted tenant publishes, and only a candidate bound to that tenant.
    /// Conditional on the recorded publication, in the same CAS: 409
    /// `candidate_superseded` unless `generation` is newer, 409
    /// `candidate_revocation_unconfirmed` unless `revoked` covers every
    /// candidate it published, 409 `candidate_generation_invalid` unless
    /// `revoked` has `generation - 1` distinct IDs, none the candidate's.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn with_candidate(
        &self,
        tenant: &str,
        operation_id: &str,
        generation: u64,
        candidate: &credentials::Candidate,
        revoked: &[String],
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        if !matches!(
            &self.lifecycle[index].slot,
            Slot::Reserved {
                kind: OperationKind::Create,
                expected_route: None,
                cancellation_requested: false,
                receipt: None,
                ..
            }
        ) || self.record_for(tenant).is_some()
            || candidate.tenant() != Some(tenant)
        {
            return Err(lifecycle_error(
                "lifecycle_transition_unavailable",
                "only an uncancelled create reservation of an unrouted tenant publishes its candidate credential",
            ));
        }
        tenants::admit(&self.tenants, tenant).map_err(|error| {
            if error.code == "tenant_suspended" {
                lifecycle_error(
                    "tenant_suspended",
                    "tenant is suspended; resume it before issuing credentials",
                )
            } else {
                error
            }
        })?;
        let published = self.candidates.iter().position(|p| p.tenant == tenant);
        if let Some(index) = published {
            let record = &self.candidates[index];
            if record.operation_id != operation_id {
                return Err(lifecycle_error(
                    "lifecycle_transition_unavailable",
                    "another operation published the tenant's candidate credential",
                ));
            }
            if generation <= record.generation {
                return Err(lifecycle_error(
                    "candidate_superseded",
                    "a candidate credential of the same or a later delivery generation is published",
                ));
            }
            if !record
                .superseded
                .iter()
                .chain([&record.credential_id])
                .all(|id| revoked.contains(id))
            {
                return Err(lifecycle_error(
                    "candidate_revocation_unconfirmed",
                    "the replaced candidates omit a published candidate credential",
                ));
            }
        }
        let mut ids = std::collections::HashSet::new();
        if generation != revoked.len() as u64 + 1
            || !revoked
                .iter()
                .map(String::as_str)
                .chain([candidate.id()])
                .all(|id| delivery_id(id) && ids.insert(id))
        {
            return Err(lifecycle_error(
                "candidate_generation_invalid",
                "a candidate's generation follows exactly its distinct replaced candidates",
            ));
        }
        let mut next = self.clone();
        next.credentials = self.credentials.with_candidate(candidate, revoked, now)?;
        let record = Publication {
            tenant: tenant.to_owned(),
            operation_id: operation_id.to_owned(),
            generation,
            credential_id: candidate.id().to_owned(),
            superseded: revoked.to_vec(),
            application_keys: Vec::new(),
        };
        match published {
            Some(index) => next.candidates[index] = record,
            None => next.candidates.push(record),
        }
        Ok(next)
    }

    /// ITEM-010: whether this snapshot publishes exactly `candidate` (its
    /// whole entry: secret hash, grant, tenant and lineage, still active)
    /// as the tenant's recorded candidate of delivery `generation`, with
    /// exactly `revoked` superseded and none of them live. A view written
    /// before publication records existed never does.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn publishes_candidate(
        &self,
        tenant: &str,
        operation_id: &str,
        generation: u64,
        candidate: &credentials::Candidate,
        revoked: &[String],
        now: u64,
    ) -> bool {
        self.records_publication(tenant, operation_id, generation, candidate.id(), revoked)
            && candidate.tenant() == Some(tenant)
            && self.credentials.publishes(candidate, now)
            && revoked
                .iter()
                .all(|id| self.live_credential(id, now).is_none())
    }

    /// ITEM-010: whether this snapshot records `credential_id` as the
    /// candidate `operation_id` published for `tenant` at delivery
    /// `generation`, superseding exactly `superseded`. The record only; a
    /// caller checks liveness and binding separately.
    pub(super) fn records_publication(
        &self,
        tenant: &str,
        operation_id: &str,
        generation: u64,
        credential_id: &str,
        superseded: &[String],
    ) -> bool {
        self.candidates.iter().any(|p| {
            p.tenant == tenant
                && p.operation_id == operation_id
                && p.generation == generation
                && p.credential_id == credential_id
                && p.superseded == superseded
        })
    }

    pub(super) fn application_key(&self, tenant: &str, create: &str) -> Option<(u64, &str)> {
        let keys = &self
            .candidates
            .iter()
            .find(|p| p.tenant == tenant && p.operation_id == create)?
            .application_keys;
        Some((keys.len() as u64, keys.last()?))
    }

    /// The application key and its predecessor's revocation are one control
    /// write. Never mutate the acknowledged validator or reset the key history.
    pub(super) fn with_application_key(
        &self,
        tenant: &str,
        create: &str,
        expected: Option<(u64, &str)>,
        candidate: &credentials::Candidate,
        now: u64,
    ) -> Result<Self, ApiError> {
        self.admit(tenant)?;
        let mut next = self.clone();
        let publication = next
            .candidates
            .iter_mut()
            .find(|p| p.tenant == tenant && p.operation_id == create)
            .ok_or_else(Self::invalid)?;
        if self.application_key(tenant, create) != expected
            || self.writer_profile(tenant) != Some(WriterProfile::DisposableV1)
            || !matches!(
                self.lifecycle(tenant).map(|l| &l.slot),
                Some(Slot::Released { .. })
            )
            || candidate.tenant() != Some(tenant)
        {
            return Err(lifecycle_error(
                "application_key_stale",
                "read the current released create and application key before issuing or replacing it",
            ));
        }
        next.credentials =
            self.credentials
                .with_candidate(candidate, &publication.application_keys, now)?;
        if !next
            .credentials
            .live_grant(candidate.id(), now)
            .is_some_and(|grant| {
                self.record_for(tenant)
                    .is_some_and(|route| route.lineage == grant.lineage)
            })
        {
            return Err(Self::invalid());
        }
        publication.application_keys.push(candidate.id().to_owned());
        Ok(next)
    }

    pub(super) fn publishes_application_key(
        &self,
        tenant: &str,
        create: &str,
        generation: u64,
        candidate: &credentials::Candidate,
        now: u64,
    ) -> bool {
        self.application_key(tenant, create) == Some((generation, candidate.id()))
            && self.credentials.publishes(candidate, now)
    }

    /// Scheduling hints only. Recheck live credentials, the operation and
    /// the exact admission before issuing any new validation witness.
    pub(super) fn pending_candidates(&self) -> impl Iterator<Item = &str> {
        self.candidates.iter().filter_map(|candidate| {
            match &self.lifecycle(&candidate.tenant)?.slot {
                Slot::Reserved {
                    operation_id,
                    kind: OperationKind::Create,
                    receipt: None,
                    cancellation_requested: false,
                    expected_route: None,
                    ..
                } if *operation_id == candidate.operation_id => Some(operation_id.as_str()),
                _ => None,
            }
        })
    }

    /// The directory record for `tenant`, if it is routed.
    pub(super) fn record_for(&self, tenant: &str) -> Option<&Route> {
        self.directory.iter().find(|route| route.tenant == tenant)
    }

    /// design-tenant-provisioning ITEM-010: credential `id` as this
    /// snapshot publishes it, when it is unrevoked and unexpired at `now`:
    /// `(tenant binding, lineage binding)`. Read through the stored
    /// entry shape, so it needs no new credential API.
    pub(super) fn live_credential(&self, id: &str, now: u64) -> Option<(Option<String>, u64)> {
        let entries = serde_json::to_value(&self.credentials).ok()?;
        let entry = entries
            .as_array()?
            .iter()
            .find(|entry| entry["id"].as_str() == Some(id))?;
        let live = entry["revoked_unix_ms"].is_null()
            && entry["expires_unix_ms"].as_u64().is_some_and(|at| now < at);
        let lineage = u64::from_str_radix(entry["lineage"].as_str()?, 16).ok()?;
        live.then(|| (entry["tenant_id"].as_str().map(str::to_owned), lineage))
    }

    /// The grant of the live credential `id` (see `credentials::Snapshot::live_grant`).
    pub(super) fn live_grant(&self, id: &str, now: u64) -> Option<credentials::Grant> {
        self.credentials.live_grant(id, now)
    }

    /// Tenant admission (deleted: 503, suspended: 403) from this snapshot.
    pub(super) fn admit(&self, tenant: &str) -> Result<(), ApiError> {
        tenants::admit(&self.tenants, tenant).map(drop)
    }

    /// `admit`, returning the admitted tenant (its name, for display).
    pub(super) fn admitted(&self, tenant: &str) -> Result<tenants::Tenant, ApiError> {
        tenants::admit(&self.tenants, tenant)
    }

    /// The tenant's quota record, as `tenants::Store::quota` answers it.
    pub(super) fn tenant_quota(&self, tenant: &str) -> Result<Option<tenants::Tenant>, ApiError> {
        tenants::quota_in(&self.tenants, tenant)
    }

    /// Authenticates a `vlk_` token against this snapshot, with the same
    /// credential and tenant admission rules as a standalone server.
    pub(super) fn authenticate(
        &self,
        token: &str,
        now: u64,
    ) -> Result<Arc<credentials::Grant>, ApiError> {
        let grant = self.credentials.authenticate(token, now)?;
        if let Some(tenant) = &grant.tenant_id {
            tenants::admit(&self.tenants, tenant)?;
        }
        Ok(grant)
    }

    fn invalid() -> ApiError {
        unavailable("control_state_invalid", "control state object is invalid")
    }

    fn parse(bytes: &[u8]) -> Result<Self, ApiError> {
        let snapshot: Self = serde_json::from_slice(bytes).map_err(|_| Self::invalid())?;
        if snapshot.schema != SCHEMA
            || snapshot.generation == 0
            || !tenants::valid_store(&snapshot.tenants)
            || !snapshot.credentials.valid()
            || !valid_directory(&snapshot.directory, &snapshot.tenants)
            || !snapshot.valid_migrations()
            || !snapshot.valid_lifecycle()
            || !snapshot.valid_withdrawn()
            || !snapshot.valid_candidates()
            || !snapshot.valid_route_epoch_floors()
            || !snapshot.valid_writer_profiles()
            || !snapshot.valid_suffix_metadata()
        {
            return Err(Self::invalid());
        }
        Ok(snapshot)
    }

    fn valid_route_epoch_floors(&self) -> bool {
        let mut keys = std::collections::HashSet::new();
        self.route_epoch_floors.iter().all(|floor| {
            floor.tenant.len() == 32
                && floor.tenant.bytes().all(|b| b.is_ascii_hexdigit())
                && floor.epoch > 0
                && keys.insert((floor.tenant.as_str(), floor.lineage))
                && self
                    .record_for(&floor.tenant)
                    .is_none_or(|route| floor.allows(route))
        })
    }

    fn epoch_floors(&self) -> impl Iterator<Item = RouteEpochFloor> + '_ {
        self.route_epoch_floors
            .iter()
            .cloned()
            // Legacy objects may carry an authoritative route but no floor.
            .chain(self.directory.iter().filter_map(RouteEpochFloor::of))
    }

    fn check_route_epochs(&self, next: &Self) -> Result<(), ApiError> {
        for floor in self.epoch_floors() {
            if next
                .record_for(&floor.tenant)
                .is_some_and(|route| !floor.allows(route))
            {
                return Err(lifecycle_error(
                    "route_epoch_regression",
                    "a tenant lineage cannot lose authority or reduce its published route epoch",
                ));
            }
        }
        Ok(())
    }

    fn raise_route_epoch_floor(&mut self, floor: RouteEpochFloor) {
        match self
            .route_epoch_floors
            .iter_mut()
            .find(|f| f.tenant == floor.tenant && f.lineage == floor.lineage)
        {
            Some(existing) => existing.epoch = existing.epoch.max(floor.epoch),
            None => self.route_epoch_floors.push(floor),
        }
    }

    fn keep_route_epochs(&mut self, current: &Self) -> Result<(), ApiError> {
        current.check_route_epochs(self)?;
        // A change closure may return an old snapshot or a fresh import.
        // History comes from the CAS observation, never from that closure.
        for floor in current.epoch_floors() {
            self.raise_route_epoch_floor(floor);
        }
        Ok(())
    }
}

#[cfg_attr(not(test), allow(dead_code))]
impl Snapshot {
    fn valid_migrations(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        let mut active = std::collections::HashSet::new();
        self.migrations.iter().all(|migration| {
            migration.valid(&self.tenants)
                && self.record_for(&migration.tenant).is_some()
                && ids.insert(migration.id.as_str())
                && (migration.phase.terminal() || active.insert(migration.tenant.as_str()))
        })
    }

    pub(super) fn migration(&self, id: &str) -> Option<&Migration> {
        self.migrations.iter().find(|migration| migration.id == id)
    }

    pub(super) fn prepare(
        &self,
        expected_generation: u64,
        migration_id: &str,
        migration: &Migration,
        now: u64,
    ) -> Result<Self, ApiError> {
        if self.generation != expected_generation
            || migration.id != migration_id
            || migration.phase != Phase::Prepared
            || !migration.valid(&self.tenants)
            || self.migration(migration_id).is_some()
            || self
                .migrations
                .iter()
                .any(|existing| existing.tenant == migration.tenant && !existing.phase.terminal())
            || self.record_for(&migration.tenant) != Some(&migration.source)
            || self.slot_held(&migration.tenant)
        {
            return Err(tenant_migration::conflict());
        }
        let mut next = self.clone();
        let mut migration = migration.clone();
        migration.updated_unix_ms = now;
        next.migrations.push(migration);
        Ok(next)
    }

    fn migration_index(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
    ) -> Result<usize, ApiError> {
        if self.generation != expected_generation {
            return Err(tenant_migration::conflict());
        }
        let index = self
            .migrations
            .iter()
            .position(|migration| migration.id == migration_id)
            .ok_or_else(tenant_migration::conflict)?;
        let migration = &self.migrations[index];
        let route = if matches!(migration.phase, Phase::Validating | Phase::Released) {
            &migration.target
        } else {
            &migration.source
        };
        if !migration.same_identity(identity) || self.record_for(&migration.tenant) != Some(route) {
            return Err(tenant_migration::conflict());
        }
        Ok(index)
    }

    fn with_phase(&self, index: usize, phase: Phase, now: u64) -> Self {
        let mut next = self.clone();
        next.migrations[index].phase = phase;
        next.migrations[index].updated_unix_ms = now;
        next
    }

    pub(super) fn freeze(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.migration_index(expected_generation, migration_id, identity)?;
        if self.migrations[index].phase != Phase::Prepared {
            return Err(tenant_migration::conflict());
        }
        Ok(self.with_phase(index, Phase::Frozen, now))
    }

    pub(super) fn target_verified(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.migration_index(expected_generation, migration_id, identity)?;
        if self.migrations[index].phase != Phase::Frozen {
            return Err(tenant_migration::conflict());
        }
        Ok(self.with_phase(index, Phase::TargetVerified, now))
    }

    fn switch_migration(
        &self,
        index: usize,
        phase: Phase,
        views: &tenant_migration::CredentialViews,
        now: u64,
    ) -> Result<Self, ApiError> {
        let migration = &self.migrations[index];
        if !views.source.migration_views_match(
            &views.target,
            &migration.tenant,
            migration.source_lineage,
            migration.target_lineage,
        ) {
            return Err(tenant_migration::conflict());
        }
        if phase == Phase::RolledBack
            && !self
                .credentials
                .migration_view_is_current(&migration.tenant, &views.target)
        {
            return Err(tenant_migration::conflict());
        }
        let (route, view) = if phase == Phase::Validating {
            (&migration.target, &views.target)
        } else {
            (&migration.source, &views.source)
        };
        let mut next = self.with_phase(index, phase, now);
        next.credentials = self
            .credentials
            .with_migration_view(&migration.tenant, view)
            .ok_or_else(tenant_migration::conflict)?;
        let current = next
            .directory
            .iter_mut()
            .find(|route| route.tenant == migration.tenant)
            .ok_or_else(tenant_migration::conflict)?;
        *current = route.clone();
        Ok(next)
    }

    pub(super) fn cutover(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
        views: &tenant_migration::CredentialViews,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.migration_index(expected_generation, migration_id, identity)?;
        if self.migrations[index].phase != Phase::TargetVerified {
            return Err(tenant_migration::conflict());
        }
        self.switch_migration(index, Phase::Validating, views, now)
    }

    pub(super) fn rollback(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
        views: &tenant_migration::CredentialViews,
        target_acked_mutations: bool,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.migration_index(expected_generation, migration_id, identity)?;
        let phase = self.migrations[index].phase;
        if phase == Phase::Released {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "migration_source_released",
                "migration source was irreversibly released",
            ));
        }
        if !Phase::RolledBack.can_follow(phase) {
            return Err(tenant_migration::conflict());
        }
        if target_acked_mutations {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "rollback_requires_reconciliation",
                "target acknowledged mutations; rollback requires reconciliation",
            ));
        }
        if phase == Phase::Validating {
            self.switch_migration(index, Phase::RolledBack, views, now)
        } else {
            Ok(self.with_phase(index, Phase::RolledBack, now))
        }
    }

    pub(super) fn release(
        &self,
        expected_generation: u64,
        migration_id: &str,
        identity: &Migration,
        ack_irreversible: bool,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.migration_index(expected_generation, migration_id, identity)?;
        if self.migrations[index].phase != Phase::Validating {
            return Err(tenant_migration::conflict());
        }
        if !ack_irreversible {
            return Err(ApiError::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "tenant_migration_ack_required",
                "source release requires explicit irreversible acknowledgement",
            ));
        }
        Ok(self.with_phase(index, Phase::Released, now))
    }
}

/// design-tenant-provisioning ITEM-002/003: the lifecycle slot. Every change
/// is one control-state CAS (`Objects::update`); these build the next state.
#[cfg_attr(not(test), allow(dead_code))]
impl Snapshot {
    fn valid_lifecycle(&self) -> bool {
        let mut tenants = std::collections::HashSet::new();
        self.lifecycle.len() <= MAX_LIFECYCLE
            && self.lifecycle.iter().all(|entry| {
                hex_id(&entry.tenant, 32)
                    && entry.generation > 0
                    && tenants.insert(entry.tenant.as_str())
                    && self.valid_slot(entry)
            })
    }

    fn valid_slot(&self, entry: &Lifecycle) -> bool {
        match &entry.slot {
            Slot::Released {
                operation_id,
                terminal_digest,
            } => hex_id(operation_id, 32) && hex_id(terminal_digest, 64),
            Slot::Reserved {
                operation_id,
                kind: _,
                request_digest,
                expected_route,
                cancellation_requested,
                receipt,
            } => {
                let shape = hex_id(operation_id, 32)
                    && hex_id(request_digest, 64)
                    && expected_route.as_deref().is_none_or(|d| hex_id(d, 64))
                    // A reservation excludes a legacy migration of the tenant.
                    && !self
                        .migrations
                        .iter()
                        .any(|m| m.tenant == entry.tenant && !m.phase.terminal());
                // A published receipt must still describe the routed tenant:
                // replacing the directory cannot silently drop or change it.
                shape
                    && receipt.as_ref().is_none_or(|receipt| {
                        !cancellation_requested
                            && receipt.operation_id == *operation_id
                            && receipt.request_digest == *request_digest
                            && hex_id(&receipt.proof_digest, 64)
                            && self.record_for(&entry.tenant).is_some_and(|route| {
                                route_digest(route) == receipt.route_digest
                                    && route.lineage == receipt.lineage
                                    && route.epoch == Some(receipt.epoch)
                            })
                    })
            }
        }
    }

    fn slot_held(&self, tenant: &str) -> bool {
        self.lifecycle(tenant)
            .is_some_and(|entry| matches!(entry.slot, Slot::Reserved { .. }))
    }

    /// A withdrawn operation never held (nor holds) its tenant's slot.
    fn valid_withdrawn(&self) -> bool {
        let mut ids = std::collections::HashSet::new();
        self.withdrawn.len() <= MAX_WITHDRAWN && self.withdrawn.iter().all(|entry| {
            hex_id(&entry.tenant, 32)
                && hex_id(&entry.operation_id, 32)
                && ids.insert(entry.operation_id.as_str())
                && !matches!(
                    self.lifecycle(&entry.tenant).map(|e| &e.slot),
                    Some(Slot::Reserved { operation_id, .. } | Slot::Released { operation_id, .. })
                        if *operation_id == entry.operation_id
                )
        })
    }

    /// ITEM-010: one publication per tenant that has a lifecycle slot, its
    /// generation following exactly its distinct superseded candidates. The
    /// credential itself may since have been revoked or dropped.
    fn valid_candidates(&self) -> bool {
        let mut tenants = std::collections::HashSet::new();
        self.candidates.len() <= MAX_LIFECYCLE
            && self.candidates.iter().all(|p| {
                let mut ids = std::collections::HashSet::new();
                hex_id(&p.tenant, 32)
                    && hex_id(&p.operation_id, 32)
                    && tenants.insert(p.tenant.as_str())
                    && self.lifecycle(&p.tenant).is_some()
                    && (p.application_keys.is_empty()
                        || (self.writer_profile(&p.tenant) == Some(WriterProfile::DisposableV1)
                            && self
                                .credentials
                                .valid_application_keys(&p.tenant, &p.application_keys)))
                    && p.generation == p.superseded.len() as u64 + 1
                    && p.superseded
                        .iter()
                        .chain([&p.credential_id])
                        .chain(&p.application_keys)
                        .all(|id| delivery_id(id) && ids.insert(id.as_str()))
            })
    }

    /// EPIC-005: whether `operation_id` was withdrawn before it reserved.
    pub(super) fn withdrawn(&self, tenant: &str, operation_id: &str) -> bool {
        self.withdrawn
            .iter()
            .any(|entry| entry.tenant == tenant && entry.operation_id == operation_id)
    }

    /// The tenant's lifecycle slot, if it was ever reserved.
    pub(super) fn lifecycle(&self, tenant: &str) -> Option<&Lifecycle> {
        self.lifecycle.iter().find(|entry| entry.tenant == tenant)
    }

    /// Every tenant's lifecycle slot (ITEM-024: the release sweep).
    pub(super) fn lifecycles(&self) -> &[Lifecycle] {
        &self.lifecycle
    }

    /// DD-009 CR-S5-L5: the writer profile `tenant` was created with;
    /// `None` for a legacy tenant.
    pub(super) fn writer_profile(&self, tenant: &str) -> Option<WriterProfile> {
        self.writer_profiles
            .iter()
            .find(|mark| mark.tenant == tenant)
            .map(|mark| mark.profile)
    }

    /// DD-009 CR-S5-L5: refuses, before it is made, a legacy change to a
    /// DD-009 managed tenant (409 `lifecycle_managed_tenant`).
    pub(super) fn refuse_managed(&self, tenant: &str) -> Result<(), ApiError> {
        match self.writer_profile(tenant) {
            Some(_) => Err(managed_tenant()),
            None => Ok(()),
        }
    }

    /// DD-009 CR-S5-L5: marks `tenant` as created with `profile`, from the
    /// create that reserves it: `operation_id` must hold the tenant's slot
    /// for an uncancelled create, and the tenant must be unrouted. Every
    /// later write keeps the mark (`keep_writer_profiles`), so it is fixed
    /// for the tenant's life. Marking again with the same profile changes
    /// nothing.
    ///
    /// DD-009 decision 23 addendum: the transfer verb's reserve also marks,
    /// for a seeded install no create ever reserved. `operation_id` must
    /// then hold the slot for an uncancelled transfer, and the verb calls
    /// this only in that reservation's compare-and-swap, after the same
    /// invocation's single authority observation showed the
    /// `disposable-v1` marker and the transfer's exact target. A tenant
    /// already marked with `profile` keeps its bytes; one marked
    /// otherwise refuses.
    pub(super) fn mark_writer_profile(
        &self,
        tenant: &str,
        operation_id: &str,
        profile: WriterProfile,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let marks = match &self.lifecycle[index].slot {
            Slot::Reserved {
                kind: OperationKind::Create,
                cancellation_requested: false,
                ..
            } => self.record_for(tenant).is_none(),
            Slot::Reserved {
                kind: OperationKind::Transfer,
                cancellation_requested: false,
                ..
            } => true,
            _ => false,
        };
        if !marks {
            return Err(lifecycle_error(
                "lifecycle_transition_unavailable",
                "only an uncancelled create of an unrouted tenant, or an uncancelled transfer, marks its writer profile",
            ));
        }
        match self.writer_profile(tenant) {
            Some(marked) if marked == profile => Ok(self.clone()),
            Some(_) => Err(managed_tenant()),
            None => {
                let mut next = self.clone();
                next.writer_profiles.push(ProfileMark {
                    tenant: tenant.to_owned(),
                    profile,
                });
                Ok(next)
            }
        }
    }

    fn valid_writer_profiles(&self) -> bool {
        let mut tenants = std::collections::HashSet::new();
        self.writer_profiles
            .iter()
            .all(|mark| hex_id(&mark.tenant, 32) && tenants.insert(mark.tenant.as_str()))
    }

    /// DD-009 CR-S5-L5: every published mark stays, first and in order. A
    /// change closure may return an old snapshot or a fresh import; marks
    /// come from the CAS observation, never from that closure, which may
    /// only add new ones.
    fn keep_writer_profiles(&mut self, current: &Self) {
        let added: Vec<_> = self
            .writer_profiles
            .iter()
            .filter(|mark| current.writer_profile(&mark.tenant).is_none())
            .cloned()
            .collect();
        self.writer_profiles = current.writer_profiles.clone();
        self.writer_profiles.extend(added);
    }

    fn slot_index(&self, tenant: &str, operation_id: &str) -> Result<usize, ApiError> {
        self.lifecycle
            .iter()
            .position(|entry| {
                entry.tenant == tenant
                    && matches!(&entry.slot, Slot::Reserved { operation_id: held, .. } if held == operation_id)
            })
            .ok_or_else(|| {
                lifecycle_error(
                    "lifecycle_not_reserved",
                    "the tenant's lifecycle slot is not held by this operation",
                )
            })
    }

    /// Reserves the tenant's slot for `operation_id`. Refused while another
    /// operation holds it or a legacy migration of the tenant is active; a
    /// `create` needs an unrouted tenant, a `transfer` (DD-009 decision
    /// 23(a)) either, every other kind a routed one. A withdrawn operation
    /// never reserves (EPIC-005).
    pub(super) fn reserve(
        &self,
        tenant: &str,
        operation_id: &str,
        kind: OperationKind,
        request_digest: &str,
    ) -> Result<Self, ApiError> {
        if self.withdrawn(tenant, operation_id) {
            return Err(lifecycle_error(
                "operation_terminal",
                "the operation was withdrawn and can never reserve",
            ));
        }
        if self.slot_held(tenant)
            || self
                .migrations
                .iter()
                .any(|m| m.tenant == tenant && !m.phase.terminal())
        {
            return Err(lifecycle_error(
                "lifecycle_reserved",
                "another operation or migration holds the tenant",
            ));
        }
        if matches!(
            self.lifecycle(tenant).map(|e| &e.slot),
            Some(Slot::Released { operation_id: done, .. }) if done == operation_id
        ) {
            return Err(lifecycle_error(
                "operation_terminal",
                "the operation has already ended",
            ));
        }
        let route = self.record_for(tenant);
        // A transfer moves a never-activated tenant (the bootstrap) as well
        // as a routed one.
        if kind != OperationKind::Transfer && (kind == OperationKind::Create) != route.is_none() {
            return Err(lifecycle_error(
                "lifecycle_transition_unavailable",
                "the tenant's routing state does not allow this operation",
            ));
        }
        let mut next = self.clone();
        let slot = Slot::Reserved {
            operation_id: operation_id.to_owned(),
            kind,
            request_digest: request_digest.to_owned(),
            expected_route: route.map(route_digest),
            cancellation_requested: false,
            receipt: None,
        };
        match next.lifecycle.iter_mut().find(|e| e.tenant == tenant) {
            Some(entry) => {
                entry.generation = entry.generation.checked_add(1).ok_or_else(Self::invalid)?;
                entry.slot = slot;
            }
            None => next.lifecycle.push(Lifecycle {
                tenant: tenant.to_owned(),
                generation: 1,
                slot,
            }),
        }
        Ok(next)
    }

    /// [`Self::reserve`] bound to what the operation was planned against:
    /// the slot must still be released by exactly `released` (operation and
    /// terminal digest) and the published route must digest to `route`.
    /// Anything else (another operation sealed or cancelled meanwhile, even
    /// one that kept the route) refuses `lifecycle_anchor_changed`, so a
    /// stale plan never takes the slot.
    pub(super) fn reserve_after(
        &self,
        tenant: &str,
        operation_id: &str,
        kind: OperationKind,
        request_digest: &str,
        released: (&str, &str),
        route: &str,
    ) -> Result<Self, ApiError> {
        let next = self.reserve(tenant, operation_id, kind, request_digest)?;
        match self.lifecycle(tenant).map(|e| &e.slot) {
            Some(Slot::Released {
                operation_id,
                terminal_digest,
            }) if (operation_id.as_str(), terminal_digest.as_str()) == released
                && self.record_for(tenant).map(route_digest).as_deref() == Some(route) =>
            {
                Ok(next)
            }
            _ => Err(lifecycle_error(
                "lifecycle_anchor_changed",
                "the tenant's lifecycle changed since the operation was planned",
            )),
        }
    }

    /// Records a cancellation request. After activation a cancel cannot
    /// unpublish the route: 409 `retirement_required`. ITEM-010: the same
    /// CAS revokes every candidate credential the operation published
    /// ([`Self::revoke_candidates`]); [`Self::with_candidate`] refuses to
    /// publish once cancellation is requested, so none can follow it.
    pub(super) fn request_cancel(
        &self,
        tenant: &str,
        operation_id: &str,
        now: u64,
    ) -> Result<Self, ApiError> {
        self.request_cancel_readers(tenant, operation_id, now, None, false)
    }

    /// [`Self::request_cancel`] for a `set_readers` reservation, given its
    /// planned reader `endpoint` (an in-place change; None for a removal)
    /// and whether it journaled an in-place update (`dispatched`).
    /// ITEM-013: a change whose current route is its reserved route with
    /// `endpoint` withdrawn ([`reader_withdrawn`]) is cancelled without
    /// republishing anything: the route stays withdrawn, and the cleanup
    /// and seal still wait for its update to be terminal. One that
    /// journaled an update while its endpoint is still published (state
    /// from before the withdrawal existed) is refused `readers_in_progress`
    /// until a resume withdraws it, so a cancelled seal never leaves the
    /// endpoint over an unverified fleet.
    pub(super) fn request_cancel_readers(
        &self,
        tenant: &str,
        operation_id: &str,
        now: u64,
        endpoint: Option<&str>,
        dispatched: bool,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let current = self.record_for(tenant);
        let route = current.map(route_digest);
        let mut next = self.clone();
        if let Slot::Reserved {
            kind,
            expected_route,
            cancellation_requested,
            receipt,
            ..
        } = &mut next.lifecycle[index].slot
        {
            if receipt.is_some() {
                return Err(lifecycle_error(
                    "retirement_required",
                    "the operation already activated its route; retire the tenant instead",
                ));
            }
            // EPIC-004 ITEM-011: once a retirement removed the route, it
            // cannot be cancelled back into service; it can only finish.
            if *kind == OperationKind::Retire && route != *expected_route {
                return Err(lifecycle_error(
                    "retirement_in_progress",
                    "the retirement already removed the route; resume it to finish",
                ));
            }
            // design-tenant-provisioning EPIC-005: once a reader change
            // republished the route (a removal unpublished the endpoint
            // before stopping the reader), it can only finish. ITEM-013:
            // an in-place change whose endpoint is withdrawn is cancelled.
            if *kind == OperationKind::SetReaders {
                let withdrawn = match (endpoint, current, expected_route.as_deref()) {
                    (Some(endpoint), Some(current), Some(expected)) => {
                        reader_withdrawn(current, expected, endpoint)
                    }
                    _ => false,
                };
                if (route != *expected_route || dispatched) && !withdrawn {
                    return Err(lifecycle_error(
                        "readers_in_progress",
                        "the reader change already republished the route, or updated the reader app with its endpoint published; resume it to finish",
                    ));
                }
            }
            *cancellation_requested = true;
        }
        next.revoke_candidates(tenant, operation_id, now);
        Ok(next)
    }

    /// ITEM-010: permanently revokes each unrevoked candidate credential
    /// (published and superseded) `operation_id` published for `tenant`,
    /// expired or not, so a cancelled create leaves no credential behind
    /// even if the clock later regresses. An earlier revocation is kept;
    /// a candidate the view no longer holds is skipped. The publication
    /// record stays: it is the operation's evidence, not a grant.
    fn revoke_candidates(&mut self, tenant: &str, operation_id: &str, now: u64) {
        let ids: Vec<String> = self
            .candidates
            .iter()
            .filter(|p| p.tenant == tenant && p.operation_id == operation_id)
            .flat_map(|p| p.superseded.iter().chain([&p.credential_id]).cloned())
            .collect();
        self.credentials.revoke_present(&ids, now);
    }

    /// EPIC-005: withdraws an operation that does not hold the tenant's
    /// slot, so it can never reserve it ([`Self::reserve`]). One CAS with
    /// any concurrent reservation: if that wins, the retried withdrawal is
    /// refused (`lifecycle_reserved`) and [`Self::request_cancel`] applies.
    /// The caller proves the operation has no terminal record (it never
    /// held the slot: a slot is released only after its holder sealed).
    pub(super) fn withdraw(&self, tenant: &str, operation_id: &str) -> Result<Self, ApiError> {
        if self.withdrawn(tenant, operation_id) {
            return Ok(self.clone());
        }
        match self.lifecycle(tenant).map(|e| &e.slot) {
            Some(Slot::Reserved {
                operation_id: held, ..
            }) if held == operation_id => {
                return Err(lifecycle_error(
                    "lifecycle_reserved",
                    "the operation holds the tenant's slot; it is cancelled through its reservation",
                ));
            }
            Some(Slot::Released {
                operation_id: done, ..
            }) if done == operation_id => {
                return Err(lifecycle_error(
                    "operation_terminal",
                    "the operation has already ended",
                ));
            }
            _ => {}
        }
        if self.withdrawn.len() >= MAX_WITHDRAWN {
            return Err(lifecycle_error(
                "withdrawal_capacity",
                "too many operations were withdrawn; nothing was written",
            ));
        }
        let mut next = self.clone();
        next.withdrawn.push(Withdrawal {
            tenant: tenant.to_owned(),
            operation_id: operation_id.to_owned(),
        });
        Ok(next)
    }

    /// EPIC-004 ITEM-011: a `retire` reservation removes the tenant's route
    /// (and so its gateway admission) when it is exactly the route the
    /// verified activation receipt published (`receipt_route`). Credentials
    /// and the tenant record are unchanged; no data is touched.
    pub(super) fn retire_route(
        &self,
        tenant: &str,
        operation_id: &str,
        receipt_route: &str,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let Slot::Reserved {
            kind,
            expected_route,
            cancellation_requested,
            receipt,
            ..
        } = &self.lifecycle[index].slot
        else {
            unreachable!("slot_index returns reserved slots");
        };
        if *cancellation_requested {
            return Err(lifecycle_error(
                "operation_cancelled",
                "cancellation was requested before the route was removed",
            ));
        }
        let current = self.record_for(tenant).map(route_digest);
        if *kind != OperationKind::Retire
            || receipt.is_some()
            || expected_route.as_deref() != Some(receipt_route)
            || current.as_deref() != Some(receipt_route)
        {
            return Err(lifecycle_error(
                "retirement_receipt_mismatch",
                "the route is not the one the verified activation receipt published",
            ));
        }
        let mut next = self.clone();
        next.directory.retain(|route| route.tenant != tenant);
        Ok(next)
    }

    /// Publishes a `create`'s writer-only dedicated route together with its
    /// receipt in one generation. Credential and tenant restrictions are the
    /// published ones, unchanged. Refused after a cancellation request.
    pub(super) fn activate(
        &self,
        tenant: &str,
        operation_id: &str,
        route: &Route,
        proof_digest: &str,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let Slot::Reserved {
            kind,
            request_digest,
            expected_route,
            cancellation_requested,
            receipt,
            ..
        } = &self.lifecycle[index].slot
        else {
            unreachable!("slot_index returns reserved slots");
        };
        if *cancellation_requested {
            return Err(lifecycle_error(
                "operation_cancelled",
                "cancellation was requested before activation",
            ));
        }
        let safe = route.tenant == tenant
            && route.kind == Kind::Dedicated
            && route.authority_mode.is_none()
            && route.epoch.is_some_and(|epoch| epoch > 0)
            && route.reader.is_none()
            && route.read_routing == ReadRouting::WriterOnly
            && hex_id(proof_digest, 64);
        if *kind != OperationKind::Create
            || receipt.is_some()
            || expected_route.is_some()
            || self.record_for(tenant).is_some()
            || !safe
        {
            return Err(lifecycle_error(
                "lifecycle_transition_unavailable",
                "the route or slot does not allow this activation",
            ));
        }
        let receipt = Receipt {
            operation_id: operation_id.to_owned(),
            request_digest: request_digest.clone(),
            generation: self.generation.checked_add(1).ok_or_else(Self::invalid)?,
            route_digest: route_digest(route),
            lineage: route.lineage,
            epoch: route.epoch.unwrap_or_default(),
            proof_digest: proof_digest.to_owned(),
        };
        let mut next = self.clone();
        next.directory.push(route.clone());
        if let Slot::Reserved { receipt: slot, .. } = &mut next.lifecycle[index].slot {
            *slot = Some(receipt);
        }
        Ok(next)
    }

    /// EPIC-005: the uncancelled `set_readers` reservation `operation_id`
    /// holds, without a receipt, over its reserved route `planned` (held
    /// as the expected route), and the tenant's current dedicated,
    /// writer-only, activated route.
    fn reader_slot(
        &self,
        tenant: &str,
        operation_id: &str,
        planned: &str,
    ) -> Result<(usize, &Route), ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let Slot::Reserved {
            kind,
            expected_route,
            cancellation_requested,
            receipt,
            ..
        } = &self.lifecycle[index].slot
        else {
            unreachable!("slot_index returns reserved slots");
        };
        if *cancellation_requested {
            return Err(lifecycle_error(
                "operation_cancelled",
                "cancellation was requested before the reader change was published",
            ));
        }
        match self.record_for(tenant) {
            Some(current)
                if *kind == OperationKind::SetReaders
                    && receipt.is_none()
                    && expected_route.as_deref() == Some(planned)
                    && current.kind == Kind::Dedicated
                    && current.authority_mode.is_none()
                    && current.epoch.is_some_and(|epoch| epoch > 0)
                    && current.read_routing == ReadRouting::WriterOnly =>
            {
                Ok((index, current))
            }
            _ => Err(reader_unavailable()),
        }
    }

    /// design-tenant-provisioning EPIC-005 ITEM-013: before a reserved
    /// reader change updates the tenant's reader app in place, withdraws the
    /// reader endpoint from the reserved route (`planned`): only the reader
    /// leaves, the route stays writer-only, and from here a cancel is
    /// refused (the route moved), so the endpoint returns only through
    /// `readers_route` with a fresh proof. Refused after a cancellation
    /// request (nothing withdrawn: the reserved route stays). Already
    /// withdrawn (`reader_withdrawn`): unchanged.
    pub(super) fn withdraw_reader(
        &self,
        tenant: &str,
        operation_id: &str,
        planned: &str,
        endpoint: &str,
    ) -> Result<Self, ApiError> {
        let (_, current) = self.reader_slot(tenant, operation_id, planned)?;
        if reader_withdrawn(current, planned, endpoint) {
            return Ok(self.clone());
        }
        if route_digest(current) != planned {
            return Err(reader_unavailable());
        }
        let mut route = current.clone();
        route.reader = None;
        let mut next = self.clone();
        for slot in next.directory.iter_mut().filter(|r| r.tenant == tenant) {
            *slot = route.clone();
        }
        Ok(next)
    }

    /// design-tenant-provisioning EPIC-005 ITEM-012/013: a `set_readers`
    /// reservation republishes its dedicated, writer-only route with the
    /// reader endpoint `reader` (None: no reader). Only the reader changes:
    /// writer, lineage, epoch, binding and audience stay, and the route
    /// stays writer-only (reader routing is never published here). The
    /// current route must be the reserved one (`planned`), that route with
    /// its endpoint `reader` withdrawn (`withdraw_reader`), or already the
    /// result (`target`), the digest the operation verified. With
    /// `proof_digest` the receipt is published in the same generation.
    /// Refused after a cancellation request.
    pub(super) fn readers_route(
        &self,
        tenant: &str,
        operation_id: &str,
        planned: &str,
        target: &str,
        reader: Option<&str>,
        proof_digest: Option<&str>,
    ) -> Result<Self, ApiError> {
        let (index, current) = self.reader_slot(tenant, operation_id, planned)?;
        let Slot::Reserved { request_digest, .. } = &self.lifecycle[index].slot else {
            unreachable!("slot_index returns reserved slots");
        };
        let digest = route_digest(current);
        let withdrawn = reader.is_some_and(|reader| reader_withdrawn(current, planned, reader));
        if (digest != planned && digest != target && !withdrawn)
            || proof_digest.is_some_and(|proof| !hex_id(proof, 64))
        {
            return Err(reader_unavailable());
        }
        let mut route = current.clone();
        route.reader = reader.map(str::to_owned);
        if route_digest(&route) != target {
            return Err(reader_unavailable());
        }
        let mut next = self.clone();
        if let Some(proof_digest) = proof_digest {
            let receipt = Receipt {
                operation_id: operation_id.to_owned(),
                request_digest: request_digest.clone(),
                generation: self.generation.checked_add(1).ok_or_else(Self::invalid)?,
                route_digest: target.to_owned(),
                lineage: route.lineage,
                epoch: route.epoch.unwrap_or_default(),
                proof_digest: proof_digest.to_owned(),
            };
            if let Slot::Reserved { receipt: slot, .. } = &mut next.lifecycle[index].slot {
                *slot = Some(receipt);
            }
        }
        for slot in next.directory.iter_mut().filter(|r| r.tenant == tenant) {
            *slot = route.clone();
        }
        Ok(next)
    }

    /// DD-009 slice E4: a `transfer` publishes its successor route together
    /// with the receipt that describes it, in one generation (the receipt a
    /// suffix seals as `Succeeded { receipt }`). `operation_id` must hold
    /// the slot at `lifecycle_generation` (L) for an uncancelled transfer
    /// of a DD-009 managed tenant (its writer profile is marked).
    /// `expected_route` names the route this publication replaces, which
    /// must be the published one: on the first publication the route the
    /// reservation found (None: the bootstrap of a tenant never activated),
    /// on a later one the route of the transfer's own receipt.
    ///
    /// The route is dedicated, authoritative and writer-only. A first
    /// publication over an activated predecessor needs an authoritative
    /// dedicated predecessor and keeps its lineage and audience. Its epoch
    /// is above every epoch the lineage ever published (the directory and
    /// the retained G9 floors), so a transfer route never reuses or rolls
    /// back an epoch. A later publication changes only the reader endpoint.
    ///
    /// `route_generation` is A, the control-state generation the route is
    /// planned to publish at (K3's `Plan.route.generation`). It must be this
    /// snapshot's next: a compare-and-swap retried after another write
    /// refuses `control_state_generation_mismatch` rather than publish at a
    /// generation K3 did not plan. The receipt records A and `proof_digest`,
    /// which binds only the startup, admission and plan evidence from
    /// before the publication (D4).
    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn transfer_route(
        &self,
        tenant: &str,
        operation_id: &str,
        lifecycle_generation: u64,
        expected_route: Option<&str>,
        route: &Route,
        route_generation: u64,
        proof_digest: &str,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(tenant, operation_id)?;
        let Slot::Reserved {
            kind,
            request_digest,
            expected_route: reserved,
            cancellation_requested,
            receipt,
            ..
        } = &self.lifecycle[index].slot
        else {
            unreachable!("slot_index returns reserved slots");
        };
        if *cancellation_requested {
            return Err(lifecycle_error(
                "operation_cancelled",
                "cancellation was requested before the transfer's route was published",
            ));
        }
        if self.generation.checked_add(1) != Some(route_generation) {
            return Err(ApiError::new(
                StatusCode::CONFLICT,
                "control_state_generation_mismatch",
                format!(
                    "control state is at generation {}, so the route cannot publish at its planned generation {route_generation}; nothing was published",
                    self.generation
                ),
            ));
        }
        let anchor = match receipt {
            Some(receipt) => Some(receipt.route_digest.as_str()),
            None => reserved.as_deref(),
        };
        let current = self.record_for(tenant);
        let shape = route.tenant == tenant
            && route.kind == Kind::Dedicated
            && route.authority_mode.is_none()
            && route.read_routing == ReadRouting::WriterOnly
            && route.epoch.is_some_and(|epoch| epoch > 0)
            && hex_id(proof_digest, 64);
        let follows = match (current, receipt) {
            // The bootstrap: the tenant was never activated.
            (None, None) => true,
            (Some(previous), None) => {
                previous.kind == Kind::Dedicated
                    && previous.authority_mode.is_none()
                    && previous.lineage == route.lineage
                    && previous.audience == route.audience
            }
            (Some(previous), Some(_)) => {
                let mut kept = route.clone();
                kept.reader.clone_from(&previous.reader);
                kept == *previous
            }
            (None, Some(_)) => false,
        };
        let fresh = receipt.is_some()
            || self.epoch_floors().all(|floor| {
                floor.tenant != tenant
                    || floor.lineage != route.lineage
                    || route.epoch.is_some_and(|epoch| epoch > floor.epoch)
            });
        if *kind != OperationKind::Transfer
            || self.lifecycle[index].generation != lifecycle_generation
            || self.writer_profile(tenant).is_none()
            || expected_route != anchor
            || current.map(route_digest).as_deref() != anchor
            || !shape
            || !follows
            || !fresh
        {
            return Err(lifecycle_error(
                "lifecycle_transition_unavailable",
                "the route or slot does not allow this transfer route",
            ));
        }
        let receipt = Receipt {
            operation_id: operation_id.to_owned(),
            request_digest: request_digest.clone(),
            generation: route_generation,
            route_digest: route_digest(route),
            lineage: route.lineage,
            epoch: route.epoch.unwrap_or_default(),
            proof_digest: proof_digest.to_owned(),
        };
        let mut next = self.clone();
        match next.directory.iter_mut().find(|r| r.tenant == tenant) {
            Some(published) => *published = route.clone(),
            None => next.directory.push(route.clone()),
        }
        if let Slot::Reserved { receipt: slot, .. } = &mut next.lifecycle[index].slot {
            *slot = Some(receipt);
        }
        Ok(next)
    }

    /// Releases the slot. Only a sealed terminal record (`Sealed`, which
    /// only `tenant_provisioning` seals) can do this, and its outcome must
    /// match the slot.
    /// ITEM-010: releasing a cancelled operation revokes any candidate it
    /// published that is still live (a state written before cancellation
    /// revoked them), so the released slot leaves none behind.
    /// DD-009 decision 28(a): a `Transferred` outcome releases only an
    /// uncancelled transfer's slot of an unrouted tenant that holds no
    /// receipt, and only with `landed`, the caller's own read of T for this
    /// release (`TransferLanded`, which only that read makes): the same
    /// operation, the slot's lifecycle generation, and the transfer receipt
    /// the terminal sealed. Anything else refuses
    /// `operation_terminal_conflict`.
    pub(super) fn release_lifecycle(
        &self,
        sealed: &tenant_provisioning::Sealed,
        landed: Option<&tenant_provisioning::TransferLanded>,
        now: u64,
    ) -> Result<Self, ApiError> {
        let index = self.slot_index(sealed.tenant_id(), sealed.operation_id())?;
        let Slot::Reserved {
            kind,
            cancellation_requested,
            receipt,
            ..
        } = &self.lifecycle[index].slot
        else {
            unreachable!("slot_index returns reserved slots");
        };
        let matches = match sealed.outcome() {
            tenant_provisioning::TerminalOutcome::Succeeded { receipt: sealed } => {
                receipt.as_ref() == Some(sealed)
            }
            tenant_provisioning::TerminalOutcome::Cancelled => {
                *cancellation_requested && receipt.is_none()
            }
            tenant_provisioning::TerminalOutcome::Retired => {
                *kind == OperationKind::Retire
                    && !*cancellation_requested
                    && receipt.is_none()
                    && self.record_for(sealed.tenant_id()).is_none()
            }
            tenant_provisioning::TerminalOutcome::Transferred { transfer_receipt } => {
                *kind == OperationKind::Transfer
                    && !*cancellation_requested
                    && receipt.is_none()
                    && self.record_for(sealed.tenant_id()).is_none()
                    && landed.is_some_and(|landed| {
                        landed.operation_id() == sealed.operation_id()
                            && landed.lifecycle_generation()
                                == DecimalU64::from(self.lifecycle[index].generation)
                            && landed.receipt() == transfer_receipt
                    })
            }
        };
        if !matches {
            return Err(lifecycle_error(
                "operation_terminal_conflict",
                "the sealed outcome does not match the lifecycle slot",
            ));
        }
        let mut next = self.clone();
        if matches!(
            sealed.outcome(),
            tenant_provisioning::TerminalOutcome::Cancelled
        ) {
            next.revoke_candidates(sealed.tenant_id(), sealed.operation_id(), now);
        }
        next.lifecycle[index].slot = Slot::Released {
            operation_id: sealed.operation_id().to_owned(),
            terminal_digest: sealed.digest().to_owned(),
        };
        Ok(next)
    }
}

impl Snapshot {
    /// `self` stamped as generation `generation`, serialized.
    fn publish(mut self, generation: u64, now: u64) -> Result<(Self, Vec<u8>), ApiError> {
        for floor in self
            .directory
            .iter()
            .filter_map(RouteEpochFloor::of)
            .collect::<Vec<_>>()
        {
            self.raise_route_epoch_floor(floor);
        }
        self.schema = SCHEMA.to_owned();
        self.generation = generation;
        self.written_unix_ms = now;
        let bytes = serde_json::to_vec(&self).map_err(|_| Self::invalid())?;
        // Never publish what a reader would refuse.
        Self::parse(&bytes)?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(Self::invalid());
        }
        Ok((self, bytes))
    }
}

#[cfg(test)]
thread_local! {
    /// The step [`on_prepared_for_test`] armed on this thread.
    static PREPARED: std::cell::RefCell<Option<Box<dyn FnMut()>>> =
        const { std::cell::RefCell::new(None) };
}

/// Runs `step` once, on this thread, in the next [`Objects::update`]
/// attempt after its next snapshot and bytes are prepared and before its
/// write: local preparation that takes time, deterministically.
#[cfg(test)]
pub(super) fn on_prepared_for_test(step: Option<Box<dyn FnMut()>>) {
    PREPARED.set(step);
}

#[cfg(test)]
fn prepared_for_test() {
    if let Some(mut step) = PREPARED.take() {
        step();
    }
}

/// The control-state object in a coordination store.
#[derive(Clone)]
pub(super) struct Objects {
    store: Arc<dyn ObjectStore>,
    name: String,
}

impl Objects {
    pub(super) fn new(store: Arc<dyn ObjectStore>, name: impl Into<String>) -> Self {
        Self {
            store,
            name: name.into(),
        }
    }

    /// The published snapshot and its ETag.
    pub(super) fn read(&self) -> Result<(Snapshot, String), ApiError> {
        self.read_published()?
            .ok_or_else(|| unavailable("control_state_missing", "control state is not published"))
    }

    /// [`Self::read`], with `None` when no control state is published yet.
    pub(super) fn read_published(&self) -> Result<Option<(Snapshot, String)>, ApiError> {
        let blob = match self.store.get(&self.name, MAX_BYTES) {
            Ok(blob) => blob,
            Err(StoreError::NotFound) => return Ok(None),
            Err(StoreError::TooLarge) => return Err(Snapshot::invalid()),
            Err(_) => {
                return Err(unavailable(
                    "control_state_unavailable",
                    "control state could not be read",
                ));
            }
        };
        Ok(Some((Snapshot::parse(&blob.bytes)?, blob.etag)))
    }

    fn write(&self, bytes: &[u8], cond: Cond<'_>) -> Result<(), Option<ApiError>> {
        match self.store.put(&self.name, bytes, cond) {
            Ok(_) => Ok(()),
            Err(StoreError::Conflict) => Err(None),
            Err(StoreError::Unknown(_)) => Err(Some(unavailable(
                "control_state_indeterminate",
                "control state write outcome is unknown; read it before retrying",
            ))),
            Err(_) => Err(Some(unavailable(
                "control_state_unavailable",
                "control state could not be written",
            ))),
        }
    }

    /// Publishes `snapshot` as generation 1; refused if any exists.
    pub(super) fn create(&self, snapshot: Snapshot, now: u64) -> Result<Snapshot, ApiError> {
        let (snapshot, bytes) = snapshot.publish(1, now)?;
        match self.write(&bytes, Cond::Create) {
            Ok(()) => Ok(snapshot),
            Err(None) => Err(ApiError::new(
                StatusCode::CONFLICT,
                "control_state_exists",
                "control state is already published",
            )),
            Err(Some(error)) => Err(error),
        }
    }

    /// Replaces the snapshot with `change(current)` at generation `A + 1`.
    pub(super) fn update(
        &self,
        now: u64,
        change: impl FnMut(&Snapshot) -> Result<Snapshot, ApiError>,
    ) -> Result<Snapshot, ApiError> {
        self.update_guarded(now, change, || Ok(()))
    }

    /// [`Objects::update`] that calls `guard` in every attempt as its last
    /// local step before the conditional write: after the read, the change
    /// and the next snapshot's complete serialized bytes (the write sends
    /// those bytes as they are). An error refuses that write and the
    /// update. What follows the guard (the store call itself, up to its
    /// commit) is not covered by it.
    pub(super) fn update_guarded(
        &self,
        now: u64,
        mut change: impl FnMut(&Snapshot) -> Result<Snapshot, ApiError>,
        guard: impl Fn() -> Result<(), ApiError>,
    ) -> Result<Snapshot, ApiError> {
        for _ in 0..CAS_ATTEMPTS {
            let (current, etag) = self.read()?;
            let generation = current
                .generation
                .checked_add(1)
                .ok_or_else(Snapshot::invalid)?;
            let mut next = change(&current)?;
            next.keep_route_epochs(&current)?;
            next.keep_writer_profiles(&current);
            current.refuse_unfenced_route_change(&next)?;
            self.link_transfer_provenance(&current, &mut next)?;
            let (next, bytes) = next.publish(generation, now)?;
            #[cfg(test)]
            prepared_for_test();
            guard()?;
            match self.write(&bytes, Cond::Match(&etag)) {
                Ok(()) => return Ok(next),
                // Lost the race: re-read and apply the change to the winner.
                Err(None) => continue,
                Err(Some(error)) => return Err(error),
            }
        }
        Err(ApiError::new(
            StatusCode::CONFLICT,
            "control_state_conflict",
            "control state is changing too often; retry later",
        ))
    }

    /// One `control-state update` through the compare-and-swap. A
    /// revocation, suspension or resumption is applied to the published
    /// state just read, not taken from the admin directory, so a concurrent
    /// or stale admin directory cannot republish older credentials or
    /// tenants with it (security review, finding 1); a lost race re-applies
    /// it to the winner. Only `Edit::Reimport` reads the admin directory. A
    /// given `directory` replaces the tenant routes. With `expected`, the
    /// update is refused (409 `control_state_generation_mismatch`) unless
    /// the published generation is exactly that. A tenant whose lifecycle
    /// slot is reserved only takes restrictions (`keep_reservations`).
    pub(super) fn apply(
        &self,
        now: u64,
        edit: &Edit<'_>,
        directory: Option<&[Route]>,
        expected: Option<u64>,
    ) -> Result<Snapshot, ApiError> {
        self.update(now, |current| {
            if let Some(expected) = expected
                && current.generation != expected
            {
                return Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "control_state_generation_mismatch",
                    format!(
                        "control state is at generation {}, not the expected {expected}; nothing was published",
                        current.generation
                    ),
                ));
            }
            let next = match edit {
                Edit::Revoke(id) => current.clone().with_revoked(id, now)?,
                Edit::Suspend(id, suspend) => current.clone().with_suspended(id, *suspend, now)?,
                Edit::Reimport(credentials, tenants) => {
                    current.reimport(credentials, Some(*tenants))?
                }
                Edit::Directory => current.clone(),
            };
            let next = match directory {
                Some(directory) => next.with_directory(directory.to_vec()),
                None => next,
            };
            // Report epoch regressions consistently, including reserved slots.
            current.check_route_epochs(&next)?;
            keep_reservations(current, &next)?;
            keep_managed_tenants(current, &next)?;
            Ok(next)
        })
    }
}

/// DD-009 CR-S5-L5: 409 `lifecycle_managed_tenant`.
fn managed_tenant() -> ApiError {
    lifecycle_error(
        "lifecycle_managed_tenant",
        "a DD-009 managed tenant changes only through its lifecycle operations; a legacy control edit may only suspend it or revoke its credentials",
    )
}

/// DD-009 CR-S5-L5: a control-state edit (legacy directory replacement,
/// revoke, suspend/resume, admin re-import, so also an admin tenant
/// deletion) may change a DD-009 managed tenant only by adding a
/// restriction, as [`keep_reservations`] allows for a reserved tenant, but
/// permanently: only its lifecycle operations ([`Objects::update`]) change
/// it otherwise. Else 409 `lifecycle_managed_tenant`, nothing written.
fn keep_managed_tenants(current: &Snapshot, next: &Snapshot) -> Result<(), ApiError> {
    for mark in &current.writer_profiles {
        let tenant = mark.tenant.as_str();
        let (before, after) = (
            TenantView::of(current, tenant)?,
            TenantView::of(next, tenant)?,
        );
        if current.record_for(tenant) != next.record_for(tenant)
            || current.lifecycle(tenant) != next.lifecycle(tenant)
            || !after.restricts(&before)
        {
            return Err(managed_tenant());
        }
    }
    Ok(())
}

/// design-tenant-provisioning ITEM-007: a control-state edit (legacy
/// directory replacement, revoke, suspend/resume, admin re-import, so also
/// an admin tenant deletion) may change a tenant whose lifecycle slot is
/// reserved only by adding a restriction: a suspension, a revocation or an
/// earlier credential expiry. Its route, tenant record, tenant-bound
/// credentials and slot stay as published until the managed operation
/// releases the slot; otherwise 409 `lifecycle_reserved`, nothing written.
fn keep_reservations(current: &Snapshot, next: &Snapshot) -> Result<(), ApiError> {
    for entry in &current.lifecycle {
        if !matches!(entry.slot, Slot::Reserved { .. }) {
            continue;
        }
        let tenant = entry.tenant.as_str();
        let (before, after) = (
            TenantView::of(current, tenant)?,
            TenantView::of(next, tenant)?,
        );
        if current.record_for(tenant) != next.record_for(tenant)
            || current.lifecycle(tenant) != next.lifecycle(tenant)
            || !after.restricts(&before)
        {
            return Err(lifecycle_error(
                "lifecycle_reserved",
                "a managed operation holds the tenant; until it ends, a control-state edit may only suspend it or revoke its credentials",
            ));
        }
    }
    Ok(())
}

/// What `keep_reservations` compares: the tenant record without its
/// suspension time, and each tenant-bound credential without its
/// revocation and expiry, kept separately so they may only tighten.
struct TenantView {
    tenant: Option<Value>,
    suspended: bool,
    credentials: std::collections::BTreeMap<String, (Value, bool, u64)>,
}

impl TenantView {
    fn of(snapshot: &Snapshot, tenant: &str) -> Result<Self, ApiError> {
        let value = |v: Result<Value, serde_json::Error>| v.map_err(|_| Snapshot::invalid());
        let mut record = snapshot
            .tenants
            .iter()
            .find(|t| t.id == tenant)
            .map(|t| value(serde_json::to_value(t)))
            .transpose()?;
        let suspended = record
            .as_mut()
            .and_then(Value::as_object_mut)
            .and_then(|t| t.remove("suspended_unix_ms"))
            .is_some_and(|at| !at.is_null());
        let mut credentials = std::collections::BTreeMap::new();
        let Value::Array(entries) = value(serde_json::to_value(&snapshot.credentials))? else {
            return Err(Snapshot::invalid());
        };
        for mut entry in entries {
            let Some(fields) = entry.as_object_mut() else {
                return Err(Snapshot::invalid());
            };
            if fields.get("tenant_id").and_then(Value::as_str) != Some(tenant) {
                continue;
            }
            let revoked = fields
                .remove("revoked_unix_ms")
                .is_some_and(|at| !at.is_null());
            let expires = fields
                .remove("expires_unix_ms")
                .and_then(|at| at.as_u64())
                .ok_or_else(Snapshot::invalid)?;
            let id = fields
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(Snapshot::invalid)?
                .to_owned();
            credentials.insert(id, (entry, revoked, expires));
        }
        Ok(Self {
            tenant: record,
            suspended,
            credentials,
        })
    }

    /// Whether `self` is `before` with at most added restrictions.
    fn restricts(&self, before: &Self) -> bool {
        self.tenant == before.tenant
            && (self.suspended || !before.suspended)
            && self.credentials.len() == before.credentials.len()
            && before
                .credentials
                .iter()
                .all(|(id, (old, revoked, expires))| {
                    self.credentials
                        .get(id)
                        .is_some_and(|(new, now_revoked, now_expires)| {
                            new == old && (*now_revoked || !revoked) && now_expires <= expires
                        })
                })
    }
}

/// What one `control-state update` changes besides the routes.
pub(super) enum Edit<'a> {
    /// Revoke the credential.
    Revoke(String),
    /// Suspend (`true`) or resume (`false`) the live tenant.
    Suspend(String, bool),
    /// Re-import the admin directory's credentials and tenants; published
    /// restrictions stay (`Snapshot::reimport`).
    Reimport(&'a credentials::Store, &'a tenants::Store),
    /// Nothing; only the given routes change.
    Directory,
}

struct Cached {
    snapshot: Arc<Snapshot>,
    etag: String,
    /// Monotonic time of the last read that confirmed this snapshot.
    confirmed: u64,
}

/// A replica's disposable cache of the control state.
pub(super) struct Poller {
    objects: Objects,
    s_ctl_ms: u64,
    cache: Mutex<Option<Cached>>,
}

impl Poller {
    pub(super) fn new(objects: Objects, s_ctl_ms: u64) -> Result<Self, &'static str> {
        if s_ctl_ms == 0 {
            return Err("S_ctl must be positive");
        }
        Ok(Self {
            objects,
            s_ctl_ms,
            cache: Mutex::new(None),
        })
    }

    /// Reads the object at monotonic time `now` (ms) and returns the cached
    /// generation. A failed read leaves the cache and its age unchanged.
    pub(super) fn poll(&self, now: u64) -> Result<u64, ApiError> {
        let (snapshot, etag) = self.objects.read()?;
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        match cache.as_mut() {
            Some(cached) if cached.etag == etag => cached.confirmed = cached.confirmed.max(now),
            Some(cached) if snapshot.generation <= cached.snapshot.generation => {
                return Err(unavailable(
                    "control_state_regressed",
                    "control state generation went backwards",
                ));
            }
            _ => {
                *cache = Some(Cached {
                    snapshot: Arc::new(snapshot),
                    etag,
                    confirmed: now,
                })
            }
        }
        Ok(cache
            .as_ref()
            .map_or(0, |cached| cached.snapshot.generation))
    }

    /// The snapshot to authorize with at monotonic time `now` (ms).
    #[cfg(test)]
    pub(super) fn current(&self, now: u64) -> Result<Arc<Snapshot>, ApiError> {
        self.current_with(|| Some(now))
    }

    /// The snapshot to authorize with, or 503 when none was read, it was
    /// last confirmed more than S_ctl before the monotonic time `now` (ms),
    /// or `now` cannot be read (`None`). `now` is sampled under the cache
    /// lock, so a wait for the lock counts against S_ctl rather than
    /// letting an expired snapshot through.
    fn current_with(&self, now: impl FnOnce() -> Option<u64>) -> Result<Arc<Snapshot>, ApiError> {
        let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        let now = now();
        let cached = cache.as_ref().ok_or_else(|| {
            unavailable(
                "control_state_unavailable",
                "control state has not been read",
            )
        })?;
        match now.and_then(|now| now.checked_sub(cached.confirmed)) {
            Some(age) if age <= self.s_ctl_ms => Ok(cached.snapshot.clone()),
            _ => Err(unavailable(
                "control_state_stale",
                "control state is older than its staleness bound",
            )),
        }
    }
}

/// An object name below the target's coordination prefix: 1..=256 of
/// `[a-z0-9._/-]`, relative, no empty, `.` or `..` segment, and never one
/// of the coordination protocols' own objects or namespaces.
pub(super) fn valid_object_name(name: &str) -> bool {
    (1..=256).contains(&name.len())
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'/' | b'-')
        })
        && name
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
        && !matches!(
            name,
            "owner.json"
                | "catalog.json"
                | "authority.json"
                | "auto-failover.json"
                | "lifecycle-guard.json"
        )
        && !name.starts_with("sets/")
        && !name.starts_with("reader-pins/")
        && !name.starts_with("tenant-operations/")
}

/// Where a process reads (and the CLI writes) the control state: a cloud
/// backup target file (account, containers, managed identity or loopback
/// emulator key) plus an object name under its coordination prefix.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Source {
    pub(super) target_file: PathBuf,
    pub(super) object: String,
    #[serde(default)]
    pub(super) shared_key_file: Option<PathBuf>,
}

impl Source {
    /// Checks the object name; touches no file or store.
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if valid_object_name(&self.object) {
            Ok(())
        } else {
            Err(
                "control_state.object must be a relative [a-z0-9._/-] name outside the set protocol",
            )
        }
    }

    /// Opens the store (blocking client: call off the async runtime).
    pub(super) fn connect(&self) -> Result<Objects, cloud_recovery::RecoveryError> {
        let (store, prefix) = self.coordination()?;
        Ok(Objects::new(store, format!("{prefix}{}", self.object)))
    }

    /// The coordination store and its prefix (blocking, as `connect`).
    pub(super) fn coordination(
        &self,
    ) -> Result<(Arc<dyn ObjectStore>, String), cloud_recovery::RecoveryError> {
        let sets = cloud_recovery::connect(&self.target_file, self.shared_key_file.as_deref())?;
        let (store, prefix) = sets.coordination();
        Ok((store, prefix.to_owned()))
    }
}

/// Bound for a `--directory-file`: the snapshot's own size bound.
pub(super) fn read_directory_file(path: &std::path::Path) -> Result<Vec<Route>, ApiError> {
    let invalid = || {
        ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "directory_invalid",
            "directory file must be a JSON array of directory records of at most 1 MiB",
        )
    };
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| invalid())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

/// A named background thread running `tick` every interval until stopped:
/// the poll loop of a `Feed` and of a tenant projection `Reader`.
#[derive(Default)]
pub(in crate::server) struct PollThread(
    Mutex<Option<(mpsc::Sender<()>, std::thread::JoinHandle<()>)>>,
);

impl PollThread {
    pub(in crate::server) fn start(
        &self,
        name: &str,
        interval: Duration,
        mut tick: impl FnMut() + Send + 'static,
    ) -> std::io::Result<()> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if slot.is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "poller already started",
            ));
        }
        let (stop, stopped) = mpsc::channel::<()>();
        let thread = std::thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(interval) {
                    tick();
                }
            })?;
        *slot = Some((stop, thread));
        Ok(())
    }

    /// Stops and joins the thread (at most one in-flight tick).
    pub(in crate::server) fn stop(&self) {
        if let Some(thread) = self.begin_stop() {
            let _ = thread.join();
        }
    }

    /// Tells the thread to stop without waiting for it: it ends after any
    /// tick in progress. Returns the thread to join, once.
    pub(in crate::server) fn begin_stop(&self) -> Option<std::thread::JoinHandle<()>> {
        let (stop, thread) = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()?;
        drop(stop);
        Some(thread)
    }
}

/// A serving process's live control state: one confirmed read before it
/// serves, then a background thread re-reading every poll interval until
/// stopped. Every failed poll is logged (`control_state_poll_failed`, with
/// its code), never swallowed; the cached snapshot is refused once it was
/// last confirmed more than S_ctl ago.
pub(super) struct Feed {
    poller: Poller,
    /// The local freshness clock in ms (ITEM-020); `None` when unreadable.
    elapsed: fn() -> Option<u64>,
    interval: Duration,
    worker: PollThread,
}

impl Feed {
    pub(super) fn new(
        objects: Objects,
        s_ctl_ms: u64,
        poll_interval_ms: u64,
    ) -> Result<Self, &'static str> {
        if poll_interval_ms == 0 || poll_interval_ms >= s_ctl_ms {
            return Err("poll interval must be positive and below S_ctl");
        }
        Ok(Self {
            poller: Poller::new(objects, s_ctl_ms)?,
            elapsed: super::freshness_clock::now_ms,
            interval: Duration::from_millis(poll_interval_ms),
            worker: PollThread::default(),
        })
    }

    /// The snapshot to authorize with now, or the fail-closed 503.
    pub(super) fn current(&self) -> Result<Arc<Snapshot>, ApiError> {
        self.poller.current_with(self.elapsed)
    }

    /// Test-only: the feed on `elapsed` instead of the freshness clock.
    #[cfg(test)]
    pub(super) fn with_clock(mut self, elapsed: fn() -> Option<u64>) -> Self {
        self.elapsed = elapsed;
        self
    }

    /// One blocking read; a failure is logged and returned. An unreadable
    /// clock refuses the poll before the read and confirms nothing.
    pub(super) fn poll_once(&self) -> Result<u64, ApiError> {
        let result = (self.elapsed)()
            .ok_or_else(|| {
                unavailable(
                    "control_state_clock_unavailable",
                    "the local clock cannot be read",
                )
            })
            .and_then(|now| self.poller.poll(now));
        if let Err(error) = &result {
            log_stderr(
                "warn",
                "control_state",
                json!({"event":"control_state_poll_failed","code":error.code}).to_string(),
            );
        }
        result
    }

    /// Starts the poll thread; `on_poll` sees each confirmed generation.
    pub(super) fn start(
        self: &Arc<Self>,
        on_poll: impl Fn(u64) + Send + 'static,
    ) -> std::io::Result<()> {
        let feed = self.clone();
        self.worker
            .start("control-state-poll", self.interval, move || {
                if let Ok(generation) = feed.poll_once() {
                    on_poll(generation);
                }
            })
    }

    /// Stops and joins the poll thread (at most one in-flight read).
    pub(super) fn stop(&self) {
        self.worker.stop();
    }

    /// Tells the poll thread to stop without waiting for it: it ends after
    /// any read in progress. Returns the thread to join, once.
    pub(super) fn begin_stop(&self) -> Option<std::thread::JoinHandle<()>> {
        self.worker.begin_stop()
    }
}

/// DD-009 E7 packet R: a transfer's no-reader route history.
#[path = "control_state_suffix.rs"]
mod suffix;

pub(in crate::server) use suffix::ResourceOwner;

#[cfg(test)]
mod tests {
    use super::super::cloud_backup::fake::{Fault, Memory, Op};
    use super::super::principal_envelope::{self as envelope, tests as env};
    use super::*;

    const T1: &str = "0123456789abcdef0123456789abcdef";
    const T2: &str = "fedcba9876543210fedcba9876543210";
    const NAME: &str = "control/state.json";

    #[test]
    fn control_object_name_cases_match_the_shared_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/ha/control-object-name-cases.json"
        ))
        .expect("valid control-object name fixture");
        let cases = fixture["cases"]
            .as_array()
            .expect("control-object name cases");
        assert!(!cases.is_empty());
        for case in cases {
            let base = case["name"].as_str().expect("case name");
            let repeat = case["repeat"].as_u64().unwrap_or(1) as usize;
            let name = base.repeat(repeat);
            assert_eq!(
                valid_object_name(&name),
                case["valid"].as_bool().expect("expected validity"),
                "{name:?}"
            );
        }
    }

    struct World {
        memory: Arc<Memory>,
        credentials: credentials::Store,
        tenants: tenants::Store,
        tokens: Vec<String>,
    }

    fn world() -> World {
        let (credentials, tokens) = credentials::tests::issued(
            &[
                ("aaaaaaaaaaaa", Some(T1)),
                ("bbbbbbbbbbbb", Some(T2)),
                ("cccccccccccc", None),
            ],
            0x77,
        );
        World {
            memory: Arc::new(Memory::default()),
            credentials,
            tenants: tenants::Store::for_test(vec![
                tenants::Tenant::for_test(T1, None),
                tenants::Tenant::for_test(T2, None),
            ]),
            tokens,
        }
    }

    impl World {
        fn objects(&self) -> Objects {
            Objects::new(self.memory.clone(), NAME)
        }
        fn import(&self) -> Snapshot {
            Snapshot::import(&self.credentials, Some(&self.tenants)).unwrap()
        }
    }

    #[test]
    fn authority_off_dedicated_route_is_valid_without_epoch_or_reader() {
        let w = world();
        let mut route = serde_json::to_value(Route::dedicated_for_test(T1, 1)).unwrap();
        route["authority_mode"] = json!("off");
        route.as_object_mut().unwrap().remove("epoch");
        route.as_object_mut().unwrap().remove("reader");
        let route: Route = serde_json::from_value(route).unwrap();
        assert!(route.valid(&w.import().tenants));
    }

    #[test]
    fn authority_off_with_epoch_or_reader_or_shared_is_rejected() {
        let w = world();
        let mut base = serde_json::to_value(Route::shared_for_test(T1)).unwrap();
        base["kind"] = json!("dedicated");
        base["authority_mode"] = json!("off");
        for (field, value) in [
            ("epoch", json!(1)),
            ("reader", json!("https://reader.internal")),
            ("kind", json!("shared-pool")),
            ("read_routing", json!("readers")),
        ] {
            let mut raw = base.clone();
            raw[field] = value;
            let route: Route = serde_json::from_value(raw).unwrap();
            assert!(!route.valid(&w.import().tenants));
        }
    }

    #[test]
    fn legacy_dedicated_route_still_requires_positive_epoch() {
        let w = world();
        for epoch in [None, Some(0), Some(1)] {
            let mut route = Route::dedicated_for_test(T1, 1);
            route.epoch = epoch;
            assert_eq!(route.valid(&w.import().tenants), epoch == Some(1));
        }
    }

    #[test]
    fn legacy_snapshot_without_migrations_or_authority_mode_round_trips_unchanged() {
        let w = world();
        w.objects()
            .create(
                w.import()
                    .with_directory(vec![Route::dedicated_for_test(T1, 7)]),
                1,
            )
            .unwrap();
        let bytes = w.memory.raw(NAME).unwrap();
        let raw = String::from_utf8(bytes.clone()).unwrap();
        assert!(!raw.contains("migrations") && !raw.contains("authority_mode"));
        assert_eq!(
            bytes,
            serde_json::to_vec(&Snapshot::parse(&bytes).unwrap()).unwrap()
        );
    }

    #[test]
    fn overlapping_migrations_for_one_tenant_are_rejected() {
        let w = world();
        let source = Route::shared_for_test(T1);
        w.objects()
            .create(w.import().with_directory(vec![source.clone()]), 1)
            .unwrap();
        let mut target = serde_json::to_value(&source).unwrap();
        target["kind"] = json!("dedicated");
        target["authority_mode"] = json!("off");
        target["lineage"] = json!(0x5678);
        let migration = json!({
            "id": "move-one", "tenant": T1, "phase": "prepared",
            "source": source, "target": target,
            "source_lineage": 0x1234, "target_lineage": 0x5678, "updated_unix_ms": 1
        });
        let mut raw: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        raw["migrations"] = json!([migration]);
        assert!(Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_ok());
        let mut second = raw["migrations"][0].clone();
        second["id"] = json!("move-two");
        raw["migrations"].as_array_mut().unwrap().push(second);
        assert!(Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_err());
        raw["migrations"][1]["phase"] = json!("rolled_back");
        assert!(Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_ok());
    }

    #[test]
    fn malformed_migration_identity_routes_lineages_and_unknown_fields_are_rejected() {
        let w = world();
        let source = Route::shared_for_test(T1);
        w.objects()
            .create(w.import().with_directory(vec![source.clone()]), 1)
            .unwrap();
        let mut target = source.clone();
        target.kind = Kind::Dedicated;
        target.authority_mode = Some(AuthorityMode::Off);
        target.lineage += 1;
        let migration = Migration {
            id: "move-one".into(),
            tenant: T1.into(),
            phase: Phase::Prepared,
            source: source.clone(),
            target,
            source_lineage: source.lineage,
            target_lineage: source.lineage + 1,
            updated_unix_ms: 1,
        };
        let mut good: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        good["migrations"] = json!([migration]);
        assert!(Snapshot::parse(&serde_json::to_vec(&good).unwrap()).is_ok());
        for (field, value) in [
            ("id", json!("")),
            ("id", json!("A")),
            ("id", json!("x".repeat(65))),
            ("id", json!("move_one")),
            ("tenant", json!(T2)),
            ("source_lineage", json!(0)),
            ("source_lineage", json!(source.lineage + 1)),
            ("target_lineage", json!(0)),
            ("target_lineage", json!(source.lineage)),
            ("phase", json!("unknown")),
            ("extra", json!(true)),
        ] {
            let mut raw = good.clone();
            raw["migrations"][0][field] = value;
            assert!(
                Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_err(),
                "{field}"
            );
        }
        for (route, field, value) in [
            ("source", "kind", json!("dedicated")),
            ("target", "kind", json!("shared-pool")),
            ("target", "authority_mode", Value::Null),
            ("target", "epoch", json!(1)),
            ("target", "tenant", json!(T2)),
            ("target", "lineage", json!(source.lineage + 2)),
            ("source", "audience", json!("")),
        ] {
            let mut raw = good.clone();
            raw["migrations"][0][route][field] = value;
            assert!(
                Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_err(),
                "{route}.{field}"
            );
        }
        let mut raw = good.clone();
        raw["migrations"][0]["phase"] = json!("released");
        let duplicate = raw["migrations"][0].clone();
        raw["migrations"].as_array_mut().unwrap().push(duplicate);
        assert!(Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_err());
        let mut raw = good;
        raw["directory"] = json!([]);
        assert!(Snapshot::parse(&serde_json::to_vec(&raw).unwrap()).is_err());
    }

    #[test]
    fn import_carries_hashes_and_state_but_no_plaintext_secret() {
        let w = world();
        credentials::tests::revoke(&w.credentials, "cccccccccccc", 5);
        let published = w.objects().create(w.import(), 10).unwrap();
        assert_eq!(published.generation(), 1);
        let raw = String::from_utf8(w.memory.raw(NAME).unwrap()).unwrap();
        for token in &w.tokens {
            let secret = token.rsplit('_').next().unwrap();
            assert!(!raw.contains(secret), "plaintext secret in control state");
        }
        assert!(raw.contains("secret_sha256") && raw.contains(SCHEMA));
        let (read, _) = w.objects().read().unwrap();
        // Same rules as standalone: active works, revoked is refused, a
        // tenant credential is admitted only while its tenant is active.
        let grant = read.authenticate(&w.tokens[0], 20).unwrap();
        assert_eq!(grant.tenant_id.as_deref(), Some(T1));
        assert_eq!(grant.lineage, 0x77);
        assert_eq!(
            read.authenticate(&w.tokens[2], 20).err().unwrap().status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            read.authenticate(
                "vlk_aaaaaaaaaaaa_wrongwrongwrongwrongwrongwrongwrongwrongwro",
                20
            )
            .err()
            .unwrap()
            .status,
            StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn tenanted_credentials_need_their_tenant_in_the_snapshot() {
        let w = world();
        let alone = Snapshot::import(&w.credentials, None).unwrap();
        assert_eq!(
            alone.authenticate(&w.tokens[0], 1).err().unwrap().code,
            "tenant_unavailable"
        );
        assert!(alone.authenticate(&w.tokens[2], 1).is_ok());
    }

    #[test]
    fn parse_refuses_unknown_schema_fields_and_invalid_content() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let good: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        let mut cases = Vec::new();
        let mut v = good.clone();
        v["schema"] = json!("vlite.control-state/2");
        cases.push(v);
        let mut v = good.clone();
        v["signing_key"] = json!("00");
        cases.push(v);
        let mut v = good.clone();
        v["generation"] = json!(0);
        cases.push(v);
        let mut v = good.clone();
        v["credentials"][0]["secret_sha256"] = json!("not-a-hash");
        cases.push(v);
        let mut v = good.clone();
        v["credentials"][1] = v["credentials"][0].clone();
        cases.push(v);
        let mut v = good.clone();
        v["tenants"][1] = v["tenants"][0].clone();
        cases.push(v);
        // A recovery inventory entry has no hash: rekey-only, never imported.
        let mut v = good.clone();
        v["credentials"][0] = json!({"id":"aaaaaaaaaaaa","name":"svc","tenant_id":null,
            "collections":["*"],"operations":["read"],"state":"active","expires_unix_ms":1});
        cases.push(v);
        for case in cases {
            w.memory.set_raw(NAME, &serde_json::to_vec(&case).unwrap());
            let error = w.objects().read().err().expect("refused");
            assert_eq!(error.code, "control_state_invalid");
        }
        w.memory.set_raw(NAME, b"{");
        assert_eq!(
            w.objects().read().err().unwrap().code,
            "control_state_invalid"
        );
    }

    #[test]
    fn create_is_exclusive_and_update_advances_generation_by_cas() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let again = w.objects().create(w.import(), 2).err().unwrap();
        assert_eq!(again.status, StatusCode::CONFLICT);
        let next = w.objects().update(3, |_| Ok(w.import())).unwrap();
        assert_eq!(next.generation(), 2);
        assert_eq!(w.objects().read().unwrap().0.generation(), 2);
    }

    #[test]
    fn update_retries_a_lost_race_against_the_new_state() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let mut seen = Vec::new();
        let other = w.memory.clone();
        let mut first = true;
        let result = w
            .objects()
            .update(3, |current| {
                seen.push(current.generation());
                if first {
                    first = false;
                    // Concurrent writer publishes generation 3 first.
                    Objects::new(other.clone(), NAME)
                        .update(3, |s| Ok(s.clone()))
                        .unwrap();
                }
                Ok(current.clone())
            })
            .unwrap();
        assert_eq!(seen, vec![1, 2]);
        assert_eq!(result.generation(), 3);
    }

    #[test]
    fn update_reports_unknown_outcomes_and_exhausted_contention() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        w.memory.fault(Op::Put, NAME, Fault::After, 0, 1);
        let error = w.objects().update(2, |s| Ok(s.clone())).err().unwrap();
        assert_eq!(error.code, "control_state_indeterminate");
        assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
        // Applied despite the unknown result; never re-applied blindly.
        assert_eq!(w.objects().read().unwrap().0.generation(), 2);

        let other = w.memory.clone();
        let error = w
            .objects()
            .update(3, |s| {
                Objects::new(other.clone(), NAME)
                    .update(3, |s| Ok(s.clone()))
                    .unwrap();
                Ok(s.clone())
            })
            .err()
            .unwrap();
        assert_eq!(error.code, "control_state_conflict");
        assert_eq!(error.status, StatusCode::CONFLICT);
    }

    #[test]
    fn poller_fails_closed_without_a_snapshot_and_after_s_ctl() {
        let w = world();
        let poller = Poller::new(w.objects(), 5_000).unwrap();
        assert!(Poller::new(w.objects(), 0).is_err());
        assert_eq!(
            poller.current(0).err().unwrap().code,
            "control_state_unavailable"
        );
        assert_eq!(poller.poll(0).err().unwrap().code, "control_state_missing");
        w.objects().create(w.import(), 1).unwrap();
        assert_eq!(poller.poll(100).unwrap(), 1);
        // TEST-014: served up to S_ctl after the last confirmation, then 503.
        assert!(poller.current(5_100).is_ok());
        let stale = poller.current(5_101).err().unwrap();
        assert_eq!(
            (stale.status, stale.code),
            (StatusCode::SERVICE_UNAVAILABLE, "control_state_stale")
        );
        // Unreachable store: the age is not refreshed, so it stays closed.
        w.memory.fault(Op::Get, NAME, Fault::Before, 0, 1);
        assert!(poller.poll(5_200).is_err());
        assert_eq!(
            poller.current(5_200).err().unwrap().code,
            "control_state_stale"
        );
        // A confirming read with the same ETag refreshes the age.
        let poller = Poller::new(w.objects(), 5_000).unwrap();
        assert_eq!(poller.poll(10).unwrap(), 1);
        assert_eq!(poller.poll(5_000).unwrap(), 1);
        assert!(poller.current(10_000).is_ok());
        // A clock that moves backwards is refused, not trusted.
        assert_eq!(
            poller.current(4_999).err().unwrap().code,
            "control_state_stale"
        );
    }

    #[test]
    fn poller_refuses_a_generation_regression() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let old = w.memory.raw(NAME).unwrap();
        w.objects().update(2, |s| Ok(s.clone())).unwrap();
        let poller = Poller::new(w.objects(), 1_000).unwrap();
        assert_eq!(poller.poll(0).unwrap(), 2);
        w.memory.set_raw(NAME, &old);
        let error = poller.poll(500).err().unwrap();
        assert_eq!(error.code, "control_state_regressed");
        // Neither replaced nor refreshed by the regressed read.
        assert_eq!(poller.current(1_000).unwrap().generation(), 2);
        assert!(poller.current(1_001).is_err());
    }

    /// TEST-014: the age is sampled under the cache lock, so time spent
    /// waiting for that lock counts against S_ctl. The injected clock is
    /// that of a caller reaching the cache at `arrive` whose lock wait ends
    /// at `acquire`: a sample taken while the lock is still free (`try_lock`
    /// succeeds) predates the wait, one taken under the lock follows it.
    #[test]
    fn poller_counts_the_cache_lock_wait_against_s_ctl() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let poller = Poller::new(w.objects(), 5_000).unwrap();
        assert_eq!(poller.poll(0).unwrap(), 1);
        let cache = &poller.cache;
        let clock = |arrive: u64, acquire: u64| {
            move || match cache.try_lock() {
                Ok(_) => Some(arrive),
                Err(std::sync::TryLockError::WouldBlock) => Some(acquire),
                Err(std::sync::TryLockError::Poisoned(_)) => unreachable!(),
            }
        };
        // A wait that ends on the inclusive S_ctl boundary still serves...
        assert!(poller.current_with(clock(4_000, 5_000)).is_ok());
        // ...one that ends past it refuses, though the caller arrived in time.
        assert_eq!(
            poller
                .current_with(clock(5_000, 5_001))
                .err()
                .map(|e| e.code),
            Some("control_state_stale")
        );
    }

    /// ITEM-020 (OD-005, C-06/C-07): on Linux a feed confirms its cache at
    /// the kernel's `CLOCK_BOOTTIME`, which keeps counting through a system
    /// suspend the kernel reports, so such a suspend ages the cache.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_feed_confirms_its_cache_on_boottime() {
        use crate::server::freshness_clock::kernel_boottime_ms;
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let feed = Feed::new(w.objects(), 60_000, 10).unwrap();
        let before = kernel_boottime_ms();
        assert_eq!(feed.poll_once().unwrap(), 1);
        let after = kernel_boottime_ms();
        let confirmed = feed
            .poller
            .cache
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .confirmed;
        assert!(
            (before..=after).contains(&confirmed),
            "{before} <= {confirmed} <= {after}"
        );
    }

    /// ITEM-020: a suspend the kernel reports ages the cache as running
    /// time does, up to the inclusive S_ctl boundary.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_reported_suspend_ages_the_cache_past_s_ctl() {
        use crate::server::freshness_clock::fake;
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        fake::boot();
        let mut feed = Feed::new(w.objects(), 5_000, 10).unwrap();
        feed.elapsed = fake::now_ms;
        assert_eq!(feed.poll_once().unwrap(), 1);
        fake::run(1_000);
        fake::suspend(4_000);
        assert_eq!(feed.current().unwrap().generation(), 1);
        fake::suspend(1);
        assert_eq!(feed.current().err().unwrap().code, "control_state_stale");
    }

    /// ITEM-020: an unreadable clock refuses a poll before the store is
    /// read, leaves the cache's confirmation as it was and refuses the
    /// cached snapshot.
    #[cfg(target_os = "linux")]
    #[test]
    fn an_unreadable_clock_fails_the_feed_closed() {
        use crate::server::freshness_clock::fake;
        use std::sync::atomic::{AtomicBool, Ordering};
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        fake::boot();
        let mut feed = Feed::new(w.objects(), 5_000, 10).unwrap();
        feed.elapsed = fake::now_ms;
        assert_eq!(feed.poll_once().unwrap(), 1);
        let confirmed = || {
            feed.poller
                .cache
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .confirmed
        };
        let before = confirmed();
        fake::break_clock();
        let read = Arc::new(AtomicBool::new(false));
        let flag = read.clone();
        w.memory
            .hook(Op::Get, NAME, move || flag.store(true, Ordering::SeqCst));
        let error = feed.poll_once().err().unwrap();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "control_state_clock_unavailable"
            )
        );
        assert!(!read.load(Ordering::SeqCst), "the store was not read");
        assert_eq!(confirmed(), before);
        assert_eq!(feed.current().err().unwrap().code, "control_state_stale");
    }

    #[test]
    fn begin_stop_returns_at_once_while_a_read_is_in_progress() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let feed = Arc::new(Feed::new(w.objects(), 60_000, 10).unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        w.memory.hook(Op::Get, NAME, move || {
            entered_tx.send(()).unwrap();
            let _ = release_rx.recv();
        });
        feed.start(|_| {}).unwrap();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let thread = feed.begin_stop().expect("the poll thread is running");
        assert!(!thread.is_finished());
        assert!(feed.begin_stop().is_none());
        release_tx.send(()).unwrap();
        thread.join().unwrap();
    }

    /// TEST-004 (library level): a revocation and a suspension published as
    /// generation 2 reach a replica on its next poll; a backend told the new
    /// generation refuses envelopes minted from the old snapshot; beyond
    /// S_ctl with the store unreachable everything fails closed.
    #[test]
    fn revocation_and_suspension_propagate_and_old_generations_are_refused() {
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        let stale_replica = Poller::new(w.objects(), 5_000).unwrap();
        let fresh_replica = Poller::new(w.objects(), 5_000).unwrap();
        stale_replica.poll(0).unwrap();
        fresh_replica.poll(0).unwrap();
        let before = stale_replica.current(0).unwrap();
        let grant = before.authenticate(&w.tokens[1], 1).unwrap();
        assert_eq!(grant.tenant_id.as_deref(), Some(T2));

        credentials::tests::revoke(&w.credentials, "aaaaaaaaaaaa", 2);
        w.tenants.suspend_for_test(T2, 2);
        let published = objects.update(3, |_| Ok(w.import())).unwrap();
        assert_eq!(published.generation(), 2);

        assert_eq!(fresh_replica.poll(1_000).unwrap(), 2);
        let after = fresh_replica.current(1_000).unwrap();
        assert_eq!(
            after.authenticate(&w.tokens[0], 4).err().unwrap().status,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            after.authenticate(&w.tokens[1], 4).err().unwrap().code,
            "tenant_suspended"
        );
        assert!(after.authenticate(&w.tokens[2], 4).is_ok());

        // A backend that learned A=2 refuses an envelope minted at A=1.
        let key = env::signer("k1", 1);
        let verifier =
            envelope::Verifier::new(vec![("k1".into(), key.public_key())], env::policy(Some(T2)))
                .unwrap();
        verifier.raise_minimum(published.generation());
        let old = envelope::Claims {
            aud: "backend-a".into(),
            iat: 10,
            exp: 20,
            generation: before.generation(),
            principal: credentials::Principal::of(&grant),
        };
        let token = key.sign(&old).unwrap();
        assert_eq!(
            verifier.verify(&token, 10).err(),
            Some(envelope::Refusal::Stale)
        );

        // The replica that cannot reach the store stops within S_ctl.
        w.memory.fault(Op::Get, NAME, Fault::Before, 0, 100);
        assert!(stale_replica.poll(1_000).is_err());
        assert!(stale_replica.current(5_000).is_ok());
        assert_eq!(
            stale_replica.current(5_001).err().unwrap().code,
            "control_state_stale"
        );
    }

    #[test]
    fn directory_round_trips_and_survives_a_reimport() {
        let w = world();
        // Objects written before the directory existed carry none and
        // still parse: every tenant is unrouted.
        w.objects().create(w.import(), 1).unwrap();
        assert!(
            !String::from_utf8(w.memory.raw(NAME).unwrap())
                .unwrap()
                .contains("directory")
        );
        assert_eq!(w.objects().read().unwrap().0.record_for(T1), None);

        let directory = vec![Route::dedicated_for_test(T1, 7), Route::shared_for_test(T2)];
        let next = w
            .objects()
            .update(2, |s| Ok(s.clone().with_directory(directory.clone())))
            .unwrap();
        assert_eq!(next.generation(), 2);
        let raw = String::from_utf8(w.memory.raw(NAME).unwrap()).unwrap();
        assert!(raw.contains(r#""kind":"shared-pool""#) && raw.contains("writer_only"));
        let (read, _) = w.objects().read().unwrap();
        assert_eq!(read.record_for(T1), Some(&directory[0]));
        assert_eq!(read.record_for(T2).unwrap().kind, Kind::SharedPool);
        assert_eq!(read.record_for(T2).unwrap().epoch, None);
        assert_eq!(read.record_for("00000000000000000000000000000000"), None);

        // A credential refresh keeps the routes; a bare import would drop them.
        credentials::tests::revoke(&w.credentials, "cccccccccccc", 3);
        let refreshed = w
            .objects()
            .update(4, |s| s.reimport(&w.credentials, Some(&w.tenants)))
            .unwrap();
        assert_eq!(refreshed.generation(), 3);
        assert_eq!(refreshed.record_for(T1), Some(&directory[0]));
        assert!(refreshed.authenticate(&w.tokens[2], 5).is_err());
    }

    fn assert_epoch_refusal(w: &World, change: impl FnOnce() -> Result<Snapshot, ApiError>) {
        let before = w.memory.raw(NAME).unwrap();
        let error = change()
            .err()
            .expect("route epoch regression must be refused");
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "route_epoch_regression")
        );
        assert_eq!(w.memory.raw(NAME).unwrap(), before, "nothing published");
    }

    fn epoch_world(epoch: u64) -> World {
        let w = world();
        w.objects()
            .create(
                w.import()
                    .with_directory(vec![Route::dedicated_for_test(T1, epoch)]),
                1,
            )
            .unwrap();
        w
    }

    #[test]
    fn dd009_policy_generation_cannot_rollback_route_epoch() {
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        let operation = "1".repeat(32);
        objects
            .update(2, |s| {
                s.reserve(T1, &operation, OperationKind::Create, &"2".repeat(64))
            })
            .unwrap();
        let mut route = Route::dedicated_for_test(T1, 8);
        route.reader = None;
        let activated = objects
            .update(3, |s| s.activate(T1, &operation, &route, &"3".repeat(64)))
            .unwrap();
        let Slot::Reserved { receipt, .. } = &activated.lifecycle(T1).unwrap().slot else {
            panic!("activation must retain the reservation");
        };
        assert_eq!(receipt.as_ref().unwrap().epoch, 8);
        // The sealed journal belongs to provisioning; install its released
        // slot shape here, retaining the route published with the receipt.
        objects
            .update(4, |s| {
                let mut next = s.clone();
                next.lifecycle[0].slot = Slot::Released {
                    operation_id: operation.clone(),
                    terminal_digest: "4".repeat(64),
                };
                Ok(next)
            })
            .unwrap();
        route.epoch = Some(7);
        assert_epoch_refusal(&w, || {
            objects.apply(
                5,
                &Edit::Directory,
                Some(std::slice::from_ref(&route)),
                Some(4),
            )
        });
        route.authority_mode = Some(AuthorityMode::Off);
        route.epoch = None;
        assert_epoch_refusal(&w, || {
            objects.apply(
                6,
                &Edit::Directory,
                Some(std::slice::from_ref(&route)),
                Some(4),
            )
        });
    }

    #[test]
    fn dd009_lower_epoch_is_refused_by_every_directory_write_path() {
        for path in 0..4 {
            let w = epoch_world(9);
            let route = Route::dedicated_for_test(T1, 8);
            assert_epoch_refusal(&w, || match path {
                0 => w.objects().apply(
                    2,
                    &Edit::Directory,
                    Some(std::slice::from_ref(&route)),
                    None,
                ),
                1 => w
                    .objects()
                    .update(2, |s| Ok(s.clone().with_directory(vec![route.clone()]))),
                2 => w.objects().update_guarded(
                    2,
                    |s| Ok(s.clone().with_directory(vec![route.clone()])),
                    || Ok(()),
                ),
                _ => w
                    .objects()
                    .update(2, |_| Ok(w.import().with_directory(vec![route.clone()]))),
            });
        }
    }

    #[test]
    fn dd009_epochless_and_shared_downgrades_are_conflicts_even_while_reserved() {
        for reserved_slot in [false, true] {
            for kind in 0..4 {
                let w = epoch_world(9);
                if reserved_slot {
                    w.objects()
                        .update(2, |s| {
                            s.reserve(
                                T1,
                                &"1".repeat(32),
                                OperationKind::SetReaders,
                                &"2".repeat(64),
                            )
                        })
                        .unwrap();
                }
                let mut route = Route::dedicated_for_test(T1, 9);
                route.epoch = None;
                route.reader = None;
                if kind == 1 {
                    route.authority_mode = Some(AuthorityMode::Off);
                } else if kind == 2 {
                    route = Route::shared_for_test(T1);
                } else if kind == 3 {
                    route.epoch = Some(8);
                }
                assert_epoch_refusal(&w, || {
                    w.objects().apply(
                        3,
                        &Edit::Directory,
                        Some(std::slice::from_ref(&route)),
                        None,
                    )
                });
            }
        }
    }

    #[test]
    fn dd009_removal_reimport_and_readdition_retain_the_epoch_floor() {
        let w = epoch_world(19);
        w.objects()
            .apply(2, &Edit::Directory, Some(&[]), None)
            .unwrap();
        w.objects()
            .apply(3, &Edit::Reimport(&w.credentials, &w.tenants), None, None)
            .unwrap();
        // A fresh import returned by a writer must not erase the history.
        w.objects().update(4, |_| Ok(w.import())).unwrap();
        for kind in 0..4 {
            let mut route = Route::dedicated_for_test(T1, 18);
            if kind > 0 {
                route.epoch = None;
                route.reader = None;
            }
            if kind == 2 {
                route.authority_mode = Some(AuthorityMode::Off);
            } else if kind == 3 {
                route = Route::shared_for_test(T1);
            }
            assert_epoch_refusal(&w, || {
                w.objects().apply(
                    5,
                    &Edit::Directory,
                    Some(std::slice::from_ref(&route)),
                    None,
                )
            });
        }
        w.objects()
            .apply(
                6,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 19)]),
                None,
            )
            .unwrap();
    }

    #[test]
    fn dd009_different_lineage_and_tenant_have_independent_floors() {
        let w = epoch_world(50);
        let mut other_lineage = Route::dedicated_for_test(T1, 1);
        other_lineage.lineage += 1;
        w.objects()
            .apply(
                2,
                &Edit::Directory,
                Some(&[other_lineage, Route::dedicated_for_test(T2, 1)]),
                None,
            )
            .unwrap();
        assert_epoch_refusal(&w, || {
            w.objects().apply(
                3,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 49)]),
                None,
            )
        });
    }

    #[test]
    fn dd009_same_epoch_edits_and_higher_epoch_are_not_policy_generations() {
        let w = epoch_world(100);
        let mut route = Route::dedicated_for_test(T1, 100);
        route.reader = Some("https://replacement-reader.internal".to_owned());
        route.read_routing = ReadRouting::Readers;
        route.binding_generation += 1;
        w.objects()
            .apply(
                2,
                &Edit::Directory,
                Some(std::slice::from_ref(&route)),
                None,
            )
            .unwrap();
        route.epoch = Some(101);
        w.objects()
            .apply(
                3,
                &Edit::Directory,
                Some(std::slice::from_ref(&route)),
                None,
            )
            .unwrap();
        // A has now overtaken E: same-E edits must still work.
        let w = epoch_world(1);
        for now in 2..6 {
            w.objects()
                .apply(now, &Edit::Directory, None, None)
                .unwrap();
        }
        assert_eq!(
            w.objects().read().unwrap().0.record_for(T1).unwrap().epoch,
            Some(1)
        );
    }

    #[test]
    fn dd009_floor_is_raised_and_cannot_be_lowered_by_a_stale_snapshot() {
        let w = epoch_world(7);
        let stale = w.objects().read().unwrap().0;
        w.objects()
            .apply(
                2,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 8)]),
                None,
            )
            .unwrap();
        w.objects()
            .update(3, |_| Ok(stale.clone().with_directory(Vec::new())))
            .unwrap();
        assert_epoch_refusal(&w, || {
            w.objects().apply(
                4,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 7)]),
                None,
            )
        });
    }

    #[test]
    fn dd009_restrictions_and_unrelated_edits_preserve_the_route() {
        let w = epoch_world(9);
        let objects = w.objects();
        objects
            .apply(2, &revoke("aaaaaaaaaaaa"), None, None)
            .unwrap();
        objects.apply(3, &suspend(T1, true), None, None).unwrap();
        let (restricted, _) = objects.read().unwrap();
        let mut entries = serde_json::to_value(&restricted.credentials).unwrap();
        entries[1]["expires_unix_ms"] = json!(5);
        let mut shorter = w.import();
        shorter.credentials = serde_json::from_value(entries).unwrap();
        objects
            .update(4, |s| {
                let mut next = s.clone();
                next.credentials = shorter.credentials.clone();
                Ok(next)
            })
            .unwrap();
        let route = Route::dedicated_for_test(T1, 9);
        objects
            .apply(
                5,
                &Edit::Directory,
                Some(&[route.clone(), Route::dedicated_for_test(T2, 1)]),
                None,
            )
            .unwrap();
        let snapshot = objects
            .apply(6, &Edit::Reimport(&w.credentials, &w.tenants), None, None)
            .unwrap();
        assert_eq!(snapshot.record_for(T1), Some(&route));
        assert_eq!(snapshot.admit(T1).err().unwrap().code, "tenant_suspended");
        assert!(snapshot.authenticate(&w.tokens[0], 4).is_err());
        assert!(snapshot.authenticate(&w.tokens[1], 6).is_err());
    }

    #[test]
    fn dd009_shared_and_never_authoritative_routes_keep_legacy_behavior() {
        let w = world();
        let mut off = Route::dedicated_for_test(T1, 1);
        off.authority_mode = Some(AuthorityMode::Off);
        off.epoch = None;
        off.reader = None;
        w.objects()
            .create(w.import().with_directory(vec![off.clone()]), 1)
            .unwrap();
        w.objects()
            .apply(
                2,
                &Edit::Directory,
                Some(&[Route::shared_for_test(T1)]),
                None,
            )
            .unwrap();
        w.objects()
            .apply(3, &Edit::Directory, Some(&[off]), None)
            .unwrap();
        let raw: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        assert!(raw.get("route_epoch_floors").is_none());
    }

    #[test]
    fn dd009_legacy_snapshot_seeds_the_floor_on_its_first_write() {
        let w = epoch_world(12);
        let mut raw: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        raw.as_object_mut().unwrap().remove("route_epoch_floors");
        let legacy: Snapshot = serde_json::from_value(raw).unwrap();
        let bytes = serde_json::to_vec(&legacy).unwrap();
        assert_eq!(
            bytes,
            serde_json::to_vec(&Snapshot::parse(&bytes).unwrap()).unwrap(),
        );
        w.memory.set_raw(NAME, &bytes);
        assert_epoch_refusal(&w, || {
            w.objects().apply(
                2,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 11)]),
                None,
            )
        });
        w.objects()
            .apply(3, &Edit::Directory, Some(&[]), None)
            .unwrap();
        assert_epoch_refusal(&w, || {
            w.objects().apply(
                4,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 11)]),
                None,
            )
        });
    }

    #[test]
    fn dd009_cas_retry_rechecks_the_winners_epoch_floor() {
        let w = epoch_world(7);
        let other = w.memory.clone();
        w.memory.hook(Op::Put, NAME, move || {
            Objects::new(other, NAME)
                .apply(
                    2,
                    &Edit::Directory,
                    Some(&[Route::dedicated_for_test(T1, 9)]),
                    None,
                )
                .unwrap();
        });
        let error = w
            .objects()
            .apply(
                3,
                &Edit::Directory,
                Some(&[Route::dedicated_for_test(T1, 8)]),
                None,
            )
            .err()
            .expect("retry must reject E=8 after the winner published E=9");
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "route_epoch_regression")
        );
        let (snapshot, _) = w.objects().read().unwrap();
        assert_eq!(snapshot.generation(), 2);
        assert_eq!(snapshot.record_for(T1).unwrap().epoch, Some(9));
    }

    #[test]
    fn dd009_floor_wire_validation_and_retained_history_round_trip() {
        let w = epoch_world(9);
        let good: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        let floor = json!({"tenant": T1, "lineage": 0x1234, "epoch": 9});
        assert_eq!(good["route_epoch_floors"], json!([floor]));
        for invalid in [
            json!([{"tenant": T1, "lineage": 0x1234, "epoch": 0}]),
            json!([{"tenant": "bad", "lineage": 0x1234, "epoch": 9}]),
            json!([{"tenant": T1, "lineage": 0x1234, "epoch": 10}]),
            json!([{"tenant": T1, "lineage": 0x1234, "epoch": 9, "extra": true}]),
            json!([floor, floor]),
        ] {
            let mut raw = good.clone();
            raw["route_epoch_floors"] = invalid;
            assert_eq!(
                Snapshot::parse(&serde_json::to_vec(&raw).unwrap())
                    .err()
                    .unwrap()
                    .code,
                "control_state_invalid"
            );
        }
        w.objects()
            .apply(2, &Edit::Directory, Some(&[]), None)
            .unwrap();
        let only_t2 = tenants::Store::for_test(vec![tenants::Tenant::for_test(T2, None)]);
        w.objects()
            .apply(3, &Edit::Reimport(&w.credentials, &only_t2), None, None)
            .unwrap();
        let bytes = w.memory.raw(NAME).unwrap();
        let snapshot = Snapshot::parse(&bytes).unwrap();
        assert_eq!(bytes, serde_json::to_vec(&snapshot).unwrap());
        assert_eq!(
            serde_json::to_value(snapshot).unwrap()["route_epoch_floors"],
            json!([floor])
        );
    }

    #[test]
    fn invalid_directory_records_are_refused() {
        let w = world();
        let bad = Route {
            epoch: Some(0),
            ..Route::dedicated_for_test(T1, 1)
        };
        let error = w
            .objects()
            .create(w.import().with_directory(vec![bad]), 1)
            .err()
            .unwrap();
        assert_eq!(error.code, "control_state_invalid");
        assert!(w.memory.raw(NAME).is_none(), "nothing published");

        let directory = vec![Route::dedicated_for_test(T1, 7), Route::shared_for_test(T2)];
        w.objects()
            .create(w.import().with_directory(directory), 1)
            .unwrap();
        let good: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        let mut cases = Vec::new();
        let mut v = good.clone();
        v["directory"][1] = v["directory"][0].clone();
        cases.push(v);
        let mut v = good.clone();
        v["directory"][0]["tenant"] = json!("00000000000000000000000000000000");
        cases.push(v);
        let mut v = good.clone();
        v["tenants"][0]["deleted"] = json!(true);
        cases.push(v);
        for (field, value) in [
            ("writer", json!("")),
            ("writer", json!("https://a\nb")),
            ("audience", json!("")),
            ("epoch", json!(0)),
            ("epoch", Value::Null),
            ("kind", json!("replica")),
            ("read_routing", json!("anywhere")),
            ("signing_key", json!("00")),
        ] {
            let mut v = good.clone();
            v["directory"][0][field] = value;
            cases.push(v);
        }
        // Opt-in reader routing needs a reader.
        let mut v = good.clone();
        v["directory"][0]["read_routing"] = json!("readers");
        v["directory"][0].as_object_mut().unwrap().remove("reader");
        cases.push(v);
        // `shared-pool` has nothing to fence and no reader.
        let mut v = good.clone();
        v["directory"][1]["epoch"] = json!(1);
        cases.push(v);
        let mut v = good.clone();
        v["directory"][1]["reader"] = json!("https://reader");
        cases.push(v);
        for case in cases {
            w.memory.set_raw(NAME, &serde_json::to_vec(&case).unwrap());
            let error = w.objects().read().err().expect("refused");
            assert_eq!(error.code, "control_state_invalid", "{case}");
        }
        let mut v = good.clone();
        v["directory"][0]["read_routing"] = json!("readers");
        w.memory.set_raw(NAME, &serde_json::to_vec(&v).unwrap());
        let (read, _) = w.objects().read().unwrap();
        assert_eq!(
            read.record_for(T1).unwrap().read_routing,
            ReadRouting::Readers
        );
    }

    fn revoke(id: &str) -> Edit<'static> {
        Edit::Revoke(id.to_owned())
    }

    fn suspend(id: &str, suspend: bool) -> Edit<'static> {
        Edit::Suspend(id.to_owned(), suspend)
    }

    #[test]
    fn edits_survive_each_other_and_a_stale_reimport() {
        // Security review, finding 1: each edit changes only the published
        // state, so the admin directory (`w`, which saw none of them) cannot
        // undo one by republishing its older copy.
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        let unauthorized =
            |read: &Snapshot, i: usize| read.authenticate(&w.tokens[i], 9).err().unwrap().status;
        assert_eq!(
            objects
                .apply(2, &revoke("aaaaaaaaaaaa"), None, None)
                .unwrap()
                .generation(),
            2
        );
        assert_eq!(
            objects
                .apply(3, &suspend(T2, true), None, None)
                .unwrap()
                .generation(),
            3
        );
        let (read, _) = objects.read().unwrap();
        assert_eq!(unauthorized(&read, 0), StatusCode::UNAUTHORIZED);
        assert_eq!(
            read.authenticate(&w.tokens[1], 9).err().unwrap().code,
            "tenant_suspended"
        );

        // A newer credential reaches the published state only by re-import,
        // which keeps the published revocation and suspension.
        let (newer, tokens) = credentials::tests::issued(
            &[
                ("aaaaaaaaaaaa", Some(T1)),
                ("bbbbbbbbbbbb", Some(T2)),
                ("cccccccccccc", None),
                ("dddddddddddd", Some(T1)),
            ],
            0x77,
        );
        let edit = Edit::Reimport(&newer, &w.tenants);
        assert_eq!(
            objects.apply(4, &edit, None, Some(3)).unwrap().generation(),
            4
        );
        let (read, _) = objects.read().unwrap();
        assert_eq!(unauthorized(&read, 0), StatusCode::UNAUTHORIZED);
        assert_eq!(
            read.authenticate(&w.tokens[1], 9).err().unwrap().code,
            "tenant_suspended"
        );
        assert!(read.authenticate(&tokens[3], 9).is_ok());

        // A re-import that did not see the current generation publishes
        // nothing.
        let error = objects.apply(5, &edit, None, Some(3)).err().unwrap();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "control_state_generation_mismatch");
        assert_eq!(objects.read().unwrap().0.generation(), 4);

        // Resuming is explicit, and revoking again keeps the first time.
        let first: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        objects.apply(6, &suspend(T2, false), None, None).unwrap();
        objects
            .apply(7, &revoke("aaaaaaaaaaaa"), None, None)
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.generation(), 6);
        assert!(read.authenticate(&w.tokens[1], 9).is_ok());
        let last: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        assert_eq!(first["credentials"][0], last["credentials"][0]);
    }

    #[test]
    fn edits_to_unknown_ids_publish_nothing() {
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        let error = objects
            .apply(2, &revoke("dddddddddddd"), None, None)
            .err()
            .unwrap();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::NOT_FOUND, "credential_not_found")
        );
        for state in [true, false] {
            let error = objects
                .apply(2, &suspend(&"0".repeat(32), state), None, None)
                .err()
                .unwrap();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::NOT_FOUND, "tenant_not_found")
            );
        }
        assert_eq!(objects.read().unwrap().0.generation(), 1);
    }

    #[test]
    fn a_lost_race_reapplies_the_edit_to_the_winner() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        let other = w.memory.clone();
        w.memory.hook(Op::Put, NAME, move || {
            Objects::new(other, NAME)
                .apply(2, &revoke("bbbbbbbbbbbb"), None, None)
                .unwrap();
        });
        let next = w
            .objects()
            .apply(3, &revoke("aaaaaaaaaaaa"), None, None)
            .unwrap();
        assert_eq!(next.generation(), 3);
        let (read, _) = w.objects().read().unwrap();
        for token in &w.tokens[..2] {
            assert_eq!(
                read.authenticate(token, 9).err().unwrap().status,
                StatusCode::UNAUTHORIZED
            );
        }
        assert!(read.authenticate(&w.tokens[2], 9).is_ok());
    }

    #[test]
    fn a_reimport_never_revives_a_deleted_tenant() {
        let w = world();
        w.objects().create(w.import(), 1).unwrap();
        // T2 was deleted through another admin directory; `w` still holds it.
        let mut v: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        let tenants = v["tenants"].as_array_mut().unwrap();
        let t2 = tenants.iter_mut().find(|t| t["id"] == T2).unwrap();
        t2["deleted"] = json!(true);
        w.memory.set_raw(NAME, &serde_json::to_vec(&v).unwrap());
        let edit = Edit::Reimport(&w.credentials, &w.tenants);
        w.objects().apply(2, &edit, None, Some(1)).unwrap();
        let (read, _) = w.objects().read().unwrap();
        assert_eq!(read.admit(T2).err().unwrap().code, "tenant_unavailable");
        assert_eq!(
            read.authenticate(&w.tokens[1], 9).err().unwrap().code,
            "tenant_unavailable"
        );
        assert!(read.authenticate(&w.tokens[0], 9).is_ok());
        // A deleted tenant cannot be resumed either.
        let error = w
            .objects()
            .apply(3, &suspend(T2, false), None, None)
            .err()
            .unwrap();
        assert_eq!(error.code, "tenant_not_found");
    }

    /// design-tenant-provisioning ITEM-007: publishes `directory`, then
    /// reserves T1 for a `kind` operation.
    fn reserved(w: &World, directory: Vec<Route>, kind: OperationKind) -> Objects {
        let objects = w.objects();
        objects
            .create(w.import().with_directory(directory), 1)
            .unwrap();
        objects
            .update(2, |current| {
                current.reserve(T1, &"1".repeat(32), kind, &"2".repeat(64))
            })
            .unwrap();
        objects
    }

    fn assert_reserved_refusal(objects: &Objects, result: Result<Snapshot, ApiError>) {
        let before = objects.read().unwrap().0.generation();
        let error = result.err().expect("refused");
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "lifecycle_reserved")
        );
        assert_eq!(objects.read().unwrap().0.generation(), before);
    }

    #[test]
    fn a_reserved_tenant_takes_only_restrictions_from_control_edits() {
        let w = world();
        let directory = vec![
            Route::dedicated_for_test(T1, 1),
            Route::dedicated_for_test(T2, 1),
        ];
        let objects = reserved(&w, directory.clone(), OperationKind::SetReaders);

        // The legacy directory replacement cannot move, change or drop the
        // reserved tenant's route.
        let mut moved = directory.clone();
        moved[0].epoch = Some(2);
        let mut readers = directory.clone();
        readers[0].read_routing = ReadRouting::Readers;
        for routes in [moved, readers, vec![directory[1].clone()]] {
            let result = objects.apply(3, &Edit::Directory, Some(&routes[..]), None);
            assert_reserved_refusal(&objects, result);
        }
        // A re-import cannot add a credential to it or delete it.
        let (newer, _) = credentials::tests::issued(
            &[
                ("aaaaaaaaaaaa", Some(T1)),
                ("bbbbbbbbbbbb", Some(T2)),
                ("cccccccccccc", None),
                ("dddddddddddd", Some(T1)),
            ],
            0x77,
        );
        let result = objects.apply(3, &Edit::Reimport(&newer, &w.tenants), None, None);
        assert_reserved_refusal(&objects, result);
        let only_t2 = tenants::Store::for_test(vec![tenants::Tenant::for_test(T2, None)]);
        let result = objects.apply(3, &Edit::Reimport(&w.credentials, &only_t2), None, None);
        assert_reserved_refusal(&objects, result);

        // Restrictions still apply at once, and only restrictions.
        objects
            .apply(3, &revoke("aaaaaaaaaaaa"), None, None)
            .unwrap();
        objects.apply(4, &suspend(T1, true), None, None).unwrap();
        let result = objects.apply(5, &suspend(T1, false), None, None);
        assert_reserved_refusal(&objects, result);
        // A re-import that keeps the reserved tenant (and its published
        // restrictions) as it is still publishes.
        objects
            .apply(5, &Edit::Reimport(&w.credentials, &w.tenants), None, None)
            .unwrap();

        // Unreserved tenants keep the legacy behaviour.
        let mut t2_moved = directory.clone();
        t2_moved[1].epoch = Some(2);
        objects
            .apply(6, &Edit::Directory, Some(&t2_moved[..]), None)
            .unwrap();
        objects.apply(7, &suspend(T2, true), None, None).unwrap();
        objects.apply(8, &suspend(T2, false), None, None).unwrap();
        let (newer_t2, _) = credentials::tests::issued(
            &[
                ("aaaaaaaaaaaa", Some(T1)),
                ("bbbbbbbbbbbb", Some(T2)),
                ("cccccccccccc", None),
                ("dddddddddddd", Some(T2)),
            ],
            0x77,
        );
        let read = objects
            .apply(9, &Edit::Reimport(&newer_t2, &w.tenants), None, None)
            .unwrap();
        assert_eq!(read.generation(), 9);
        assert!(read.record_for(T1).unwrap() == &directory[0]);
        assert!(read.slot_held(T1));
        assert_eq!(read.admit(T1).err().unwrap().code, "tenant_suspended");
    }

    #[test]
    fn a_create_reservation_cannot_be_routed_or_deleted_by_a_control_edit() {
        let w = world();
        let t2 = Route::dedicated_for_test(T2, 1);
        let objects = reserved(&w, vec![t2.clone()], OperationKind::Create);
        // Routing the unrouted reserved tenant outside its operation would
        // bypass the operation's verification and activation receipt.
        let routes = [t2.clone(), Route::dedicated_for_test(T1, 1)];
        let result = objects.apply(3, &Edit::Directory, Some(&routes[..]), None);
        assert_reserved_refusal(&objects, result);
        let only_t2 = tenants::Store::for_test(vec![tenants::Tenant::for_test(T2, None)]);
        let result = objects.apply(3, &Edit::Reimport(&w.credentials, &only_t2), None, None);
        assert_reserved_refusal(&objects, result);
        // Nothing about T1 changed; T2's route may still be replaced.
        objects
            .apply(3, &Edit::Directory, Some(&[][..]), None)
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert!(read.record_for(T1).is_none() && read.slot_held(T1));
    }

    /// DD-009 decision 23(a): a `transfer` reserves its tenant's slot
    /// whether or not the tenant is routed. The bootstrap transfer moves a
    /// tenant that was never activated; a later one moves a routed tenant.
    /// Like every kind, the slot records the route the transfer found, and
    /// the published state parses back. Like every kind, a held slot (the
    /// transfer's own included), the operation's own released slot and a
    /// withdrawal refuse it and change nothing. The other kinds keep their
    /// routing rule.
    #[test]
    fn dd009_a_transfer_reserves_a_routed_or_unrouted_tenant() {
        let w = world();
        let (op, other, digest) = ("1".repeat(32), "9".repeat(32), "2".repeat(64));
        let t2 = Route::dedicated_for_test(T2, 1);
        let start = w.import().with_directory(vec![t2.clone()]);
        for (tenant, route) in [(T1, None), (T2, Some(route_digest(&t2)))] {
            let next = start
                .reserve(tenant, &op, OperationKind::Transfer, &digest)
                .unwrap_or_else(|error| panic!("{tenant}: refused {}", error.code));
            let entry = next.lifecycle(tenant).unwrap().clone();
            assert_eq!(entry.generation, 1, "{tenant}");
            assert_eq!(
                entry.slot,
                Slot::Reserved {
                    operation_id: op.clone(),
                    kind: OperationKind::Transfer,
                    request_digest: digest.clone(),
                    expected_route: route,
                    cancellation_requested: false,
                    receipt: None,
                },
                "{tenant}"
            );
            assert_eq!(next.record_for(T2), Some(&t2), "{tenant}: routes unchanged");
            let objects = Objects::new(Arc::new(Memory::default()), NAME);
            objects.create(next, 1).unwrap();
            let (read, _) = objects.read().unwrap();
            assert_eq!(read.lifecycle(tenant), Some(&entry), "{tenant}");
        }
        let held = start
            .reserve(T1, &op, OperationKind::Transfer, &digest)
            .unwrap();
        let mut released = held.clone();
        released.lifecycle[0].slot = Slot::Released {
            operation_id: op.clone(),
            terminal_digest: "3".repeat(64),
        };
        let withdrawn = start.withdraw(T1, &other).unwrap();
        for (name, snapshot, operation, code) in [
            ("held by another", &held, &other, "lifecycle_reserved"),
            ("held by itself", &held, &op, "lifecycle_reserved"),
            (
                "its own released slot",
                &released,
                &op,
                "operation_terminal",
            ),
            ("withdrawn", &withdrawn, &other, "operation_terminal"),
        ] {
            let error = snapshot
                .reserve(T1, operation, OperationKind::Transfer, &digest)
                .err()
                .unwrap_or_else(|| panic!("{name}: reserved"));
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, code),
                "{name}"
            );
        }
        // The next transfer after a release reserves the next generation.
        let next = released
            .reserve(T1, &other, OperationKind::Transfer, &digest)
            .unwrap();
        assert_eq!(next.lifecycle(T1).unwrap().generation, 2);
        for (kind, tenant) in [
            (OperationKind::Create, T2),
            (OperationKind::SetReaders, T1),
            (OperationKind::Migrate, T1),
            (OperationKind::Retire, T1),
        ] {
            let error = start
                .reserve(tenant, &op, kind, &digest)
                .err()
                .unwrap_or_else(|| panic!("{kind:?} on {tenant}: reserved"));
            assert_eq!(error.code, "lifecycle_transition_unavailable", "{kind:?}");
        }
    }

    /// DD-009 decision 23(a), REG-008: the served OpenAPI names exactly the
    /// operation kinds, in declaration order, so the list and status routes
    /// describe every operation they can return. `wire` is exhaustive: a
    /// new kind does not compile until it is named here and in `KINDS`.
    #[test]
    fn dd009_the_served_operation_kinds_are_exactly_the_kinds() {
        const KINDS: [OperationKind; 5] = [
            OperationKind::Create,
            OperationKind::SetReaders,
            OperationKind::Migrate,
            OperationKind::Retire,
            OperationKind::Transfer,
        ];
        let wire = |kind: OperationKind| match kind {
            OperationKind::Create => "create",
            OperationKind::SetReaders => "set_readers",
            OperationKind::Migrate => "migrate",
            OperationKind::Retire => "retire",
            OperationKind::Transfer => "transfer",
        };
        for kind in KINDS {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(wire(kind)));
        }
        let openapi: Value = serde_json::from_str(include_str!("../openapi.json")).unwrap();
        let served = &openapi["components"]["schemas"]["TenantDeploymentOperation"]["properties"]["kind"]
            ["enum"];
        assert_eq!(*served, json!(KINDS.map(wire)));
    }

    const PROFILE: WriterProfile = WriterProfile::DisposableV1;

    /// DD-009 CR-S5-L5: T1 created as a DD-009 managed tenant. Its create
    /// reserved it and marked its writer profile, then published
    /// `directory` and released the slot (its own writes, collapsed).
    /// Generation 3.
    fn managed(w: &World, directory: Vec<Route>) -> Objects {
        let objects = w.objects();
        let (op, digest) = ("1".repeat(32), "2".repeat(64));
        objects.create(w.import(), 1).unwrap();
        objects
            .update(2, |current| {
                current
                    .reserve(T1, &op, OperationKind::Create, &digest)?
                    .mark_writer_profile(T1, &op, PROFILE)
            })
            .unwrap();
        objects
            .update(3, |current| {
                let mut next = current.clone().with_directory(directory.clone());
                next.lifecycle[0].slot = Slot::Released {
                    operation_id: op.clone(),
                    terminal_digest: "3".repeat(64),
                };
                Ok(next)
            })
            .unwrap();
        objects
    }

    fn assert_managed_refusal(
        objects: &Objects,
        generation: u64,
        result: Result<Snapshot, ApiError>,
    ) {
        let error = result.err().expect("refused");
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "lifecycle_managed_tenant")
        );
        assert_eq!(
            objects.read().unwrap().0.generation(),
            generation,
            "nothing was written"
        );
    }

    /// DD-009 CR-S5-L5: a writer profile is marked only by the create that
    /// holds the tenant's slot, uncancelled, while the tenant is unrouted.
    /// Marking again with the same profile changes nothing, and a snapshot
    /// without marks keeps its bytes.
    #[test]
    fn dd009_only_an_uncancelled_unrouted_create_marks_a_writer_profile() {
        let w = world();
        let (op, other, digest) = ("1".repeat(32), "9".repeat(32), "2".repeat(64));
        let unrouted = w
            .import()
            .with_directory(vec![Route::dedicated_for_test(T2, 1)]);
        let bytes = serde_json::to_string(&unrouted).unwrap();
        assert!(!bytes.contains("writer_profiles"), "{bytes}");
        let created = unrouted
            .reserve(T1, &op, OperationKind::Create, &digest)
            .unwrap();
        let marked = created.mark_writer_profile(T1, &op, PROFILE).unwrap();
        assert_eq!(
            (marked.writer_profile(T1), marked.writer_profile(T2)),
            (Some(PROFILE), None)
        );
        assert_eq!(
            marked
                .mark_writer_profile(T1, &op, PROFILE)
                .unwrap()
                .writer_profiles,
            marked.writer_profiles
        );
        let cancelled = created.request_cancel(T1, &op, 5).unwrap();
        let mut released = created.clone();
        released.lifecycle[0].slot = Slot::Released {
            operation_id: op.clone(),
            terminal_digest: "3".repeat(64),
        };
        let activated = created.clone().with_directory(vec![
            Route::dedicated_for_test(T2, 1),
            Route::dedicated_for_test(T1, 1),
        ]);
        let readers = unrouted
            .reserve(T2, &op, OperationKind::SetReaders, &digest)
            .unwrap();
        // A retire leaves its tenant unrouted with its slot still held: only
        // the slot's kind refuses it.
        let retiring = unrouted
            .reserve(T2, &op, OperationKind::Retire, &digest)
            .unwrap();
        let receipt_route = route_digest(retiring.record_for(T2).unwrap());
        let retired = retiring.retire_route(T2, &op, &receipt_route).unwrap();
        assert!(retired.record_for(T2).is_none());
        for (name, snapshot, tenant, operation, code) in [
            ("no slot", &unrouted, T1, &op, "lifecycle_not_reserved"),
            (
                "another operation",
                &created,
                T1,
                &other,
                "lifecycle_not_reserved",
            ),
            ("released", &released, T1, &op, "lifecycle_not_reserved"),
            (
                "cancelled",
                &cancelled,
                T1,
                &op,
                "lifecycle_transition_unavailable",
            ),
            (
                "activated",
                &activated,
                T1,
                &op,
                "lifecycle_transition_unavailable",
            ),
            (
                "not a create",
                &readers,
                T2,
                &op,
                "lifecycle_transition_unavailable",
            ),
            (
                "a retire that removed the route",
                &retired,
                T2,
                &op,
                "lifecycle_transition_unavailable",
            ),
        ] {
            let error = snapshot
                .mark_writer_profile(tenant, operation, PROFILE)
                .err()
                .unwrap_or_else(|| panic!("{name}: marked"));
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, code),
                "{name}"
            );
        }
    }

    /// DD-009 CR-S5-L5: a published mark is permanent. A write whose change
    /// returns a snapshot without it (here a fresh import) still publishes
    /// it, as does a reimport. Malformed marks never parse.
    #[test]
    fn dd009_a_writer_profile_mark_is_permanent() {
        let w = world();
        let objects = managed(&w, vec![Route::dedicated_for_test(T1, 1)]);
        let fresh = objects.update(4, |_| Ok(w.import())).unwrap();
        assert_eq!(fresh.writer_profile(T1), Some(PROFILE));
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.writer_profile(T1), Some(PROFILE));
        let reimported = read.reimport(&w.credentials, Some(&w.tenants)).unwrap();
        assert_eq!(reimported.writer_profile(T1), Some(PROFILE));

        let mut value = serde_json::to_value(&read).unwrap();
        assert_eq!(
            value["writer_profiles"],
            json!([{"tenant": T1, "profile": "disposable-v1"}])
        );
        for (name, marks) in [
            (
                "duplicate",
                json!([{"tenant": T1, "profile": "disposable-v1"}, {"tenant": T1, "profile": "disposable-v1"}]),
            ),
            (
                "short tenant",
                json!([{"tenant": "0123", "profile": "disposable-v1"}]),
            ),
            (
                "upper-case tenant",
                json!([{"tenant": T1.to_uppercase(), "profile": "disposable-v1"}]),
            ),
            (
                "unknown profile",
                json!([{"tenant": T1, "profile": "disposable-v2"}]),
            ),
            ("null profile", json!([{"tenant": T1, "profile": null}])),
            (
                "unknown field",
                json!([{"tenant": T1, "profile": "disposable-v1", "x": 1}]),
            ),
        ] {
            value["writer_profiles"] = marks;
            let bytes = serde_json::to_vec(&value).unwrap();
            assert_eq!(
                Snapshot::parse(&bytes).err().map(|error| error.code),
                Some("control_state_invalid"),
                "{name}"
            );
        }
    }

    /// DD-009 CR-S5-L5: a DD-009 managed tenant takes only restrictions
    /// from a legacy control edit, permanently: after its create released
    /// the slot as much as during it. Anything else is 409
    /// `lifecycle_managed_tenant` and nothing is written. Its lifecycle
    /// operations (`Objects::update`) still change it, a reservation's own
    /// refusal comes first, and unmarked tenants keep the legacy behaviour.
    #[test]
    fn dd009_a_managed_tenant_takes_only_restrictions_from_control_edits() {
        let w = world();
        let directory = vec![
            Route::dedicated_for_test(T1, 1),
            Route::dedicated_for_test(T2, 1),
        ];
        let objects = managed(&w, directory.clone());

        // The legacy directory replacement cannot move, change or drop its
        // route.
        let mut moved = directory.clone();
        moved[0].epoch = Some(2);
        let mut readers = directory.clone();
        readers[0].read_routing = ReadRouting::Readers;
        for routes in [&moved, &readers, &vec![directory[1].clone()]] {
            let result = objects.apply(4, &Edit::Directory, Some(&routes[..]), None);
            assert_managed_refusal(&objects, 3, result);
        }
        // A re-import cannot add a credential to it or delete it.
        let (newer, _) = credentials::tests::issued(
            &[
                ("aaaaaaaaaaaa", Some(T1)),
                ("bbbbbbbbbbbb", Some(T2)),
                ("cccccccccccc", None),
                ("dddddddddddd", Some(T1)),
            ],
            0x77,
        );
        let result = objects.apply(4, &Edit::Reimport(&newer, &w.tenants), None, None);
        assert_managed_refusal(&objects, 3, result);
        let only_t2 = tenants::Store::for_test(vec![tenants::Tenant::for_test(T2, None)]);
        let result = objects.apply(4, &Edit::Reimport(&w.credentials, &only_t2), None, None);
        assert_managed_refusal(&objects, 3, result);

        // Restrictions still apply at once, and only restrictions.
        objects
            .apply(4, &revoke("aaaaaaaaaaaa"), None, None)
            .unwrap();
        objects.apply(5, &suspend(T1, true), None, None).unwrap();
        let result = objects.apply(6, &suspend(T1, false), None, None);
        assert_managed_refusal(&objects, 5, result);
        objects
            .apply(6, &Edit::Reimport(&w.credentials, &w.tenants), None, None)
            .unwrap();

        // Unmarked tenants keep the legacy behaviour.
        let mut t2_moved = directory.clone();
        t2_moved[1].epoch = Some(2);
        objects
            .apply(7, &Edit::Directory, Some(&t2_moved[..]), None)
            .unwrap();
        objects.apply(8, &suspend(T2, true), None, None).unwrap();
        objects.apply(9, &suspend(T2, false), None, None).unwrap();

        // Its own lifecycle still reserves it; the reservation's refusal
        // comes first.
        objects
            .update(10, |current| {
                current.reserve(
                    T1,
                    &"4".repeat(32),
                    OperationKind::SetReaders,
                    &"5".repeat(64),
                )
            })
            .unwrap();
        let mut both_moved = t2_moved.clone();
        both_moved[0].epoch = Some(2);
        let result = objects.apply(11, &Edit::Directory, Some(&both_moved[..]), None);
        assert_reserved_refusal(&objects, result);
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.generation(), 10);
        assert_eq!(read.writer_profile(T1), Some(PROFILE));
        assert!(read.record_for(T1) == Some(&directory[0]));
        assert_eq!(read.admit(T1).err().unwrap().code, "tenant_suspended");
    }

    /// design-tenant-provisioning EPIC-005: T1 and T2 routed.
    fn routed(w: &World) -> Snapshot {
        w.import().with_directory(vec![
            Route::dedicated_for_test(T1, 1),
            Route::dedicated_for_test(T2, 1),
        ])
    }

    #[test]
    fn a_withdrawn_operation_never_reserves_and_leaves_the_slot_alone() {
        let w = world();
        let [a, b, c, d] = ["a", "b", "c", "d"].map(|x| x.repeat(32));
        let (digest, sealed) = ("2".repeat(64), "3".repeat(64));
        let reader = OperationKind::SetReaders;
        let withdrawn = routed(&w).withdraw(T1, &a).unwrap();
        assert!(withdrawn.withdrawn(T1, &a) && !withdrawn.withdrawn(T2, &a));
        assert!(withdrawn.lifecycle.is_empty());
        // Idempotent.
        assert_eq!(
            withdrawn.withdraw(T1, &a).unwrap().withdrawn,
            withdrawn.withdrawn
        );
        let error = withdrawn.reserve(T1, &a, reader, &digest).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "operation_terminal")
        );

        // Another operation still reserves; withdrawing a third keeps its
        // slot, and the holder itself is never withdrawn.
        let held = withdrawn.reserve(T1, &b, reader, &digest).unwrap();
        assert_eq!(held.withdraw(T1, &c).unwrap().lifecycle, held.lifecycle);
        assert_eq!(
            held.withdraw(T1, &b).err().unwrap().code,
            "lifecycle_reserved"
        );
        let mut released = held.clone();
        released.lifecycle[0].slot = Slot::Released {
            operation_id: b.clone(),
            terminal_digest: sealed.clone(),
        };
        assert_eq!(
            released.withdraw(T1, &b).err().unwrap().code,
            "operation_terminal"
        );

        // From the released anchor: the withdrawn operation never reserves,
        // a fresh one does.
        let route = route_digest(released.record_for(T1).unwrap());
        let anchor = (b.as_str(), sealed.as_str());
        let error = released
            .reserve_after(T1, &a, reader, &digest, anchor, &route)
            .err()
            .unwrap();
        assert_eq!(error.code, "operation_terminal");
        let next = released
            .reserve_after(T1, &d, reader, &digest, anchor, &route)
            .unwrap();
        assert!(next.withdrawn(T1, &a) && next.lifecycle(T1).unwrap().generation == 2);
    }

    #[test]
    fn withdrawals_are_bounded_and_never_dropped_by_control_edits() {
        let w = world();
        let mut full = routed(&w);
        for i in 0..MAX_WITHDRAWN {
            full = full.withdraw(T2, &format!("{i:032x}")).unwrap();
        }
        let error = full.withdraw(T2, &"f".repeat(32)).err().unwrap();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "withdrawal_capacity")
        );
        // A full list still publishes.
        let objects = w.objects();
        objects.create(full, 1).unwrap();
        assert_eq!(objects.read().unwrap().0.withdrawn.len(), MAX_WITHDRAWN);

        let objects = Objects::new(Arc::new(Memory::default()), NAME);
        objects.create(routed(&w), 1).unwrap();
        objects
            .update(2, |current| current.withdraw(T1, &"a".repeat(32)))
            .unwrap();
        let routes = [Route::dedicated_for_test(T1, 1)];
        for (now, edit, routes) in [
            (3, revoke("aaaaaaaaaaaa"), None),
            (4, suspend(T2, true), None),
            (5, Edit::Reimport(&w.credentials, &w.tenants), None),
            (6, Edit::Directory, Some(&routes[..])),
        ] {
            let read = objects.apply(now, &edit, routes, None).unwrap();
            assert!(read.withdrawn(T1, &"a".repeat(32)), "{now}");
        }
    }

    #[test]
    fn invalid_withdrawals_are_refused() {
        let w = world();
        let objects = w.objects();
        objects.create(routed(&w), 1).unwrap();
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        objects
            .update(2, |current| {
                current
                    .withdraw(T1, &a)?
                    .reserve(T1, &b, OperationKind::Retire, &"2".repeat(64))
            })
            .unwrap();
        let good: Value = serde_json::from_slice(&w.memory.raw(NAME).unwrap()).unwrap();
        let marker = |tenant: &str, operation_id: &str| json!({"tenant": tenant, "operation_id": operation_id});
        let mut cases = Vec::new();
        let push = |marker: Value| {
            let mut v = good.clone();
            v["withdrawn"].as_array_mut().unwrap().push(marker);
            v
        };
        // A marker naming the holder, reserved or released.
        cases.push(push(marker(T1, &b)));
        let mut v = good.clone();
        v["lifecycle"][0]["slot"] =
            json!({"state": "released", "operation_id": a, "terminal_digest": "3".repeat(64)});
        cases.push(v);
        // Duplicate, malformed, unknown field, over capacity.
        cases.push(push(marker(T2, &a)));
        let mut v = good.clone();
        v["withdrawn"][0] = marker(T1, "A".repeat(32).as_str());
        cases.push(v);
        let mut v = good.clone();
        v["withdrawn"][0] = marker("tenant", &a);
        cases.push(v);
        let mut v = good.clone();
        v["withdrawn"][0]["at"] = json!(1);
        cases.push(v);
        let mut v = good.clone();
        v["withdrawn"] = (0..=MAX_WITHDRAWN)
            .map(|i| marker(T2, &format!("{i:032x}")))
            .collect();
        cases.push(v);
        for case in cases {
            w.memory.set_raw(NAME, &serde_json::to_vec(&case).unwrap());
            let error = objects.read().err().expect("refused");
            assert_eq!(error.code, "control_state_invalid", "{case}");
        }
    }

    #[test]
    fn withdrawals_are_absent_until_the_first_and_older_consumers_refuse_them() {
        // The field set of a pre-withdrawal control-state consumer (strict).
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Older {
            schema: String,
            generation: u64,
            written_unix_ms: u64,
            tenants: Value,
            credentials: Value,
            #[serde(default)]
            directory: Value,
            #[serde(default)]
            migrations: Value,
            #[serde(default)]
            lifecycle: Value,
        }
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        let bytes = w.memory.raw(NAME).unwrap();
        assert!(
            !String::from_utf8(bytes.clone())
                .unwrap()
                .contains("withdrawn")
        );
        assert!(serde_json::from_slice::<Older>(&bytes).is_ok());
        objects
            .update(2, |current| current.withdraw(T1, &"a".repeat(32)))
            .unwrap();
        let bytes = w.memory.raw(NAME).unwrap();
        assert!(serde_json::from_slice::<Older>(&bytes).is_err());
        assert_eq!(
            bytes,
            serde_json::to_vec(&Snapshot::parse(&bytes).unwrap()).unwrap()
        );
    }

    /// design-tenant-provisioning ITEM-013: a reserved reader change
    /// withdraws its endpoint only from its own reserved route, a cancel
    /// that landed first wins, a cancel after it is refused, and only the
    /// reserved route with exactly its endpoint is ever restored. A moved
    /// route is forged here: control edits cannot move a reserved route.
    #[test]
    fn a_reader_withdrawal_needs_the_reserved_route_and_restores_only_it() {
        let w = world();
        let op = "1".repeat(32);
        let proof = "4".repeat(64);
        let published = Route::dedicated_for_test(T1, 1);
        let endpoint = published.reader.clone().unwrap();
        let planned = route_digest(&published);
        let held = routed(&w)
            .reserve(T1, &op, OperationKind::SetReaders, &"2".repeat(64))
            .unwrap();
        let unavailable = |result: Result<Snapshot, ApiError>| {
            assert_eq!(
                result.err().expect("refused").code,
                "lifecycle_transition_unavailable"
            );
        };
        let moved = |snapshot: &Snapshot| {
            let mut moved = snapshot.clone();
            for route in moved.directory.iter_mut().filter(|r| r.tenant == T1) {
                route.audience = "drifted".into();
            }
            moved
        };
        // Stale route, wrong plan or another operation: nothing withdrawn.
        unavailable(moved(&held).withdraw_reader(T1, &op, &planned, &endpoint));
        unavailable(held.withdraw_reader(T1, &op, &"5".repeat(64), &endpoint));
        assert_eq!(
            held.withdraw_reader(T1, &"9".repeat(32), &planned, &endpoint)
                .err()
                .unwrap()
                .code,
            "lifecycle_not_reserved"
        );
        // A cancel requested first wins.
        let cancelled = held.request_cancel(T1, &op, 0).unwrap();
        assert_eq!(
            cancelled
                .withdraw_reader(T1, &op, &planned, &endpoint)
                .err()
                .unwrap()
                .code,
            "operation_cancelled"
        );
        // Withdrawn: only the reader left; idempotent; no cancel after it.
        let withdrawn = held.withdraw_reader(T1, &op, &planned, &endpoint).unwrap();
        let expected = Route {
            reader: None,
            ..published.clone()
        };
        assert!(withdrawn.record_for(T1).unwrap() == &expected);
        assert!(withdrawn.record_for(T2).unwrap() == &Route::dedicated_for_test(T2, 1));
        assert!(reader_withdrawn(&expected, &planned, &endpoint));
        let again = withdrawn
            .withdraw_reader(T1, &op, &planned, &endpoint)
            .unwrap();
        assert!(again.record_for(T1).unwrap() == &expected);
        assert_eq!(
            withdrawn.request_cancel(T1, &op, 0).err().unwrap().code,
            "readers_in_progress"
        );
        // ITEM-013: an in-place change that names its withdrawn endpoint is
        // cancelled, dispatched or not, and nothing is republished; another
        // endpoint, or a moved route, is refused. With the endpoint still
        // published, a journaled update (legacy state) is refused.
        let recovered = withdrawn
            .request_cancel_readers(T1, &op, 0, Some(&endpoint), true)
            .unwrap();
        assert!(recovered.record_for(T1).unwrap() == &expected);
        assert_eq!(
            recovered
                .readers_route(T1, &op, &planned, &planned, Some(&endpoint), Some(&proof))
                .err()
                .unwrap()
                .code,
            "operation_cancelled"
        );
        for refused in [
            withdrawn.request_cancel_readers(T1, &op, 0, Some("https://other.internal"), true),
            moved(&withdrawn).request_cancel_readers(T1, &op, 0, Some(&endpoint), true),
            held.request_cancel_readers(T1, &op, 0, Some(&endpoint), true),
        ] {
            assert_eq!(refused.err().unwrap().code, "readers_in_progress");
        }
        held.request_cancel_readers(T1, &op, 0, Some(&endpoint), false)
            .unwrap();
        // A moved withdrawn route, or another endpoint, is never published.
        unavailable(moved(&withdrawn).readers_route(
            T1,
            &op,
            &planned,
            &planned,
            Some(&endpoint),
            Some(&proof),
        ));
        unavailable(withdrawn.readers_route(
            T1,
            &op,
            &planned,
            &planned,
            Some("https://other.internal"),
            Some(&proof),
        ));
        // The reserved route, restored with the receipt.
        let restored = withdrawn
            .readers_route(T1, &op, &planned, &planned, Some(&endpoint), Some(&proof))
            .unwrap();
        assert!(restored.record_for(T1).unwrap() == &published);
        assert!(matches!(
            &restored.lifecycle(T1).unwrap().slot,
            Slot::Reserved { receipt: Some(receipt), .. } if receipt.route_digest == planned
        ));
    }

    /// DD-009 slice E4: the transfer whose route these tests publish.
    const TRANSFER: &str = "66666666666666666666666666666666";

    /// DD-009 slice E4: T1 created managed and routed at `epoch` without a
    /// reader (generation 3, lifecycle generation 1), then reserved by the
    /// transfer `TRANSFER` (generation 4, lifecycle generation 2).
    fn transferring(w: &World, epoch: u64) -> (Objects, Route) {
        let mut route = Route::dedicated_for_test(T1, epoch);
        route.reader = None;
        let objects = managed(w, vec![route.clone()]);
        objects
            .update(4, |s| {
                s.reserve(T1, TRANSFER, OperationKind::Transfer, &"5".repeat(64))
            })
            .unwrap();
        (objects, route)
    }

    /// `previous`'s successor at E+1: the next writer and its binding.
    fn successor(previous: &Route) -> Route {
        let mut route = previous.clone();
        route.epoch = previous.epoch.map(|epoch| epoch + 1);
        route.writer = format!("https://writer-{T1}-next.internal");
        route.binding_generation += 1;
        route
    }

    /// One `transfer_route` call for T1, with the arguments a case edits.
    #[derive(Clone)]
    struct Call {
        operation: String,
        lifecycle: u64,
        expected: Option<String>,
        route: Route,
        generation: u64,
        proof: String,
    }

    impl Call {
        fn on(&self, s: &Snapshot) -> Result<Snapshot, ApiError> {
            s.transfer_route(
                T1,
                &self.operation,
                self.lifecycle,
                self.expected.as_deref(),
                &self.route,
                self.generation,
                &self.proof,
            )
        }

        fn with(&self, edit: impl FnOnce(&mut Self)) -> Self {
            let mut call = self.clone();
            edit(&mut call);
            call
        }
    }

    fn refused(s: &Snapshot, call: &Call, code: &str, name: &str) {
        let error = call
            .on(s)
            .err()
            .unwrap_or_else(|| panic!("{name}: published"));
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, code),
            "{name}"
        );
    }

    /// DD-009 slice E4: a transfer publishes its successor route and the
    /// receipt that describes it in one generation, the one it planned:
    /// over its activated predecessor (E to E+1, the same lineage and
    /// audience), then again with only the reader endpoint changed, against
    /// its own receipt, which the second publication replaces. A seeded
    /// tenant that was never activated is routed the same way (the
    /// bootstrap). The published state parses back, the lineage's G9 floor
    /// rises to E+1, and a cancel now refuses: nothing goes back past the
    /// route.
    #[test]
    fn dd009_e4_a_transfer_publishes_its_route_with_its_receipt() {
        let (digest, proof, later) = ("5".repeat(64), "7".repeat(64), "8".repeat(64));
        let w = world();
        let (objects, previous) = transferring(&w, 4);
        let next = successor(&previous);
        let reserved = route_digest(&previous);
        let published = objects
            .update(5, |s| {
                s.transfer_route(T1, TRANSFER, 2, Some(&reserved), &next, 5, &proof)
            })
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert_eq!(
            serde_json::to_vec(&read).unwrap(),
            serde_json::to_vec(&published).unwrap()
        );
        assert_eq!(read.generation(), 5);
        assert_eq!(read.record_for(T1), Some(&next));
        let held = |receipt: Receipt| Lifecycle {
            tenant: T1.to_owned(),
            generation: 2,
            slot: Slot::Reserved {
                operation_id: TRANSFER.to_owned(),
                kind: OperationKind::Transfer,
                request_digest: digest.clone(),
                expected_route: Some(reserved.clone()),
                cancellation_requested: false,
                receipt: Some(receipt),
            },
        };
        let first = Receipt {
            operation_id: TRANSFER.to_owned(),
            request_digest: digest.clone(),
            generation: 5,
            route_digest: route_digest(&next),
            lineage: next.lineage,
            epoch: 5,
            proof_digest: proof.clone(),
        };
        assert_eq!(read.lifecycle(T1), Some(&held(first.clone())));
        assert_eq!(
            serde_json::to_value(&read.route_epoch_floors).unwrap(),
            json!([{"tenant": T1, "lineage": next.lineage, "epoch": 5}])
        );

        // A later publication changes only the reader endpoint, against the
        // transfer's own receipt, and replaces that receipt.
        let mut readers = next.clone();
        readers.reader = Some(format!("https://reader-{T1}-next.internal"));
        let routed = route_digest(&next);
        objects
            .update(6, |s| {
                s.transfer_route(T1, TRANSFER, 2, Some(&routed), &readers, 6, &later)
            })
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.record_for(T1), Some(&readers));
        assert_eq!(
            read.lifecycle(T1),
            Some(&held(Receipt {
                generation: 6,
                route_digest: route_digest(&readers),
                proof_digest: later,
                ..first
            }))
        );
        let error = read.request_cancel(T1, TRANSFER, 9).err().unwrap();
        assert_eq!(error.code, "retirement_required");

        // The bootstrap: a seeded tenant never activated, marked by its
        // transfer's reservation.
        let w = world();
        let objects = w.objects();
        objects.create(w.import(), 1).unwrap();
        objects
            .update(2, |s| {
                s.reserve(T1, TRANSFER, OperationKind::Transfer, &digest)?
                    .mark_writer_profile(T1, TRANSFER, PROFILE)
            })
            .unwrap();
        let mut route = Route::dedicated_for_test(T1, 2);
        route.reader = None;
        objects
            .update(3, |s| {
                s.transfer_route(T1, TRANSFER, 1, None, &route, 3, &proof)
            })
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.record_for(T1), Some(&route));
        assert_eq!(
            read.lifecycle(T1).unwrap().slot,
            Slot::Reserved {
                operation_id: TRANSFER.to_owned(),
                kind: OperationKind::Transfer,
                request_digest: digest.clone(),
                expected_route: None,
                cancellation_requested: false,
                receipt: Some(Receipt {
                    operation_id: TRANSFER.to_owned(),
                    request_digest: digest,
                    generation: 3,
                    route_digest: route_digest(&route),
                    lineage: route.lineage,
                    epoch: 2,
                    proof_digest: proof,
                }),
            }
        );
    }

    /// DD-009 slice E4: a transfer route is refused, and nothing is
    /// returned to publish, unless the transfer holds its exact slot (the
    /// operation, the kind, L, uncancelled, a marked tenant), names the
    /// route it replaces and that route is the published one, plans this
    /// generation, and the route is a dedicated, authoritative, writer-only
    /// successor whose epoch is fresh for its lineage, over an
    /// authoritative dedicated predecessor (or none). A later publication
    /// changes only the reader endpoint.
    #[test]
    fn dd009_e4_a_transfer_route_refuses_what_its_slot_does_not_hold() {
        const UNAVAILABLE: &str = "lifecycle_transition_unavailable";
        let (digest, proof) = ("5".repeat(64), "7".repeat(64));
        let w = world();
        let (objects, previous) = transferring(&w, 4);
        let (s, _) = objects.read().unwrap();
        let reserved = route_digest(&previous);
        let next = successor(&previous);
        let base = Call {
            operation: TRANSFER.to_owned(),
            lifecycle: 2,
            expected: Some(reserved.clone()),
            route: next.clone(),
            generation: 5,
            proof: proof.clone(),
        };
        base.on(&s).unwrap();

        // The slot.
        refused(
            &s,
            &base.with(|c| c.operation = "9".repeat(32)),
            "lifecycle_not_reserved",
            "another operation",
        );
        for kind in [
            OperationKind::Create,
            OperationKind::SetReaders,
            OperationKind::Migrate,
            OperationKind::Retire,
        ] {
            let mut other = s.clone();
            if let Slot::Reserved { kind: held, .. } = &mut other.lifecycle[0].slot {
                *held = kind;
            }
            refused(&other, &base, UNAVAILABLE, &format!("{kind:?}"));
        }
        for lifecycle in [1, 3] {
            refused(
                &s,
                &base.with(|c| c.lifecycle = lifecycle),
                UNAVAILABLE,
                &format!("lifecycle generation {lifecycle}"),
            );
        }
        let cancelled = s.request_cancel(T1, TRANSFER, 9).unwrap();
        refused(&cancelled, &base, "operation_cancelled", "cancelled");
        let mut unmarked = s.clone();
        unmarked.writer_profiles.clear();
        refused(&unmarked, &base, UNAVAILABLE, "an unmarked tenant");

        // The route it replaces, and the plan's generation.
        for expected in [None, Some("8".repeat(64)), Some(route_digest(&next))] {
            refused(
                &s,
                &base.with(|c| c.expected = expected.clone()),
                UNAVAILABLE,
                &format!("expected {expected:?}"),
            );
        }
        let mut moved = s.clone();
        moved.directory[0].reader = Some("https://moved.internal".to_owned());
        refused(&moved, &base, UNAVAILABLE, "the route moved");
        let moved_route = route_digest(&moved.directory[0]);
        refused(
            &moved,
            &base.with(|c| c.expected = Some(moved_route)),
            UNAVAILABLE,
            "the moved route named",
        );
        for generation in [4, 6] {
            refused(
                &s,
                &base.with(|c| c.generation = generation),
                "control_state_generation_mismatch",
                &format!("generation {generation}"),
            );
        }

        // The route.
        let route = |edit: fn(&mut Route)| base.with(|c| edit(&mut c.route));
        refused(
            &s,
            &route(|r| r.tenant = T2.to_owned()),
            UNAVAILABLE,
            "another tenant",
        );
        refused(
            &s,
            &route(|r| r.kind = Kind::SharedPool),
            UNAVAILABLE,
            "shared",
        );
        refused(
            &s,
            &route(|r| r.authority_mode = Some(AuthorityMode::Off)),
            UNAVAILABLE,
            "authority off",
        );
        refused(
            &s,
            &route(|r| r.read_routing = ReadRouting::Readers),
            UNAVAILABLE,
            "reader routing",
        );
        refused(
            &s,
            &route(|r| r.lineage += 1),
            UNAVAILABLE,
            "another lineage",
        );
        refused(
            &s,
            &route(|r| r.audience = "backend-other".to_owned()),
            UNAVAILABLE,
            "another audience",
        );
        refused(&s, &route(|r| r.epoch = Some(4)), UNAVAILABLE, "E again");
        refused(&s, &route(|r| r.epoch = Some(3)), UNAVAILABLE, "below E");
        for proof in ["7".repeat(63), "A".repeat(64), "g".repeat(64)] {
            refused(
                &s,
                &base.with(|c| c.proof = proof.clone()),
                UNAVAILABLE,
                &format!("proof {proof}"),
            );
        }

        // A later publication: against its own receipt, the reader only.
        objects.update(5, |s| base.on(s)).unwrap();
        let (s1, _) = objects.read().unwrap();
        let mut readers = next.clone();
        readers.reader = Some("https://reader-next.internal".to_owned());
        let chained = base.with(|c| {
            c.expected = Some(route_digest(&next));
            c.route = readers;
            c.generation = 6;
        });
        chained.on(&s1).unwrap();
        refused(
            &s1,
            &chained.with(|c| c.expected = Some(reserved.clone())),
            UNAVAILABLE,
            "the reserved route after a receipt",
        );
        let later = |edit: fn(&mut Route)| chained.with(|c| edit(&mut c.route));
        refused(
            &s1,
            &later(|r| r.epoch = Some(6)),
            UNAVAILABLE,
            "a later epoch",
        );
        refused(
            &s1,
            &later(|r| r.writer = "https://writer-other.internal".to_owned()),
            UNAVAILABLE,
            "another writer",
        );
        refused(
            &s1,
            &later(|r| r.binding_generation += 1),
            UNAVAILABLE,
            "another binding",
        );

        // A predecessor that is not an authoritative dedicated route.
        let shared = Route {
            audience: format!("backend-{T1}"),
            ..Route::shared_for_test(T1)
        };
        let off = Route {
            epoch: None,
            reader: None,
            authority_mode: Some(AuthorityMode::Off),
            ..Route::dedicated_for_test(T1, 1)
        };
        for (name, previous) in [("shared", shared), ("authority off", off)] {
            let w = world();
            let objects = w.objects();
            objects
                .create(w.import().with_directory(vec![previous.clone()]), 1)
                .unwrap();
            objects
                .update(2, |s| {
                    s.reserve(T1, TRANSFER, OperationKind::Transfer, &digest)?
                        .mark_writer_profile(T1, TRANSFER, PROFILE)
                })
                .unwrap();
            let (s, _) = objects.read().unwrap();
            let mut route = Route::dedicated_for_test(T1, 1);
            route.audience.clone_from(&previous.audience);
            route.reader = None;
            refused(
                &s,
                &Call {
                    operation: TRANSFER.to_owned(),
                    lifecycle: 1,
                    expected: Some(route_digest(&previous)),
                    route,
                    generation: 3,
                    proof: proof.clone(),
                },
                UNAVAILABLE,
                name,
            );
        }

        // The bootstrap: the lineage's retained floor still binds it.
        let w = epoch_world(5);
        let objects = w.objects();
        objects.apply(2, &Edit::Directory, Some(&[]), None).unwrap();
        objects
            .update(3, |s| {
                s.reserve(T1, TRANSFER, OperationKind::Transfer, &digest)?
                    .mark_writer_profile(T1, TRANSFER, PROFILE)
            })
            .unwrap();
        let (s, _) = objects.read().unwrap();
        let mut first = Route::dedicated_for_test(T1, 6);
        first.reader = None;
        let boot = Call {
            operation: TRANSFER.to_owned(),
            lifecycle: 1,
            expected: None,
            route: first,
            generation: 4,
            proof,
        };
        boot.on(&s).unwrap();
        for epoch in [5, 4] {
            refused(
                &s,
                &boot.with(|c| c.route.epoch = Some(epoch)),
                UNAVAILABLE,
                &format!("bootstrap epoch {epoch}"),
            );
        }
        refused(
            &s,
            &boot.with(|c| c.expected = Some(reserved.clone())),
            UNAVAILABLE,
            "a bootstrap naming a route",
        );
        // Another lineage has its own floors (none): any positive epoch.
        let other = boot.with(|c| {
            c.route.lineage = 0x9999;
            c.route.epoch = Some(1);
        });
        other.on(&s).unwrap();
        for epoch in [Some(0), None] {
            refused(
                &s,
                &other.with(|c| c.route.epoch = epoch),
                UNAVAILABLE,
                &format!("bootstrap epoch {epoch:?}"),
            );
        }
    }

    /// DD-009 slice E4, K3's plan barrier: a route is published only at the
    /// generation its plan named. When another write wins the race, the
    /// compare-and-swap's retry refuses `control_state_generation_mismatch`
    /// on the winner and publishes nothing; a fresh plan at the winner's
    /// next generation publishes.
    #[test]
    fn dd009_e4_a_retried_route_cas_never_publishes_at_an_unplanned_generation() {
        let proof = "7".repeat(64);
        let w = world();
        let (objects, previous) = transferring(&w, 4);
        let reserved = route_digest(&previous);
        let next = successor(&previous);
        let other = w.memory.clone();
        w.memory.hook(Op::Put, NAME, move || {
            Objects::new(other, NAME)
                .apply(5, &revoke("cccccccccccc"), None, None)
                .unwrap();
        });
        let error = objects
            .update(6, |s| {
                s.transfer_route(T1, TRANSFER, 2, Some(&reserved), &next, 5, &proof)
            })
            .err()
            .expect("the retry must refuse the unplanned generation");
        assert_eq!(
            (error.status, error.code),
            (StatusCode::CONFLICT, "control_state_generation_mismatch")
        );
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.generation(), 5, "only the winner published");
        assert_eq!(read.record_for(T1), Some(&previous));
        assert!(matches!(
            &read.lifecycle(T1).unwrap().slot,
            Slot::Reserved { receipt: None, .. }
        ));
        objects
            .update(7, |s| {
                s.transfer_route(T1, TRANSFER, 2, Some(&reserved), &next, 6, &proof)
            })
            .unwrap();
        let (read, _) = objects.read().unwrap();
        assert_eq!(read.generation(), 6);
        assert_eq!(read.record_for(T1), Some(&next));
    }
}
