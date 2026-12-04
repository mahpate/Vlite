//! ITEM-044 architecture decision (offline, not production qualification):
//! use an independent control host, with durable failover state in the existing
//! operation journal. Its role needs exact-target authority write and ARM read
//! scope, never ARM mutation permission. The operator/other actuator stops the
//! old writer; neither this host nor recovery may reactivate it.
//!
//! A complete stopped-revision inventory is not exclusion evidence. Transfer
//! also needs independent evidence that no principal/platform can admit a new
//! old-writer mutation, plus exact-resource settlement of every prior admission
//! (including delayed effects). Stopping a Job, revoking an identity, a custody
//! ledger seal, and caller flags cannot establish these facts.
//!
//! This extends the manual journal and earlier interleaving model. The adapter
//! seam is private. Its implementations are the test fixture, the DD-009 S5
//! lifecycle wrapper (`failover_lifecycle.rs`) and the decision-23 production
//! adapter over the authority store (`lifecycle::AuthorityAdapter`, which
//! alone reserves, owns and guards nothing). The driver is built in
//! production only by the lifecycle module: by the decision-23 entry point
//! (`lifecycle::transfer`), which `tenant-deployment work` runs for a
//! lifecycle transfer (the lifecycle wrapper over the production adapter,
//! on the production slot port `ControlSlots`, CR-S5-L1), by
//! `lifecycle::stage`, which only reads a transfer's journal, and by
//! `lifecycle::resume::settle` (decision 23(e), slice E), which settles a
//! dispatched T for a resumer and seals only G4's exact `Landed`, over an
//! adapter that reads the authority and checks custody and nothing else.
//! A legacy target still refuses at step 4 there.
//! There is no production actuator, host or ARM permission source, and the
//! manual and automatic failover shortcuts are unchanged.
//! Production guards, routes and qualification gates are unchanged.
//!
//! DD-009 decision 23(b): a managed target's step 4 (its observation carries
//! the `disposable-v1` marker) needs none of the stop, exclusion and
//! prior-operation proofs above. It needs `ManagedEvidence`, minted only from
//! the observation the report describes and the transfer CAS is conditioned
//! on, plus the reservation claim and the lifecycle owner, re-read at every
//! acting step. The marker makes every claimant run the DD-009 protocol, so
//! E+1 fences the old writer whether it runs or not. A legacy target still
//! needs every proof, so its step 4 still refuses in production.
//!
//! OD-002 option A (2): `reserve` also writes a create-only reservation claim
//! (`failover-reservations/<target scope>/<generation>.json`) in the same Blob
//! coordination store, and every later step re-reads it. Absent, unreadable,
//! superseded, foreign or malformed claims refuse; the claim is a fence token
//! for this journal only, not proof that the old writer is excluded.
//!
//! Review F1 linearization: a claim is a separate object, so it cannot by
//! itself retire an authority ETag an older generation already checked.
//! `reserve` therefore takes effect only after an authority barrier (same
//! bytes, new ETag, conditioned on the version read) completes. An older CAS
//! on a pre-barrier ETag then loses with `Conflict`; a CAS that won earlier is
//! ordered before the newer reservation, whose report reads the post-barrier
//! authority, and the older driver's reconcile refuses instead of sealing.
//! Either way the older T is settled read-only by `history` (DD-009 S5 G4),
//! which writes nothing and mints no ticket. If
//! the barrier is missing or unproven, `reserve` refuses and the journal stays
//! `Accepted`; a retry settles the existing claim on exact bytes and repeats
//! the barrier.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::{
    AcceptedOperation, OperationError, OperationJournal, OperationRecord, cancelled_status,
    initial_status, validate_record,
};
use crate::server::{
    authority::{Observed, Phase, Record},
    cloud_backup::{Cond, StoreError},
    failover::{
        self, LossReport,
        api::{
            Acknowledgement, OperationIntent, OperationPhase, Status, TargetBinding,
            TerminalOutcome,
        },
    },
    failover_proof::WriterFenceProof,
};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reservation {
    operation_id: String,
    owner: String,
    tenant: String,
    generation: u64,
    target: TargetBinding,
}

const RESERVATION_SCHEMA: &str = "vlite.failover-reservation/1";
const RESERVATION_SUFFIX: &str = ".json";

/// Create-only claim beside the journal. Its name embeds the fence generation,
/// so a successor generation in the same target directory supersedes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReservationRecord {
    schema: String,
    reservation: Reservation,
}

fn reservation_directory(prefix: &str, reservation: &Reservation) -> Result<String, Error> {
    let target = &reservation.target;
    let scope = digest(&(
        "vlite.failover-reservation-scope/1",
        &target.installation_id,
        &target.scope_id,
        &target.lineage,
        &target.target_id,
        &target.authority_store_id,
        &target.authority_prefix,
    ))?;
    Ok(format!("{prefix}failover-reservations/{scope}/"))
}

fn reservation_name(prefix: &str, reservation: &Reservation) -> Result<String, Error> {
    Ok(format!(
        "{}{:020}{RESERVATION_SUFFIX}",
        reservation_directory(prefix, reservation)?,
        reservation.generation
    ))
}

/// Fails closed unless every claim in the target directory parses and
/// none is newer than `reservation`.
fn not_superseded(journal: &OperationJournal, reservation: &Reservation) -> Result<(), Error> {
    let directory = reservation_directory(&journal.prefix, reservation)?;
    let names = journal
        .store
        .list(&directory)
        .map_err(|error| match error {
            StoreError::NotFound | StoreError::Unknown(_) => Error::Indeterminate,
            _ => Error::Journal(OperationError::Unavailable),
        })?;
    for name in names {
        let generation = name
            .strip_prefix(&directory)
            .and_then(|rest| rest.strip_suffix(RESERVATION_SUFFIX))
            .filter(|digits| digits.len() == 20 && digits.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|digits| digits.parse::<u64>().ok())
            .ok_or(Error::Invalid)?;
        if generation > reservation.generation {
            return Err(Error::Stale);
        }
    }
    Ok(())
}

/// The retained claim of `expected`, re-read: the authenticated binding
/// must equal it, at a generation nothing supersedes. Reads only the
/// journal, so the read-only suffix context (E7 lane I) shares it.
fn claim_holds(journal: &OperationJournal, expected: &Reservation) -> Result<(), Error> {
    not_superseded(journal, expected)?;
    let name = reservation_name(&journal.prefix, expected)?;
    let blob = journal
        .store
        .get(&name, super::MAX_RECORD_BYTES)
        .map_err(|error| match error {
            StoreError::NotFound => Error::MissingProof,
            StoreError::Unknown(_) => Error::Indeterminate,
            _ => Error::Journal(OperationError::Unavailable),
        })?;
    let record: ReservationRecord =
        serde_json::from_slice(&blob.bytes).map_err(|_| Error::Invalid)?;
    if record.schema != RESERVATION_SCHEMA {
        return Err(Error::Invalid);
    }
    if record.reservation.generation != expected.generation {
        return Err(Error::Generation);
    }
    if record.reservation != *expected {
        return Err(Error::Binding);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    record: Record,
    etag: String,
}

impl From<Observed> for Snapshot {
    fn from(observed: Observed) -> Self {
        Self {
            record: observed.record,
            etag: observed.etag,
        }
    }
}

impl Snapshot {
    fn observed(&self) -> Observed {
        Observed {
            record: self.record.clone(),
            etag: self.etag.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Execution {
    reservation: Reservation,
    expected: Option<Snapshot>,
    report: Option<LossReport>,
    candidate: Option<Record>,
    evidence_digest: Option<String>,
    terminal_digest: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Error {
    Journal(OperationError),
    MissingProof,
    Binding,
    Ownership,
    Generation,
    Stale,
    Acknowledgement,
    Conflict,
    Indeterminate,
    Invalid,
    /// DD-009 S5: a managed target's lifecycle owner refused (its slot,
    /// actuator fence or target guard), with the refusal code.
    Lifecycle(&'static str),
}

impl From<OperationError> for Error {
    fn from(error: OperationError) -> Self {
        Self::Journal(error)
    }
}

/// DD-009 S5 G4: what one operation's transfer T did, settled read-only.
/// It is history, never a grant: no variant is or yields a dispatch, start
/// or admission ticket, and `reconcile` keeps refusing superseded work (F2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TransferHistory {
    /// No dispatch was journaled, so this operation never issued T (dispatch
    /// persists `Reconciling` before its CAS).
    NotDispatched,
    /// T landed: the sealed `TransferPrepared` receipt, or this operation's
    /// exact candidate record under a newer ETag. The candidate's revision
    /// digests the operation, reservation, expected ETag and report, so no
    /// other operation writes it.
    Landed,
    /// T did not land and never can: the authority is still at E, but the
    /// version its CAS is conditioned on is retired (by a barrier or any
    /// other write), and E only rises.
    Lost,
    /// The authority has moved past E. T can no longer land, but whether it
    /// landed before the move is not recorded in the current authority.
    Overtaken,
}

// These are typed source results, not deserializable request DTOs. Only the
// recording fixture can mint them; no production authentication is implied.
// Exclusion must cover the resource across transfer/restart, not merely a
// point-in-time permission read. A terminal admission must have no delayed effect.
struct NoNewMutations {
    reservation: Reservation,
    excluded_mutators: BTreeSet<String>,
    platform: PlatformExclusion,
    evidence_digest: String,
}

enum PlatformExclusion {
    RecordedNonReactivation,
}

struct PriorAdmission {
    resource_id: String,
    operation_id: String,
    request_digest: String,
    outcome: PriorOutcome,
}

enum PriorOutcome {
    Pending,
    Unknown,
    RecordedTerminalWithoutDelayedEffects { evidence_digest: String },
}

struct PriorOperations {
    reservation: Reservation,
    inventory_digest: String,
    admissions: Vec<PriorAdmission>,
}

struct Safety {
    binding: TargetBinding,
    reservation: Reservation,
    target_tenants: Vec<String>,
    mutators: BTreeSet<String>,
    no_new_mutations: Option<NoNewMutations>,
    prior_operations: Option<PriorOperations>,
    stopped: Option<WriterFenceProof>,
    now_ms: u64,
    max_age_ms: u64,
}

const MANAGED_STEP_FOUR: &str = "vlite.dd009-managed-step-four/1";

/// DD-009 decision 23(b): a managed target's step-4 evidence, in place of
/// the stop, exclusion and prior-operation proofs. It is the
/// `disposable-v1` marker ([`failover::Profile::of`]) in the very
/// observation the report describes, whose archived position is its head
/// (else its base), and whose version the transfer CAS is conditioned on.
/// It is typed, has no `Deserialize`, and only [`ManagedEvidence::mint`]
/// makes one, from that observation, never from the request. Lifecycle
/// ownership and the reservation claim are still checked at every step.
struct ManagedEvidence {
    digest: String,
}

impl ManagedEvidence {
    /// `None` for a legacy observation, or one the report does not
    /// describe: step 4 then needs the legacy proofs.
    fn mint(
        observed: &Snapshot,
        report: &LossReport,
        target: &TargetBinding,
    ) -> Result<Option<Self>, Error> {
        if failover::Profile::of(&observed.record) != failover::Profile::Managed
            || !report_matches(report, observed, target)
        {
            return Ok(None);
        }
        Ok(Some(Self {
            digest: digest(&(MANAGED_STEP_FOUR, observed, &report.report_id))?,
        }))
    }
}

/// Read-only observations except the one exact authority CAS and the
/// content-preserving authority barrier. There is no ARM mutation,
/// claim/reclaim, replacement start, or old-writer activation method.
trait OfflineAdapter {
    fn reservation(
        &mut self,
        operation: &OperationIntent,
        owner: &str,
    ) -> Result<Reservation, Error>;
    fn safety(&mut self, reservation: &Reservation) -> Result<Safety, Error>;
    /// One validated read of the exact authority record. The driver builds
    /// a loss report and the snapshot its transfer CAS is conditioned on
    /// from a single such read (DD-009 S5 G5), never from two.
    fn authority(&mut self, target: &TargetBinding) -> Result<Snapshot, Error>;
    /// The target guard, before reserve and inside every safety check.
    /// `settling` marks the one such step that only settles an outcome
    /// that already happened (sealing a landed T): a managed target lets a
    /// requested cancellation through then (FR-006), never for new work.
    fn check_guard(&mut self, target: &TargetBinding, settling: bool) -> Result<(), Error>;
    /// DD-009 S5: the lifecycle owner of a managed target, for the
    /// transitions that call no other adapter method: acknowledge, and
    /// cancel, which settles (`settling` lets a requested cancellation
    /// through). An adapter of a target outside any lifecycle has no owner
    /// to check.
    fn check_owner(&mut self, reservation: &Reservation, settling: bool) -> Result<(), Error>;
    /// Rewrites the exact authority record unchanged under a new ETag,
    /// conditioned on the version read, so every authority version readable
    /// before the call loses a later CAS. Missing record: `MissingProof`; an
    /// unproven or failed rewrite: `Indeterminate`.
    fn retire_authority(&mut self, target: &TargetBinding) -> Result<(), Error>;
    fn compare_exchange(
        &mut self,
        target: &TargetBinding,
        expected: &Snapshot,
        candidate: &Record,
    ) -> Result<(), Error>;
}

struct Driver<'a, A> {
    journal: &'a OperationJournal,
    adapter: A,
}

struct Retained {
    record: OperationRecord,
    etag: String,
    direct: bool,
}

fn digest(value: &impl Serialize) -> Result<String, Error> {
    let bytes = serde_json::to_vec(value).map_err(|_| Error::Invalid)?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn candidate(operation: &OperationIntent, execution: &Execution) -> Result<Record, Error> {
    let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
    let report = execution.report.as_ref().ok_or(Error::Invalid)?;
    let mut record = expected.record.clone();
    record.epoch = record.epoch.checked_add(1).ok_or(Error::Invalid)?;
    record.base = record.head.take().or(record.base);
    record.writer_id = None;
    record.claimed_unix_ms = None;
    record.phase = Phase::Recovering;
    record.revision = digest(&(
        "vlite.failover-transfer/1",
        &operation.operation_id,
        &execution.reservation,
        &expected.etag,
        &report.report_id,
    ))?[..32]
        .into();
    record.validate().map_err(|_| Error::Invalid)?;
    Ok(record)
}

fn report_matches(report: &LossReport, expected: &Snapshot, target: &TargetBinding) -> bool {
    let record = &expected.record;
    record.validate().is_ok()
        && !expected.etag.is_empty()
        && record.installation_id == target.installation_id
        && record.scope_id == target.scope_id
        && record.lineage == target.lineage
        && report.scope_id == record.scope_id
        && report.lineage == record.lineage
        && report.epoch == record.epoch
        && report.revision == record.revision
        && report.phase == record.phase
        && report.archived.as_ref() == record.head.as_ref().or(record.base.as_ref())
        && report.writer_id_prefix
            == record
                .writer_id
                .as_ref()
                .map(|id| id.chars().take(8).collect())
        && report
            .digest()
            .is_ok_and(|digest| digest == report.report_id)
}

fn seal(
    operation: &OperationIntent,
    status: &Status,
    execution: &Execution,
) -> Result<String, Error> {
    digest(&(
        "vlite.failover-terminal/1",
        &operation.operation_id,
        &execution.reservation,
        &execution.expected,
        &execution.report,
        &execution.candidate,
        &execution.evidence_digest,
        &status.acknowledgement,
        status.report_generation,
        &status.terminal,
    ))
}

pub(super) fn validate(
    operation: &OperationIntent,
    status: &Status,
    execution: &Execution,
) -> Result<(), OperationError> {
    validate_execution(operation, status, execution).map_err(|_| OperationError::Corrupt)
}

fn validate_execution(
    operation: &OperationIntent,
    status: &Status,
    execution: &Execution,
) -> Result<(), Error> {
    use OperationPhase::*;
    let reservation = &execution.reservation;
    if reservation.operation_id != operation.operation_id
        || reservation.owner.is_empty()
        || reservation.tenant.is_empty()
        || reservation.target != operation.intent.target
        || operation
            .intent
            .target
            .lifecycle_generation
            .0
            .checked_add(1)
            != Some(reservation.generation)
        || status.operation_id != operation.operation_id
        || status.attempt_id.as_deref() != Some(&reservation.owner)
        || status.lifecycle_generation.0 != reservation.generation
        || status.operation_generation.0 < 2
        || (status.phase == Reserved && status.operation_generation.0 != 2)
        || status.refusal_code.is_some()
    {
        return Err(Error::Invalid);
    }
    match (&execution.expected, &execution.report, &status.report) {
        (None, None, None)
            if matches!(status.phase, Reserved | Cancelled)
                && status.report_generation.0 == 0
                && status.text.is_none() => {}
        (Some(expected), Some(report), Some(dto))
            if status.phase != Reserved
                && report_matches(report, expected, &operation.intent.target)
                && *dto == report.into()
                && status.text.as_deref()
                    == Some(
                        report
                            .render_for(failover::Profile::of(&expected.record))
                            .as_str(),
                    )
                && status.report_generation.0 > 0
                && status.report_generation.0 <= status.operation_generation.0 - 2 => {}
        _ => return Err(Error::Invalid),
    }
    let offset = match status.phase {
        Reserved | ReportReady | Cancelled => 0,
        Acknowledged => 1,
        TransferPending => 2,
        Reconciling => 3,
        TransferPrepared => 4,
        _ => return Err(Error::Invalid),
    };
    if offset == 0 {
        if status.acknowledgement.is_some() {
            return Err(Error::Invalid);
        }
    } else {
        let ack = status.acknowledgement.as_ref().ok_or(Error::Invalid)?;
        let report = status.report.as_ref().ok_or(Error::Invalid)?;
        if ack.actor != operation.principal
            || ack.report_id != report.report_id
            || ack.expected_epoch != report.epoch
            || ack.expected_revision != report.revision
            || ack.report_generation != status.report_generation
            || ack.lifecycle_generation != status.lifecycle_generation
            || ack.operation_generation.0.checked_add(offset) != Some(status.operation_generation.0)
        {
            return Err(Error::Invalid);
        }
    }
    let pending = matches!(
        status.phase,
        TransferPending | Reconciling | TransferPrepared
    );
    if pending {
        if execution.candidate.as_ref() != Some(&candidate(operation, execution)?)
            || !execution
                .evidence_digest
                .as_deref()
                .is_some_and(valid_digest)
        {
            return Err(Error::Invalid);
        }
    } else if execution.candidate.is_some() || execution.evidence_digest.is_some() {
        return Err(Error::Invalid);
    }
    if status.indeterminate != (status.phase == Reconciling) {
        return Err(Error::Invalid);
    }
    match (&status.terminal, &execution.terminal_digest) {
        (Some(TerminalOutcome::TransferPrepared { record, etag }), Some(retained))
            if status.phase == TransferPrepared
                && execution.candidate.as_ref().map(Into::into).as_ref()
                    == Some(record.as_ref())
                && !etag.is_empty()
                && execution
                    .expected
                    .as_ref()
                    .is_some_and(|expected| *etag != expected.etag)
                && *retained == seal(operation, status, execution)? => {}
        (Some(TerminalOutcome::Cancelled), Some(retained))
            if status.phase == Cancelled && *retained == seal(operation, status, execution)? => {}
        (None, None) if !matches!(status.phase, TransferPrepared | Cancelled) => {}
        _ => return Err(Error::Invalid),
    }
    Ok(())
}

impl<A: OfflineAdapter> Driver<'_, A> {
    #[cfg(test)]
    fn recording(journal: &OperationJournal, adapter: A) -> Driver<'_, A> {
        Driver { journal, adapter }
    }

    fn load(&self, id: &str) -> Result<Retained, Error> {
        let name = self.journal.object_name(id)?;
        let blob = self
            .journal
            .store
            .get(&name, super::MAX_RECORD_BYTES)
            .map_err(|error| match error {
                StoreError::NotFound | StoreError::Unknown(_) => Error::Indeterminate,
                _ => Error::Journal(OperationError::Unavailable),
            })?;
        let record = super::decode_record(&blob.bytes)?;
        validate_record(&record, id)?;
        if blob.etag.is_empty() {
            return Err(Error::Invalid);
        }
        Ok(Retained {
            record,
            etag: blob.etag,
            direct: false,
        })
    }

    fn owned(&self, id: &str, owner: &str, generation: u64) -> Result<Retained, Error> {
        let current = self.load(id)?;
        let execution = current.record.execution.as_ref().ok_or(Error::Ownership)?;
        if execution.reservation.owner != owner {
            return Err(Error::Ownership);
        }
        if current.record.status.operation_generation.0 != generation {
            return Err(Error::Generation);
        }
        Ok(current)
    }

    fn persist(&self, current: &Retained, record: OperationRecord) -> Result<Retained, Error> {
        validate_record(&record, &record.intent.operation_id)?;
        let bytes = serde_json::to_vec(&record).map_err(|_| Error::Invalid)?;
        if bytes.len() as u64 > super::MAX_RECORD_BYTES {
            return Err(Error::Invalid);
        }
        let name = self.journal.object_name(&record.intent.operation_id)?;
        match self
            .journal
            .store
            .put(&name, &bytes, Cond::Match(&current.etag))
        {
            Ok(etag) if !etag.is_empty() && etag != current.etag => Ok(Retained {
                record,
                etag,
                direct: true,
            }),
            Err(error @ (StoreError::Conflict | StoreError::Unknown(_))) => {
                // Exact readback can settle a journal transition, but never
                // grants a dispatch ticket to this caller.
                let retained = self.load(&record.intent.operation_id)?;
                if serde_json::to_vec(&retained.record).map_err(|_| Error::Invalid)? == bytes {
                    Ok(retained)
                } else if matches!(error, StoreError::Conflict) {
                    Err(Error::Conflict)
                } else {
                    Err(Error::Indeterminate)
                }
            }
            Ok(_) | Err(StoreError::NotFound | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(Error::Journal(OperationError::Unavailable))
            }
        }
    }

    fn advance(record: &mut OperationRecord, phase: OperationPhase) -> Result<(), Error> {
        record.status.operation_generation = record
            .status
            .operation_generation
            .0
            .checked_add(1)
            .ok_or(Error::Invalid)?
            .into();
        record.status.phase = phase;
        Ok(())
    }

    fn reserve(&mut self, accepted: &AcceptedOperation, owner: &str) -> Result<Status, Error> {
        let current = self.load(&accepted.intent.operation_id)?;
        if current.record.intent != accepted.intent
            || current.etag != accepted.etag
            || current.record.status != initial_status(&accepted.intent)
            || owner.is_empty()
        {
            return Err(Error::Conflict);
        }
        let reservation = self.adapter.reservation(&current.record.intent, owner)?;
        let mut next = current.record.clone();
        next.status.attempt_id = Some(owner.into());
        next.status.lifecycle_generation = reservation.generation.into();
        Self::advance(&mut next, OperationPhase::Reserved)?;
        next.execution = Some(Execution {
            reservation,
            expected: None,
            report: None,
            candidate: None,
            evidence_digest: None,
            terminal_digest: None,
        });
        self.adapter
            .check_guard(&next.intent.intent.target, false)?;
        validate_record(&next, &next.intent.operation_id)?;
        let reservation = next
            .execution
            .as_ref()
            .ok_or(Error::Invalid)?
            .reservation
            .clone();
        self.claim(&reservation)?;
        Ok(self.persist(&current, next)?.record.status)
    }

    /// [`not_superseded`] in this driver's journal.
    fn check_superseded(&self, reservation: &Reservation) -> Result<(), Error> {
        not_superseded(self.journal, reservation)
    }

    /// Create-only write. An existing object settles only on exact bytes.
    /// The claim takes effect only once the authority barrier then retires
    /// every authority version an older generation could have read.
    fn claim(&mut self, reservation: &Reservation) -> Result<(), Error> {
        self.publish_claim(reservation)?;
        self.adapter.retire_authority(&reservation.target)
    }

    fn publish_claim(&self, reservation: &Reservation) -> Result<(), Error> {
        self.check_superseded(reservation)?;
        let name = reservation_name(&self.journal.prefix, reservation)?;
        let bytes = serde_json::to_vec(&ReservationRecord {
            schema: RESERVATION_SCHEMA.into(),
            reservation: reservation.clone(),
        })
        .map_err(|_| Error::Invalid)?;
        match self.journal.store.put(&name, &bytes, Cond::Create) {
            Ok(etag) if !etag.is_empty() => Ok(()),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => {
                let blob = self
                    .journal
                    .store
                    .get(&name, super::MAX_RECORD_BYTES)
                    .map_err(|error| match error {
                        StoreError::NotFound | StoreError::Unknown(_) => Error::Indeterminate,
                        _ => Error::Journal(OperationError::Unavailable),
                    })?;
                if blob.bytes == bytes {
                    Ok(())
                } else {
                    Err(Error::Conflict)
                }
            }
            Ok(_) | Err(StoreError::NotFound | StoreError::Failed(_) | StoreError::TooLarge) => {
                Err(Error::Journal(OperationError::Unavailable))
            }
        }
    }

    /// Every report/acknowledge/prepare/cancel/dispatch/reconcile step
    /// re-reads the claim (F2, and S5 G3 for acknowledge and cancel):
    /// [`claim_holds`] in this driver's journal.
    fn check_claim(&self, expected: &Reservation) -> Result<(), Error> {
        claim_holds(self.journal, expected)
    }

    fn check_safety(&mut self, execution: &Execution, settling: bool) -> Result<String, Error> {
        let observed = execution.expected.as_ref().zip(execution.report.as_ref());
        self.check_safety_on(execution, settling, observed)
    }

    /// Step 4 for `observed`: the authority observation and the report built
    /// from it, the version the transfer CAS is conditioned on (`None`
    /// before any report). A managed observation needs its
    /// [`ManagedEvidence`] (decision 23(b)); any other needs every legacy
    /// proof. The reservation claim and the guard (for a managed target,
    /// its lifecycle owner) are checked either way.
    fn check_safety_on(
        &mut self,
        execution: &Execution,
        settling: bool,
        observed: Option<(&Snapshot, &LossReport)>,
    ) -> Result<String, Error> {
        let expected = &execution.reservation;
        self.check_claim(expected)?;
        let managed = match observed {
            Some((snapshot, report)) => ManagedEvidence::mint(snapshot, report, &expected.target)?,
            None => None,
        };
        if let Some(evidence) = managed {
            self.adapter.check_guard(&expected.target, settling)?;
            return digest(&(expected, MANAGED_STEP_FOUR, evidence.digest));
        }
        let safety = self.adapter.safety(expected)?;
        if safety.binding != expected.target
            || safety.reservation != *expected
            || safety.target_tenants != [expected.tenant.clone()]
        {
            return Err(Error::Binding);
        }
        let excluded = safety.no_new_mutations.ok_or(Error::MissingProof)?;
        if excluded.reservation != *expected
            || safety.mutators.is_empty()
            || excluded.excluded_mutators != safety.mutators
            || !valid_digest(&excluded.evidence_digest)
        {
            return Err(Error::MissingProof);
        }
        let PlatformExclusion::RecordedNonReactivation = excluded.platform;
        let stopped = safety.stopped.ok_or(Error::MissingProof)?;
        let stopped_digest = stopped
            .check_target(
                &expected.target,
                expected.generation,
                safety.now_ms,
                safety.max_age_ms,
            )
            .ok_or(Error::MissingProof)?;
        let prior = safety.prior_operations.ok_or(Error::MissingProof)?;
        if prior.reservation != *expected || !valid_digest(&prior.inventory_digest) {
            return Err(Error::MissingProof);
        }
        let mut ids = BTreeSet::new();
        let mut settled = Vec::new();
        for admission in prior.admissions {
            if !stopped.covers_resource(&admission.resource_id)
                || admission.operation_id.is_empty()
                || !ids.insert(admission.operation_id.clone())
                || !valid_digest(&admission.request_digest)
            {
                return Err(Error::MissingProof);
            }
            match admission.outcome {
                PriorOutcome::RecordedTerminalWithoutDelayedEffects { evidence_digest }
                    if valid_digest(&evidence_digest) =>
                {
                    settled.push((
                        admission.resource_id,
                        admission.operation_id,
                        admission.request_digest,
                        evidence_digest,
                    ));
                }
                _ => return Err(Error::MissingProof),
            }
        }
        self.adapter.check_guard(&expected.target, settling)?;
        digest(&(
            expected,
            excluded.evidence_digest,
            prior.inventory_digest,
            settled,
            stopped_digest,
        ))
    }

    fn publish_report(&mut self, id: &str, owner: &str, generation: u64) -> Result<Status, Error> {
        let current = self.owned(id, owner, generation)?;
        if !matches!(
            current.record.status.phase,
            OperationPhase::Reserved
                | OperationPhase::ReportReady
                | OperationPhase::Acknowledged
                | OperationPhase::TransferPending
        ) {
            return Err(Error::Indeterminate);
        }
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        let target = &current.record.intent.intent.target;
        // DD-009 S5 G5: the report and the expected snapshot come from this
        // one observation, so the transfer CAS is conditioned on exactly the
        // version the report describes. Step 4 judges that observation
        // (decision 23(b)). The second read only validates: any change since
        // (a barrier included) refuses, and a retry observes again.
        let observed = self.adapter.authority(target)?;
        let report =
            failover::report_from(&observed.observed(), None, None).map_err(|_| Error::Invalid)?;
        self.check_safety_on(execution, false, Some((&observed, &report)))?;
        // Caller-supplied diagnostics are not evidence: no verified
        // archive-status or writer-observation source exists, so the report
        // is the authority observation's alone.
        if current.record.intent.intent.diagnostics.is_some() {
            return Err(Error::MissingProof);
        }
        if !report_matches(&report, &observed, target)
            || self.adapter.authority(target)? != observed
        {
            return Err(Error::Stale);
        }
        let mut next = current.record.clone();
        Self::advance(&mut next, OperationPhase::ReportReady)?;
        next.status.report_generation = next
            .status
            .report_generation
            .0
            .checked_add(1)
            .ok_or(Error::Invalid)?
            .into();
        next.status.report = Some((&report).into());
        next.status.text = Some(report.render_for(failover::Profile::of(&observed.record)));
        next.status.acknowledgement = None;
        let execution = next.execution.as_mut().ok_or(Error::Invalid)?;
        execution.expected = Some(observed);
        execution.report = Some(report);
        execution.candidate = None;
        execution.evidence_digest = None;
        Ok(self.persist(&current, next)?.record.status)
    }

    fn acknowledge(
        &mut self,
        id: &str,
        owner: &str,
        ack: Acknowledgement,
    ) -> Result<Status, Error> {
        let current = self.owned(id, owner, ack.operation_generation.0)?;
        if current.record.status.phase != OperationPhase::ReportReady {
            return Err(Error::Acknowledgement);
        }
        // DD-009 S5 G3: an acknowledgement is a transition of this
        // reservation; it is never recorded once the claim stops proving it.
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        self.check_claim(&execution.reservation)?;
        // DD-009 S5: nor once a managed target's lifecycle owner moved.
        self.adapter.check_owner(&execution.reservation, false)?;
        let mut next = current.record.clone();
        Self::advance(&mut next, OperationPhase::Acknowledged)?;
        next.status.acknowledgement = Some(ack);
        validate_record(&next, id).map_err(|_| Error::Acknowledgement)?;
        Ok(self.persist(&current, next)?.record.status)
    }

    fn prepare(&mut self, id: &str, owner: &str, generation: u64) -> Result<Status, Error> {
        let current = self.owned(id, owner, generation)?;
        if current.record.status.phase != OperationPhase::Acknowledged {
            return Err(Error::Acknowledgement);
        }
        let mut next = current.record.clone();
        let execution = next.execution.as_mut().ok_or(Error::Invalid)?;
        if Some(self.adapter.authority(&next.intent.intent.target)?) != execution.expected {
            return Err(Error::Stale);
        }
        execution.evidence_digest = Some(self.check_safety(execution, false)?);
        execution.candidate = Some(candidate(&next.intent, execution)?);
        Self::advance(&mut next, OperationPhase::TransferPending)?;
        Ok(self.persist(&current, next)?.record.status)
    }

    fn cancel(&mut self, id: &str, owner: &str, generation: u64) -> Result<Status, Error> {
        let current = self.owned(id, owner, generation)?;
        if !matches!(
            current.record.status.phase,
            OperationPhase::Reserved
                | OperationPhase::ReportReady
                | OperationPhase::Acknowledged
                | OperationPhase::TransferPending
        ) {
            return Err(Error::Indeterminate);
        }
        // DD-009 S5 G3: cancelling seals this reservation's journal, so it
        // re-reads the claim like every other step. A missing, superseded,
        // corrupt or unreadable claim refuses and the operation stays where
        // it was (an uncertain claim never releases anything).
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        self.check_claim(&execution.reservation)?;
        // DD-009 S5: a managed target's lifecycle owner, which may cancel
        // once a cancellation is requested.
        self.adapter.check_owner(&execution.reservation, true)?;
        let mut next = current.record.clone();
        Self::advance(&mut next, OperationPhase::Cancelled)?;
        next.status.acknowledgement = None;
        next.status.terminal = Some(TerminalOutcome::Cancelled);
        let execution = next.execution.as_mut().ok_or(Error::Invalid)?;
        execution.candidate = None;
        execution.evidence_digest = None;
        execution.terminal_digest = Some(seal(&next.intent, &next.status, execution)?);
        Ok(self.persist(&current, next)?.record.status)
    }

    fn dispatch(&mut self, id: &str, owner: &str, generation: u64) -> Result<Status, Error> {
        let current = self.owned(id, owner, generation)?;
        if current.record.status.phase != OperationPhase::TransferPending {
            return Err(Error::Indeterminate);
        }
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        let evidence_digest = self.check_safety(execution, false)?;
        if Some(
            self.adapter
                .authority(&current.record.intent.intent.target)?,
        ) != execution.expected
        {
            return Err(Error::Stale);
        }
        let mut next = current.record.clone();
        next.execution
            .as_mut()
            .ok_or(Error::Invalid)?
            .evidence_digest = Some(evidence_digest);
        Self::advance(&mut next, OperationPhase::Reconciling)?;
        next.status.indeterminate = true;
        let retained = self.persist(&current, next)?;
        if !retained.direct {
            return Err(Error::Indeterminate);
        }
        let execution = retained.record.execution.as_ref().ok_or(Error::Invalid)?;
        // Repeat after persistence: loss of any proof consumes the ticket.
        // Restart never recreates it, even if authority still looks unchanged.
        self.check_safety(execution, false)?;
        let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
        if self
            .adapter
            .authority(&retained.record.intent.intent.target)?
            != *expected
        {
            return Err(Error::Stale);
        }
        let candidate = execution.candidate.as_ref().ok_or(Error::Invalid)?;
        match self.adapter.compare_exchange(
            &retained.record.intent.intent.target,
            expected,
            candidate,
        ) {
            Ok(()) | Err(Error::Conflict | Error::Indeterminate) => {}
            Err(error) => return Err(error),
        }
        self.reconcile(id, owner)
    }

    /// Read-only authority recovery. Never dispatch, claim, release custody,
    /// cancel or infer success from an unchanged/foreign/missing authority.
    /// Every call, including one that finds a sealed `TransferPrepared`
    /// record, first re-reads the exact reservation claim (review F2): an
    /// absent, superseded, corrupt or unreadable claim refuses instead of
    /// returning historical success as current authority.
    fn reconcile(&mut self, id: &str, owner: &str) -> Result<Status, Error> {
        let current = self.load(id)?;
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        if execution.reservation.owner != owner {
            return Err(Error::Ownership);
        }
        self.check_claim(&execution.reservation)?;
        if current.record.status.phase == OperationPhase::TransferPrepared {
            return Ok(current.record.status);
        }
        if current.record.status.phase != OperationPhase::Reconciling {
            return Err(Error::Indeterminate);
        }
        let observed = self
            .adapter
            .authority(&current.record.intent.intent.target)?;
        let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
        if Some(&observed.record) != execution.candidate.as_ref() {
            return Err(if observed == *expected {
                Error::Indeterminate
            } else {
                Error::Conflict
            });
        }
        if observed.etag.is_empty() || observed.etag == expected.etag {
            return Err(Error::Indeterminate);
        }
        self.seal_landed(&current, observed)
    }

    /// Seals `current`, a dispatched (`Reconciling`) record whose T
    /// `observed` shows landed (the exact candidate under a retired
    /// version), `TransferPrepared` with that observation.
    fn seal_landed(&mut self, current: &Retained, observed: Snapshot) -> Result<Status, Error> {
        let execution = current.record.execution.as_ref().ok_or(Error::Invalid)?;
        // A matching CAS settles the authority write, not the exclusion of
        // the old writer. Do not seal a new terminal record without both.
        // Sealing only settles a T that landed, so a requested cancellation
        // does not stop it (DD-009 S5, FR-006).
        self.check_safety(execution, true)?;
        let mut next = current.record.clone();
        Self::advance(&mut next, OperationPhase::TransferPrepared)?;
        next.status.indeterminate = false;
        next.status.terminal = Some(TerminalOutcome::TransferPrepared {
            record: Box::new((&observed.record).into()),
            etag: observed.etag,
        });
        let execution = next.execution.as_mut().ok_or(Error::Invalid)?;
        execution.terminal_digest = Some(seal(&next.intent, &next.status, execution)?);
        Ok(self.persist(current, next)?.record.status)
    }

    /// DD-009 decision 23(e), slice E (E2): settles a dispatched T for a
    /// resumer that holds no fence of the operation (its attempt ended
    /// after the dispatch). Like [`Self::history`] it reads the authority
    /// once and judges that read by G4 ([`verdict`]). Only an exact
    /// `Landed` is sealed `TransferPrepared`, through the seal `reconcile`
    /// uses, so the step-4 safety is checked again (settling); `Lost`,
    /// `Overtaken` and a version not yet retired (`Indeterminate`) are
    /// returned unsealed. Every answer but `NotDispatched` first re-reads
    /// the reservation claim (F2), a sealed record's too, so a superseded
    /// operation is `Stale` and only `history` settles it. It never
    /// reserves, reports, acknowledges, prepares, dispatches or retires a
    /// version: the adapter's CAS and barrier are never called.
    fn settle(&mut self, id: &str, owner: &str) -> Result<TransferHistory, Error> {
        let current = self.load(id)?;
        let Some(execution) = current.record.execution.as_ref() else {
            return unreserved(&current.record);
        };
        if execution.reservation.owner != owner {
            return Err(Error::Ownership);
        }
        match current.record.status.phase {
            OperationPhase::TransferPrepared => {
                self.check_claim(&execution.reservation)?;
                return Ok(TransferHistory::Landed);
            }
            OperationPhase::Reconciling => {}
            OperationPhase::Reserved
            | OperationPhase::ReportReady
            | OperationPhase::Acknowledged
            | OperationPhase::TransferPending
            | OperationPhase::Cancelled => return Ok(TransferHistory::NotDispatched),
            _ => return Err(Error::Invalid),
        }
        self.check_claim(&execution.reservation)?;
        let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
        let candidate = execution.candidate.as_ref().ok_or(Error::Invalid)?;
        let observed = self
            .adapter
            .authority(&current.record.intent.intent.target)?;
        match verdict(expected, candidate, &observed)? {
            TransferHistory::Landed => {
                self.seal_landed(&current, observed)?;
                Ok(TransferHistory::Landed)
            }
            other => Ok(other),
        }
    }

    /// DD-009 S5 G4: settles an operation's T as history. It checks no
    /// claim, owner or proof and writes nothing, so it still answers after a
    /// newer reservation superseded the operation and F2 stopped `reconcile`
    /// from answering ("an old operation whose authority CAS won before
    /// step 3 is ordered before the new reservation and is reconciled, never
    /// erased"). It returns [`TransferHistory`], never a `Status`.
    fn history(&mut self, id: &str) -> Result<TransferHistory, Error> {
        let current = self.load(id)?;
        let Some(execution) = current.record.execution.as_ref() else {
            return unreserved(&current.record);
        };
        match current.record.status.phase {
            OperationPhase::TransferPrepared => return Ok(TransferHistory::Landed),
            OperationPhase::Reconciling => {}
            OperationPhase::Reserved
            | OperationPhase::ReportReady
            | OperationPhase::Acknowledged
            | OperationPhase::TransferPending
            | OperationPhase::Cancelled => return Ok(TransferHistory::NotDispatched),
            _ => return Err(Error::Invalid),
        }
        let expected = execution.expected.as_ref().ok_or(Error::Invalid)?;
        let candidate = execution.candidate.as_ref().ok_or(Error::Invalid)?;
        let observed = self
            .adapter
            .authority(&current.record.intent.intent.target)?;
        verdict(expected, candidate, &observed)
    }
}

/// DD-009 S5 G4: the history of an operation without an execution. It was
/// never reserved, so it never dispatched: the accepted record, or the one
/// `cancel_accepted` writes (review CR-S5-3). Exactly those two; any other
/// execution-less record is not history.
fn unreserved(record: &OperationRecord) -> Result<TransferHistory, Error> {
    let (status, intent) = (&record.status, &record.intent);
    if *status == initial_status(intent) || *status == cancelled_status(intent) {
        Ok(TransferHistory::NotDispatched)
    } else {
        Err(Error::Invalid)
    }
}

/// DD-009 S5 G4: what one read `observed` of a dispatched operation's
/// authority says of its T, the CAS from `expected` to `candidate`. The
/// same installation, scope and lineage are required (else `Binding`) and a
/// version (else `Invalid`). While `expected`'s version is not retired, a
/// CAS in flight on it could still land: `Indeterminate` if the record is
/// still `expected`'s, else `Invalid`. Under a retired version: `Landed`
/// only for exactly `candidate`; otherwise `Lost` at E, `Overtaken` past
/// it, and `Invalid` below it.
fn verdict(
    expected: &Snapshot,
    candidate: &Record,
    observed: &Snapshot,
) -> Result<TransferHistory, Error> {
    let (now, before) = (&observed.record, &expected.record);
    if now.installation_id != before.installation_id
        || now.scope_id != before.scope_id
        || now.lineage != before.lineage
    {
        return Err(Error::Binding);
    }
    if observed.etag.is_empty() {
        return Err(Error::Invalid);
    }
    if observed.etag == expected.etag {
        // Not retired: a CAS in flight on this version could still land.
        return Err(if observed == expected {
            Error::Indeterminate
        } else {
            Error::Invalid
        });
    }
    if now == candidate {
        return Ok(TransferHistory::Landed);
    }
    match now.epoch.cmp(&before.epoch) {
        std::cmp::Ordering::Equal => Ok(TransferHistory::Lost),
        std::cmp::Ordering::Greater => Ok(TransferHistory::Overtaken),
        std::cmp::Ordering::Less => Err(Error::Invalid),
    }
}

#[path = "failover_lifecycle.rs"]
pub(in crate::server) mod lifecycle;

/// DD-009 E7 lane I: the read-only reservation context of a landed T's
/// suffix. A child of this module, so it reuses the reservation types.
#[path = "failover_suffix/reservation_context.rs"]
pub(in crate::server) mod reservation_context;

#[cfg(test)]
#[path = "failover_phase_two_tests.rs"]
mod tests;
