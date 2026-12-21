//! DD-009 S2 slice C2d: a disposable attempt's work port, B2's
//! [`AttemptWork`] (`dd009-s3-admission.md`, "B2 ↔ C port"), over the image
//! volume's capacity ledger (C1) and the attempt's own work journal (C2b) at
//! `<attempt>/work/`.
//!
//! Each call makes its durable record before it answers and fails closed:
//! - a spool's peak is reserved on the ledger, then journaled; a journal
//!   that refuses leaves the reservation charged;
//! - a materialized spool is journaled, then its whole reservation is
//!   released, once: the walk already counts the file in U (ruling 1 on the
//!   C1″ review). An unsettled spool keeps its charge;
//! - an upload step is journaled before its first store write, and its
//!   settlement keeps every unconfirmed object as debt (ruling 2);
//! - a superseded spool's reclamation (decision 31(c)) is journaled before
//!   the runtime unlinks it, once, and only for a materialized spool of
//!   exactly its settled bytes at its own staging path. Nothing is refunded:
//!   its reservation was released at `Materialized`;
//! - a release is never retried, and nothing is deleted.

use std::path::PathBuf;

use super::super::super::{
    cloud_backup::work::{
        AttemptWork, HeadOutcome, Reclamation, Settlement, Spool, SpoolOutcome, UploadBatch,
        UploadKind, UploadTicket, work_id,
    },
    image_quarantine::{self, Context, Evidence, Peak, Reservation, Unknown},
    writer_fence::attempt::AttemptIdentity,
};
use super::super::image::{
    capacity::Volume,
    journal::{
        Entry, HeadRecord, ReclaimRecord, ReservationRecord, SpoolSettle, SupersedingRecord,
        UploadKindRecord, UploadObject, WorkJournal,
    },
};

/// The archive runtime's spool directory under the attempt's backup-state
/// (`backup_policy`'s `STAGING`): every spool the port accounts for is
/// `{backup-state}/staging/{name}` (`Spool::path`).
pub(super) const STAGING: &str = "staging";

/// Agent decision 8: samples of the volume's ledger a reservation takes when
/// another writer of the same volume moves it between a sample and its CAS,
/// or the lock wait runs out. Nothing is charged before the CAS succeeds, so
/// a re-sample repeats nothing.
const RESERVE_SAMPLES: usize = 4;

/// Reserves `peak` for `owner`'s `work` on `volume`'s ledger by S6's sample
/// CAS, re-sampling only on `Changed` ([`resample`]): the restore's
/// reservation at startup and each snapshot spool's.
pub(super) fn reserve(
    volume: &Volume,
    context: &Context,
    owner: &str,
    work: &str,
    peak: Peak,
) -> Evidence<Reservation> {
    let port = volume.work(owner, work);
    resample(|| image_quarantine::reserve(&port, context, volume.id(), peak.clone()))
}

/// Agent decision 8: takes a reservation's sample again while the ledger
/// moved between a sample and its CAS (`Changed`), up to
/// [`RESERVE_SAMPLES`] samples in all. Any other answer is final at once.
pub(super) fn resample<T>(mut reserve: impl FnMut() -> Evidence<T>) -> Evidence<T> {
    let mut samples = 1;
    loop {
        match reserve() {
            Err(Unknown::Changed) if samples < RESERVE_SAMPLES => samples += 1,
            result => return result,
        }
    }
}

/// The port of one claimed disposable attempt. Built once, at its claim,
/// from the attempt's prepared image; its journal is never reopened.
pub(in crate::server) struct DisposableWork {
    identity: AttemptIdentity,
    owner: String,
    context: Context,
    pub(super) volume: Volume,
    journal: WorkJournal,
    /// `{backup-state}/staging` of the attempt.
    staging: PathBuf,
}

impl DisposableWork {
    pub(super) fn new(
        identity: AttemptIdentity,
        context: Context,
        volume: Volume,
        journal: WorkJournal,
        staging: PathBuf,
    ) -> Self {
        Self {
            owner: identity.attempt.hex(),
            identity,
            context,
            volume,
            journal,
            staging,
        }
    }
}

impl AttemptWork for DisposableWork {
    fn attempt(&self) -> &AttemptIdentity {
        &self.identity
    }

    fn reserve_spool(&self, spool: &Spool) -> Evidence<Reservation> {
        // Only the attempt's own spools, so a reclamation's path is the one
        // its registration implies.
        if spool.path != self.staging.join(&spool.name) {
            return Err(Unknown::Invalid("spool path"));
        }
        let peak = Peak {
            additional_bytes: spool.source_bytes,
            inodes: 1,
        };
        let reservation = reserve(&self.volume, &self.context, &self.owner, &spool.name, peak)?;
        self.journal.append(&Entry::SpoolReserved {
            spool: spool.name.clone(),
            source_bytes: spool.source_bytes,
            reservation: ReservationRecord {
                id: reservation.id.clone(),
                sample_revision: reservation.sample_revision,
                additional_bytes: reservation.peak.additional_bytes,
                inodes: reservation.peak.inodes,
            },
        })?;
        Ok(reservation)
    }

    fn settle_spool(
        &self,
        spool: &Spool,
        reservation: &Reservation,
        outcome: SpoolOutcome,
    ) -> Evidence<()> {
        let settled = |outcome| Entry::SpoolSettled {
            spool: spool.name.clone(),
            reservation_id: reservation.id.clone(),
            outcome,
        };
        match outcome {
            SpoolOutcome::Materialized { bytes } => {
                self.journal
                    .append(&settled(SpoolSettle::Materialized { bytes }))?;
                self.volume.release(
                    &reservation.id,
                    reservation.peak.additional_bytes,
                    reservation.peak.inodes,
                )
            }
            SpoolOutcome::Unsettled { reason } => {
                self.journal.append(&settled(SpoolSettle::Unsettled {
                    reason: reason.into(),
                }))
            }
        }
    }

    fn register_uploads(&self, batch: &UploadBatch) -> Evidence<UploadTicket> {
        let ticket = work_id().map_err(|_| Unknown::Unreadable("work id"))?;
        self.journal.append(&Entry::UploadsRegistered {
            ticket: ticket.clone(),
            set_id: batch.set_id.clone(),
            upload: match batch.kind {
                UploadKind::Baseline => UploadKindRecord::Baseline,
                UploadKind::Checkpoint => UploadKindRecord::Checkpoint,
            },
            objects: batch
                .objects
                .iter()
                .map(|object| UploadObject {
                    name: object.name.clone(),
                    role: object.role.into(),
                    sha256: object.sha256.clone(),
                    bytes: object.bytes,
                })
                .collect(),
        })?;
        Ok(UploadTicket(ticket))
    }

    fn settle_uploads(&self, ticket: &UploadTicket, settled: &Settlement) -> Evidence<()> {
        self.journal.append(&Entry::UploadsSettled {
            ticket: ticket.0.clone(),
            confirmed: settled.confirmed.clone(),
            head: match &settled.head {
                HeadOutcome::Advanced(head) => HeadRecord::Advanced { head: head.clone() },
                HeadOutcome::NotAdvanced => HeadRecord::NotAdvanced,
                HeadOutcome::Unknown => HeadRecord::Unknown,
            },
        })
    }

    fn reclaim_spool(&self, reclamation: &Reclamation) -> Evidence<()> {
        let by = &reclamation.superseded_by;
        self.journal.reclaim(
            &self.staging,
            &reclamation.path,
            &ReclaimRecord {
                spool: reclamation.spool.clone(),
                bytes: reclamation.bytes,
                set_id: reclamation.set_id.clone(),
                head: reclamation.head.clone(),
                superseded_by: SupersedingRecord {
                    set_id: by.set_id.clone(),
                    head: by.head.clone(),
                    revision: by.revision.clone(),
                    etag: by.etag.clone(),
                },
            },
        )
    }
}
