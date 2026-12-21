//! DD-009 S3: archive authorization separated from data admission, and the
//! strict unarchived budget, for the opt-in disposable-writer profile only.
//!
//! A writer is disposable only when S2 enrolled its startup attempt
//! (`AttemptIdentity`) and its archive policy carries a complete
//! `disposable_writer` budget; either one without the other refuses
//! startup. Every other writer is `Legacy` and keeps its behaviour.
#![cfg_attr(not(test), allow(dead_code))]

use super::super::{
    ApiError,
    authority::{AuthorityError, Observed},
    backup_policy::{DisposableWriterPolicy, Policy, check_writer_target},
    cloud_backup::archive::Checkpoint,
};
use super::admission_record::RecordState;
use super::attempt::{AttemptIdentity, AttemptNonce, ClaimLinkage};
use super::first_head::{FirstHead, SCHEMA as FIRST_HEAD_SCHEMA, Unpublished};
use crate::CommitRefusal;
use axum::http::StatusCode;
use serde_json::{Value, json};

/// The operator's unarchived budget: committed frames and their encoded
/// log bytes after the verified archived position. No default exists (S8
/// measures the values); zero admits no unarchived frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Budget {
    pub commits: u64,
    pub bytes: u64,
}

impl From<DisposableWriterPolicy> for Budget {
    fn from(policy: DisposableWriterPolicy) -> Self {
        Self {
            commits: policy.max_unarchived_commits,
            bytes: policy.max_unarchived_bytes,
        }
    }
}

/// The writer profile of one startup. Built once per startup, so the
/// variant sizes do not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Profile {
    /// Every writer S2 did not enroll: behaviour unchanged.
    Legacy,
    /// A DD-009 disposable writer: S2's attempt plus the policy budget.
    Disposable {
        identity: AttemptIdentity,
        budget: Budget,
    },
}

/// Binds S2's enrollment evidence to the writer archive policy. A budget
/// alone never converts a writer, and an enrolled attempt without a complete
/// budget, archiving or a matching target never starts. Called once per
/// startup, before the writer fence is built, so the settings are immutable
/// for the attempt before any data latch can open.
pub(crate) fn bind(
    enrollment: Option<AttemptIdentity>,
    policy: Option<&Policy>,
) -> Result<Profile, String> {
    let invalid = |message: &str| format!("invalid_arguments: archive_policy_invalid: {message}");
    let budget = policy.and_then(|policy| policy.disposable_writer);
    match (enrollment, policy, budget) {
        (None, _, None) => Ok(Profile::Legacy),
        (None, _, Some(_)) => Err(invalid(
            "disposable_writer needs a DD-009 disposable writer enrollment",
        )),
        (Some(_), None, _) => Err(invalid(
            "a DD-009 disposable writer needs an archive policy file",
        )),
        (Some(_), Some(_), None) => Err(invalid(
            "a DD-009 disposable writer needs disposable_writer.max_unarchived_commits and max_unarchived_bytes",
        )),
        (Some(identity), Some(policy), Some(budget)) => {
            policy.validate().map_err(|message| invalid(&message))?;
            check_writer_target(&policy.target, &identity.target)
                .map_err(|error| format!("{}: {}", error.code, error.message))?;
            Ok(Profile::Disposable {
                identity,
                budget: budget.into(),
            })
        }
    }
}

/// Each refusal is a 503: the request was not executed and may be retried.
/// The server's `From<Error> for ApiError` answers a meter refusal that
/// reaches a handler the same way (CR-S3-4).
impl From<CommitRefusal> for ApiError {
    fn from(refusal: CommitRefusal) -> Self {
        let (code, message) = match refusal {
            CommitRefusal::ArchiveNotReady => (
                "writer_archive_not_ready",
                "this writer's first archive baseline is not confirmed, so it serves no data yet",
            ),
            CommitRefusal::ArchivePositionUnknown => (
                "writer_archive_position_unknown",
                "this writer's verified archive position is unknown; new writes are refused until a new baseline is confirmed",
            ),
            CommitRefusal::UnarchivedBudgetExceeded => (
                "writer_unarchived_budget_exceeded",
                "this writer's unarchived commits or bytes reached the configured budget; retry once the archive catches up",
            ),
            // The same answer as a write refused before it reached the engine.
            CommitRefusal::WriterClosed => return AuthorityError::Unavailable.into(),
        };
        ApiError::new(StatusCode::SERVICE_UNAVAILABLE, code, message)
    }
}

/// Where this attempt's verified archive stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Position {
    /// No usable position: before the first baseline, after an unresolved
    /// head outcome or after an inconsistency. Never a zero backlog.
    Unknown(&'static str),
    /// H and B_H: the archived commit and the ledger's cumulative frame
    /// bytes at that commit.
    Known { sequence: u64, bytes: u64 },
}

/// C and B_C: the last reserved commit and the cumulative encoded bytes of
/// every frame reserved since the ledger began. The restored base is
/// already archived and is never charged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ledger {
    sequence: u64,
    bytes: u64,
}

/// The ledger at the instant archive data was captured, taken under the
/// same database lock as that capture. Only the admission state mints one,
/// and a receipt advances the archived position to exactly this cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CutToken {
    attempt: AttemptNonce,
    epoch: u64,
    writer_id: String,
    sequence: u64,
    bytes: u64,
    /// The unknown-position generation when the cut was taken: a cut older
    /// than the last unknown mark never clears it.
    generation: u64,
    /// For a checkpoint segment, the archived position it continues; `None`
    /// for a snapshot.
    continues: Option<u64>,
}

impl CutToken {
    pub(crate) fn sequence(&self) -> u64 {
        self.sequence
    }

    /// B_C at the cut: the ledger's cumulative frame bytes.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

/// A fence that is not a DD-009 disposable writer has no latch or ledger.
pub(crate) const NOT_DISPOSABLE: &str = "internal_error: not a DD-009 disposable writer";

/// A receipt or cut that cannot establish the archived position.
pub(crate) fn position_unknown(reason: &str) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_archive_position_unknown",
        format!(
            "this writer's archive position could not be confirmed ({reason}); new writes stay refused until a new baseline is confirmed"
        ),
    )
}

/// The exact authority observation a successful baseline head CAS returned
/// (`Sets::publish_ha`), with the set and database object the runtime
/// meant to publish for the cut.
#[derive(Clone, Debug)]
pub(crate) struct SnapshotReceipt {
    pub observed: Observed,
    pub set_id: String,
    pub database_sha256: String,
}

/// The checkpoint `Sets::append_checkpoint_ha` appended for a cut, and the
/// set whose archive it extends. It returns only after its head CAS
/// succeeded or was read back exactly; the head is checked against the
/// authority record read when ownership is revalidated.
#[derive(Clone, Debug)]
pub(crate) struct CheckpointReceipt {
    pub set_id: String,
    pub checkpoint: Checkpoint,
}

/// CR-S4-1b (I-6): where this attempt's first-head receipt stands.
#[derive(Clone, Debug, PartialEq, Eq)]
enum FirstHeadState {
    /// No baseline receipt has been accepted yet.
    Unbuilt,
    /// The bytes the first accepted baseline receipt fixed, not yet
    /// confirmed at the store. Every retry publishes exactly these.
    Pending(Vec<u8>),
    /// Confirmed at the store by an exact-bytes readback.
    Published,
    /// Other bytes hold the name, so the latch never opens.
    Conflict,
}

impl FirstHeadState {
    fn label(&self) -> &'static str {
        match self {
            Self::Unbuilt => "unbuilt",
            Self::Pending(_) => "pending",
            Self::Published => "published",
            Self::Conflict => "conflict",
        }
    }
}

/// The data latch, archived position and commit ledger of one disposable
/// writer attempt. Pure state: the writer fence holds it under its gate
/// mutex and adds the ownership checks.
pub(crate) struct Admission {
    identity: AttemptIdentity,
    linkage: ClaimLinkage,
    budget: Budget,
    baseline: bool,
    position: Position,
    ledger: Option<Ledger>,
    generation: u64,
    first_head: FirstHeadState,
    first_head_digest: Option<String>,
    pub(super) admission_record: RecordState,
}

impl Admission {
    pub(crate) fn new(identity: AttemptIdentity, linkage: ClaimLinkage, budget: Budget) -> Self {
        Self {
            identity,
            linkage,
            budget,
            baseline: false,
            position: Position::Unknown("first_baseline_pending"),
            ledger: None,
            generation: 0,
            first_head: FirstHeadState::Unbuilt,
            first_head_digest: None,
            admission_record: RecordState::default(),
        }
    }

    /// The attempt this admission belongs to.
    pub(crate) fn identity(&self) -> &AttemptIdentity {
        &self.identity
    }

    pub(super) fn claim_receipt_sha256(&self) -> &str {
        &self.linkage.claim_receipt_sha256
    }

    pub(crate) fn budget(&self) -> Budget {
        self.budget
    }

    pub(crate) fn baseline_confirmed(&self) -> bool {
        self.baseline
    }

    /// DD-009 D-S8-1: this attempt's barrier site.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(in crate::server) fn barrier_site(&self) -> super::super::writer_authority::barrier::Site {
        self.identity.barrier_site(None)
    }

    /// DD-009 D-S8-1: this attempt's barrier site while its first baseline
    /// is unconfirmed, the runtime's first-head path (S2 interface section
    /// 9, steps 11-13); `None` once the latch has opened.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(in crate::server) fn first_head_site(
        &self,
    ) -> Option<super::super::writer_authority::barrier::Site> {
        (!self.baseline).then(|| self.barrier_site())
    }

    /// Reads wait only for the first baseline: an incomplete installation
    /// is never served as an empty tenant (decision 2d).
    pub(crate) fn admit_reads(&self) -> Result<(), CommitRefusal> {
        if self.baseline {
            Ok(())
        } else {
            Err(CommitRefusal::ArchiveNotReady)
        }
    }

    /// Request admission, before any frame size is known: refused once no
    /// positive next frame could fit. The per-frame reservation stays the
    /// authoritative check.
    pub(crate) fn admit_data(&self) -> Result<(), CommitRefusal> {
        let (commits, bytes) = self.unarchived()?;
        if commits >= self.budget.commits || bytes >= self.budget.bytes {
            return Err(CommitRefusal::UnarchivedBudgetExceeded);
        }
        Ok(())
    }

    /// C - H and B_C - B_H, or why no backlog can be stated.
    fn unarchived(&self) -> Result<(u64, u64), CommitRefusal> {
        if !self.baseline {
            return Err(CommitRefusal::ArchiveNotReady);
        }
        let (Position::Known { sequence, bytes }, Some(ledger)) = (self.position, self.ledger)
        else {
            return Err(CommitRefusal::ArchivePositionUnknown);
        };
        match (
            ledger.sequence.checked_sub(sequence),
            ledger.bytes.checked_sub(bytes),
        ) {
            (Some(commits), Some(bytes)) => Ok((commits, bytes)),
            _ => Err(CommitRefusal::ArchivePositionUnknown),
        }
    }

    /// Starts the attempt-local ledger at the opened database's sequence C0,
    /// with zero bytes. Once per attempt.
    pub(crate) fn begin_ledger(&mut self, sequence: u64) -> Result<(), String> {
        if self.ledger.is_some() {
            return Err("internal_error: the DD-009 commit ledger has already begun".into());
        }
        self.ledger = Some(Ledger { sequence, bytes: 0 });
        Ok(())
    }

    /// Reserves the frame at `sequence` of exactly `bytes` encoded bytes for
    /// the engine meter, under the database owner lock before any byte of it
    /// is appended (D-S8-2). Reaching a cap exactly is admitted and any
    /// projected excess refused. A reservation is never refunded: an
    /// indeterminate append keeps it and marks the position unknown. A frame
    /// the ledger did not expect makes the position unknown.
    pub(crate) fn reserve(&mut self, sequence: u64, bytes: u64) -> Result<(), CommitRefusal> {
        let (commits, unarchived) = self.unarchived()?;
        let ledger = self.ledger.ok_or(CommitRefusal::ArchivePositionUnknown)?;
        if ledger.sequence.checked_add(1) != Some(sequence) {
            self.mark_unknown("ledger_diverged");
            return Err(CommitRefusal::ArchivePositionUnknown);
        }
        let Some(total) = ledger.bytes.checked_add(bytes) else {
            self.mark_unknown("ledger_overflow");
            return Err(CommitRefusal::ArchivePositionUnknown);
        };
        if commits >= self.budget.commits || unarchived.saturating_add(bytes) > self.budget.bytes {
            return Err(CommitRefusal::UnarchivedBudgetExceeded);
        }
        self.ledger = Some(Ledger {
            sequence,
            bytes: total,
        });
        Ok(())
    }

    pub(crate) fn position_known(&self) -> bool {
        matches!(self.position, Position::Known { .. })
    }

    /// A synchronous reply must cover the entire local ledger, not just a
    /// matching remote sequence that this attempt has never confirmed.
    pub(crate) fn fully_archived(&self, sequence: u64) -> bool {
        self.ledger
            .is_some_and(|ledger| ledger.sequence == sequence)
            && self.unarchived() == Ok((0, 0))
    }

    /// Marks the position unknown. Returns whether it was known.
    pub(crate) fn mark_unknown(&mut self, reason: &'static str) -> bool {
        self.generation = self.generation.wrapping_add(1);
        let known = matches!(self.position, Position::Known { .. });
        self.position = Position::Unknown(reason);
        known
    }

    /// DD-009 S3 (e): `current` is the authority record an archive
    /// publication observed in place of the head it expected (a lost head
    /// CAS). It still names this writer and epoch, so the head moved without
    /// a transfer. A head at the archived position's sequence keeps the
    /// position: a provisioning hold rewrites the same record, and another
    /// set at that sequence archives the same frames. Any other head makes
    /// it unknown, because the authority no longer names a position this
    /// attempt confirmed. Returns whether it was known.
    pub(crate) fn head_moved(&mut self, current: &Observed) -> bool {
        let Position::Known { sequence, .. } = self.position else {
            return false;
        };
        if current
            .record
            .head
            .as_ref()
            .is_some_and(|head| head.sequence == sequence)
        {
            return false;
        }
        self.mark_unknown("head_moved")
    }

    /// Cuts the ledger for a snapshot of a database whose sequence was read
    /// under the same lock. A database that committed outside the ledger
    /// makes the position unknown. After a first-head conflict no cut is
    /// taken: the latch can never open, so nothing more is uploaded.
    pub(crate) fn cut_snapshot(
        &mut self,
        database_sequence: u64,
    ) -> Result<CutToken, CommitRefusal> {
        if self.first_head == FirstHeadState::Conflict {
            return Err(CommitRefusal::ArchivePositionUnknown);
        }
        let Some(ledger) = self.ledger else {
            return Err(CommitRefusal::ArchivePositionUnknown);
        };
        if ledger.sequence != database_sequence {
            self.mark_unknown("ledger_diverged");
            return Err(CommitRefusal::ArchivePositionUnknown);
        }
        Ok(CutToken {
            attempt: self.identity.attempt,
            epoch: self.identity.epoch,
            writer_id: self.identity.writer_id.clone(),
            sequence: ledger.sequence,
            bytes: ledger.bytes,
            generation: self.generation,
            continues: None,
        })
    }

    /// Cuts the ledger for a checkpoint `segment` exported from a database
    /// whose sequence was read under the same lock as the export. The
    /// segment must continue exactly the archived position H, reach the
    /// database's sequence C (a truncated segment can never be one HA
    /// checkpoint) and carry exactly the frame bytes the meter reserved
    /// since H. Anything else makes the position unknown, so the next
    /// archive cycle takes a new snapshot.
    pub(crate) fn cut_checkpoint(
        &mut self,
        database_sequence: u64,
        segment: &crate::LogSegment,
    ) -> Result<CutToken, CommitRefusal> {
        let (Position::Known { sequence, bytes }, Some(ledger)) = (self.position, self.ledger)
        else {
            return Err(CommitRefusal::ArchivePositionUnknown);
        };
        let reason = if segment.base_sequence != sequence {
            Some("archive_diverged")
        } else if segment.last_sequence != segment.head_sequence {
            Some("segment_truncated")
        } else if ledger.sequence != database_sequence
            || bytes.checked_add(segment.frames.len() as u64) != Some(ledger.bytes)
        {
            // Frames have positive length, so only the whole tail after H
            // carries exactly the reserved bytes.
            Some("ledger_diverged")
        } else {
            None
        };
        if let Some(reason) = reason {
            self.mark_unknown(reason);
            return Err(CommitRefusal::ArchivePositionUnknown);
        }
        Ok(CutToken {
            attempt: self.identity.attempt,
            epoch: self.identity.epoch,
            writer_id: self.identity.writer_id.clone(),
            sequence: ledger.sequence,
            bytes: ledger.bytes,
            generation: self.generation,
            continues: Some(sequence),
        })
    }

    /// Advances the archived position to exactly a checkpoint `cut` once
    /// its checkpoint is appended. `current` is the authority record read
    /// when ownership was revalidated: its head must be exactly this
    /// checkpoint of this writer's archive. A snapshot cut, a foreign or
    /// stale cut, or a position moved since the cut, confirms nothing; any
    /// other mismatch also makes the position unknown.
    pub(crate) fn confirm_checkpoint(
        &mut self,
        cut: &CutToken,
        receipt: &CheckpointReceipt,
        current: &Observed,
    ) -> Result<(), &'static str> {
        self.check_cut(cut)?;
        let Some(base) = cut.continues else {
            return Err("foreign_cut");
        };
        if !matches!(self.position, Position::Known { sequence, .. } if sequence == base) {
            return Err("stale_cut");
        }
        let identity = &self.identity;
        let record = &current.record;
        let checkpoint = &receipt.checkpoint;
        let named = record.epoch == identity.epoch
            && record.writer_id.as_deref() == Some(identity.writer_id.as_str())
            && record.installation_id == identity.installation_id
            && record.scope_id == identity.scope_id
            && record.lineage == identity.lineage;
        let exact = checkpoint.base_sequence == base
            && checkpoint.sequence == cut.sequence
            && record.head.as_ref().is_some_and(|head| {
                head.epoch == identity.epoch
                    && head.index_sha256.is_some()
                    && head.set_id == receipt.set_id
                    && head.sequence == cut.sequence
                    && head.chain_sha256 == checkpoint.chain_sha256
            });
        if !named || !exact {
            self.mark_unknown("receipt_mismatch");
            return Err("receipt_mismatch");
        }
        self.position = Position::Known {
            sequence: cut.sequence,
            bytes: cut.bytes,
        };
        Ok(())
    }

    fn check_cut(&self, cut: &CutToken) -> Result<(), &'static str> {
        let identity = &self.identity;
        if cut.attempt != identity.attempt
            || cut.epoch != identity.epoch
            || cut.writer_id != identity.writer_id
        {
            return Err("foreign_cut");
        }
        if cut.generation != self.generation {
            return Err("stale_cut");
        }
        Ok(())
    }

    /// The exact-receipt rule both confirmation steps share: `cut` is this
    /// attempt's current cut, and `receipt` exactly this attempt's baseline
    /// head for it, not behind the archived position. A receipt that names
    /// another head also makes the position unknown.
    fn accept_snapshot(
        &mut self,
        cut: &CutToken,
        receipt: &SnapshotReceipt,
    ) -> Result<(), &'static str> {
        self.check_cut(cut)?;
        let identity = &self.identity;
        let record = &receipt.observed.record;
        let named = record.epoch == identity.epoch
            && record.writer_id.as_deref() == Some(identity.writer_id.as_str())
            && record.installation_id == identity.installation_id
            && record.scope_id == identity.scope_id
            && record.lineage == identity.lineage;
        let exact = record.head.as_ref().is_some_and(|head| {
            head.epoch == identity.epoch
                && head.index_sha256.is_none()
                && head.set_id == receipt.set_id
                && head.chain_sha256 == receipt.database_sha256
                && head.sequence == cut.sequence
        });
        if !named || !exact {
            self.mark_unknown("receipt_mismatch");
            return Err("receipt_mismatch");
        }
        // Frames have positive length, so bytes regress exactly with the
        // sequence.
        if let Position::Known { sequence, .. } = self.position
            && cut.sequence < sequence
        {
            return Err("receipt_regressed");
        }
        Ok(())
    }

    /// CR-S4-1b (I-6), step 1 of a snapshot confirmation: checks `cut` and
    /// `receipt` exactly as [`Self::confirm_snapshot`] will, opening and
    /// advancing nothing, and returns the first-head receipt bytes still to
    /// publish. `None` once they are published or the latch is open. The
    /// first receipt accepted here fixes the bytes, so a retry publishes
    /// the same bytes whichever later baseline it confirms.
    pub(crate) fn check_snapshot(
        &mut self,
        cut: &CutToken,
        receipt: &SnapshotReceipt,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        self.accept_snapshot(cut, receipt)?;
        if self.baseline {
            return Ok(None);
        }
        match &self.first_head {
            FirstHeadState::Unbuilt => {
                let bytes = self.first_head_bytes(receipt)?;
                self.first_head = FirstHeadState::Pending(bytes.clone());
                Ok(Some(bytes))
            }
            FirstHeadState::Pending(bytes) => Ok(Some(bytes.clone())),
            FirstHeadState::Published => Ok(None),
            FirstHeadState::Conflict => Err("first_head_conflict"),
        }
    }

    /// I-6, step 2's outcome for `bytes`: only the exact pending bytes,
    /// confirmed at the store, publish the receipt. A conflict is final and
    /// makes the position unknown.
    pub(crate) fn first_head_published(&mut self, bytes: &[u8], outcome: Result<(), Unpublished>) {
        let FirstHeadState::Pending(pending) = &self.first_head else {
            return;
        };
        match outcome {
            Ok(()) if pending.as_slice() == bytes => {
                self.first_head_digest = Some(super::super::cloud_backup::sha_hex(bytes));
                self.first_head = FirstHeadState::Published;
            }
            Err(Unpublished::Conflict) => {
                self.first_head = FirstHeadState::Conflict;
                self.mark_unknown("first_head_conflict");
            }
            _ => {}
        }
    }

    /// This attempt's first-head receipt for its first accepted baseline
    /// `receipt` (I-5). Its head must be at the claim's frozen base when the
    /// claim has one: no frame precedes the first baseline, so the first cut
    /// is at C0, the restored base (I-7).
    fn first_head_bytes(&self, receipt: &SnapshotReceipt) -> Result<Vec<u8>, &'static str> {
        let record = &receipt.observed.record;
        let head = record.head.clone().ok_or("receipt_mismatch")?;
        if record
            .base
            .as_ref()
            .is_some_and(|base| base.sequence != head.sequence)
        {
            return Err("first_head_not_at_base");
        }
        FirstHead {
            schema: FIRST_HEAD_SCHEMA.into(),
            epoch: self.identity.epoch,
            writer_id: self.identity.writer_id.clone(),
            attempt_nonce: self.identity.attempt.hex(),
            claim_receipt_sha256: self.linkage.claim_receipt_sha256.clone(),
            head,
            head_revision: record.revision.clone(),
            head_etag: receipt.observed.etag.clone(),
            memory_binding_generation: self.linkage.memory_binding_generation,
        }
        .encode()
    }

    /// I-6, step 3: confirms a published snapshot as the archived position,
    /// opening the data latch the first time, which needs this attempt's
    /// first-head receipt published. Refuses anything that is not exactly
    /// this attempt's baseline head for this cut, and an inconsistent
    /// receipt also makes the position unknown. Returns whether the latch
    /// opened.
    pub(crate) fn confirm_snapshot(
        &mut self,
        cut: &CutToken,
        receipt: &SnapshotReceipt,
    ) -> Result<bool, &'static str> {
        self.accept_snapshot(cut, receipt)?;
        if !self.baseline && self.first_head != FirstHeadState::Published {
            return Err("first_head_unpublished");
        }
        self.position = Position::Known {
            sequence: cut.sequence,
            bytes: cut.bytes,
        };
        let opened = !self.baseline;
        self.baseline = true;
        Ok(opened)
    }

    pub(super) fn build_admission_record(
        &mut self,
        receipt: &SnapshotReceipt,
        observed: &Observed,
    ) -> Result<(), &'static str> {
        self.admission_record.build(
            &self.identity,
            &self.linkage,
            self.first_head_digest.as_deref(),
            receipt.observed.record.head.as_ref(),
            observed,
        )
    }

    /// Structured log fields; no secret and no record content.
    pub(crate) fn log_fields(&self) -> Value {
        let (position, unknown) = match self.position {
            Position::Known { sequence, .. } => (Some(sequence), None),
            Position::Unknown(reason) => (None, Some(reason)),
        };
        let writer: String = self.identity.writer_id.chars().take(8).collect();
        let attempt: String = self.identity.attempt.hex().chars().take(8).collect();
        json!({
            "epoch": self.identity.epoch,
            "writer_prefix": writer,
            "attempt_prefix": attempt,
            "baseline_confirmed": self.baseline,
            "archived_sequence": position,
            "unknown_reason": unknown,
            "first_head": self.first_head.label(),
            "admission_record": self.admission_record.label(),
        })
    }
}

#[cfg(test)]
pub(in crate::server) mod tests {
    use super::super::attempt::AttemptNonce;
    use super::super::{State, WriterFence};
    use super::*;
    use crate::server::authority::{AuthorityStore, Claim, HeadRef};
    use crate::server::cloud_backup::{fake::Memory, new_set_id};
    use serde_json::{Value, json};
    use std::sync::Arc;

    pub(in crate::server) fn target() -> Value {
        json!({"account":"vlitebackup","container":"vlite-data",
            "coordination_container":"vlite-meta","prefix":"vlite/prod/"})
    }

    /// The identity S2 would hand over for `claim` and the startup attempt
    /// `[nonce; 16]`, on the authority the fence fixtures create.
    pub(in crate::server) fn attempt_identity(claim: &Claim, nonce: u8) -> AttemptIdentity {
        AttemptIdentity {
            installation_id: "installation".into(),
            scope_id: "scope".into(),
            lineage: "0123456789abcdef".into(),
            target: serde_json::from_value(target()).unwrap(),
            epoch: claim.epoch,
            writer_id: claim.writer_id.clone(),
            attempt: AttemptNonce::new([nonce; 16]),
        }
    }

    /// The claim facts S2 would hand over beside the identity (CR-S4-1a
    /// I-4): a claim receipt digest and a memory-binding generation. The
    /// generation is 0, the real value: a disposable writer refuses any
    /// memory-bindings file at startup (coordinator decision 27).
    pub(in crate::server) fn claim_linkage() -> ClaimLinkage {
        ClaimLinkage {
            claim_receipt_sha256: "5c".repeat(32),
            memory_binding_generation: 0,
        }
    }

    /// A serving DD-009 disposable fence over `memory`, claimed like the
    /// legacy fence fixtures, for the startup attempt `[nonce; 16]`.
    pub(in crate::server) fn disposable_fence(
        memory: &Arc<Memory>,
        budget: Budget,
        nonce: u8,
    ) -> (AuthorityStore, Claim, WriterFence) {
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let prepared = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let (claim, _) = store.claim(&prepared, 1).unwrap();
        let fence = WriterFence::disposable(
            AuthorityStore::new(memory.clone(), "test/".into()),
            claim.clone(),
            attempt_identity(&claim, nonce),
            claim_linkage(),
            budget,
        )
        .unwrap();
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        (store, claim, fence)
    }

    /// What `Sets::publish_ha` returns for a baseline of the cut at
    /// `sequence`: the exact observation of this writer's head CAS.
    pub(in crate::server) fn receipt(
        store: &AuthorityStore,
        claim: &Claim,
        sequence: u64,
        set: u64,
    ) -> SnapshotReceipt {
        let set_id = new_set_id(1_700_000_000_000 + set).unwrap();
        let database_sha256 = format!("{set:064x}");
        let current = store.read().unwrap();
        let observed = store
            .advance_head(
                claim,
                &current,
                HeadRef {
                    epoch: claim.epoch,
                    set_id: set_id.clone(),
                    manifest_sha256: "a".repeat(64),
                    index_sha256: None,
                    sequence,
                    chain_sha256: database_sha256.clone(),
                },
            )
            .unwrap();
        SnapshotReceipt {
            observed,
            set_id,
            database_sha256,
        }
    }

    pub(in crate::server) fn identity() -> AttemptIdentity {
        AttemptIdentity {
            installation_id: "0123456789abcdef".into(),
            scope_id: "tenant-a".into(),
            lineage: "00000000000000aa".into(),
            target: serde_json::from_value(target()).unwrap(),
            epoch: 3,
            writer_id: "0123456789abcdef0123456789abcdef".into(),
            attempt: AttemptNonce::new([7; 16]),
        }
    }

    fn claim(identity: &AttemptIdentity) -> Claim {
        Claim {
            writer_id: identity.writer_id.clone(),
            epoch: identity.epoch,
            revision: "a".repeat(32),
        }
    }

    pub(in crate::server) fn budget(commits: u64, bytes: u64) -> Value {
        json!({"max_unarchived_commits": commits, "max_unarchived_bytes": bytes})
    }

    fn policy(budget: Option<Value>) -> Policy {
        let mut value = json!({"target": target(), "enabled": true, "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": 60}});
        if let Some(budget) = budget {
            value["disposable_writer"] = budget;
        }
        serde_json::from_value(value).unwrap()
    }

    /// DD-009 S3 (a): the budget alone never converts a writer, and an
    /// enrolled attempt without a complete budget never starts.
    #[test]
    fn disposable_profile_needs_both_enrollment_and_budget() {
        let legacy = policy(None);
        let budgeted = policy(Some(budget(5, 4096)));
        assert_eq!(bind(None, None).unwrap(), Profile::Legacy);
        assert_eq!(bind(None, Some(&legacy)).unwrap(), Profile::Legacy);
        assert_eq!(
            bind(Some(identity()), Some(&budgeted)).unwrap(),
            Profile::Disposable {
                identity: identity(),
                budget: Budget {
                    commits: 5,
                    bytes: 4096
                },
            }
        );
        assert_eq!(
            bind(Some(identity()), Some(&policy(Some(budget(0, 0))))).unwrap(),
            Profile::Disposable {
                identity: identity(),
                budget: Budget {
                    commits: 0,
                    bytes: 0
                },
            }
        );
        for (enrollment, policy, why) in [
            (None, Some(&budgeted), "a budget without enrollment"),
            (Some(identity()), None, "an enrollment without a policy"),
            (
                Some(identity()),
                Some(&legacy),
                "an enrollment without a budget",
            ),
        ] {
            let error = bind(enrollment, policy).unwrap_err();
            assert!(
                error.starts_with("invalid_arguments: archive_policy_invalid: "),
                "{why}: {error}"
            );
        }
        let mut elsewhere = identity();
        elsewhere.target.prefix = "vlite/other/".into();
        let error = bind(Some(elsewhere), Some(&budgeted)).unwrap_err();
        assert!(
            error.starts_with("writer_authority_target_mismatch: "),
            "{error}"
        );
    }

    /// DD-009 S3 (a): S3 consumes S2's identity as evidence and refuses one
    /// that is malformed or does not name the claim (never a synthesized E).
    #[test]
    fn attempt_identity_must_be_well_formed_and_name_the_claim() {
        let good = identity();
        good.check(&claim(&good)).unwrap();
        let mut cases: Vec<(&str, AttemptIdentity, Claim)> = Vec::new();
        let mut push = |why, change: &dyn Fn(&mut AttemptIdentity, &mut Claim)| {
            let (mut identity, mut claim) = (identity(), claim(&identity()));
            change(&mut identity, &mut claim);
            cases.push((why, identity, claim));
        };
        push("zero nonce", &|i, _| i.attempt = AttemptNonce::new([0; 16]));
        push("epoch zero", &|i, c| {
            i.epoch = 0;
            c.epoch = 0;
        });
        push("E differs from the claim", &|i, _| i.epoch = 4);
        push("writer differs from the claim", &|i, _| {
            i.writer_id = "f".repeat(32);
        });
        push("short lineage", &|i, _| i.lineage = "00aa".into());
        push("uppercase lineage", &|i, _| {
            i.lineage = "00000000000000AA".into()
        });
        push("short writer", &|i, c| {
            i.writer_id = "abc".into();
            c.writer_id = "abc".into();
        });
        push("empty installation", &|i, _| i.installation_id.clear());
        push("bad scope", &|i, _| i.scope_id = "tenant/a".into());
        push("invalid target", &|i, _| i.target.account = "Bad".into());
        for (why, identity, claim) in cases {
            assert!(identity.check(&claim).is_err(), "{why}");
        }
    }

    /// A claim on a fresh authority over its own store, for the pure tests.
    fn fresh_claim() -> (Arc<Memory>, AuthorityStore, Claim) {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let prepared = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let (claim, _) = store.claim(&prepared, 1).unwrap();
        (memory, store, claim)
    }

    /// DD-009 CR-S4-1a (I-4): S3 refuses a malformed claim linkage, which
    /// the first-head receipt would bind, before any fence exists.
    #[test]
    fn claim_linkage_must_be_well_formed() {
        claim_linkage().check().unwrap();
        let mut largest = claim_linkage();
        largest.memory_binding_generation = (1 << 53) - 1;
        largest.check().unwrap();
        type Change = fn(&mut ClaimLinkage);
        let cases: [(&str, Change); 4] = [
            ("short digest", |l| l.claim_receipt_sha256.truncate(63)),
            ("uppercase digest", |l| {
                l.claim_receipt_sha256 = "5C".repeat(32)
            }),
            ("empty digest", |l| l.claim_receipt_sha256.clear()),
            ("generation above 2^53 - 1", |l| {
                l.memory_binding_generation = 1 << 53
            }),
        ];
        let (memory, _, claim) = fresh_claim();
        for (why, change) in cases {
            let mut linkage = claim_linkage();
            change(&mut linkage);
            assert!(linkage.check().is_err(), "{why}");
            let fence = WriterFence::disposable(
                AuthorityStore::new(memory.clone(), "test/".into()),
                claim.clone(),
                attempt_identity(&claim, 9),
                linkage,
                Budget {
                    commits: 1,
                    bytes: 1,
                },
            );
            assert!(fence.is_err(), "{why}");
        }
    }

    /// DD-009 CR-S4-1b (I-6), the pure state: the first baseline opens the
    /// latch only once its first-head receipt is published. The first
    /// accepted receipt fixes the bytes and every retry gets them back. A
    /// refused or unresolved write, or other bytes confirmed, publish
    /// nothing. A conflict is final. Later baselines publish nothing.
    #[test]
    fn a_first_baseline_opens_only_after_its_receipt_is_published() {
        let (_, store, claim) = fresh_claim();
        let fresh = || {
            let budget = Budget {
                commits: 5,
                bytes: 1 << 20,
            };
            let mut admission =
                Admission::new(attempt_identity(&claim, 9), claim_linkage(), budget);
            admission.begin_ledger(4).unwrap();
            admission
        };
        let mut admission = fresh();
        let cut = admission.cut_snapshot(4).unwrap();
        let first = receipt(&store, &claim, 4, 1);
        assert_eq!(
            admission.confirm_snapshot(&cut, &first),
            Err("first_head_unpublished")
        );
        assert_eq!(admission.admit_reads(), Err(CommitRefusal::ArchiveNotReady));
        let bytes = admission
            .check_snapshot(&cut, &first)
            .unwrap()
            .expect("the first baseline has a receipt to publish");
        let written = super::super::first_head::decode_first_head(&bytes).unwrap();
        assert_eq!(Some(written.head), first.observed.record.head.clone());
        assert_eq!(written.head_etag, first.observed.etag);
        let cut = admission.cut_snapshot(4).unwrap();
        let second = receipt(&store, &claim, 4, 2);
        assert_eq!(
            admission.check_snapshot(&cut, &second),
            Ok(Some(bytes.clone()))
        );
        for outcome in [Err(Unpublished::Failed), Err(Unpublished::Unresolved)] {
            admission.first_head_published(&bytes, outcome);
            assert_eq!(
                admission.confirm_snapshot(&cut, &second),
                Err("first_head_unpublished"),
                "{outcome:?}"
            );
        }
        let mut other = bytes.clone();
        other.push(b' ');
        admission.first_head_published(&other, Ok(()));
        assert_eq!(
            admission.confirm_snapshot(&cut, &second),
            Err("first_head_unpublished")
        );
        assert_eq!(
            admission.check_snapshot(&cut, &second),
            Ok(Some(bytes.clone()))
        );
        admission.first_head_published(&bytes, Ok(()));
        assert_eq!(admission.check_snapshot(&cut, &second), Ok(None));
        assert_eq!(admission.confirm_snapshot(&cut, &second), Ok(true));
        admission.admit_reads().unwrap();
        let cut = admission.cut_snapshot(4).unwrap();
        let third = receipt(&store, &claim, 4, 3);
        assert_eq!(admission.check_snapshot(&cut, &third), Ok(None));
        assert_eq!(admission.confirm_snapshot(&cut, &third), Ok(false));

        let mut admission = fresh();
        let cut = admission.cut_snapshot(4).unwrap();
        let fourth = receipt(&store, &claim, 4, 4);
        let bytes = admission.check_snapshot(&cut, &fourth).unwrap().unwrap();
        admission.first_head_published(&bytes, Err(Unpublished::Conflict));
        assert!(!admission.position_known());
        assert_eq!(
            admission.cut_snapshot(4),
            Err(CommitRefusal::ArchivePositionUnknown)
        );
        assert!(admission.confirm_snapshot(&cut, &fourth).is_err());
        assert_eq!(admission.admit_reads(), Err(CommitRefusal::ArchiveNotReady));
    }
}
