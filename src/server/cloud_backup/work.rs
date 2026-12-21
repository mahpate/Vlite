//! DD-009 S6 slice B2: a disposable writer's archive work, accounted to its
//! startup attempt through the port S2's slice C implements
//! (`dd009-s3-admission.md`, "B2 ↔ C port"; decision 24(d), (e) and (j)).
//!
//! - Local work: each snapshot's spool, a copy of the database in the
//!   attempt's `backup-state/staging`, is reserved before it exists and
//!   settled after the copy. It is retained until a later confirmed
//!   snapshot of the same attempt supersedes it. The runtime then journals
//!   its reclamation here before it unlinks the file (decision 31(c),
//!   `backup_policy::reclaim`).
//! - Shared work: each HA baseline or checkpoint registers every data-store
//!   object it can create before its first store write, and settles after
//!   it ends, whatever its outcome.
//! - Restore: a [`RestorePermit`] carries C's reservation for one exact
//!   base, and [`Sets::restore_permitted`] downloads and replays that base
//!   through the shared download and replay code, with strict space checks.
//!
//! Nothing here deletes, renames, truncates or reuses anything, and nothing
//! asks C for a refund: an ambiguous reservation or registration stays
//! charged or open in C.
use super::archive::{Replayed, RestorePlan};
use super::*;
use crate::server::authority::HeadRef;
use crate::server::image_quarantine::{Evidence, Reservation, Unknown};
use crate::server::writer_authority::image::space_error;
use crate::server::writer_fence::attempt::{AttemptIdentity, AttemptNonce};

/// The role a step's manifest is registered under: the manifest is not one
/// of the objects it lists.
pub(in crate::server) const ROLE_MANIFEST: &str = "ha_manifest";

/// The protocol of S3's accepted B2 capability (`s3-b2`, decision 41
/// section 1.6): [`AttemptWork`] and the B2 runtime that drives it
/// (`dd009-s3-admission.md`). A D9 prerequisite and W1b's `s3-b2` entry
/// must both name it. Bump it when that contract changes, so evidence for
/// the earlier contract no longer qualifies.
pub(in crate::server) const S3B2_PROTOCOL: &str = "vlite.s3-b2/1";

/// One attempt's work: C's capacity ledger on the attempt's private volume
/// and its durable work journal. Implemented by C, called by B2. Every
/// method blocks for a bounded time and fails closed.
pub(in crate::server) trait AttemptWork: Send + Sync {
    /// The attempt this port accounts for.
    fn attempt(&self) -> &AttemptIdentity;
    /// Local work, before the spool file exists: register it and reserve
    /// its peak on the attempt's volume.
    fn reserve_spool(&self, spool: &Spool) -> Evidence<Reservation>;
    /// After the copy: charge the spool, or keep its reservation charged.
    fn settle_spool(
        &self,
        spool: &Spool,
        reservation: &Reservation,
        outcome: SpoolOutcome,
    ) -> Evidence<()>;
    /// Shared work, before the first store write of one HA baseline or
    /// checkpoint.
    fn register_uploads(&self, batch: &UploadBatch) -> Evidence<UploadTicket>;
    /// After that step ends, whatever its outcome.
    fn settle_uploads(&self, ticket: &UploadTicket, settled: &Settlement) -> Evidence<()>;
    /// Decision 31(c): durably journals the intent to reclaim one
    /// superseded spool, before its unlink. It refuses unless the spool's
    /// registration is open in this attempt's journal: at exactly `path`,
    /// with a `Materialized` settle of exactly `bytes` and no reclaim entry
    /// since it was registered. The entry closes that registration; a later
    /// registration of the same name opens it again (C2's open state,
    /// review 9e5b16c8 F2). A name is not unique for the attempt's life, so
    /// the caller binds each reclamation to its own file. Every error means
    /// the spool is retained, and is never retried.
    fn reclaim_spool(&self, reclamation: &Reclamation) -> Evidence<()>;
}

/// One snapshot's spool: local work of the attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Spool {
    /// `snapshot-{32 lowercase hex}.vlite`: 16 fresh random bytes, the work id.
    pub name: String,
    /// `{backup-state}/staging/{name}`, the attempt's own runtime directory.
    pub path: PathBuf,
    /// The database length read under the write lock: exactly the bytes copied.
    pub source_bytes: u64,
}

impl Spool {
    /// A spool of `source_bytes` with a fresh name under `staging`.
    pub(in crate::server) fn new(staging: &FilePath, source_bytes: u64) -> Result<Self, ApiError> {
        let name = format!("snapshot-{}.vlite", work_id()?);
        Ok(Self {
            path: staging.join(&name),
            name,
            source_bytes,
        })
    }

    /// Refuses a reservation that does not bind this spool: an empty id,
    /// sample revision 0, fewer bytes than the spool's or no inode.
    pub(in crate::server) fn check(&self, reservation: &Reservation) -> Result<(), ApiError> {
        if reservation.id.is_empty()
            || reservation.sample_revision == 0
            || reservation.peak.additional_bytes < self.source_bytes
            || reservation.peak.inodes == 0
        {
            return Err(unavailable(format!(
                "the attempt's work ledger answered a reservation that does not bind the snapshot spool {}",
                self.name
            )));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum SpoolOutcome {
    /// Created, copied and synced, `bytes` long.
    Materialized { bytes: u64 },
    /// Not created, not completed, or of unknown outcome.
    Unsettled { reason: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) enum UploadKind {
    Baseline,
    Checkpoint,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct UploadEntry {
    /// The full object key.
    pub name: String,
    pub role: &'static str,
    pub sha256: String,
    /// Exact, so also the byte ceiling.
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct UploadBatch {
    pub set_id: String,
    pub kind: UploadKind,
    /// Every data-store object the step can create.
    pub objects: Vec<UploadEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct UploadTicket(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) enum HeadOutcome {
    /// The head CAS returned this head.
    Advanced(HeadRef),
    /// Everything else: no CAS, a refused or lost CAS, an earlier failure.
    NotAdvanced,
    /// Only an unresolved head CAS.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Settlement {
    /// Objects whose exact bytes were read back.
    pub confirmed: Vec<String>,
    pub head: HeadOutcome,
}

/// Decision 31(c): one superseded spool's reclamation, journaled before
/// its unlink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Reclamation {
    /// The spool's work id, `snapshot-{32 hex}.vlite`.
    pub spool: String,
    /// `{backup-state}/staging/{spool}`.
    pub path: PathBuf,
    /// Its `Materialized` length.
    pub bytes: u64,
    /// The set it materialized.
    pub set_id: String,
    /// That set's confirmed head, from its own receipt.
    pub head: HeadRef,
    pub superseded_by: Superseding,
}

/// A confirmed set and its receipt (`admission::SnapshotReceipt`): the
/// observation its head CAS returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Superseding {
    pub set_id: String,
    /// `observed.record.head`.
    pub head: HeadRef,
    /// `observed.record.revision`.
    pub revision: String,
    /// `observed.etag`.
    pub etag: String,
}

impl Superseding {
    /// `set_id`'s receipt, from the observation its head CAS returned:
    /// `None` unless that head names `set_id`.
    pub(in crate::server) fn of(
        set_id: &str,
        observed: &crate::server::authority::Observed,
    ) -> Option<Self> {
        let head = observed.record.head.clone()?;
        (head.set_id == set_id).then(|| Self {
            set_id: set_id.to_owned(),
            head,
            revision: observed.record.revision.clone(),
            etag: observed.etag.clone(),
        })
    }
}

/// A fresh work id: 16 random bytes in lowercase hex.
pub(in crate::server) fn work_id() -> Result<String, ApiError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(hex(&bytes))
}

/// 503 `writer_attempt_work_unavailable`: the port did not admit the work,
/// or its exclusivity or durability is unproven.
pub(in crate::server) fn unavailable(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "writer_attempt_work_unavailable",
        message,
    )
}

/// A port refusal before an effect (port section, item 4): `Capacity` is
/// 507 `writer_image_space_insufficient`, every other variant 503
/// `writer_attempt_work_unavailable`.
pub(in crate::server) fn refusal(unknown: &Unknown, what: &str) -> ApiError {
    match unknown {
        Unknown::Capacity => space_error(format!(
            "the attempt's volume has no reservable space for {what}"
        )),
        other => unavailable(format!(
            "the attempt's work ledger did not admit {what}: {other:?}"
        )),
    }
}

/// A failed settle after an effect changes nothing: the item stays charged
/// or open in C, the safe default. It is only logged.
pub(in crate::server) fn unsettled(work: &str, item: &str, error: &Unknown) {
    crate::server::logs::stderr(
        "warn",
        "cloud_backup",
        serde_json::json!({"event":"writer_attempt_work_unsettled","work":work,"item":item,
            "error":format!("{error:?}")})
        .to_string(),
    );
}

/// How a registered step ended, for its settlement.
pub(in crate::server) enum Ended {
    /// The step returned its head.
    Advanced,
    /// The step failed with an unresolved authority write.
    Unresolved,
    /// Any other failure.
    Failed,
}

/// The upload registration of one HA baseline or checkpoint step (port
/// section, item 2). Without a port it does nothing. It has no `Drop`: a
/// step that unwinds leaves its ticket open, which is possibly-late debt.
pub(in crate::server) struct Step {
    work: Option<Arc<dyn AttemptWork>>,
    ticket: Option<UploadTicket>,
    confirmed: Vec<String>,
    head: Option<HeadRef>,
}

impl Step {
    pub(in crate::server) fn new(work: Option<Arc<dyn AttemptWork>>) -> Self {
        Self {
            work,
            ticket: None,
            confirmed: Vec::new(),
            head: None,
        }
    }

    /// Before the step's first store write: registers every data-store
    /// object it can create. A refusal returns before any write.
    pub(in crate::server) fn register(
        &mut self,
        batch: impl FnOnce() -> UploadBatch,
    ) -> Result<(), ApiError> {
        let Some(work) = &self.work else {
            return Ok(());
        };
        let ticket = work
            .register_uploads(&batch())
            .map_err(|error| refusal(&error, "the archive uploads"))?;
        self.ticket = Some(ticket);
        Ok(())
    }

    /// An object whose exact bytes were read back.
    pub(in crate::server) fn confirm(&mut self, name: String) {
        if self.ticket.is_some() {
            self.confirmed.push(name);
        }
    }

    /// Right before the head CAS that may advance the head to `head`.
    pub(in crate::server) fn head_cas(&mut self, head: &HeadRef) {
        if self.ticket.is_some() {
            self.head = Some(head.clone());
        }
    }

    /// After the step ended, whatever its outcome. Only a CAS this step
    /// tried can make its head unknown; a failed settle is logged only.
    pub(in crate::server) fn settle(self, ended: Ended) {
        let (Some(work), Some(ticket)) = (self.work, self.ticket) else {
            return;
        };
        let head = match (ended, self.head) {
            (Ended::Advanced, Some(head)) => HeadOutcome::Advanced(head),
            (Ended::Advanced, None) | (Ended::Unresolved, Some(_)) => HeadOutcome::Unknown,
            (Ended::Unresolved | Ended::Failed, _) => HeadOutcome::NotAdvanced,
        };
        let settlement = Settlement {
            confirmed: self.confirmed,
            head,
        };
        if let Err(error) = work.settle_uploads(&ticket, &settlement) {
            unsettled("uploads", &ticket.0, &error);
        }
    }
}

/// C's committed restore reservation for one attempt's exact base (port
/// section, item 3). Minted before the claim, so it binds the pre-claim
/// attempt: its nonce and E. Not `Clone`: restoring consumes it. Slice C
/// mints it and restores through it (CR-S3-7).
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(in crate::server) struct RestorePermit {
    attempt: AttemptNonce,
    epoch: u64,
    base: HeadRef,
    plan: RestorePlan,
    reservation: Reservation,
    destination: PathBuf,
}

impl RestorePermit {
    /// Refuses `Unknown::Invalid` for an all-zero nonce, E = 0, a base that
    /// does not precede E, an empty reservation id, sample revision 0 or no
    /// inode; and `Unknown::Capacity` for a peak below the plan's exact
    /// peak (equality admitted), or for a plan whose exact peak exceeds
    /// `u64` (`exact_peak`).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn new(
        attempt: AttemptNonce,
        epoch: u64,
        base: HeadRef,
        plan: RestorePlan,
        reservation: Reservation,
        destination: PathBuf,
    ) -> Evidence<Self> {
        if attempt.is_zero() || epoch == 0 || base.epoch >= epoch {
            return Err(Unknown::Invalid("restore permit attempt"));
        }
        if reservation.id.is_empty()
            || reservation.sample_revision == 0
            || reservation.peak.inodes == 0
        {
            return Err(Unknown::Invalid("restore permit reservation"));
        }
        match exact_peak(&plan) {
            Some(needed) if reservation.peak.additional_bytes >= needed => {}
            _ => return Err(Unknown::Capacity),
        }
        Ok(Self {
            attempt,
            epoch,
            base,
            plan,
            reservation,
            destination,
        })
    }
}

/// The exact peak `RestorePlan::needed` estimates, 2(D + S_seg) + B and the
/// margin, or `None` past `u64`, where that estimate saturates (pool review
/// 852b99d6). A permit's plan therefore never saturates, and its later
/// space checks may use the estimate.
fn exact_peak(plan: &RestorePlan) -> Option<u64> {
    plan.database
        .checked_add(plan.segments)?
        .checked_mul(2)?
        .checked_add(plan.bundle)?
        .checked_add(super::RESTORE_SPACE_MARGIN)
}

/// How a download or a replay checks its space.
#[derive(Clone, Copy)]
pub(in crate::server) enum Space<'a> {
    /// The legacy check, skipped where free space is not measurable.
    Legacy,
    /// A permit's exact base and plan: strict (port section, item 3).
    #[cfg_attr(not(test), allow(dead_code))]
    Permit {
        base: &'a HeadRef,
        plan: &'a RestorePlan,
    },
}

impl Space<'_> {
    /// Before the download creates its first file. A permit also requires
    /// the record to name its base's manifest, with the plan's sizes.
    pub(in crate::server) fn before_download(
        &self,
        record: &Record,
        database: &ObjectEntry,
        bundle: &ObjectEntry,
        dir: &FilePath,
    ) -> Result<(), ApiError> {
        match self {
            Self::Legacy => check_restore_space(
                free_bytes(dir),
                restore_space_needed(database.bytes, bundle.bytes),
            ),
            Self::Permit { base, plan } => {
                if record.set_id != base.set_id
                    || record.manifest_sha256 != base.manifest_sha256
                    || database.bytes != plan.database
                    || bundle.bytes != plan.bundle
                {
                    return Err(corrupt(
                        "the permitted base's record or manifest differs from its restore plan",
                    ));
                }
                strict(free_bytes(dir), plan.needed(), dir)
            }
        }
    }

    /// Before the replay of `segments` archived bytes extends the downloaded
    /// database of `database` bytes in `dir`. A permit needs its plan's
    /// remaining peak: `plan.needed()` less what the restore already
    /// allocated there (S2's A2).
    pub(in crate::server) fn before_replay(
        &self,
        database: u64,
        segments: u64,
        dir: &FilePath,
    ) -> Result<(), ApiError> {
        match self {
            Self::Legacy => check_restore_space(
                free_bytes(dir),
                restore_space_needed(database.saturating_add(segments), 0),
            ),
            Self::Permit { plan, .. } => remaining_space(plan, dir),
        }
    }
}

fn remaining_space(plan: &RestorePlan, dir: &FilePath) -> Result<(), ApiError> {
    let allocated = allocated_under(dir).map_err(internal)?;
    strict(
        free_bytes(dir),
        plan.needed().saturating_sub(allocated),
        dir,
    )
}

/// The permit's fail-closed space check: unmeasurable or short free space
/// is 507 `writer_image_space_insufficient`, with no legacy skip.
fn strict(free: Option<u64>, needed: u64, dir: &FilePath) -> Result<(), ApiError> {
    match free {
        Some(free) if free >= needed => Ok(()),
        Some(free) => Err(space_error(format!(
            "the permitted restore needs {needed} free bytes and {free} are free"
        ))),
        None => Err(space_error(format!(
            "the free space at {} cannot be measured, and the permitted restore needs {needed} bytes",
            dir.display()
        ))),
    }
}

/// Bytes allocated to the regular files directly under `dir`: on Unix the
/// blocks the file system allocated, elsewhere their lengths.
pub(in crate::server) fn allocated_under(dir: &FilePath) -> std::io::Result<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(dir)? {
        let meta = entry?.metadata()?;
        if meta.is_file() {
            #[cfg(unix)]
            let allocated = {
                use std::os::unix::fs::MetadataExt;
                meta.blocks().saturating_mul(512)
            };
            #[cfg(not(unix))]
            let allocated = meta.len();
            total = total.saturating_add(allocated);
        }
    }
    Ok(total)
}

impl Sets {
    /// This `Sets` publishes for the port's attempt: HA baselines and
    /// checkpoints register their uploads.
    pub(in crate::server) fn with_attempt_work(mut self, work: Arc<dyn AttemptWork>) -> Self {
        self.work = Some(work);
        self
    }

    /// The only disposable download and replay entrypoint (port section,
    /// item 3). It consumes the permit. Before anything is created, the
    /// destination must be an existing, real, empty directory, and the plan
    /// re-derived from the base's metadata must equal the permit's. Then the
    /// shared download and replay run, each after its strict space check.
    /// Nothing is deleted, renamed or truncated, whatever the outcome.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(in crate::server) fn restore_permitted(
        &self,
        permit: RestorePermit,
        pin_id: &str,
        key: Option<&EncryptionKey>,
    ) -> Result<(Fetched, Option<Replayed>), ApiError> {
        let RestorePermit {
            attempt,
            epoch,
            base,
            plan,
            reservation,
            destination,
        } = permit;
        empty_directory(&destination)?;
        if self.restore_plan_with_key(&base, key)? != plan {
            return Err(corrupt(
                "the permitted base's metadata no longer matches its restore plan",
            ));
        }
        crate::server::logs::stderr(
            "info",
            "cloud_backup",
            serde_json::json!({"event":"writer_restore_permitted","attempt":attempt.hex(),
                "epoch":epoch,"set_id":base.set_id,"sequence":base.sequence,
                "reservation":reservation.id,"needed":plan.needed()})
            .to_string(),
        );
        let space = Space::Permit {
            base: &base,
            plan: &plan,
        };
        let fetched = self.fetch_in_with_key(
            &base.set_id,
            pin_id,
            &destination,
            MAX_DATABASE_BYTES,
            space,
            key,
        )?;
        let replayed =
            self.restore_ha_head_in_with_key(&fetched, &destination, &base, space, key)?;
        // A baseline-only restore skips before_replay. Require the remaining
        // margin before handing off either kind of encrypted image for installation.
        if key.is_some() {
            remaining_space(&plan, &destination)?;
        }
        Ok((fetched, replayed))
    }
}

/// A permit's destination: an existing, real (not a symlink), empty
/// directory. Anything else is 500 `internal_error`, and nothing is created.
#[cfg_attr(not(test), allow(dead_code))]
fn empty_directory(path: &FilePath) -> Result<(), ApiError> {
    let unusable = |why: String| {
        internal(format!(
            "the permitted restore's destination {} {why}",
            path.display()
        ))
    };
    let meta = std::fs::symlink_metadata(path)
        .map_err(|error| unusable(format!("is unusable: {error}")))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(unusable("is not a real directory".into()));
    }
    let mut entries =
        std::fs::read_dir(path).map_err(|error| unusable(format!("cannot be listed: {error}")))?;
    if entries.next().is_some() {
        return Err(unusable("is not empty".into()));
    }
    Ok(())
}

/// Test port: answers like C, records every call in order, and refuses,
/// misbinds, fails or panics where a test asks it to.
#[cfg(test)]
pub(in crate::server) mod fake {
    use super::*;
    use crate::server::image_quarantine::Peak;
    use std::sync::Mutex;

    /// The events of one test, in order: every port call, and whatever
    /// else the test records there (a store spy), so one log orders both.
    #[derive(Clone, Default)]
    pub(in crate::server) struct Events(Arc<Mutex<Vec<String>>>);

    impl Events {
        pub(in crate::server) fn push(&self, event: impl Into<String>) {
            self.0.lock().unwrap().push(event.into());
        }

        pub(in crate::server) fn take(&self) -> Vec<String> {
            std::mem::take(&mut *self.0.lock().unwrap())
        }
    }

    /// A reservation that does not bind its spool.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(in crate::server) enum Unbound {
        EmptyId,
        ZeroRevision,
        ShortBytes,
        NoInode,
    }

    /// What the fake does on its next calls; each entry applies once.
    #[derive(Default)]
    pub(in crate::server) struct Script {
        pub reserve: Option<Unknown>,
        pub unbound: Option<Unbound>,
        pub register: Option<Unknown>,
        pub settle_spool: Option<Unknown>,
        pub settle_uploads: Option<Unknown>,
        /// Refuses the next `reclaim_spool`, after its hook ran.
        pub reclaim: Option<Unknown>,
        /// Panics in this method, after recording the call.
        pub panic_in: Option<&'static str>,
        /// Runs in `reserve_spool`, before it answers.
        #[allow(clippy::type_complexity)]
        pub on_reserve: Option<Box<dyn FnOnce(&Spool) + Send>>,
        /// Runs in `reclaim_spool`, before it answers.
        #[allow(clippy::type_complexity)]
        pub on_reclaim: Option<Box<dyn FnOnce(&Reclamation) + Send>>,
    }

    pub(in crate::server) struct Fake {
        attempt: AttemptIdentity,
        pub events: Events,
        pub script: Mutex<Script>,
        next: std::sync::atomic::AtomicU64,
        /// Every spool reserved, its reservation and its settlement.
        pub spools: Mutex<Vec<(Spool, Reservation, Option<SpoolOutcome>)>>,
        /// Every batch registered, its ticket and its settlement.
        pub batches: Mutex<Vec<(UploadBatch, UploadTicket, Option<Settlement>)>>,
        /// Every reclamation journaled, in order, and whether its spool
        /// file was still present when it was journaled.
        pub reclaims: Mutex<Vec<(Reclamation, bool)>>,
    }

    impl Fake {
        pub(in crate::server) fn new(attempt: AttemptIdentity, events: Events) -> Self {
            Self {
                attempt,
                events,
                script: Mutex::default(),
                next: std::sync::atomic::AtomicU64::new(1),
                spools: Mutex::default(),
                batches: Mutex::default(),
                reclaims: Mutex::default(),
            }
        }

        fn next(&self) -> u64 {
            self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        }

        fn panic_in(&self, method: &str) {
            let armed = self.script.lock().unwrap().panic_in == Some(method);
            if armed {
                self.script.lock().unwrap().panic_in = None;
                panic!("fake attempt work: injected panic in {method}");
            }
        }
    }

    impl AttemptWork for Fake {
        fn attempt(&self) -> &AttemptIdentity {
            &self.attempt
        }

        fn reserve_spool(&self, spool: &Spool) -> Evidence<Reservation> {
            self.events.push(format!(
                "reserve_spool {} {}",
                spool.name, spool.source_bytes
            ));
            self.panic_in("reserve_spool");
            let (refused, unbound, hook) = {
                let mut script = self.script.lock().unwrap();
                (
                    script.reserve.take(),
                    script.unbound.take(),
                    script.on_reserve.take(),
                )
            };
            if let Some(hook) = hook {
                hook(spool);
            }
            if let Some(error) = refused {
                return Err(error);
            }
            let n = self.next();
            let mut reservation = Reservation {
                id: format!("spool-{n}"),
                sample_revision: n,
                peak: Peak {
                    additional_bytes: spool.source_bytes,
                    inodes: 1,
                },
            };
            match unbound {
                Some(Unbound::EmptyId) => reservation.id.clear(),
                Some(Unbound::ZeroRevision) => reservation.sample_revision = 0,
                Some(Unbound::ShortBytes) => reservation.peak.additional_bytes -= 1,
                Some(Unbound::NoInode) => reservation.peak.inodes = 0,
                None => {}
            }
            self.spools
                .lock()
                .unwrap()
                .push((spool.clone(), reservation.clone(), None));
            Ok(reservation)
        }

        fn settle_spool(
            &self,
            spool: &Spool,
            reservation: &Reservation,
            outcome: SpoolOutcome,
        ) -> Evidence<()> {
            self.events.push(match &outcome {
                SpoolOutcome::Materialized { bytes } => {
                    format!("settle_spool {} materialized {bytes}", spool.name)
                }
                SpoolOutcome::Unsettled { reason } => {
                    format!("settle_spool {} unsettled {reason}", spool.name)
                }
            });
            self.panic_in("settle_spool");
            if let Some(entry) = self
                .spools
                .lock()
                .unwrap()
                .iter_mut()
                .find(|(s, r, _)| s == spool && r == reservation)
            {
                entry.2 = Some(outcome);
            }
            match self.script.lock().unwrap().settle_spool.take() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }

        fn register_uploads(&self, batch: &UploadBatch) -> Evidence<UploadTicket> {
            let names: Vec<&str> = batch.objects.iter().map(|o| o.name.as_str()).collect();
            self.events.push(format!(
                "register_uploads {:?} {} {}",
                batch.kind,
                batch.set_id,
                names.join(",")
            ));
            self.panic_in("register_uploads");
            if let Some(error) = self.script.lock().unwrap().register.take() {
                return Err(error);
            }
            let ticket = UploadTicket(format!("ticket-{}", self.next()));
            self.batches
                .lock()
                .unwrap()
                .push((batch.clone(), ticket.clone(), None));
            Ok(ticket)
        }

        fn settle_uploads(&self, ticket: &UploadTicket, settled: &Settlement) -> Evidence<()> {
            let head = match &settled.head {
                HeadOutcome::Advanced(_) => "advanced",
                HeadOutcome::NotAdvanced => "not_advanced",
                HeadOutcome::Unknown => "unknown",
            };
            self.events.push(format!(
                "settle_uploads {} confirmed={} head={head}",
                ticket.0,
                settled.confirmed.len()
            ));
            self.panic_in("settle_uploads");
            if let Some(entry) = self
                .batches
                .lock()
                .unwrap()
                .iter_mut()
                .find(|(_, t, _)| t == ticket)
            {
                entry.2 = Some(settled.clone());
            }
            match self.script.lock().unwrap().settle_uploads.take() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        }

        /// Mirrors C2's cross-check (S2's amendment 1) over C2's open state
        /// (review 9e5b16c8 F2): only the name's latest registration can be
        /// open, and each reclaim closes one registration. A settle the fake
        /// refused still counts as journaled: C2's outcome is then unknown,
        /// so only S3's own rule keeps such a spool.
        fn reclaim_spool(&self, reclamation: &Reclamation) -> Evidence<()> {
            self.events.push(format!(
                "reclaim_spool {} {} {} by {}",
                reclamation.spool,
                reclamation.bytes,
                reclamation.set_id,
                reclamation.superseded_by.set_id
            ));
            self.panic_in("reclaim_spool");
            let (refused, hook) = {
                let mut script = self.script.lock().unwrap();
                (script.reclaim.take(), script.on_reclaim.take())
            };
            if let Some(hook) = hook {
                hook(reclamation);
            }
            if let Some(error) = refused {
                return Err(error);
            }
            let registered = {
                let spools = self.spools.lock().unwrap();
                let registrations: Vec<_> = spools
                    .iter()
                    .filter(|(spool, ..)| spool.name == reclamation.spool)
                    .collect();
                let Some((spool, _, settled)) = registrations.last() else {
                    return Err(Unknown::Invalid("reclaim of an unregistered spool"));
                };
                if spool.path != reclamation.path {
                    return Err(Unknown::Invalid("reclaim of another path"));
                }
                if *settled
                    != Some(SpoolOutcome::Materialized {
                        bytes: reclamation.bytes,
                    })
                {
                    return Err(Unknown::Invalid("reclaim of an unmaterialized spool"));
                }
                registrations.len()
            };
            let mut reclaims = self.reclaims.lock().unwrap();
            let closed = reclaims
                .iter()
                .filter(|(earlier, _)| earlier.spool == reclamation.spool)
                .count();
            if closed >= registered {
                return Err(Unknown::Invalid("reclaim of a closed registration"));
            }
            reclaims.push((reclamation.clone(), reclamation.path.exists()));
            Ok(())
        }
    }
}
