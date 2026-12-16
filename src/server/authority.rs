//! Writer authority shared by explicit initialization, startup enrollment,
//! serving checks and operator failover. The stable object is also the head CAS
//! serialization point.

use std::sync::Arc;

use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use super::ApiError;
use super::cloud_backup::{
    Cond, ObjectStore, StoreError, is_sha256, lower_hex, random_hex, valid_set_id,
};

mod planned;
pub(super) use planned::{Planned, SealedCut};

#[cfg_attr(not(test), allow(dead_code))]
pub(super) const MAX_AUTHORITY_BYTES: u64 = 64 * 1024;
#[cfg_attr(not(test), allow(dead_code))]
const SCHEMA: &str = "vlite.writer-authority/1";

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HeadRef {
    pub epoch: u64,
    pub set_id: String,
    pub manifest_sha256: String,
    pub index_sha256: Option<String>,
    pub sequence: u64,
    pub chain_sha256: String,
}

#[cfg_attr(not(test), allow(dead_code))]
impl HeadRef {
    fn valid(&self) -> bool {
        self.epoch >= 1
            && valid_set_id(&self.set_id)
            && is_sha256(&self.manifest_sha256)
            && self.index_sha256.as_deref().is_none_or(is_sha256)
            && is_sha256(&self.chain_sha256)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Phase {
    Recovering,
    Serving,
}

/// DD-009 (CR-S5-1): the writer profile a target was created for. Absent
/// from the record means legacy; there is no explicit legacy value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum WriterProfile {
    /// A DD-009 disposable writer (`--writer-profile disposable-v1`).
    #[serde(rename = "disposable-v1")]
    DisposableV1,
}

/// A present `writer_profile` must name a profile: `null` is refused, so a
/// legacy record has exactly one encoding (the field absent).
fn present_profile<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<WriterProfile>, D::Error> {
    WriterProfile::deserialize(deserializer).map(Some)
}

/// Offline maintenance handoff state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum MaintenanceState {
    /// The writer is fenced and no writer may claim; the job owns the file.
    Frozen,
    /// The job installed `database_sha256` at `sequence`; exactly one
    /// startup may claim with that file instead of restoring the base.
    Ready,
}

/// Which file a `Ready` handoff installed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum MaintenanceOutcome {
    /// The verified identity-preserving compaction candidate.
    Compacted,
    /// The original frozen source (aborted maintenance).
    Original,
}

/// An offline maintenance handoff on the authority record. Present only
/// while no writer holds the record; [`AuthorityStore::claim`] refuses it
/// and only [`AuthorityStore::claim_maintenance`] consumes a `Ready` one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Maintenance {
    pub operation_id: String,
    pub state: MaintenanceState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<MaintenanceOutcome>,
}

impl Maintenance {
    fn valid(&self, base: Option<&HeadRef>) -> bool {
        let id = self.operation_id.len() == 32 && lower_hex(self.operation_id.as_bytes());
        id && match self.state {
            MaintenanceState::Frozen => {
                self.sequence.is_none() && self.database_sha256.is_none() && self.outcome.is_none()
            }
            MaintenanceState::Ready => {
                self.outcome.is_some()
                    && self.database_sha256.as_deref().is_some_and(is_sha256)
                    && self
                        .sequence
                        .is_some_and(|s| base.is_none_or(|base| s >= base.sequence))
            }
        }
    }
}

fn present_maintenance<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Maintenance>, D::Error> {
    Maintenance::deserialize(deserializer).map(Some)
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub schema: String,
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
    pub writer_id: Option<String>,
    pub epoch: u64,
    pub revision: String,
    pub phase: Phase,
    pub base: Option<HeadRef>,
    pub head: Option<HeadRef>,
    pub claimed_unix_ms: Option<u64>,
    /// DD-009 (CR-S5-1): set only at creation ([`AuthorityStore::create_profiled`])
    /// and kept by every transition, which clone the record. Absent, so a
    /// legacy record's bytes are unchanged; a binary that predates the
    /// field refuses a marked record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_profile"
    )]
    pub writer_profile: Option<WriterProfile>,
    /// Offline maintenance handoff; absent otherwise, so records without
    /// maintenance keep their bytes and older binaries refuse a marked one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_maintenance"
    )]
    pub maintenance: Option<Maintenance>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "planned::present"
    )]
    pub planned: Option<Box<Planned>>,
    /// Opt-in template binding of a non-disposable HA writer: 32 lowercase
    /// hex chosen by the operator at creation or replaced only by an
    /// explicit transfer, and kept by every other transition (they clone
    /// the record). A writer must present exactly this value to prepare or
    /// claim, so a stale revision cannot consume a newer transfer or `Ready`
    /// handoff. A nonsecret configuration check, never a fencing claim.
    /// Absent, so a legacy record's bytes are unchanged; a binary that
    /// predates the field refuses a bound record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_binding"
    )]
    pub binding: Option<String>,
}

fn present_binding<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

/// A well-formed template binding: exactly 32 lowercase hex.
pub(super) fn valid_binding(binding: &str) -> bool {
    binding.len() == 32 && lower_hex(binding.as_bytes())
}

#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::result_large_err)]
impl Record {
    pub fn validate(&self) -> Result<(), AuthorityError> {
        let valid_id = |id: &str| {
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        };
        let hex_id = |id: &str, len| id.len() == len && lower_hex(id.as_bytes());
        if self.schema != SCHEMA
            || !valid_id(&self.installation_id)
            || !valid_id(&self.scope_id)
            || !hex_id(&self.lineage, 16)
            || self.epoch == 0
            || !hex_id(&self.revision, 32)
            || self.writer_id.as_deref().is_some_and(|id| !hex_id(id, 32))
            || self
                .binding
                .as_deref()
                .is_some_and(|binding| !valid_binding(binding) || self.writer_profile.is_some())
            || self
                .base
                .as_ref()
                .is_some_and(|base| !base.valid() || base.epoch >= self.epoch || self.epoch == 1)
        {
            return Err(AuthorityError::Invalid);
        }
        if let Some(maintenance) = &self.maintenance
            && (self.writer_id.is_some()
                || self.phase != Phase::Recovering
                || self.writer_profile.is_some()
                || !maintenance.valid(self.base.as_ref()))
        {
            return Err(AuthorityError::Invalid);
        }
        if let Some(plan) = &self.planned {
            plan.validate(self)?;
        }
        match self.phase {
            Phase::Recovering if self.head.is_none() => Ok(()),
            Phase::Serving
                if self.writer_id.is_some()
                    && self
                        .head
                        .as_ref()
                        .is_some_and(|head| head.valid() && head.epoch == self.epoch) =>
            {
                Ok(())
            }
            _ => Err(AuthorityError::Invalid),
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Observed {
    pub record: Record,
    pub etag: String,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Claim {
    pub writer_id: String,
    pub epoch: u64,
    pub revision: String,
}

// Keep the full observation in HeadMoved so callers can explicitly rebase.
#[allow(clippy::large_enum_variant)]
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(super) enum AuthorityError {
    Missing,
    Exists,
    Lost,
    Fenced { observed_epoch: u64 },
    HeadMoved(Observed),
    Unavailable,
    Unresolved,
    Invalid,
}

impl From<AuthorityError> for ApiError {
    fn from(error: AuthorityError) -> Self {
        let (status, code, message) = match error {
            AuthorityError::Missing => (
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_missing",
                "the writer authority is missing; explicit initialization is required",
            ),
            AuthorityError::Exists => (
                StatusCode::CONFLICT,
                "writer_authority_exists",
                "the writer authority already exists",
            ),
            AuthorityError::Lost | AuthorityError::HeadMoved(_) => (
                StatusCode::CONFLICT,
                "writer_authority_conflict",
                "the writer authority changed; read the current authority before proceeding",
            ),
            AuthorityError::Fenced { .. } => (
                StatusCode::CONFLICT,
                "writer_fenced",
                "this writer no longer holds the authority",
            ),
            AuthorityError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
                "the writer authority store is unavailable",
            ),
            AuthorityError::Unresolved => (
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unresolved",
                "the writer authority update could not be confirmed",
            ),
            AuthorityError::Invalid => (
                StatusCode::BAD_GATEWAY,
                "writer_authority_invalid",
                "the writer authority record or requested transition is invalid",
            ),
        };
        ApiError::new(status, code, message)
    }
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct AuthorityStore {
    store: Arc<dyn ObjectStore>,
    key: String,
}

#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::result_large_err)]
impl AuthorityStore {
    pub fn new(store: Arc<dyn ObjectStore>, prefix: String) -> Self {
        Self {
            store,
            key: format!("{prefix}authority.json"),
        }
    }

    /// The coordination store and prefix this record lives under.
    pub fn objects(&self) -> Arc<dyn ObjectStore> {
        self.store.clone()
    }

    pub fn prefix(&self) -> &str {
        self.key.strip_suffix("authority.json").unwrap_or("")
    }

    fn fresh_id() -> Result<String, AuthorityError> {
        Ok(format!(
            "{}{}",
            random_hex().map_err(|_| AuthorityError::Unavailable)?,
            random_hex().map_err(|_| AuthorityError::Unavailable)?
        ))
    }

    fn encode(record: &Record) -> Result<Vec<u8>, AuthorityError> {
        record.validate()?;
        let bytes = serde_json::to_vec(record).map_err(|_| AuthorityError::Invalid)?;
        if bytes.len() as u64 > MAX_AUTHORITY_BYTES {
            return Err(AuthorityError::Invalid);
        }
        Ok(bytes)
    }

    fn read_bytes(&self) -> Result<(Observed, Vec<u8>), AuthorityError> {
        let blob = self
            .store
            .get(&self.key, MAX_AUTHORITY_BYTES)
            .map_err(|error| match error {
                StoreError::NotFound => AuthorityError::Missing,
                StoreError::TooLarge => AuthorityError::Invalid,
                _ => AuthorityError::Unavailable,
            })?;
        if blob.bytes.len() as u64 > MAX_AUTHORITY_BYTES {
            return Err(AuthorityError::Invalid);
        }
        let record: Record =
            serde_json::from_slice(&blob.bytes).map_err(|_| AuthorityError::Invalid)?;
        record.validate()?;
        Ok((
            Observed {
                record,
                etag: blob.etag,
            },
            blob.bytes,
        ))
    }

    pub fn read(&self) -> Result<Observed, AuthorityError> {
        self.read_bytes().map(|(observed, _)| observed)
    }

    fn readback(&self, intended: &[u8]) -> Result<(Observed, bool), AuthorityError> {
        let (observed, bytes) = self.read_bytes().map_err(|_| AuthorityError::Unresolved)?;
        Ok((observed, bytes == intended))
    }

    /// A legacy target's record: [`Self::create_profiled`] without a profile.
    pub fn create(
        &self,
        installation_id: &str,
        scope_id: &str,
        lineage: &str,
    ) -> Result<Observed, AuthorityError> {
        self.create_profiled(installation_id, scope_id, lineage, None)
    }

    /// Creates the record at E=1 for a target of `profile` (`None`: legacy).
    /// This is the only place a profile is written.
    pub fn create_profiled(
        &self,
        installation_id: &str,
        scope_id: &str,
        lineage: &str,
        profile: Option<WriterProfile>,
    ) -> Result<Observed, AuthorityError> {
        self.create_bound(installation_id, scope_id, lineage, profile, None)
    }

    /// [`Self::create_profiled`] with an optional template binding. A
    /// binding is refused on a disposable profile and when malformed,
    /// before any write.
    pub fn create_bound(
        &self,
        installation_id: &str,
        scope_id: &str,
        lineage: &str,
        profile: Option<WriterProfile>,
        binding: Option<&str>,
    ) -> Result<Observed, AuthorityError> {
        if binding.is_some_and(|binding| !valid_binding(binding) || profile.is_some()) {
            return Err(AuthorityError::Invalid);
        }
        let record = Record {
            schema: SCHEMA.into(),
            installation_id: installation_id.into(),
            scope_id: scope_id.into(),
            lineage: lineage.into(),
            writer_id: None,
            epoch: 1,
            revision: Self::fresh_id()?,
            phase: Phase::Recovering,
            base: None,
            head: None,
            claimed_unix_ms: None,
            writer_profile: profile,
            maintenance: None,
            planned: None,
            binding: binding.map(str::to_owned),
        };
        let bytes = Self::encode(&record)?;
        match self.store.put(&self.key, &bytes, Cond::Create) {
            Ok(etag) => Ok(Observed { record, etag }),
            Err(StoreError::Conflict) => Err(AuthorityError::Exists),
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => Ok(observed),
                (_, false) => Err(AuthorityError::Exists),
            },
            Err(_) => Err(AuthorityError::Unavailable),
        }
    }

    pub fn claim(
        &self,
        prepared: &Observed,
        now_ms: u64,
    ) -> Result<(Claim, Observed), AuthorityError> {
        self.claim_bound(prepared, None, now_ms)
    }

    /// [`Self::claim`] by a writer configured with `binding`: the prepared
    /// record's binding must equal it exactly (both absent included), else
    /// `Invalid` before any write. The CAS is conditioned on the prepared
    /// version, so a binding replaced since then loses it.
    pub fn claim_bound(
        &self,
        prepared: &Observed,
        binding: Option<&str>,
        now_ms: u64,
    ) -> Result<(Claim, Observed), AuthorityError> {
        if prepared.record.maintenance.is_some() || prepared.record.binding.as_deref() != binding {
            return Err(AuthorityError::Invalid);
        }
        self.claim_clearing(prepared, now_ms)
    }

    /// Claims a record whose `Ready` maintenance handoff is `operation_id`,
    /// consuming it in the same CAS: the handoff is single-use.
    pub fn claim_maintenance(
        &self,
        prepared: &Observed,
        operation_id: &str,
        now_ms: u64,
    ) -> Result<(Claim, Observed), AuthorityError> {
        self.claim_maintenance_bound(prepared, operation_id, None, now_ms)
    }

    /// [`Self::claim_maintenance`] with [`Self::claim_bound`]'s binding check.
    pub fn claim_maintenance_bound(
        &self,
        prepared: &Observed,
        operation_id: &str,
        binding: Option<&str>,
        now_ms: u64,
    ) -> Result<(Claim, Observed), AuthorityError> {
        if prepared.record.binding.as_deref() != binding {
            return Err(AuthorityError::Invalid);
        }
        match &prepared.record.maintenance {
            Some(m) if m.state == MaintenanceState::Ready && m.operation_id == operation_id => {
                self.claim_clearing(prepared, now_ms)
            }
            _ => Err(AuthorityError::Invalid),
        }
    }

    fn claim_clearing(
        &self,
        prepared: &Observed,
        now_ms: u64,
    ) -> Result<(Claim, Observed), AuthorityError> {
        prepared.record.validate()?;
        if prepared.record.writer_id.is_some() || prepared.record.phase != Phase::Recovering {
            return Err(AuthorityError::Invalid);
        }
        let claim = Claim {
            writer_id: Self::fresh_id()?,
            epoch: prepared.record.epoch,
            revision: Self::fresh_id()?,
        };
        let mut record = prepared.record.clone();
        record.writer_id = Some(claim.writer_id.clone());
        record.revision.clone_from(&claim.revision);
        record.claimed_unix_ms = Some(now_ms);
        if let Some(Planned::Sealed {
            successor_sha256, ..
        }) = record.planned.as_deref_mut()
        {
            *successor_sha256 = record
                .maintenance
                .as_ref()
                .and_then(|m| m.database_sha256.clone());
        }
        record.maintenance = None;
        let bytes = Self::encode(&record)?;
        let observed = match self
            .store
            .put(&self.key, &bytes, Cond::Match(&prepared.etag))
        {
            Ok(etag) => Observed { record, etag },
            Err(StoreError::Conflict) => return Err(AuthorityError::Lost),
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => observed,
                (_, false) => return Err(AuthorityError::Lost),
            },
            Err(_) => return Err(AuthorityError::Unavailable),
        };
        Ok((claim, observed))
    }

    fn check_writer(claim: &Claim, observed: &Observed) -> Result<(), AuthorityError> {
        if observed.record.epoch != claim.epoch
            || observed.record.writer_id.as_deref() != Some(claim.writer_id.as_str())
        {
            return Err(AuthorityError::Fenced {
                observed_epoch: observed.record.epoch,
            });
        }
        Ok(())
    }

    pub fn verify_writer(&self, claim: &Claim) -> Result<Observed, AuthorityError> {
        let observed = self.read()?;
        Self::check_writer(claim, &observed)?;
        Ok(observed)
    }

    pub fn advance_head(
        &self,
        claim: &Claim,
        current: &Observed,
        next: HeadRef,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        Self::check_writer(claim, current)?;
        if !next.valid()
            || next.epoch != claim.epoch
            || current
                .record
                .head
                .as_ref()
                .is_some_and(|head| next.sequence < head.sequence)
        {
            return Err(AuthorityError::Invalid);
        }
        let mut record = current.record.clone();
        record.head = Some(next);
        record.phase = Phase::Serving;
        record.revision = Self::fresh_id()?;
        let bytes = Self::encode(&record)?;
        let observed = match self
            .store
            .put(&self.key, &bytes, Cond::Match(&current.etag))
        {
            Ok(etag) => return Ok(Observed { record, etag }),
            Err(StoreError::Conflict) => self.read()?,
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => return Ok(observed),
                (observed, false) => observed,
            },
            Err(_) => return Err(AuthorityError::Unavailable),
        };
        Self::check_writer(claim, &observed)?;
        Err(AuthorityError::HeadMoved(observed))
    }

    /// Retires every version of the record that exists now, without
    /// changing it: rewrites the same bytes conditioned on the version read,
    /// so the store issues a new ETag. Any transfer, claim or head advance
    /// conditioned on an earlier version then loses its compare-and-swap.
    /// Proven once the version read is no longer current, whichever write
    /// retired it; `Unresolved` when that cannot be shown. `None`: no record.
    pub fn barrier(&self) -> Result<Option<Observed>, AuthorityError> {
        let (read, bytes) = match self.read_bytes() {
            Ok(read) => read,
            Err(AuthorityError::Missing) => return Ok(None),
            Err(error) => return Err(error),
        };
        match self.store.put(&self.key, &bytes, Cond::Match(&read.etag)) {
            Ok(etag) if etag != read.etag => Ok(Some(Observed {
                record: read.record,
                etag,
            })),
            Ok(_) => Err(AuthorityError::Unresolved),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => match self.read() {
                Ok(current) if current.etag != read.etag => Ok(Some(current)),
                _ => Err(AuthorityError::Unresolved),
            },
            Err(_) => Err(AuthorityError::Unavailable),
        }
    }

    /// The legacy transfer: unbound records only. A bound record needs an
    /// explicit replacement binding ([`Self::prepare_transfer_rebinding`]),
    /// so this (and every automatic or unqualified transfer built on it)
    /// refuses one with `Invalid` before any write.
    pub fn prepare_transfer(
        &self,
        current: &Observed,
        expected_epoch: u64,
        expected_revision: &str,
    ) -> Result<Observed, AuthorityError> {
        self.prepare_transfer_rebinding(current, expected_epoch, expected_revision, None)
    }

    /// [`Self::prepare_transfer`] that writes `binding` on the successor, so
    /// only a writer of the template it names can claim it. An unbound
    /// record stays unbound without one; a bound record requires a fresh
    /// one: missing, malformed or equal to the current binding is `Invalid`
    /// before any write.
    pub fn prepare_transfer_rebinding(
        &self,
        current: &Observed,
        expected_epoch: u64,
        expected_revision: &str,
        binding: Option<&str>,
    ) -> Result<Observed, AuthorityError> {
        self.transfer(
            current,
            expected_epoch,
            expected_revision,
            binding,
            AuthorityError::Lost,
        )
    }

    /// [`Self::prepare_transfer_rebinding`] for the DD-009 S7 bootstrap's shared CAS
    /// (the coordinator's ruling on its decision 3): `Lost` only when the
    /// store refused the write definitely. An unknown outcome read back as
    /// any record but its own is `Unresolved`: unchanged, the request may yet
    /// land (review 69104bc4 F4); changed, its own write may have applied
    /// first and been overwritten.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub fn prepare_transfer_proven(
        &self,
        current: &Observed,
        expected_epoch: u64,
        expected_revision: &str,
        binding: Option<&str>,
    ) -> Result<Observed, AuthorityError> {
        self.transfer(
            current,
            expected_epoch,
            expected_revision,
            binding,
            AuthorityError::Unresolved,
        )
    }

    /// The transfer CAS. `unknown` answers an unknown outcome whose readback
    /// is not its own record.
    fn transfer(
        &self,
        current: &Observed,
        expected_epoch: u64,
        expected_revision: &str,
        binding: Option<&str>,
        unknown: AuthorityError,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if current.record.epoch != expected_epoch || current.record.revision != expected_revision {
            return Err(AuthorityError::Invalid);
        }
        if current.record.maintenance.is_some() || current.record.planned.is_some() {
            return Err(AuthorityError::Invalid);
        }
        match (current.record.binding.as_deref(), binding) {
            (None, None) => {}
            (Some(_), None) => return Err(AuthorityError::Invalid),
            (old, Some(new)) => {
                if !valid_binding(new)
                    || old == Some(new)
                    || current.record.writer_profile.is_some()
                {
                    return Err(AuthorityError::Invalid);
                }
            }
        }
        let mut record = current.record.clone();
        record.binding = binding.map(str::to_owned);
        record.epoch = record.epoch.checked_add(1).ok_or(AuthorityError::Invalid)?;
        record.base = record.head.take().or(record.base);
        record.writer_id = None;
        record.phase = Phase::Recovering;
        record.revision = Self::fresh_id()?;
        record.claimed_unix_ms = None;
        let bytes = Self::encode(&record)?;
        match self
            .store
            .put(&self.key, &bytes, Cond::Match(&current.etag))
        {
            Ok(etag) => Ok(Observed { record, etag }),
            Err(StoreError::Conflict) => Err(AuthorityError::Lost),
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => Ok(observed),
                (_, false) => Err(unknown),
            },
            Err(_) => Err(AuthorityError::Unavailable),
        }
    }

    /// DD-009 decision 23: phase two's T on a managed target. Like
    /// [`Self::prepare_transfer`], but under the caller's revision (phase
    /// two digests it, so its read-only history recognises its own T).
    /// `candidate` must be exactly `current`'s transfer successor: E+1, the
    /// head (else the base) frozen as the base, no writer, `Recovering`, no
    /// claim time, and every other field (identity and writer profile
    /// included) unchanged. Anything else is `Invalid` before any write.
    /// Conditioned on `current`'s version. An unknown outcome counts only on
    /// the exact bytes read back; while `current`'s version is still the
    /// one read back, the request may yet land, so it is `Unresolved`
    /// (review 69104bc4 F4), and only another version settles it as `Lost`.
    pub fn transfer_exact(
        &self,
        current: &Observed,
        candidate: &Record,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        // A managed transfer never names a replacement binding, so a bound
        // record (which would keep its old one) is refused.
        if current.record.maintenance.is_some()
            || current.record.planned.is_some()
            || current.record.binding.is_some()
        {
            return Err(AuthorityError::Invalid);
        }
        let mut successor = current.record.clone();
        successor.epoch = successor
            .epoch
            .checked_add(1)
            .ok_or(AuthorityError::Invalid)?;
        successor.base = successor.head.take().or(successor.base);
        successor.writer_id = None;
        successor.phase = Phase::Recovering;
        successor.claimed_unix_ms = None;
        successor.revision.clone_from(&candidate.revision);
        if *candidate != successor {
            return Err(AuthorityError::Invalid);
        }
        let bytes = Self::encode(candidate)?;
        match self
            .store
            .put(&self.key, &bytes, Cond::Match(&current.etag))
        {
            Ok(etag) => Ok(Observed {
                record: candidate.clone(),
                etag,
            }),
            Err(StoreError::Conflict) => Err(AuthorityError::Lost),
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => Ok(observed),
                (observed, false) if observed.etag == current.etag => {
                    Err(AuthorityError::Unresolved)
                }
                (_, false) => Err(AuthorityError::Lost),
            },
            Err(_) => Err(AuthorityError::Unavailable),
        }
    }

    /// Conditional write of a maintenance successor of `current`. An unknown
    /// outcome counts only on the exact bytes read back; otherwise it is
    /// `Unresolved` (the caller re-reads and matches its operation ID).
    fn put_maintenance(
        &self,
        current: &Observed,
        record: Record,
    ) -> Result<Observed, AuthorityError> {
        let bytes = Self::encode(&record)?;
        match self
            .store
            .put(&self.key, &bytes, Cond::Match(&current.etag))
        {
            Ok(etag) => Ok(Observed { record, etag }),
            Err(StoreError::Conflict) => Err(AuthorityError::Lost),
            Err(StoreError::Unknown(_)) => match self.readback(&bytes)? {
                (observed, true) => Ok(observed),
                (_, false) => Err(AuthorityError::Unresolved),
            },
            Err(_) => Err(AuthorityError::Unavailable),
        }
    }

    /// Starts offline maintenance: a transfer (E+1, the head frozen as the
    /// base, no writer) that also records a `Frozen` handoff, so the epoch
    /// fences the serving writer and no startup can claim until the job
    /// marks it `Ready`. Disposable targets and an existing handoff refuse.
    pub fn maintenance_freeze(
        &self,
        current: &Observed,
        expected_epoch: u64,
        expected_revision: &str,
        operation_id: &str,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if current.record.epoch != expected_epoch
            || current.record.revision != expected_revision
            || current.record.maintenance.is_some()
            || current.record.planned.is_some()
            || current.record.writer_profile.is_some()
        {
            return Err(AuthorityError::Invalid);
        }
        self.freeze_with_plan(current, operation_id, None)
    }

    fn freeze_with_plan(
        &self,
        current: &Observed,
        operation_id: &str,
        planned: Option<Box<Planned>>,
    ) -> Result<Observed, AuthorityError> {
        let mut record = current.record.clone();
        record.planned = planned;
        record.epoch = record.epoch.checked_add(1).ok_or(AuthorityError::Invalid)?;
        record.base = record.head.take().or(record.base);
        record.writer_id = None;
        record.phase = Phase::Recovering;
        record.revision = Self::fresh_id()?;
        record.claimed_unix_ms = None;
        record.maintenance = Some(Maintenance {
            operation_id: operation_id.into(),
            state: MaintenanceState::Frozen,
            sequence: None,
            database_sha256: None,
            outcome: None,
        });
        self.put_maintenance(current, record)
    }

    /// Retire a candidate before abort changes the file. Even a still
    /// Frozen observation must advance its ETag: an unresolved Ready PUT
    /// against the old version may otherwise land after the replacement.
    pub fn maintenance_refreeze(
        &self,
        current: &Observed,
        operation_id: &str,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        let mut record = current.record.clone();
        let handoff = record
            .maintenance
            .as_mut()
            .filter(|m| m.operation_id == operation_id)
            .ok_or(AuthorityError::Invalid)?;
        handoff.state = MaintenanceState::Frozen;
        handoff.sequence = None;
        handoff.database_sha256 = None;
        handoff.outcome = None;
        record.revision = Self::fresh_id()?;
        self.put_maintenance(current, record)
    }

    /// Marks `operation_id` `Ready` with the installed file. Allowed from
    /// `Frozen` or (to switch outcome before any claim) from `Ready`; an
    /// identical `Ready` is returned unchanged, so a resumed job converges.
    pub fn maintenance_ready(
        &self,
        current: &Observed,
        operation_id: &str,
        sequence: u64,
        database_sha256: &str,
        outcome: MaintenanceOutcome,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        let ready = Maintenance {
            operation_id: operation_id.into(),
            state: MaintenanceState::Ready,
            sequence: Some(sequence),
            database_sha256: Some(database_sha256.into()),
            outcome: Some(outcome),
        };
        match &current.record.maintenance {
            Some(m) if *m == ready => return Ok(current.clone()),
            Some(m) if m.operation_id == operation_id => {}
            _ => return Err(AuthorityError::Invalid),
        }
        let mut record = current.record.clone();
        record.revision = Self::fresh_id()?;
        record.maintenance = Some(ready);
        self.put_maintenance(current, record)
    }

    /// Abandons `operation_id` without its file: E+1 and no handoff, so the
    /// next startup restores the archived base as after any failover. Any
    /// writes after that base are lost; operators use this only when the
    /// frozen file itself cannot be recovered.
    pub fn maintenance_discard(
        &self,
        current: &Observed,
        operation_id: &str,
    ) -> Result<Observed, AuthorityError> {
        current.record.validate()?;
        if current
            .record
            .maintenance
            .as_ref()
            .is_none_or(|m| m.operation_id != operation_id)
        {
            return Err(AuthorityError::Invalid);
        }
        let mut record = current.record.clone();
        record.epoch = record.epoch.checked_add(1).ok_or(AuthorityError::Invalid)?;
        record.revision = Self::fresh_id()?;
        record.maintenance = None;
        record.planned = None;
        self.put_maintenance(current, record)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};

    const KEY: &str = "test/authority.json";

    fn setup() -> (Arc<Memory>, Arc<AuthorityStore>) {
        let memory = Arc::new(Memory::default());
        let store = Arc::new(AuthorityStore::new(memory.clone(), "test/".into()));
        (memory, store)
    }

    fn create(store: &AuthorityStore) -> Observed {
        store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap()
    }

    fn head(epoch: u64, sequence: u64) -> HeadRef {
        HeadRef {
            epoch,
            set_id: "20261118T000000Z-0123456789abcdef".into(),
            manifest_sha256: "a".repeat(64),
            index_sha256: Some("b".repeat(64)),
            sequence,
            chain_sha256: "c".repeat(64),
        }
    }

    fn serving(store: &AuthorityStore) -> (Claim, Observed) {
        let prepared = create(store);
        let (claim, claimed) = store.claim(&prepared, 42).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        (claim, served)
    }

    #[test]
    fn authority_create_once() {
        let (memory, store) = setup();
        let first = create(&store);
        assert_eq!(first.record.epoch, 1);
        assert_eq!(first.record.phase, Phase::Recovering);
        assert!(first.record.writer_id.is_none());
        assert!(first.record.head.is_none());
        assert!(first.record.base.is_none());
        assert!(first.record.claimed_unix_ms.is_none());
        let bytes = memory.raw(KEY).unwrap();
        assert!(matches!(
            store.create("other", "scope", "0123456789abcdef"),
            Err(AuthorityError::Exists)
        ));
        assert_eq!(memory.raw(KEY).unwrap(), bytes);
        assert_eq!(memory.names(), vec![KEY]);
        assert!(!String::from_utf8(bytes).unwrap().contains("etag"));
    }

    #[test]
    fn authority_claim_consumes_prepared_revision() {
        let (_, store) = setup();
        let prepared = create(&store);
        let (claim, observed) = store.claim(&prepared, 123).unwrap();
        assert_ne!(observed.etag, prepared.etag);
        assert_ne!(claim.revision, prepared.record.revision);
        assert_eq!(claim.revision, observed.record.revision);
        assert_eq!(observed.record.writer_id.as_ref(), Some(&claim.writer_id));
        assert_eq!(observed.record.claimed_unix_ms, Some(123));
        assert!(matches!(
            store.claim(&prepared, 456),
            Err(AuthorityError::Lost)
        ));
        assert!(matches!(
            store.claim(&observed, 456),
            Err(AuthorityError::Invalid)
        ));
    }

    #[test]
    fn authority_double_claim_has_one_winner() {
        let (memory, store) = setup();
        let prepared = create(&store);
        let rival_store = store.clone();
        let rival_prepared = prepared.clone();
        let winner = Arc::new(std::sync::Mutex::new(None));
        let result = winner.clone();
        memory.hook(Op::Put, KEY, move || {
            *result.lock().unwrap() = Some(rival_store.claim(&rival_prepared, 2).unwrap());
        });
        assert!(matches!(
            store.claim(&prepared, 1),
            Err(AuthorityError::Lost)
        ));
        let (claim, observed) = winner.lock().unwrap().take().unwrap();
        assert_eq!(store.verify_writer(&claim).unwrap(), observed);
    }

    #[test]
    fn authority_copied_config_is_not_same_writer() {
        let (_, first) = setup();
        let (_, second) = setup();
        let (a, _) = first.claim(&create(&first), 1).unwrap();
        let (b, _) = second.claim(&create(&second), 1).unwrap();
        assert_ne!(a.writer_id, b.writer_id);
        assert_eq!(a.writer_id.len(), 32);
        assert_eq!(b.writer_id.len(), 32);
        assert!(matches!(
            first.verify_writer(&b),
            Err(AuthorityError::Fenced { observed_epoch: 1 })
        ));
    }

    #[test]
    fn authority_epoch_checked_increment() {
        let (memory, store) = setup();
        let (_, served) = serving(&store);
        assert!(matches!(
            store.prepare_transfer(&served, 0, &served.record.revision),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.prepare_transfer(&served, 1, &"0".repeat(32)),
            Err(AuthorityError::Invalid)
        ));
        let original = memory.raw(KEY).unwrap();
        let mut malformed: serde_json::Value = serde_json::from_slice(&original).unwrap();
        for (field, value) in [
            ("epoch", serde_json::json!(0)),
            ("schema", serde_json::json!("vlite.writer-authority/2")),
            ("installation_id", serde_json::json!("bad/id")),
            ("scope_id", serde_json::json!("")),
            ("scope_id", serde_json::json!("x".repeat(129))),
            ("lineage", serde_json::json!("0123456789abcdeF")),
            ("revision", serde_json::json!("A".repeat(32))),
            ("writer_id", serde_json::json!("short")),
            ("extra", serde_json::json!(true)),
        ] {
            let mut value_record = malformed.clone();
            value_record[field] = value;
            memory.set_raw(KEY, &serde_json::to_vec(&value_record).unwrap());
            assert!(
                matches!(store.read(), Err(AuthorityError::Invalid)),
                "{field}"
            );
        }
        for field in [
            "manifest_sha256",
            "index_sha256",
            "chain_sha256",
            "set_id",
            "extra",
        ] {
            let mut value_record = malformed.clone();
            value_record["head"][field] = serde_json::json!("invalid");
            memory.set_raw(KEY, &serde_json::to_vec(&value_record).unwrap());
            assert!(
                matches!(store.read(), Err(AuthorityError::Invalid)),
                "{field}"
            );
        }
        malformed["epoch"] = serde_json::json!(u64::MAX);
        malformed["head"]["epoch"] = serde_json::json!(u64::MAX);
        memory.set_raw(KEY, &serde_json::to_vec(&malformed).unwrap());
        let maximum = store.read().unwrap();
        assert!(matches!(
            store.prepare_transfer(&maximum, u64::MAX, &maximum.record.revision),
            Err(AuthorityError::Invalid)
        ));
        assert_eq!(store.read().unwrap(), maximum);
        memory.set_raw(KEY, &original);
        let restored = store.read().unwrap();
        let claim = Claim {
            writer_id: restored.record.writer_id.clone().unwrap(),
            epoch: 1,
            revision: restored.record.revision.clone(),
        };
        assert!(matches!(
            store.advance_head(&claim, &restored, head(1, 9)),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.advance_head(&claim, &restored, head(0, 11)),
            Err(AuthorityError::Invalid)
        ));
        let mut invalid = restored.clone();
        invalid.record.epoch = 0;
        assert!(matches!(
            store.prepare_transfer(&invalid, 0, &invalid.record.revision),
            Err(AuthorityError::Invalid)
        ));
    }

    #[test]
    fn authority_unknown_claim_readback() {
        let (memory, store) = setup();
        let prepared = create(&store);
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.claim(&prepared, 1),
            Err(AuthorityError::Lost)
        ));
        assert_eq!(store.read().unwrap(), prepared);
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let (claim, observed) = store.claim(&prepared, 2).unwrap();
        assert_eq!(store.verify_writer(&claim).unwrap(), observed);

        let prepared = store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let replacement = prepared.record.clone();
        let rival_memory = memory.clone();
        memory.hook(Op::Get, KEY, move || {
            rival_memory.set_raw(KEY, &serde_json::to_vec(&replacement).unwrap());
        });
        assert!(matches!(
            store.claim(&prepared, 3),
            Err(AuthorityError::Lost)
        ));

        let prepared = store.read().unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        memory.fault(Op::Get, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.claim(&prepared, 4),
            Err(AuthorityError::Unresolved)
        ));
    }

    #[test]
    fn authority_missing_does_not_reinitialize() {
        let (memory, store) = setup();
        assert!(matches!(store.read(), Err(AuthorityError::Missing)));
        assert!(memory.names().is_empty());
        let (claim, _) = serving(&store);
        memory.remove(KEY);
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Missing)
        ));
        assert!(memory.names().is_empty());
    }

    #[test]
    fn head_epoch_bump_invalidates_old_etag() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let verified = store.verify_writer(&claim).unwrap();
        let transferred = store
            .prepare_transfer(&served, 1, &served.record.revision)
            .unwrap();
        assert_eq!(transferred.record.epoch, 2);
        assert_eq!(transferred.record.base, served.record.head);
        assert!(transferred.record.head.is_none());
        assert!(transferred.record.writer_id.is_none());
        assert!(transferred.record.claimed_unix_ms.is_none());
        let frozen = memory.raw(KEY).unwrap();
        assert!(matches!(
            store.advance_head(&claim, &verified, head(1, 11)),
            Err(AuthorityError::Fenced { observed_epoch: 2 })
        ));
        assert_eq!(memory.raw(KEY).unwrap(), frozen);
        let again = store
            .prepare_transfer(&transferred, 2, &transferred.record.revision)
            .unwrap();
        assert_eq!(again.record.epoch, 3);
        assert_eq!(again.record.base, transferred.record.base);
        assert!(matches!(
            store.prepare_transfer(&served, 1, &served.record.revision),
            Err(AuthorityError::Lost)
        ));
    }

    /// OD-002 option A item 4: `claimed_unix_ms` is an audit timestamp.
    /// Claim, transfer and fencing are decided by ETag, epoch and revision;
    /// no wall-clock value wins, loses or extends authority.
    #[test]
    fn authority_claim_and_transfer_ignore_wall_clock_time() {
        for now_ms in [0, 1, 42, u64::MAX] {
            let (memory, store) = setup();
            let prepared = create(&store);
            let (claim, claimed) = store.claim(&prepared, now_ms).unwrap();
            assert_eq!(claimed.record.claimed_unix_ms, Some(now_ms));
            for later in [0, now_ms, u64::MAX] {
                assert!(matches!(
                    store.claim(&prepared, later),
                    Err(AuthorityError::Lost)
                ));
            }
            let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
            assert!(matches!(
                store.prepare_transfer(&served, 2, &served.record.revision),
                Err(AuthorityError::Invalid)
            ));
            let transferred = store
                .prepare_transfer(&served, 1, &served.record.revision)
                .unwrap();
            assert!(transferred.record.claimed_unix_ms.is_none());
            assert!(matches!(
                store.verify_writer(&claim),
                Err(AuthorityError::Fenced { observed_epoch: 2 })
            ));
            let frozen = memory.raw(KEY).unwrap();
            assert!(matches!(
                store.prepare_transfer(&served, 1, &served.record.revision),
                Err(AuthorityError::Lost)
            ));
            assert_eq!(memory.raw(KEY).unwrap(), frozen);
            let (next, _) = store.claim(&transferred, 0).unwrap();
            assert_eq!(next.epoch, 2);
            assert!(matches!(
                store.claim(&transferred, u64::MAX),
                Err(AuthorityError::Lost)
            ));
            assert!(matches!(
                store.verify_writer(&claim),
                Err(AuthorityError::Fenced { observed_epoch: 2 })
            ));
        }
    }

    #[test]
    fn head_unknown_commit_requires_exact_reference() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let committed = store.advance_head(&claim, &served, head(1, 11)).unwrap();
        assert_eq!(committed.record.head, Some(head(1, 11)));
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.advance_head(&claim, &committed, head(1, 12)),
            Err(AuthorityError::HeadMoved(current)) if current == committed
        ));
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let mut replacement = committed.record.clone();
        // Even the same revision and writer cannot stand in for the exact head.
        replacement.head = Some(head(1, 99));
        let rival_memory = memory.clone();
        memory.hook(Op::Get, KEY, move || {
            let mut intended: Record =
                serde_json::from_slice(&rival_memory.raw(KEY).unwrap()).unwrap();
            intended.head = replacement.head;
            rival_memory.set_raw(KEY, &serde_json::to_vec(&intended).unwrap());
        });
        assert!(matches!(
            store.advance_head(&claim, &committed, head(1, 12)),
            Err(AuthorityError::HeadMoved(current))
                if current.record.head == Some(head(1, 99))
        ));
        let current = store.read().unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        memory.fault(Op::Get, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.advance_head(&claim, &current, head(1, 100)),
            Err(AuthorityError::Unresolved)
        ));
    }

    #[test]
    fn head_moved_same_writer_is_rebased_not_overwritten() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let advanced = store.advance_head(&claim, &served, head(1, 20)).unwrap();
        let bytes = memory.raw(KEY).unwrap();
        let moved = match store.advance_head(&claim, &served, head(1, 11)) {
            Err(AuthorityError::HeadMoved(current)) => current,
            other => panic!("expected head moved, got {other:?}"),
        };
        assert_eq!(moved, advanced);
        assert_eq!(memory.raw(KEY).unwrap(), bytes);
        assert!(matches!(
            store.advance_head(&claim, &moved, head(1, 11)),
            Err(AuthorityError::Invalid)
        ));
        assert_eq!(
            store
                .advance_head(&claim, &moved, head(1, 21))
                .unwrap()
                .record
                .head,
            Some(head(1, 21))
        );
    }

    #[test]
    fn verify_writer_fences_on_new_epoch() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        store
            .prepare_transfer(&served, 1, &served.record.revision)
            .unwrap();
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Fenced { observed_epoch: 2 })
        ));
        memory.fault(Op::Get, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Unavailable)
        ));
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Unavailable)
        ));
    }

    #[test]
    fn serving_requires_head_of_same_epoch() {
        let (_, store) = setup();
        let mut record = create(&store).record;
        record.phase = Phase::Serving;
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.writer_id = Some("1".repeat(32));
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.head = Some(head(2, 1));
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.head = Some(head(1, 1));
        assert!(record.validate().is_ok());
        record.base = Some(head(1, 0));
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.epoch = 2;
        record.head = Some(head(2, 1));
        assert!(record.validate().is_ok());
        record.base = Some(head(0, 0));
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.base = None;
        record.phase = Phase::Recovering;
        assert!(matches!(record.validate(), Err(AuthorityError::Invalid)));
        record.head = None;
        assert!(record.validate().is_ok());
        record.writer_id = None;
        assert!(record.validate().is_ok());
    }

    #[test]
    fn authority_create_and_transfer_unknown_outcomes() {
        let (memory, store) = setup();
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.create("installation", "scope", "0123456789abcdef"),
            Err(AuthorityError::Unresolved)
        ));
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let prepared = create(&store);
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let transferred = store
            .prepare_transfer(&prepared, 1, &prepared.record.revision)
            .unwrap();
        assert_eq!(transferred.record.epoch, 2);
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.prepare_transfer(&transferred, 2, &transferred.record.revision),
            Err(AuthorityError::Lost)
        ));
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        memory.fault(Op::Get, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.prepare_transfer(&transferred, 2, &transferred.record.revision),
            Err(AuthorityError::Unresolved)
        ));
    }

    #[test]
    fn authority_reads_are_bounded_and_errors_are_sanitized() {
        let (memory, store) = setup();
        memory.set_raw(KEY, &vec![b' '; MAX_AUTHORITY_BYTES as usize + 1]);
        assert!(matches!(store.read(), Err(AuthorityError::Invalid)));
        memory.set_raw(KEY, b"not-json");
        assert!(matches!(store.read(), Err(AuthorityError::Invalid)));
        let prepared = {
            memory.remove(KEY);
            create(&store)
        };
        for fault in [Fault::Before, Fault::Refuse] {
            memory.fault(Op::Get, KEY, fault, 0, 1);
            assert!(matches!(store.read(), Err(AuthorityError::Unavailable)));
        }
        memory.fault(Op::Put, KEY, Fault::Refuse, 0, 1);
        assert!(matches!(
            store.claim(&prepared, 1),
            Err(AuthorityError::Unavailable)
        ));
        for (error, status, code) in [
            (
                AuthorityError::Missing,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_missing",
            ),
            (
                AuthorityError::Exists,
                StatusCode::CONFLICT,
                "writer_authority_exists",
            ),
            (
                AuthorityError::Lost,
                StatusCode::CONFLICT,
                "writer_authority_conflict",
            ),
            (
                AuthorityError::Fenced { observed_epoch: 2 },
                StatusCode::CONFLICT,
                "writer_fenced",
            ),
            (
                AuthorityError::HeadMoved(prepared),
                StatusCode::CONFLICT,
                "writer_authority_conflict",
            ),
            (
                AuthorityError::Unavailable,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
            ),
            (
                AuthorityError::Unresolved,
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unresolved",
            ),
            (
                AuthorityError::Invalid,
                StatusCode::BAD_GATEWAY,
                "writer_authority_invalid",
            ),
        ] {
            let api = ApiError::from(error);
            assert_eq!(api.status, status);
            assert_eq!(api.code, code);
            assert!(!api.message.contains("injected"));
            assert!(!api.message.contains(&store.read().unwrap().etag));
        }
    }

    /// S1 (DD-009 property P): an old head advance that lands between a
    /// transfer's read and its CAS defeats that transfer. Retried from a
    /// fresh read, the transfer freezes exactly the head the old writer
    /// committed, and the old writer is fenced from then on.
    #[test]
    fn head_committed_before_transfer_cas_is_frozen_into_base() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let stale = store.read().unwrap();
        assert_eq!(stale, served);
        let advanced = store.advance_head(&claim, &served, head(1, 11)).unwrap();
        let bytes = memory.raw(KEY).unwrap();
        assert!(matches!(
            store.prepare_transfer(&stale, 1, &stale.record.revision),
            Err(AuthorityError::Lost)
        ));
        assert_eq!(memory.raw(KEY).unwrap(), bytes);
        let fresh = store.read().unwrap();
        assert_eq!(fresh, advanced);
        assert!(matches!(
            store.prepare_transfer(&fresh, 1, &stale.record.revision),
            Err(AuthorityError::Invalid)
        ));
        let transferred = store
            .prepare_transfer(&fresh, 1, &fresh.record.revision)
            .unwrap();
        assert_eq!(transferred.record.base, Some(head(1, 11)));
        let frozen = memory.raw(KEY).unwrap();
        assert!(matches!(
            store.advance_head(&claim, &advanced, head(1, 12)),
            Err(AuthorityError::Fenced { observed_epoch: 2 })
        ));
        assert_eq!(memory.raw(KEY).unwrap(), frozen);
    }

    /// S1: the barrier retires the observed journal version (the authority
    /// ETag) without changing epoch, revision, writer or head. It is not the
    /// tenant reservation generation and not a route snapshot; those are
    /// separate counters (see the barrier tests in
    /// `tenant_provisioning::guard`). A writer holding a pre-barrier
    /// observation cannot advance from it, and must rebase on a fresh read.
    #[test]
    fn barrier_retires_head_observation_without_changing_record() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let bytes = memory.raw(KEY).unwrap();
        let barriered = store.barrier().unwrap().unwrap();
        assert_eq!(barriered.record, served.record);
        assert_ne!(barriered.etag, served.etag);
        assert_eq!(memory.raw(KEY).unwrap(), bytes);
        assert!(matches!(
            store.advance_head(&claim, &served, head(1, 11)),
            Err(AuthorityError::HeadMoved(current)) if current == barriered
        ));
        assert!(matches!(
            store.prepare_transfer(&served, 1, &served.record.revision),
            Err(AuthorityError::Lost)
        ));
        assert_eq!(memory.raw(KEY).unwrap(), bytes);
        assert_eq!(store.verify_writer(&claim).unwrap(), barriered);
        assert_eq!(
            store
                .advance_head(&claim, &barriered, head(1, 11))
                .unwrap()
                .record
                .head,
            Some(head(1, 11))
        );
    }

    /// S1 negative boundary, outside property P (DD-009 decision 2a): a
    /// principal holding raw or retained store credentials can roll the
    /// record back past a transfer, and the authority then accepts the
    /// fenced writer again. ETag, epoch and revision fence only writers that
    /// run this protocol; they are not a resource-side fence, so
    /// `actuator_fence_unproven` stays closed.
    #[test]
    fn raw_rollback_by_retained_credentials_is_outside_property_p() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let old = memory.raw(KEY).unwrap();
        store
            .prepare_transfer(&served, 1, &served.record.revision)
            .unwrap();
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Fenced { observed_epoch: 2 })
        ));
        memory.set_raw(KEY, &old);
        let readmitted = store.verify_writer(&claim).unwrap();
        assert_eq!(readmitted.record, served.record);
        assert_ne!(readmitted.etag, served.etag);
    }

    /// DD-009 CR-S5-1: a profile is written only by `create_profiled`, at
    /// E=1, and every transition keeps it, the transfer included, so none
    /// of them can turn a managed target into a legacy one.
    #[test]
    fn a_profile_is_written_at_creation_and_every_transition_keeps_it() {
        let (memory, store) = setup();
        let profile = Some(WriterProfile::DisposableV1);
        let created = store
            .create_profiled("installation", "scope", "0123456789abcdef", profile)
            .unwrap();
        let raw = String::from_utf8(memory.raw(KEY).unwrap()).unwrap();
        assert!(raw.contains(r#""writer_profile":"disposable-v1""#), "{raw}");
        let kept = |step: &str, observed: &Observed| {
            assert_eq!(observed.record.writer_profile, profile, "{step}");
            assert_eq!(store.read().unwrap(), *observed, "{step}");
        };
        kept("create", &created);
        let (claim, claimed) = store.claim(&created, 42).unwrap();
        kept("claim", &claimed);
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        kept("head", &served);
        let retired = store.barrier().unwrap().unwrap();
        kept("barrier", &retired);
        let transferred = store
            .prepare_transfer(&retired, 1, &retired.record.revision)
            .unwrap();
        kept("transfer", &transferred);
        let (claim, claimed) = store.claim(&transferred, 43).unwrap();
        kept("claim at E+1", &claimed);
        let served = store.advance_head(&claim, &claimed, head(2, 11)).unwrap();
        kept("head at E+1", &served);
    }

    /// DD-009 CR-S5-1: a legacy record has one encoding, the field absent,
    /// so a record written before the field existed keeps its bytes. A
    /// present profile must name a known one: `null`, an explicit legacy
    /// value or an unknown profile makes the record invalid.
    #[test]
    fn a_legacy_record_has_one_encoding() {
        let (memory, store) = setup();
        assert_eq!(create(&store).record.writer_profile, None);
        let bytes = memory.raw(KEY).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(!text.contains("writer_profile"), "{text}");
        let parsed: Record = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(serde_json::to_vec(&parsed).unwrap(), bytes);
        // The profile read, or whether the record was refused as invalid.
        let with = |value: &str| {
            let edited = format!(
                "{},\"writer_profile\":{value}}}",
                text.strip_suffix('}').unwrap()
            );
            memory.set_raw(KEY, edited.as_bytes());
            store
                .read()
                .map(|observed| observed.record.writer_profile)
                .map_err(|error| matches!(error, AuthorityError::Invalid))
        };
        for value in [
            "null",
            r#""legacy""#,
            r#""disposable-v2""#,
            r#""DisposableV1""#,
            "1",
        ] {
            assert_eq!(with(value), Err(true), "{value}");
        }
        assert_eq!(
            with(r#""disposable-v1""#),
            Ok(Some(WriterProfile::DisposableV1))
        );
    }

    /// The authority record exactly as binaries before CR-S5-1 parse it.
    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct PreChange {
        schema: String,
        installation_id: String,
        scope_id: String,
        lineage: String,
        writer_id: Option<String>,
        epoch: u64,
        revision: String,
        phase: Phase,
        base: Option<HeadRef>,
        head: Option<HeadRef>,
        claimed_unix_ms: Option<u64>,
    }

    /// DD-009 CR-S5-1: legacy bytes are pinned (golden), and a binary that
    /// predates the field still reads a legacy record but refuses a marked
    /// one, so version skew fails closed.
    #[test]
    fn legacy_bytes_are_golden_and_an_older_binary_refuses_a_marked_record() {
        const GOLDEN: &str = r#"{"schema":"vlite.writer-authority/1","installation_id":"installation","scope_id":"scope","lineage":"0123456789abcdef","writer_id":null,"epoch":1,"revision":"0123456789abcdef0123456789abcdef","phase":"recovering","base":null,"head":null,"claimed_unix_ms":null}"#;
        let record: Record = serde_json::from_str(GOLDEN).unwrap();
        assert_eq!(record.writer_profile, None);
        assert_eq!(serde_json::to_string(&record).unwrap(), GOLDEN);
        serde_json::from_str::<PreChange>(GOLDEN).unwrap();
        let (memory, store) = setup();
        create(&store);
        serde_json::from_slice::<PreChange>(&memory.raw(KEY).unwrap()).unwrap();
        let (memory, store) = setup();
        store
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        let error = serde_json::from_slice::<PreChange>(&memory.raw(KEY).unwrap()).unwrap_err();
        assert!(
            error.to_string().contains("unknown field `writer_profile`"),
            "{error}"
        );
    }

    /// The transfer successor of `current`, with revision `d…d`.
    fn successor(current: &Observed) -> Record {
        let mut record = current.record.clone();
        record.epoch += 1;
        record.base = record.head.take().or(record.base);
        record.writer_id = None;
        record.phase = Phase::Recovering;
        record.claimed_unix_ms = None;
        record.revision = "d".repeat(32);
        record
    }

    /// DD-009 decision 23: `transfer_exact` is T with the caller's revision
    /// (phase two digests it, so its history can recognise its own T). It
    /// writes only the exact transfer successor of the version it is
    /// conditioned on: E+1, the head (or else the base) as the base, no
    /// writer, `Recovering`, no claim time, and the same identity and
    /// writer profile. Any other record is refused before any write, even a
    /// valid one. A lost race is `Lost`. An unknown outcome counts only on
    /// an exact readback; read back unchanged it is `Unresolved` (the
    /// request may yet land, and here does), and `Lost` once another
    /// version replaced the one it is conditioned on.
    #[test]
    fn transfer_exact_writes_only_the_exact_successor() {
        for profile in [None, Some(WriterProfile::DisposableV1)] {
            let (memory, store) = setup();
            let prepared = store
                .create_profiled("installation", "scope", "0123456789abcdef", profile)
                .unwrap();
            let (claim, claimed) = store.claim(&prepared, 42).unwrap();
            let current = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
            let good = successor(&current);
            good.validate().unwrap();
            let before = memory.raw(KEY).unwrap();
            type Change = fn(&mut Record);
            let rows: [(&str, Change); 10] = [
                ("epoch + 2", |r| r.epoch += 1),
                ("no base", |r| r.base = None),
                ("another base", |r| r.base = Some(head(1, 9))),
                ("a writer", |r| r.writer_id = Some("a".repeat(32))),
                ("a claim time", |r| r.claimed_unix_ms = Some(1)),
                ("another installation", |r| {
                    r.installation_id = "other".into()
                }),
                ("another scope", |r| r.scope_id = "other".into()),
                ("another lineage", |r| r.lineage = "fedcba9876543210".into()),
                ("another profile", |r| {
                    r.writer_profile = match r.writer_profile {
                        None => Some(WriterProfile::DisposableV1),
                        Some(_) => None,
                    }
                }),
                ("an invalid revision", |r| r.revision = "x".into()),
            ];
            for (name, change) in rows {
                let mut candidate = good.clone();
                change(&mut candidate);
                assert!(
                    matches!(
                        store.transfer_exact(&current, &candidate),
                        Err(AuthorityError::Invalid)
                    ),
                    "{name}"
                );
                assert_eq!(memory.raw(KEY).unwrap(), before, "{name}: written");
            }
            assert!(matches!(
                store.transfer_exact(&claimed, &successor(&claimed)),
                Err(AuthorityError::Lost)
            ));
            assert_eq!(memory.raw(KEY).unwrap(), before);
            let landed = store.transfer_exact(&current, &good).unwrap();
            assert_eq!(landed.record, good);
            assert_eq!(store.read().unwrap(), landed);
            assert_eq!(landed.record.writer_profile, profile);
        }
        // An unknown outcome: landed bytes count.
        let (memory, store) = setup();
        let (_, current) = serving(&store);
        let good = successor(&current);
        memory.fault(Op::Put, "authority.json", Fault::After, 0, 1);
        assert_eq!(store.transfer_exact(&current, &good).unwrap().record, good);
        // Review 69104bc4 F4, delayed completion: not landed when read
        // back, and the version T is conditioned on is still current, so the
        // request may yet land (`Unresolved`, never `Lost`). Here the
        // pending request lands after the readback.
        let (memory, store) = setup();
        let (_, current) = serving(&store);
        let good = successor(&current);
        memory.fault(Op::Put, "authority.json", Fault::Before, 0, 1);
        assert!(matches!(
            store.transfer_exact(&current, &good),
            Err(AuthorityError::Unresolved)
        ));
        assert_eq!(store.read().unwrap(), current, "not landed yet");
        let pending = AuthorityStore::encode(&good).unwrap();
        memory
            .put(KEY, &pending, Cond::Match(&current.etag))
            .unwrap();
        assert_eq!(store.read().unwrap().record, good, "it landed late");
        // Another version replaced it before the readback (the old writer
        // advanced its head): the request can no longer land, so `Lost`.
        let (memory, store) = setup();
        let (claim, current) = serving(&store);
        let good = successor(&current);
        memory.fault(Op::Put, "authority.json", Fault::Before, 0, 1);
        let (writer, served) = (store.clone(), current.clone());
        memory.hook(Op::Get, "authority.json", move || {
            writer.advance_head(&claim, &served, head(1, 11)).unwrap();
        });
        assert!(matches!(
            store.transfer_exact(&current, &good),
            Err(AuthorityError::Lost)
        ));
        let pending = AuthorityStore::encode(&good).unwrap();
        assert!(matches!(
            memory.put(KEY, &pending, Cond::Match(&current.etag)),
            Err(StoreError::Conflict)
        ));
        assert_eq!(store.read().unwrap().record.head, Some(head(1, 11)));
    }

    const OP: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn planned_cut_requires_full_matching_image_and_survives_claim_until_reverified() {
        let (_, store) = setup();
        let (claim, serving) = serving(&store);
        let request = store.request_cut(&serving, OP).unwrap();
        assert!(request.record.sealed_cut().is_none());
        assert!(
            store
                .seal_cut(&request, &claim, OP, &"c".repeat(64), 123, 10)
                .is_err()
        );
        assert!(
            store
                .maintenance_freeze(&request, 1, &request.record.revision, OP)
                .is_err()
        );
        let mut full = head(1, 10);
        full.index_sha256 = None;
        let published = store.advance_head(&claim, &request, full.clone()).unwrap();
        for (op, digest, length, sequence) in [
            ("0123456789abcdef0123456789abcdee", "c", 123, 10),
            (OP, "a", 123, 10),
            (OP, "c", 0, 10),
            (OP, "c", 123, 11),
        ] {
            assert!(
                store
                    .seal_cut(&published, &claim, op, &digest.repeat(64), length, sequence)
                    .is_err()
            );
            assert_eq!(store.read().unwrap(), published);
        }
        let frozen = store
            .seal_cut(&published, &claim, OP, &"c".repeat(64), 123, 10)
            .unwrap();
        assert_eq!(frozen.record.base.as_ref(), Some(&full));
        let cut = frozen.record.sealed_cut().unwrap();
        assert_eq!(cut.head, full);
        assert_eq!(cut.writer_id, claim.writer_id);
        assert!(store.verify_writer(&claim).is_err());
        let mut altered = frozen.record.clone();
        altered.base.as_mut().unwrap().manifest_sha256 = "0".repeat(64);
        assert!(altered.validate().is_err());
        let sha = "d".repeat(64);
        assert!(
            store
                .maintenance_ready(&frozen, OP, 11, &sha, MaintenanceOutcome::Compacted)
                .is_err()
        );
        let ready = store
            .maintenance_ready(&frozen, OP, 10, &sha, MaintenanceOutcome::Compacted)
            .unwrap();
        assert_eq!(ready.record.sealed_cut().unwrap(), cut);
        let (next, claimed) = store.claim_maintenance(&ready, OP, 81).unwrap();
        assert_eq!(claimed.record.sealed_cut().unwrap(), cut);
        assert!(store.retire_cut(&claimed, &next, &sha, 10).is_err());
        let mut new_head = head(2, 10);
        new_head.index_sha256 = None;
        new_head.set_id = "20261118T000000Z-abcd0123456789ef".into();
        assert!(
            store
                .advance_head(&next, &claimed, new_head.clone())
                .is_err()
        );
        new_head.chain_sha256 = sha.clone();
        let baseline = store.advance_head(&next, &claimed, new_head).unwrap();
        assert_eq!(baseline.record.sealed_cut().unwrap(), cut);
        assert!(store.retire_cut(&baseline, &claim, &sha, 10).is_err());
        assert!(store.retire_cut(&baseline, &next, &sha, 11).is_err());
        let retired = store.retire_cut(&baseline, &next, &sha, 10).unwrap();
        assert!(retired.record.planned.is_none());
        assert_eq!(store.verify_writer(&next).unwrap(), retired);
    }

    #[test]
    fn planned_wire_is_strict_and_ambiguous_cuts_require_exact_readback() {
        let (memory, store) = setup();
        let (claim, served) = serving(&store);
        let mut plain = serde_json::to_value(&served.record).unwrap();
        assert!(plain.get("planned").is_none());
        plain["planned"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Record>(plain).is_err());
        let mut full = head(1, 10);
        full.index_sha256 = None;
        let current = store.advance_head(&claim, &served, full).unwrap();
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let request = store.request_cut(&current, OP).unwrap();
        assert_eq!(store.read().unwrap(), request);
        let digest = "c".repeat(64);
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.seal_cut(&request, &claim, OP, &digest, 123, 10),
            Err(AuthorityError::Unresolved)
        ));
        assert_eq!(store.read().unwrap(), request);
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let frozen = store
            .seal_cut(&request, &claim, OP, &digest, 123, 10)
            .unwrap();
        assert_eq!(store.read().unwrap(), frozen);
        for (field, value) in [
            ("successor_sha256", serde_json::Value::Null),
            ("extra", serde_json::json!(true)),
            ("state", serde_json::json!("other")),
        ] {
            let mut bad = serde_json::to_value(&frozen.record).unwrap();
            bad["planned"][field] = value;
            memory.set_raw(KEY, &serde_json::to_vec(&bad).unwrap());
            assert!(
                matches!(store.read(), Err(AuthorityError::Invalid)),
                "{field}"
            );
        }
    }

    #[test]
    fn cancellation_cannot_overwrite_a_racing_request_or_claim_ambiguous_success() {
        for unknown in [false, true] {
            let (memory, store) = setup();
            let (_, current) = serving(&store);
            let rival = store.clone();
            let prior = current.clone();
            if unknown {
                memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
            }
            memory.hook(if unknown { Op::Get } else { Op::Put }, KEY, move || {
                rival.request_cut(&prior, OP).unwrap();
            });
            let result = store.cancel_unconfirmed_cut(&current, &current.record.revision);
            if unknown {
                assert!(matches!(result, Err(AuthorityError::Unresolved)));
            } else {
                assert!(matches!(result, Err(AuthorityError::Lost)));
            }
            let winner = store.read().unwrap();
            assert_eq!(winner.record.planned.as_ref().unwrap().operation_id(), OP);
            assert!(store.cancel_cut(&winner, &"e".repeat(32)).is_err());
            assert_eq!(store.read().unwrap(), winner);
        }
    }

    #[test]
    fn planned_cut_cancellation_retires_a_delayed_freeze_and_discard_invalidates_the_cut() {
        let (_, store) = setup();
        let (claim, serving) = serving(&store);
        let mut full = head(1, 10);
        full.index_sha256 = None;
        let current = store.advance_head(&claim, &serving, full).unwrap();
        let request = store.request_cut(&current, OP).unwrap();
        let cancelled = store.cancel_cut(&request, OP).unwrap();
        assert!(
            store
                .seal_cut(&request, &claim, OP, &"c".repeat(64), 123, 10)
                .is_err()
        );
        assert_eq!(store.read().unwrap(), cancelled);
        let request = store.request_cut(&cancelled, OP).unwrap();
        let frozen = store
            .seal_cut(&request, &claim, OP, &"c".repeat(64), 123, 10)
            .unwrap();
        assert!(store.cancel_cut(&frozen, OP).is_err());
        let discarded = store.maintenance_discard(&frozen, OP).unwrap();
        assert!(discarded.record.planned.is_none());
        assert!(discarded.record.sealed_cut().is_none());
    }

    fn frozen(store: &AuthorityStore) -> (Claim, Observed) {
        let (claim, served) = serving(store);
        let frozen = store
            .maintenance_freeze(&served, 1, &served.record.revision, OP)
            .unwrap();
        (claim, frozen)
    }

    #[test]
    fn maintenance_freeze_fences_the_writer_and_blocks_every_claim() {
        let (_, store) = setup();
        let (claim, frozen) = frozen(&store);
        assert_eq!(frozen.record.epoch, 2);
        assert_eq!(frozen.record.base, Some(head(1, 10)));
        assert!(frozen.record.head.is_none() && frozen.record.writer_id.is_none());
        assert_eq!(frozen.record.phase, Phase::Recovering);
        assert_eq!(store.read().unwrap(), frozen);
        assert!(matches!(
            store.verify_writer(&claim),
            Err(AuthorityError::Fenced { observed_epoch: 2 })
        ));
        assert!(matches!(
            store.claim(&frozen, 1),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.claim_maintenance(&frozen, OP, 1),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.prepare_transfer(&frozen, 2, &frozen.record.revision),
            Err(AuthorityError::Invalid)
        ));
        let mut successor = frozen.record.clone();
        successor.epoch = 3;
        successor.revision = "f".repeat(32);
        assert!(matches!(
            store.transfer_exact(&frozen, &successor),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.maintenance_freeze(&frozen, 2, &frozen.record.revision, OP),
            Err(AuthorityError::Invalid)
        ));
        assert_eq!(store.read().unwrap(), frozen);
    }

    #[test]
    fn maintenance_ready_claim_is_single_use_and_clears_the_handoff() {
        let (memory, store) = setup();
        let (_, frozen) = frozen(&store);
        let sha = "d".repeat(64);
        assert!(matches!(
            store.maintenance_ready(
                &frozen,
                &"9".repeat(32),
                10,
                &sha,
                MaintenanceOutcome::Compacted
            ),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.maintenance_ready(&frozen, OP, 9, &sha, MaintenanceOutcome::Compacted),
            Err(AuthorityError::Unavailable | AuthorityError::Invalid)
        ));
        let ready = store
            .maintenance_ready(&frozen, OP, 10, &sha, MaintenanceOutcome::Compacted)
            .unwrap();
        assert_eq!(ready.record.epoch, 2);
        let again = store
            .maintenance_ready(&ready, OP, 10, &sha, MaintenanceOutcome::Compacted)
            .unwrap();
        assert_eq!(again, ready);
        assert!(matches!(
            store.claim(&ready, 1),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(
            store.claim_maintenance(&ready, &"9".repeat(32), 1),
            Err(AuthorityError::Invalid)
        ));
        let (claim, claimed) = store.claim_maintenance(&ready, OP, 7).unwrap();
        assert!(claimed.record.maintenance.is_none());
        assert_eq!(claim.epoch, 2);
        assert!(
            !String::from_utf8(memory.raw(KEY).unwrap())
                .unwrap()
                .contains("maintenance")
        );
        assert!(matches!(
            store.claim_maintenance(&ready, OP, 8),
            Err(AuthorityError::Lost)
        ));
        assert_eq!(store.verify_writer(&claim).unwrap(), claimed);
    }

    #[test]
    fn maintenance_ready_can_switch_to_the_original_before_any_claim() {
        let (_, store) = setup();
        let (_, frozen) = frozen(&store);
        let ready = store
            .maintenance_ready(
                &frozen,
                OP,
                12,
                &"d".repeat(64),
                MaintenanceOutcome::Compacted,
            )
            .unwrap();
        let original = store
            .maintenance_ready(
                &ready,
                OP,
                12,
                &"e".repeat(64),
                MaintenanceOutcome::Original,
            )
            .unwrap();
        let m = original.record.maintenance.unwrap();
        assert_eq!(m.outcome, Some(MaintenanceOutcome::Original));
        assert_eq!(m.database_sha256.as_deref(), Some("e".repeat(64).as_str()));
    }

    #[test]
    fn maintenance_discard_bumps_the_epoch_and_restores_the_base_path() {
        let (_, store) = setup();
        let (_, frozen) = frozen(&store);
        assert!(matches!(
            store.maintenance_discard(&frozen, &"9".repeat(32)),
            Err(AuthorityError::Invalid)
        ));
        let discarded = store.maintenance_discard(&frozen, OP).unwrap();
        assert_eq!(discarded.record.epoch, 3);
        assert!(discarded.record.maintenance.is_none());
        assert_eq!(discarded.record.base, Some(head(1, 10)));
        store.claim(&discarded, 1).unwrap();
    }

    #[test]
    fn maintenance_unknown_outcomes_resolve_by_exact_readback() {
        let (memory, store) = setup();
        let (_, served) = serving(&store);
        memory.fault(Op::Put, KEY, Fault::After, 0, 1);
        let frozen = store
            .maintenance_freeze(&served, 1, &served.record.revision, OP)
            .unwrap();
        assert_eq!(store.read().unwrap(), frozen);
        memory.fault(Op::Put, KEY, Fault::Before, 0, 1);
        assert!(matches!(
            store.maintenance_ready(
                &frozen,
                OP,
                10,
                &"d".repeat(64),
                MaintenanceOutcome::Original
            ),
            Err(AuthorityError::Unresolved)
        ));
        assert_eq!(store.read().unwrap(), frozen);
    }

    #[test]
    fn maintenance_field_is_strict() {
        let (memory, store) = setup();
        let (_, frozen) = frozen(&store);
        let good: serde_json::Value = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
        assert_eq!(good["maintenance"]["state"], "frozen");
        for (pointer, value) in [
            ("maintenance", serde_json::Value::Null),
            ("maintenance/operation_id", serde_json::json!("ABC")),
            ("maintenance/state", serde_json::json!("done")),
            ("maintenance/extra", serde_json::json!(1)),
            ("maintenance/sequence", serde_json::json!(10)),
            ("writer_id", serde_json::json!("f".repeat(32))),
        ] {
            let mut bad = good.clone();
            let (parent, leaf) = pointer.rsplit_once('/').unwrap_or(("", pointer));
            let target = if parent.is_empty() {
                &mut bad
            } else {
                &mut bad[parent]
            };
            target[leaf] = value;
            memory.set_raw(KEY, &serde_json::to_vec(&bad).unwrap());
            assert!(
                matches!(store.read(), Err(AuthorityError::Invalid)),
                "{pointer}"
            );
        }
        let mut stale = good.clone();
        stale["maintenance"] = serde_json::json!({
            "operation_id": OP, "state": "ready", "sequence": 9,
            "database_sha256": "d".repeat(64), "outcome": "compacted"});
        memory.set_raw(KEY, &serde_json::to_vec(&stale).unwrap());
        assert!(
            matches!(store.read(), Err(AuthorityError::Invalid)),
            "below base"
        );
        memory.set_raw(KEY, &serde_json::to_vec(&good).unwrap());
        assert_eq!(store.read().unwrap().record, frozen.record);
    }

    #[test]
    fn maintenance_refuses_disposable_targets() {
        let (_, store) = setup();
        let created = store
            .create_profiled(
                "installation",
                "scope",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
            )
            .unwrap();
        assert!(matches!(
            store.maintenance_freeze(&created, 1, &created.record.revision, OP),
            Err(AuthorityError::Invalid)
        ));
    }

    const BOUND: &str = "00112233445566778899aabbccddeeff";
    const REBOUND: &str = "ffeeddccbbaa99887766554433221100";

    fn create_bound(store: &AuthorityStore, binding: Option<&str>) -> Observed {
        store
            .create_bound("installation", "scope", "0123456789abcdef", None, binding)
            .unwrap()
    }

    #[test]
    fn binding_is_strict_on_the_wire_and_absent_keeps_legacy_bytes() {
        let (memory, store) = setup();
        let legacy = create(&store);
        let plain = serde_json::to_value(&legacy.record).unwrap();
        assert!(plain.get("binding").is_none());
        assert!(
            !String::from_utf8(memory.raw(KEY).unwrap())
                .unwrap()
                .contains("binding")
        );
        let mut bound = plain.clone();
        bound["binding"] = serde_json::json!(BOUND);
        let decoded: Record = serde_json::from_value(bound).unwrap();
        assert_eq!(decoded.binding.as_deref(), Some(BOUND));
        decoded.validate().unwrap();
        for bad in [
            serde_json::Value::Null,
            serde_json::json!(""),
            serde_json::json!(BOUND.to_uppercase()),
            serde_json::json!(&BOUND[1..]),
            serde_json::json!(format!("{BOUND}0")),
            serde_json::json!(BOUND.replace('0', "g")),
            serde_json::json!(7),
        ] {
            let mut wire = plain.clone();
            wire["binding"] = bad.clone();
            let refused = serde_json::from_value::<Record>(wire)
                .map_err(|_| ())
                .and_then(|record| record.validate().map_err(|_| ()));
            assert!(refused.is_err(), "{bad}");
        }
        let (_, other) = setup();
        for bad in ["", "0011", &BOUND.to_uppercase()] {
            assert!(matches!(
                other.create_bound("i", "s", "0123456789abcdef", None, Some(bad)),
                Err(AuthorityError::Invalid)
            ));
        }
        assert!(matches!(
            other.create_bound(
                "i",
                "s",
                "0123456789abcdef",
                Some(WriterProfile::DisposableV1),
                Some(BOUND)
            ),
            Err(AuthorityError::Invalid)
        ));
        assert!(matches!(other.read(), Err(AuthorityError::Missing)));
    }

    #[test]
    fn a_claim_requires_the_exact_binding_before_any_write() {
        for (recorded, presented, ok) in [
            (None, None, true),
            (Some(BOUND), Some(BOUND), true),
            (Some(BOUND), None, false),
            (None, Some(BOUND), false),
            (Some(BOUND), Some(REBOUND), false),
        ] {
            let (memory, store) = setup();
            let prepared = create_bound(&store, recorded);
            let before = memory.raw(KEY);
            let claimed = store.claim_bound(&prepared, presented, 1);
            if ok {
                let (_, claimed) = claimed.unwrap();
                assert_eq!(claimed.record.binding.as_deref(), recorded);
            } else {
                assert!(matches!(claimed, Err(AuthorityError::Invalid)));
                assert_eq!(memory.raw(KEY), before, "{recorded:?} {presented:?}");
            }
        }
        // The legacy claim is the unbound one.
        let (_, store) = setup();
        let bound = create_bound(&store, Some(BOUND));
        assert!(matches!(
            store.claim(&bound, 1),
            Err(AuthorityError::Invalid)
        ));
    }

    #[test]
    fn a_transfer_replaces_a_binding_only_with_a_fresh_one() {
        let (memory, store) = setup();
        let prepared = create_bound(&store, Some(BOUND));
        let (claim, claimed) = store.claim_bound(&prepared, Some(BOUND), 1).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        let (epoch, revision) = (served.record.epoch, served.record.revision.clone());
        let before = memory.raw(KEY);
        for refused in [
            store.prepare_transfer(&served, epoch, &revision),
            store.prepare_transfer_rebinding(&served, epoch, &revision, None),
            store.prepare_transfer_rebinding(&served, epoch, &revision, Some(BOUND)),
            store.prepare_transfer_rebinding(&served, epoch, &revision, Some("00")),
            store.prepare_transfer_proven(&served, epoch, &revision, None),
            store.transfer_exact(&served, &successor(&served)),
        ] {
            assert!(matches!(refused, Err(AuthorityError::Invalid)));
        }
        assert_eq!(memory.raw(KEY), before);
        let moved = store
            .prepare_transfer_rebinding(&served, epoch, &revision, Some(REBOUND))
            .unwrap();
        assert_eq!(moved.record.binding.as_deref(), Some(REBOUND));
        assert_eq!(moved.record.epoch, 2);
        // A stale revision of the old template cannot consume it.
        assert!(matches!(
            store.claim_bound(&moved, Some(BOUND), 2),
            Err(AuthorityError::Invalid)
        ));
        assert_eq!(store.read().unwrap(), moved);
        // A binding replaced after a writer prepared loses the claim's CAS.
        let (_, unbound) = setup();
        let legacy = create(&unbound);
        let bound = unbound
            .prepare_transfer_rebinding(&legacy, 1, &legacy.record.revision, Some(BOUND))
            .unwrap();
        assert_eq!(bound.record.binding.as_deref(), Some(BOUND));
        assert!(matches!(
            unbound.claim_bound(&legacy, None, 3),
            Err(AuthorityError::Lost)
        ));
        let (_, claimed) = store.claim_bound(&moved, Some(REBOUND), 3).unwrap();
        assert_eq!(claimed.record.binding.as_deref(), Some(REBOUND));
    }

    #[test]
    fn maintenance_and_planned_cuts_keep_the_binding() {
        let (_, store) = setup();
        let prepared = create_bound(&store, Some(BOUND));
        let (claim, claimed) = store.claim_bound(&prepared, Some(BOUND), 1).unwrap();
        let served = store.advance_head(&claim, &claimed, head(1, 10)).unwrap();
        let frozen = store
            .maintenance_freeze(&served, 1, &served.record.revision, OP)
            .unwrap();
        let refrozen = store.maintenance_refreeze(&frozen, OP).unwrap();
        let sha = "d".repeat(64);
        let ready = store
            .maintenance_ready(&refrozen, OP, 10, &sha, MaintenanceOutcome::Original)
            .unwrap();
        for step in [&frozen, &refrozen, &ready] {
            assert_eq!(step.record.binding.as_deref(), Some(BOUND));
        }
        for wrong in [None, Some(REBOUND)] {
            assert!(matches!(
                store.claim_maintenance_bound(&ready, OP, wrong, 2),
                Err(AuthorityError::Invalid)
            ));
        }
        assert!(matches!(
            store.claim_maintenance(&ready, OP, 2),
            Err(AuthorityError::Invalid)
        ));
        assert_eq!(store.read().unwrap(), ready);
        let discarded = store.maintenance_discard(&ready, OP).unwrap();
        assert_eq!(discarded.record.binding.as_deref(), Some(BOUND));

        let (_, store) = setup();
        let prepared = create_bound(&store, Some(BOUND));
        let (claim, claimed) = store.claim_bound(&prepared, Some(BOUND), 1).unwrap();
        let mut full = head(1, 10);
        full.index_sha256 = None;
        let served = store.advance_head(&claim, &claimed, full).unwrap();
        let request = store.request_cut(&served, OP).unwrap();
        let cancelled = store.cancel_cut(&request, OP).unwrap();
        let request = store.request_cut(&cancelled, OP).unwrap();
        let sealed = store
            .seal_cut(&request, &claim, OP, &"c".repeat(64), 123, 10)
            .unwrap();
        let ready = store
            .maintenance_ready(&sealed, OP, 10, &sha, MaintenanceOutcome::Compacted)
            .unwrap();
        for step in [&request, &cancelled, &sealed, &ready] {
            assert_eq!(step.record.binding.as_deref(), Some(BOUND));
        }
        let (_, consumed) = store
            .claim_maintenance_bound(&ready, OP, Some(BOUND), 2)
            .unwrap();
        assert_eq!(consumed.record.binding.as_deref(), Some(BOUND));
        let recovered = store
            .recover_cut_claim(&consumed, OP, &sha, MaintenanceOutcome::Compacted)
            .unwrap();
        assert_eq!(recovered.record.binding.as_deref(), Some(BOUND));
        assert!(store.claim_maintenance(&recovered, OP, 3).is_err());
        let barrier = store.barrier().unwrap().unwrap();
        assert_eq!(barrier.record.binding.as_deref(), Some(BOUND));
    }
}
