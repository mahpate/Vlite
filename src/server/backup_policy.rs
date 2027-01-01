//! Persisted, opt-in Azure Blob backup policy, its scheduler and the admin
//! routes (feature-backup-ha ITEM-006/007).
//!
//! State lives under `<admin>/cloud-backup/`:
//!
//! - `state.json`: one versioned document with the operator policy (target,
//!   schedule, retention, drill cadence) and the run status, including the
//!   handle of a publication whose final result was unknown (resolved by the
//!   next run before anything else). Policy and status are replaced together
//!   by one atomic rename, so a crash never pairs a new policy with an older
//!   status. It holds no secret: managed identity needs none and the
//!   emulator key is read per process from `VLITE_CLOUD_BACKUP_SHARED_KEY_FILE`.
//! - `installation-id`: this installation's identity, created with the first
//!   policy; it owns the configured prefix.
//! - `staging/`: snapshot copies and download directories, emptied at startup.
//!
//! One cloud operation that writes (run, collection, policy change) runs at a
//! time; downloads (drill, restore) and pins only take pins on the remote
//! record. A restore never touches the live database: it writes a new
//! `restore-*.vlite` copy with a new lineage that the existing restore
//! selection activates at the next start.
use super::cloud_backup::{self as cloud, Manifest, Publication, Retention, Sets, Target, Upload};
#[cfg(any(test, feature = "ha-fault-barriers"))]
use super::writer_authority::barrier::{self, Barrier};
use super::*;
use crate::maintenance;
use serde::{Serialize, de::DeserializeOwned};
use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path as FilePath, PathBuf};
use std::sync::Weak;
use std::sync::atomic::{AtomicBool, AtomicUsize};

const STATE: &str = "state.json";
const FORMAT: u32 = 1;
const INSTALLATION: &str = "installation-id";
const STAGING: &str = "staging";
pub(super) const MAX_FILE: u64 = 64 * 1024;
/// IDs kept per list in the persisted collection summary; the HTTP response
/// and the audit log carry the complete lists.
const SUMMARY_SAMPLE: usize = 20;
/// Deleted set IDs per audit event.
const AUDIT_CHUNK: usize = 500;
/// Characters kept from an error message in the persisted status.
const MAX_MESSAGE: usize = 500;
/// Retention floors (PRD sec. 3.3): a policy can keep more, never fewer. The
/// newest verified set is kept on top of these by the collection itself.
/// A set's policy capture is held to the same bounds.
pub(super) const MIN_KEEP_SETS: usize = 3;
pub(super) const MIN_KEEP_DAYS: u64 = 30;
pub(super) const MAX_KEEP_SETS: usize = 1000;
pub(super) const MAX_KEEP_DAYS: u64 = 3650;
/// Delay before a scheduled run skipped by a busy queue or operation retries.
const RETRY_MS: u64 = 30_000;
/// How often `shutdown` checks for running operations.
const SHUTDOWN_POLL: std::time::Duration = std::time::Duration::from_millis(20);
/// Process-level emulator key file; never part of the persisted policy.
pub(super) const SHARED_KEY_ENV: &str = "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE";

fn default_interval() -> u64 {
    3600
}
fn default_keep_sets() -> usize {
    MIN_KEEP_SETS
}
fn default_keep_days() -> u64 {
    MIN_KEEP_DAYS
}
fn default_grace() -> u64 {
    24
}
fn default_drill_every() -> u64 {
    24
}

/// The operator policy. Everything is off until `enabled` is set; collection
/// deletes nothing unless `retention_enabled` is set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Policy {
    pub target: Target,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_interval")]
    pub interval_secs: u64,
    #[serde(default)]
    pub retention_enabled: bool,
    #[serde(default = "default_keep_sets")]
    pub keep_sets: usize,
    #[serde(default = "default_keep_days")]
    pub keep_days: u64,
    #[serde(default = "default_grace")]
    pub orphan_grace_hours: u64,
    /// Drill every Nth published set (0 disables scheduled drills).
    #[serde(default = "default_drill_every")]
    pub drill_every: u64,
    /// Opt-in continuous log archive of the latest published set (blob-pitr
    /// EPIC-PITR-001). Absent means snapshot-only, and an absent field
    /// leaves the policy document and its capture hash unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<ArchivePolicy>,
    /// DD-009 S3: the unarchived budget of an opt-in disposable writer.
    /// Absent for every other writer, and an absent field leaves the policy
    /// document and its capture hash unchanged. The budget alone never makes
    /// a writer disposable: startup also needs S2's enrollment evidence
    /// (`writer_fence::admission::bind`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disposable_writer: Option<DisposableWriterPolicy>,
}

/// Both caps are required JSON integers with no default (S8 measures the
/// values); an explicit zero admits no unarchived commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DisposableWriterPolicy {
    pub max_unarchived_commits: u64,
    pub max_unarchived_bytes: u64,
}

fn default_archive_interval() -> u64 {
    300
}

/// Continuous archive settings. The interval is how often a checkpoint is
/// attempted, not a recovery-point guarantee.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArchivePolicy {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_archive_interval")]
    pub interval_secs: u64,
}

impl Policy {
    fn check_budget(&self, handle: &Handle) -> Result<(), ApiError> {
        if self
            .disposable_writer
            .map(writer_fence::admission::Budget::from)
            != handle.writer_fence.budget()
        {
            return Err(conflict(
                "archive_policy_invalid",
                "disposable_writer must equal this writer's startup budget: absent unless it started as a DD-009 disposable writer, and fixed for its startup attempt",
            ));
        }
        Ok(())
    }

    fn archive_interval_ms(&self) -> Option<u64> {
        let archive = self.archive.as_ref().filter(|a| a.enabled)?;
        self.enabled
            .then(|| archive.interval_secs.saturating_mul(1000))
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        self.target.validate()?;
        if !(300..=604_800).contains(&self.interval_secs) {
            return Err("interval_secs must be 300-604800".into());
        }
        if !(MIN_KEEP_SETS..=MAX_KEEP_SETS).contains(&self.keep_sets) {
            return Err(format!("keep_sets must be {MIN_KEEP_SETS}-{MAX_KEEP_SETS}"));
        }
        if !(MIN_KEEP_DAYS..=MAX_KEEP_DAYS).contains(&self.keep_days) {
            return Err(format!("keep_days must be {MIN_KEEP_DAYS}-{MAX_KEEP_DAYS}"));
        }
        if !(1..=720).contains(&self.orphan_grace_hours) {
            return Err("orphan_grace_hours must be 1-720".into());
        }
        if self.drill_every > 100 {
            return Err("drill_every must be 0-100".into());
        }
        if let Some(archive) = &self.archive
            && !(60..=86_400).contains(&archive.interval_secs)
        {
            return Err("archive.interval_secs must be 60-86400".into());
        }
        if self.disposable_writer.is_some() {
            if self.archive_interval_ms().is_none() {
                return Err("disposable_writer needs enabled and archive.enabled".into());
            }
            // DD-009 decision 2f: a disposable writer's collection is
            // quarantine only, so retention never deletes its sets.
            if self.retention_enabled {
                return Err("disposable_writer needs retention_enabled false".into());
            }
            // DD-009 decision 12b: a drill downloads a whole set into scratch
            // on the image volume, outside S2's free-space check and S6's
            // reservation, so a disposable writer never drills.
            if self.drill_every > 0 {
                return Err("disposable_writer needs drill_every 0".into());
            }
        }
        Ok(())
    }

    fn retention(&self) -> Retention {
        Retention {
            enabled: self.retention_enabled,
            keep_sets: self.keep_sets,
            keep_days: self.keep_days,
            orphan_grace_hours: self.orphan_grace_hours,
        }
    }
}

pub(super) fn read_writer_policy(path: &FilePath) -> std::io::Result<Policy> {
    let invalid = || {
        io_error(
            "invalid_arguments: archive_policy_invalid: invalid or unavailable archive policy file",
        )
    };
    let bytes = read_limited(path)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    let policy: Policy = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    policy.validate().map_err(|_| invalid())?;
    if !policy.enabled || policy.archive_interval_ms().is_none() {
        return Err(io_error(
            "invalid_arguments: archive_policy_invalid: enabled and archive.enabled must both be true",
        ));
    }
    Ok(policy)
}

pub(super) fn check_writer_target(target: &Target, expected: &Target) -> Result<(), ApiError> {
    if target.account != expected.account
        || target.container != expected.container
        || target.coordination_container != expected.coordination_container
        || target.prefix != expected.prefix
        || target.endpoint != expected.endpoint
    {
        return Err(conflict(
            "writer_authority_target_mismatch",
            "the cloud backup target must match the writer authority target",
        ));
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct LastError {
    pub code: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Status {
    /// Runs that reached the cloud (refusals included, busy skips excluded).
    pub runs: u64,
    pub published: u64,
    pub failures: u64,
    pub skipped_busy: u64,
    pub last_attempt_unix_ms: Option<u64>,
    pub last_success_unix_ms: Option<u64>,
    pub last_failure_unix_ms: Option<u64>,
    pub last_error: Option<LastError>,
    pub last_set: Option<String>,
    pub drills: u64,
    pub drill_failures: u64,
    pub last_drill: Option<Value>,
    pub last_collection: Option<Value>,
    /// A publication whose final CAS result is unknown.
    pub pending: Option<cloud::Pending>,
    pub policy_updated_unix_ms: Option<u64>,
    /// The run in progress, saved before any remote work. One still present
    /// at startup, or left by a panic, is recorded as interrupted.
    pub job: Option<Job>,
    /// Runs that stopped without finishing: a panic, a process exit, or a
    /// run still going when shutdown stopped waiting (recorded at the next
    /// start). Saturates at the maximum, like every counter here.
    pub interrupted: u64,
    /// When schedule times found in the future were pulled back to the
    /// clock (a clock that ran ahead and was corrected).
    pub clock_reset_unix_ms: Option<u64>,
    /// Continuous archive progress; absent until the first archive attempt.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archive: Option<ArchiveStatus>,
}

/// Archive progress. `last_checkpoint_*` is the newest verified recovery
/// point; commits after it are not recoverable from the archive.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct ArchiveStatus {
    pub runs: u64,
    pub checkpoints: u64,
    pub failures: u64,
    pub last_attempt_unix_ms: Option<u64>,
    pub baseline_set: Option<String>,
    /// Verified checkpoints of `baseline_set` in the archive index.
    pub baseline_checkpoints: u64,
    pub last_checkpoint_sequence: Option<u64>,
    pub last_checkpoint_unix_ms: Option<u64>,
    pub last_error: Option<LastError>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Job {
    pub id: String,
    pub scheduled: bool,
    pub started_unix_ms: u64,
    /// `publish` until the new set is published, then `after_publish`
    /// (drill and collection).
    pub phase: String,
}

/// The policy a job runs under and its revision, read together when the
/// job is admitted so the manifest names the policy actually used.
pub(super) struct Admitted {
    pub(super) policy: Policy,
    pub(super) revision: Option<u64>,
}

impl Admitted {
    pub(super) fn capture(&self) -> Result<cloud::PolicyCapture, ApiError> {
        let document = serde_json::to_vec(&self.policy).map_err(internal)?;
        Ok(cloud::PolicyCapture {
            revision_unix_ms: self.revision,
            sha256: cloud::sha_hex(&document),
            retention_enabled: self.policy.retention_enabled,
            keep_sets: self.policy.keep_sets,
            keep_days: self.policy.keep_days,
        })
    }
}

const PHASE_PUBLISH: &str = "publish";
const PHASE_AFTER_PUBLISH: &str = "after_publish";

/// Status counters saturate: a counter restored from a file near the maximum
/// must not overflow (in a destructor that would abort the process).
fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

/// Records a job that never finished. Only an interrupted publication counts
/// as a failed run; after publication the set exists, so only the drill or
/// collection was cut short. A job whose outcome was already counted has
/// been cleared, so it is never counted twice.
fn interrupt(status: &mut Status, id: Option<&str>, at: u64) -> Option<Job> {
    let job = status.job.take_if(|job| id.is_none_or(|id| job.id == id))?;
    if job.phase == PHASE_PUBLISH {
        bump(&mut status.runs);
        bump(&mut status.failures);
        status.last_failure_unix_ms = Some(at);
    }
    bump(&mut status.interrupted);
    status.last_error = Some(LastError {
        code: "cloud_backup_interrupted".into(),
        message: format!(
            "cloud backup job {} stopped during its {} phase without finishing",
            job.id, job.phase
        ),
    });
    Some(job)
}

/// The durable document (`state.json`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    format: u32,
    policy: Option<Policy>,
    #[serde(default)]
    status: Status,
}

struct Loaded {
    policy: Option<Policy>,
    status: Status,
    installation: Option<String>,
    retry_at: Option<u64>,
    /// Set when a policy write failed and `state.json` could not be read
    /// back: the next start may load a different policy than memory holds,
    /// so policy-dependent work is refused until a reread succeeds.
    uncertain: bool,
    /// Set when `shutdown` gave up waiting: this runtime no longer writes
    /// its files, so a runtime opened later on the directory owns them.
    fenced: bool,
}

type Connector = Box<dyn Fn(&Target) -> Result<Sets, ApiError> + Send + Sync>;

/// DD-009 S7 hook item 5 (decision 22(d)): the fault harness's archive
/// trigger for one writer attempt. The process-wide control
/// (`barrier::control::active`) is the real source; tests stand in for it,
/// because the test binary cannot bind that control.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(super) trait ArchiveTrigger: Send + Sync {
    /// Takes the trigger pending at `site`: true once per trigger. An error
    /// is a control failure, never an archive outcome.
    fn consume(&self, site: &barrier::Site) -> Result<bool, String>;
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
impl ArchiveTrigger for barrier::control::Control {
    fn consume(&self, site: &barrier::Site) -> Result<bool, String> {
        self.consume_archive_trigger(site)
            .map_err(|error| error.to_string())
    }
}

pub(super) struct Runtime {
    dir: PathBuf,
    state: Mutex<Loaded>,
    busy: AtomicBool,
    /// Set by `shutdown`: new operations are refused.
    stopping: AtomicBool,
    /// Operations in progress (scheduled or operator), waited for by
    /// `shutdown`.
    active: Arc<AtomicUsize>,
    /// Operation pins (restores, drills) this process is still using: even a
    /// forced removal refuses them.
    live: Mutex<HashSet<String>>,
    /// The thread of the last scheduled run, waited for at shutdown.
    operation: Mutex<Option<std::thread::JoinHandle<()>>>,
    /// Set with `busy` when the claimed scheduled run is an archive
    /// checkpoint rather than a snapshot.
    archive_claim: AtomicBool,
    connector: Connector,
    /// DD-009 D-S8-1: the barrier site of a disposable writer attempt's
    /// runtime ([`Runtime::open_attempt`]); `None` for every other runtime,
    /// which reaches no barrier.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    site: Option<barrier::Site>,
    /// A test's stand-in for the harness's control ([`ArchiveTrigger`]).
    #[cfg(test)]
    trigger: Option<Arc<dyn ArchiveTrigger>>,
    /// The control error the archive poll recorded last: an identical
    /// error on the next poll is not recorded again.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    poll_error: Mutex<Option<String>>,
    /// DD-009 S6 slice B2: the attempt work port slice C installs on a
    /// disposable writer's runtime ([`Runtime::with_attempt_work`]). `None`
    /// until C (the interim keeps its spools uncharged) and for every other
    /// runtime.
    work: Option<Arc<dyn cloud::work::AttemptWork>>,
    /// Set by [`Runtime::open_attempt`]: every file of this runtime is the
    /// attempt's work, so its state writes never unlink (24(j)).
    retain: bool,
    /// DD-009 decision 31(c): the attempt's latest confirmed spool, which
    /// the next confirmed snapshot supersedes and reclaims. Only a runtime
    /// with a port records one.
    spools: reclaim::Spools,
}

/// Finalizes a job whose cycle panicked; a normal return finalizes itself.
struct Unwinding<'a> {
    runtime: &'a Runtime,
    handle: &'a Handle,
    id: &'a str,
}

/// A snapshot's copy, made under the database lock.
enum Copied {
    /// A legacy snapshot's temporary file.
    Temp(tempfile::NamedTempFile),
    /// A disposable writer's spool, settled outside the lock.
    Spool(Spooling),
}

/// A disposable writer's spool, its reservation and its copy's outcome,
/// before the reservation settles.
struct Spooling {
    spool: cloud::work::Spool,
    charge: (
        Arc<dyn cloud::work::AttemptWork>,
        super::image_quarantine::Reservation,
    ),
    copied: Result<ops::Retained, ApiError>,
}

/// A snapshot's staged copy.
enum Staged {
    /// A legacy snapshot's temporary file, removed when dropped.
    Temp(tempfile::NamedTempFile),
    /// A disposable writer's retained spool. Only the live attempt removes
    /// it, once a later confirmed snapshot supersedes it (decision 31(c)).
    Spool(PathBuf),
}

impl Copied {
    /// The staged copy and, for a disposable writer's spool that the port
    /// settled as materialized, the spool to record once its set is
    /// confirmed (decision 31(c)).
    fn settle(self) -> Result<(Staged, Option<reclaim::Settled>), ApiError> {
        match self {
            Self::Temp(temp) => Ok((Staged::Temp(temp), None)),
            Self::Spool(spooling) => spooling
                .settle()
                .map(|(path, settled)| (Staged::Spool(path), settled)),
        }
    }
}

impl Spooling {
    /// Settles the spool's reservation after the copy, outside the database
    /// lock: materialized only when the spool holds exactly the database's
    /// bytes, otherwise unsettled, which keeps the reservation charged. A
    /// failed settle is only logged; an unwind before it settles nothing.
    /// Returns the spool's path and, only when the port settled it as
    /// materialized and its identity was read, the spool to record once
    /// its set is confirmed (decision 31(c)). Or the copy's error.
    fn settle(self) -> Result<(PathBuf, Option<reclaim::Settled>), ApiError> {
        let Self {
            spool,
            charge,
            copied,
        } = self;
        let copied = copied.and_then(|retained| {
            if retained.bytes == spool.source_bytes {
                Ok(retained)
            } else {
                Err(internal(format!(
                    "the snapshot spool {} holds {} bytes, not the database's {}",
                    spool.name, retained.bytes, spool.source_bytes
                )))
            }
        });
        let mut settled = None;
        let (work, reservation) = charge;
        let outcome = match &copied {
            Ok(retained) => cloud::work::SpoolOutcome::Materialized {
                bytes: retained.bytes,
            },
            Err(_) => cloud::work::SpoolOutcome::Unsettled {
                reason: "spool_copy_failed",
            },
        };
        match work.settle_spool(&spool, &reservation, outcome) {
            Ok(()) => {
                if let Ok(ops::Retained {
                    bytes,
                    identity: Some(identity),
                }) = &copied
                {
                    settled = Some(reclaim::Settled::new(
                        work,
                        spool.clone(),
                        *bytes,
                        *identity,
                    ));
                }
            }
            Err(error) => cloud::work::unsettled("spool", &spool.name, &error),
        }
        copied.map(|_| (spool.path, settled))
    }
}

impl Staged {
    fn path(&self) -> &FilePath {
        match self {
            Self::Temp(temp) => temp.path(),
            Self::Spool(path) => path,
        }
    }
}

impl Loaded {
    /// Rereads `state.json` while the policy is uncertain and adopts it, so
    /// memory again matches what the next start loads; refused while it
    /// still cannot be read.
    fn settle(&mut self, dir: &FilePath) -> Result<(), ApiError> {
        if !self.uncertain {
            return Ok(());
        }
        let Ok(document) = read_document(dir) else {
            return Err(policy_uncertain());
        };
        let (policy, status) = document.map_or((None, Status::default()), |d| (d.policy, d.status));
        self.policy = policy;
        self.status = status;
        self.retry_at = None;
        self.uncertain = false;
        logs::stderr(
            "info",
            "cloud_backup",
            json!({"event":"cloud_backup_policy_confirmed"}).to_string(),
        );
        Ok(())
    }
}

impl Drop for Unwinding<'_> {
    /// Runs during unwinding, where a second panic aborts the process: the
    /// counters saturate and the log ignores a failed stderr write.
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let at = now();
        let mut phase = None;
        let saved = self.runtime.update(|l| {
            phase = interrupt(&mut l.status, Some(self.id), at).map(|job| job.phase);
        });
        // The outcome was counted before the panic: nothing to record.
        let Some(phase) = phase else {
            return;
        };
        if let Err(error) = saved {
            logs::stderr_quiet(
                "error",
                "cloud_backup",
                json!({"event":"cloud_backup_state_write_failed","code":error.code}).to_string(),
            );
        }
        self.handle
            .audit(json!({"event":"cloud_backup_interrupted","job_id":self.id,"phase":phase}));
        logs::stderr_quiet(
            "error",
            "cloud_backup",
            json!({"event":"cloud_backup_interrupted","job_id":self.id,"phase":phase}).to_string(),
        );
    }
}

/// An operation counted in `Runtime::active` until it is dropped.
struct Active(Arc<AtomicUsize>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Releases the single-operation flag.
struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Busy<'_> {
    /// Hands the flag to the thread that runs the claimed operation, which
    /// releases it ([`Runtime::spawn_claimed`]).
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    fn hand_over(self) {
        std::mem::forget(self);
    }
}

/// An operation pin held by this process; it leaves the live set on drop,
/// after its owner released (or failed to release) it.
struct Held<'a> {
    live: &'a Mutex<HashSet<String>>,
    pin: cloud::Pin,
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.pin.id);
    }
}

/// What a cycle needs from the service, without keeping it alive.
#[derive(Clone)]
pub(super) struct Handle {
    database: Weak<RwLock<Option<Database>>>,
    // None only while publishing on a mutation worker that holds its permit.
    workers: Option<Arc<Semaphore>>,
    admin: Weak<admin::AdminState>,
    webhooks: Arc<webhooks::Dispatcher>,
    served: Arc<reserved::Served>,
    key: Option<crate::EncryptionKey>,
    file_backed: bool,
    metrics: Arc<Metrics>,
    writer_fence: writer_fence::WriterFence,
    synchronous_attempt: Option<Arc<writer_authority::ClaimedAttempt>>,
}

impl Handle {
    pub(super) fn new(s: &Service) -> Self {
        Self {
            database: Arc::downgrade(&s.database),
            workers: Some(s.workers.clone()),
            admin: Arc::downgrade(&s.admin),
            webhooks: s.webhooks.clone(),
            served: s.memory_bindings.clone(),
            key: s.encryption_key.clone(),
            file_backed: s.ops.file_backed(),
            metrics: s.metrics.clone(),
            writer_fence: s.writer_fence.clone(),
            synchronous_attempt: if s.archive_before_ack {
                s.writer_attempt.clone()
            } else {
                None
            },
        }
    }

    fn copy_permit(&self) -> Result<Option<tokio::sync::OwnedSemaphorePermit>, ApiError> {
        self.workers
            .as_ref()
            .map(|workers| {
                workers
                    .clone()
                    .try_acquire_owned()
                    .map_err(|_| busy_queue())
            })
            .transpose()
    }

    fn refusal(&self) -> Result<(), ApiError> {
        if !self.file_backed {
            return Err(conflict(
                "cloud_backup_requires_database_file",
                "cloud backups need a file-backed database; this server runs in memory or in recovery mode",
            ));
        }
        self.refusal_for_policy()
    }

    /// The database key. Admission ([`Handle::refusal_for_policy`]) only lets
    /// an HA writer use it: its sets carry the encrypted manifest profile.
    fn key(&self) -> Option<&crate::EncryptionKey> {
        self.key.as_ref()
    }

    fn audit(&self, event: Value) {
        let Some(admin) = self.admin.upgrade() else {
            return;
        };
        if let Some(log) = &admin.audit_log
            && log.append(event, true).is_err()
        {
            self.metrics.audit_failures.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn check_authority(
        &self,
        target: &Target,
        installation: Option<&str>,
    ) -> Result<Option<authority::Observed>, ApiError> {
        let Some((store, claim)) = self.writer_fence.authority() else {
            return Ok(None);
        };
        if let Some(expected) = self.writer_fence.authority_target() {
            check_writer_target(target, expected)?;
        }
        self.writer_fence.archive_authorized()?;
        let observed = store
            .verify_writer(claim)
            .map_err(|error| self.ha_error(error))?;
        if installation.is_some_and(|id| id != observed.record.installation_id) {
            return Err(conflict(
                "writer_authority_installation_mismatch",
                "the cloud backup installation-id must match the writer authority installation_id",
            ));
        }
        Ok(Some(observed))
    }

    fn ha_error(&self, error: impl Into<ApiError>) -> ApiError {
        // Latch an ownership loss observed inside the HA protocol as well.
        match self.writer_fence.archive_authorized() {
            Ok(()) => error.into(),
            Err(error) => error,
        }
    }

    /// DD-009 S3 (e): what a failed head CAS leaves of a disposable writer's
    /// archived position. An unresolved CAS leaves it unknown, since the
    /// head may have landed. A CAS that lost keeps it only while the head it
    /// lost to is still at the archived position. A no-op for other writers.
    fn head_outcome(&self, error: &authority::AuthorityError) {
        match error {
            authority::AuthorityError::Unresolved => {
                self.writer_fence.mark_archive_unknown("head_unresolved");
            }
            authority::AuthorityError::HeadMoved(current) => {
                self.writer_fence.archive_head_moved(current);
            }
            _ => {}
        }
    }
}

fn now() -> u64 {
    admin::now_ms() as u64
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ApiError> {
    mutex.lock().map_err(internal)
}

fn conflict(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn not_configured() -> ApiError {
    conflict(
        "cloud_backup_not_configured",
        "configure the cloud backup policy first (PUT /v1/admin/cloud-backup)",
    )
}

fn busy_queue() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "busy",
        "database queue is full",
    )
}

fn io_error(message: impl Into<String>) -> std::io::Error {
    std::io::Error::other(message.into())
}

pub(super) fn read_limited(path: &FilePath) -> std::io::Result<Option<Vec<u8>>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io_error(format!("{} is too large", path.display())));
    }
    Ok(Some(bytes))
}

fn read_json<T: DeserializeOwned>(path: &FilePath) -> std::io::Result<Option<T>> {
    match read_limited(path)? {
        None => Ok(None),
        Some(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| io_error(format!("invalid {}: {e}", path.display()))),
    }
}

fn policy_uncertain() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "cloud_backup_policy_uncertain",
        "the cloud backup policy on disk could not be confirmed; policy-dependent operations are refused until it can be read again (GET /v1/admin/cloud-backup retries, PUT replaces it)",
    )
}

fn closed() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "cloud_backup_closed",
        "the server is shutting down; cloud backup operations are refused",
    )
}

fn state_too_large() -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "cloud_backup_state_too_large",
        "the cloud backup status exceeds its size limit and was not saved",
    )
}

/// Encodes the durable document; one that the next start could not read is
/// refused before anything is written.
fn encode(policy: Option<&Policy>, status: &Status) -> Result<Vec<u8>, ApiError> {
    let document = json!({"format":FORMAT,"policy":policy,"status":status});
    let bytes = serde_json::to_vec_pretty(&document).map_err(internal)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(state_too_large());
    }
    Ok(bytes)
}

fn read_document(dir: &FilePath) -> std::io::Result<Option<Document>> {
    #[cfg(test)]
    if READ_FAULT.with(std::cell::Cell::get) || dir_fault(dir, |f| f.1).unwrap_or(false) {
        return Err(io_error("injected read fault"));
    }
    let Some(document) = read_json::<Document>(&dir.join(STATE))? else {
        return Ok(None);
    };
    if document.format != FORMAT {
        return Err(io_error(format!(
            "unsupported cloud backup state format {}",
            document.format
        )));
    }
    if let Some(policy) = &document.policy {
        policy
            .validate()
            .map_err(|e| io_error(format!("invalid cloud backup policy: {e}")))?;
    }
    Ok(Some(document))
}

/// The archive runtime's installation ID: exactly 16 lowercase hexadecimal
/// characters. A disposable writer's `init` and start refuse any other
/// earlier, with [`INVALID_INSTALLATION`] (S7a finding 1).
pub(super) fn valid_installation(id: &str) -> bool {
    id.len() == 16
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The refusal of an installation ID that [`valid_installation`] rejects.
pub(super) const INVALID_INSTALLATION: &str =
    "installation-id must be 16 lowercase hexadecimal characters";

#[cfg(test)]
thread_local! {
    /// Test fault: fail the next write before (`false`) or after (`true`)
    /// its rename.
    static WRITE_FAULT: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Test fault: `read_document` fails while set.
    static READ_FAULT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test faults for one runtime directory, seen from every thread (the routes
/// do their work on the blocking pool, out of reach of the thread-local
/// faults): the next write fails as with `WRITE_FAULT`, and `read_document`
/// fails while the flag is set. Keyed by directory, so tests never share one.
#[cfg(test)]
static DIR_FAULTS: Mutex<std::collections::BTreeMap<PathBuf, (Option<bool>, bool)>> =
    Mutex::new(std::collections::BTreeMap::new());

#[cfg(test)]
fn dir_fault<T>(dir: &FilePath, f: impl FnOnce(&mut (Option<bool>, bool)) -> T) -> Option<T> {
    DIR_FAULTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_mut(dir)
        .map(f)
}

#[cfg(test)]
thread_local! {
    /// Test hook: runs in `hold` after the pin is written, before it is live.
    #[allow(clippy::type_complexity)]
    static AFTER_PIN: std::cell::RefCell<Option<Box<dyn FnOnce(&str)>>> =
        const { std::cell::RefCell::new(None) };
}

fn write_atomic(dir: &FilePath, name: &str, bytes: &[u8]) -> Result<(), ApiError> {
    #[cfg(test)]
    let fault = WRITE_FAULT
        .with(|f| f.take())
        .or_else(|| dir_fault(dir, |f| f.0.take()).flatten());
    #[cfg(test)]
    if fault == Some(false) {
        return Err(internal("injected write fault"));
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(internal)?;
    file.write_all(bytes).map_err(internal)?;
    file.as_file().sync_all().map_err(internal)?;
    file.persist(dir.join(name)).map_err(internal)?;
    #[cfg(test)]
    if fault == Some(true) {
        return Err(internal("injected write fault"));
    }
    admin::sync_directory(dir)
}

/// DD-009 S6 slice B2 (decision 24(j)): an attempt runtime's atomic
/// replacement of `name`, which never unlinks anything. A new owner-only
/// temp in the same directory, `.{name}.{32 hex}.tmp`, is written and
/// synced, then renamed over `name`. A failure leaves the temp in place,
/// unlike `NamedTempFile`, whose drop removes it. The test faults fail the
/// write after its temp is synced (`false`) or after its rename (`true`).
fn write_retained(dir: &FilePath, name: &str, bytes: &[u8]) -> Result<(), ApiError> {
    #[cfg(test)]
    let fault = WRITE_FAULT
        .with(|f| f.take())
        .or_else(|| dir_fault(dir, |f| f.0.take()).flatten());
    let temp = dir.join(format!(".{name}.{}.tmp", cloud::work::work_id()?));
    let mut file = cloud::create_private_file(&temp).map_err(internal)?;
    file.write_all(bytes).map_err(internal)?;
    file.sync_all().map_err(internal)?;
    drop(file);
    #[cfg(test)]
    if fault == Some(false) {
        return Err(internal("injected write fault"));
    }
    std::fs::rename(&temp, dir.join(name)).map_err(internal)?;
    #[cfg(test)]
    if fault == Some(true) {
        return Err(internal("injected write fault"));
    }
    admin::sync_directory(dir)
}

/// The runtime's state and installation writes: retained for an attempt
/// runtime, a `NamedTempFile` replacement otherwise.
fn write_file(retain: bool, dir: &FilePath, name: &str, bytes: &[u8]) -> Result<(), ApiError> {
    if retain {
        write_retained(dir, name, bytes)
    } else {
        write_atomic(dir, name, bytes)
    }
}

fn real_directory(path: &FilePath) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => Err(io_error(format!(
            "{} must be a real directory",
            path.display()
        ))),
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// The production connector: managed identity, or the emulator shared key
/// read from the process-level key file.
fn connect(target: &Target) -> Result<Sets, ApiError> {
    let key = match (target.auth, std::env::var_os(SHARED_KEY_ENV)) {
        (cloud::AuthMode::EmulatorSharedKey, Some(path)) => {
            Some(cloud::azure::read_shared_key(FilePath::new(&path)).map_err(unprocessable)?)
        }
        _ => None,
    };
    cloud::azure::connect(target, key)
}

pub(super) fn inspection(i: &maintenance::Inspection) -> Value {
    json!({"format_version":i.format_version,"dimensions":i.dimensions,"live_records":i.live_records,
        "commits":i.commits,"file_bytes":i.file_bytes,"valid_bytes":i.valid_bytes,
        "incomplete_tail_bytes":i.incomplete_tail_bytes})
}

pub(super) fn lineage_hex(lineage: Option<u64>) -> Option<String> {
    lineage.map(|l| format!("{l:016x}"))
}

/// A message bounded for the persisted status.
fn clip(message: &str) -> String {
    message.chars().take(MAX_MESSAGE).collect()
}

/// The persisted form of a collection: counts and a bounded sample of IDs.
fn summarize(collection: &cloud::Collection) -> Value {
    let list = |ids: &[String]| {
        json!({"count":ids.len(),"sample":&ids[..ids.len().min(SUMMARY_SAMPLE)],
            "truncated":ids.len() > SUMMARY_SAMPLE})
    };
    let failures = &collection.failures;
    let sample: Vec<Value> = failures
        .iter()
        .take(SUMMARY_SAMPLE)
        .map(|f| json!({"set_id":f.set_id,"code":f.code,"message":clip(&f.message)}))
        .collect();
    json!({"decision":collection.decision,"deleted":list(&collection.deleted),
        "orphans_deleted":list(&collection.orphans_deleted),"resumed":list(&collection.resumed),
        "skipped":list(&collection.skipped),"swept":list(&collection.swept),
        "unreadable":list(&collection.unreadable),
        "failures":{"count":failures.len(),"sample":sample,
            "truncated":failures.len() > SUMMARY_SAMPLE}})
}

/// What the operator must re-provision; the bundle never carries secrets.
pub(super) fn bundle_summary(bundle: &recovery_bundle::Bundle) -> Value {
    let c = &bundle.config;
    let memory = recovery_bundle::memory_set(bundle)
        .ok()
        .flatten()
        .map(|set| recovery_bundle::memory_summary(&set));
    json!({"schema":bundle.schema,"created_unix_ms":bundle.created_unix_ms,
        "installation_id":bundle.installation_id,"source_lineage":bundle.source_lineage,
        "rekey_only":bundle.rekey_only,"tenants":c.tenants.len(),"accounts":c.accounts.len(),
        "credentials":c.credentials.len(),"webhook_subscriptions":c.webhook_subscriptions,
        "secret_references":c.secret_references,"excluded":c.excluded,"memory":memory})
}

/// The startup binding checks of a bundle's memory section, run read-only
/// against a scratch restore of `database` in `workdir` (always deleted).
/// `None` when the bundle carries no memory section.
pub(super) fn check_memory(
    bundle: &recovery_bundle::Bundle,
    database: &FilePath,
    workdir: &FilePath,
    key: Option<&crate::EncryptionKey>,
) -> Result<Option<Value>, ApiError> {
    let Some(set) = recovery_bundle::memory_set(bundle)
        .map_err(|message| conflict("cloud_restore_memory_invalid", message))?
    else {
        return Ok(None);
    };
    let scratch = workdir.join(admin::name("memory-check-"));
    let restored = match key {
        Some(key) => maintenance::restore_with_key(database, &scratch, key),
        None => maintenance::restore(database, &scratch),
    };
    let checked = restored
        .map_err(ApiError::from)
        .and_then(|_| verify_memory(&scratch, &set, key));
    let removed = std::fs::remove_file(&scratch);
    let report = checked?;
    if let Err(error) = removed
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(internal(error));
    }
    Ok(Some(report))
}

/// [`memory::verify_restored`] of `set` against the database copy at `path`,
/// reported as the bundle's memory summary with the orphan-record count.
fn verify_memory(
    path: &FilePath,
    set: &crate::memory::binding::BindingSet,
    key: Option<&crate::EncryptionKey>,
) -> Result<Value, ApiError> {
    let (_, orphans) = super::memory::verify_restored_with_key(path, set, now(), key)
        .map_err(|message| conflict("cloud_restore_memory_failed", message))?;
    let mut report = recovery_bundle::memory_summary(set);
    report["orphan_records"] = json!(orphans);
    Ok(report)
}

/// [`maintenance::verify`] and [`maintenance::inspect_detail`] of an
/// encrypted database copy in one authenticated pass.
fn verify_encrypted(
    path: &FilePath,
    key: &crate::EncryptionKey,
) -> Result<(maintenance::Verification, maintenance::InspectionDetail), ApiError> {
    Ok(maintenance::verify_summary(path, Some(key))?)
}

/// Pulls schedule times that lie in the future back to `now`. A clock that
/// ran ahead and was then corrected would otherwise defer every run by the
/// size of the error; this caps the delay at one interval (or one retry)
/// once the clock is stable again. The interval is measured on the wall
/// clock: repeated forward jumps can start extra runs and repeated backward
/// jumps keep moving the deadline.
fn reconcile_clock(loaded: &mut Loaded, now: u64) -> bool {
    let status = &mut loaded.status;
    let mut changed = false;
    for stamp in [
        &mut status.last_attempt_unix_ms,
        &mut status.policy_updated_unix_ms,
    ] {
        if stamp.is_some_and(|at| at > now) {
            *stamp = Some(now);
            changed = true;
        }
    }
    if let Some(stamp) = status.archive.as_mut().map(|a| &mut a.last_attempt_unix_ms)
        && stamp.is_some_and(|at| at > now)
    {
        *stamp = Some(now);
        changed = true;
    }
    let retry = now.saturating_add(RETRY_MS);
    if loaded.retry_at.is_some_and(|at| at > retry) {
        loaded.retry_at = Some(retry);
        changed = true;
    }
    if changed {
        status.clock_reset_unix_ms = Some(now);
        logs::stderr(
            "warn",
            "cloud_backup",
            json!({"event":"cloud_backup_clock_reconciled","now_unix_ms":now}).to_string(),
        );
    }
    changed
}

fn next_run(loaded: &Loaded) -> Option<u64> {
    let policy = loaded.policy.as_ref().filter(|p| p.enabled)?;
    Some(loaded.retry_at.unwrap_or_else(|| {
        let s = &loaded.status;
        s.last_attempt_unix_ms
            .max(s.policy_updated_unix_ms)
            .unwrap_or(0)
            .saturating_add(policy.interval_secs.saturating_mul(1000))
    }))
}

/// When the next archive checkpoint is due, if archiving is enabled. It runs
/// only when no snapshot is due (a due snapshot has priority).
fn next_archive(loaded: &Loaded) -> Option<u64> {
    let interval = loaded.policy.as_ref()?.archive_interval_ms()?;
    let s = &loaded.status;
    Some(
        s.archive
            .as_ref()
            .and_then(|a| a.last_attempt_unix_ms)
            .max(s.policy_updated_unix_ms)
            .unwrap_or(0)
            .saturating_add(interval),
    )
}

impl Runtime {
    pub(super) fn seed_installation(&self, id: &str) -> Result<(), ApiError> {
        if !valid_installation(id) {
            return Err(conflict("archive_policy_invalid", INVALID_INSTALLATION));
        }
        let mut loaded = lock(&self.state)?;
        if let Some(existing) = &loaded.installation {
            return if existing == id {
                Ok(())
            } else {
                Err(conflict(
                    "writer_authority_installation_mismatch",
                    "the cloud backup installation-id must match the writer authority installation_id",
                ))
            };
        }
        write_file(self.retain, &self.dir, INSTALLATION, id.as_bytes())?;
        loaded.installation = Some(id.to_owned());
        Ok(())
    }

    pub(super) fn open(dir: PathBuf) -> std::io::Result<Self> {
        Self::open_with(dir, Box::new(connect))
    }

    /// DD-009 S6 slice B: the archive runtime of a disposable writer's
    /// startup attempt `attempt`, on that attempt's own `backup-state`
    /// directory (S2 interface section 4). Its status writes reach
    /// `before-backup-state-write` at the attempt's site (D-S8-1). Not wired
    /// yet: S2d builds the disposable runtime through it (ruling 4).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn open_attempt(
        dir: PathBuf,
        attempt: &writer_fence::attempt::AttemptIdentity,
    ) -> std::io::Result<Self> {
        Self::open_attempt_with(dir, attempt, Box::new(connect))
    }

    /// The attempt's directory must be fresh: absent (created here) or
    /// empty. Anything in it, such as a retained predecessor's staging
    /// download, state or installation, refuses startup and is kept: a
    /// disposable writer never clears or reuses retained backup state.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn open_attempt_with(
        dir: PathBuf,
        attempt: &writer_fence::attempt::AttemptIdentity,
        connector: Connector,
    ) -> std::io::Result<Self> {
        if real_directory(&dir)? {
            if std::fs::read_dir(&dir)?.next().is_some() {
                return Err(io_error(format!(
                    "writer_archive_state_not_fresh: {} holds retained backup state; a disposable writer's attempt never clears or reuses it",
                    dir.display()
                )));
            }
        } else {
            cloud::create_private_subdir(&dir)?;
        }
        Self::load(dir, connector, true).map(|runtime| runtime.at_site(attempt))
    }

    /// The attempt's barrier site: its tenant scope, nonce and epoch, with
    /// no request id.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    fn at_site(mut self, attempt: &writer_fence::attempt::AttemptIdentity) -> Self {
        self.site = Some(attempt.barrier_site(None));
        self
    }

    /// Ordinary builds keep no barrier site.
    #[cfg(not(any(test, feature = "ha-fault-barriers")))]
    fn at_site(self, _: &writer_fence::attempt::AttemptIdentity) -> Self {
        self
    }

    /// Loads the policy and state; an invalid file fails startup rather than
    /// silently disabling backups. Leftover staging data is removed.
    pub(super) fn open_with(dir: PathBuf, connector: Connector) -> std::io::Result<Self> {
        if !real_directory(&dir)? {
            std::fs::create_dir_all(&dir)?;
        }
        let staging = dir.join(STAGING);
        if real_directory(&staging)? {
            std::fs::remove_dir_all(&staging)?;
        }
        Self::load(dir, connector, false)
    }

    /// Opens the runtime on `dir`, whose staging directory is absent.
    fn load(dir: PathBuf, connector: Connector, retain: bool) -> std::io::Result<Self> {
        let staging = dir.join(STAGING);
        cloud::create_private_subdir(&staging)?;
        let (policy, mut status) = match read_document(&dir)? {
            Some(document) => (document.policy, document.status),
            None => (None, Status::default()),
        };
        // A job saved by a process that stopped mid-run: record it once.
        if let Some(job) = interrupt(&mut status, None, now()) {
            let bytes = encode(policy.as_ref(), &status).map_err(|e| io_error(e.message))?;
            write_file(retain, &dir, STATE, &bytes).map_err(|e| io_error(e.message))?;
            logs::stderr(
                "warn",
                "cloud_backup",
                json!({"event":"cloud_backup_interrupted","job_id":job.id,"phase":job.phase,
                    "detected":"startup"})
                .to_string(),
            );
        }
        let installation = match read_limited(&dir.join(INSTALLATION))? {
            None => None,
            Some(bytes) => {
                let id = String::from_utf8(bytes)
                    .ok()
                    .filter(|id| valid_installation(id))
                    .ok_or_else(|| io_error("invalid cloud backup installation-id"))?;
                Some(id)
            }
        };
        if policy.is_some() && installation.is_none() {
            return Err(io_error(
                "cloud backup policy without an installation-id; restore the file or remove the policy",
            ));
        }
        let mut loaded = Loaded {
            policy,
            status,
            installation,
            retry_at: None,
            uncertain: false,
            fenced: false,
        };
        if reconcile_clock(&mut loaded, now()) {
            let bytes =
                encode(loaded.policy.as_ref(), &loaded.status).map_err(|e| io_error(e.message))?;
            write_file(retain, &dir, STATE, &bytes).map_err(|e| io_error(e.message))?;
        }
        Ok(Self {
            dir,
            state: Mutex::new(loaded),
            busy: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            active: Arc::default(),
            live: Mutex::default(),
            operation: Mutex::default(),
            archive_claim: AtomicBool::new(false),
            connector,
            #[cfg(any(test, feature = "ha-fault-barriers"))]
            site: None,
            #[cfg(test)]
            trigger: None,
            #[cfg(any(test, feature = "ha-fault-barriers"))]
            poll_error: Mutex::default(),
            work: None,
            retain,
            spools: reclaim::Spools::default(),
        })
    }

    /// DD-009 S6 slice B2: slice C installs its attempt work port on a
    /// disposable writer's runtime, before the runtime is shared (CR-S3-7).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn with_attempt_work(mut self, work: Arc<dyn cloud::work::AttemptWork>) -> Self {
        self.work = Some(work);
        self
    }

    /// Tests: `trigger` stands in for the harness's control.
    #[cfg(test)]
    pub(super) fn with_trigger(mut self, trigger: Arc<dyn ArchiveTrigger>) -> Self {
        self.trigger = Some(trigger);
        self
    }

    /// Whether the scheduler should run: also while the policy is uncertain,
    /// so its ticks retry the reread (`claim_due` refuses until it succeeds).
    pub(super) fn enabled(&self) -> bool {
        self.state
            .lock()
            .is_ok_and(|s| s.uncertain || s.policy.as_ref().is_some_and(|p| p.enabled))
    }

    /// Counts an operation until the guard drops; refused once `shutdown`
    /// began. `shutdown` sets the flag before it reads the count, so either
    /// the operation sees the flag or `shutdown` waits for it.
    fn enter(&self) -> Result<Active, ApiError> {
        self.active.fetch_add(1, Ordering::SeqCst);
        let active = Active(self.active.clone());
        if self.stopping.load(Ordering::SeqCst) {
            return Err(closed());
        }
        Ok(active)
    }

    fn try_busy(&self) -> Result<Busy<'_>, ApiError> {
        if self.busy.swap(true, Ordering::AcqRel) {
            return Err(conflict(
                "cloud_backup_busy",
                "another cloud backup run, collection or policy change is in progress; retry later",
            ));
        }
        Ok(Busy(&self.busy))
    }

    pub(super) fn staging(&self) -> PathBuf {
        self.dir.join(STAGING)
    }

    /// DD-009 S6 slice B2: the attempt work port, for a disposable writer's
    /// fence only; `None` for every other runtime. A disposable runtime
    /// without a port (port-mandatory since C's CR-S3-7), or with a port
    /// that accounts for another attempt, refuses 503
    /// `writer_attempt_work_unavailable` before any archive effect.
    fn attempt_work(
        &self,
        handle: &Handle,
    ) -> Result<Option<Arc<dyn cloud::work::AttemptWork>>, ApiError> {
        let Some(attempt) = handle.writer_fence.attempt() else {
            return Ok(None);
        };
        let Some(work) = &self.work else {
            return Err(cloud::work::unavailable(
                "the disposable writer's archive runtime has no attempt work port",
            ));
        };
        if *work.attempt() != attempt
            || handle
                .synchronous_attempt
                .as_ref()
                .is_some_and(|claimed| !Arc::ptr_eq(work, &claimed.work))
        {
            return Err(cloud::work::unavailable(
                "the archive runtime's attempt work port accounts for another attempt",
            ));
        }
        Ok(Some(work.clone()))
    }

    /// `sets`, registering its HA uploads with the attempt's port, if any.
    fn attach(&self, handle: &Handle, sets: Sets) -> Result<Sets, ApiError> {
        Ok(match self.attempt_work(handle)? {
            Some(work) => sets.with_attempt_work(work),
            None => sets,
        })
    }

    /// DD-009 S6 slice B2, under the database lock and after the cut: a
    /// disposable writer's snapshot spool (port section, item 1). The
    /// database is checked and synced, then its length is the spool's. Its
    /// peak is reserved through the attempt's port and must bind before the
    /// file exists; then it is created (create-new, owner-only) and copied.
    /// It settles outside the lock ([`Spooling::settle`]). Without a port it
    /// refuses, as `attach` already did.
    fn spool(&self, handle: &Handle, db: &mut Database) -> Result<Spooling, ApiError> {
        ops::prepare_snapshot(db)?;
        let bytes = db.file.0.metadata().map_err(internal)?.len();
        let spool = cloud::work::Spool::new(&self.staging(), bytes)?;
        let Some(work) = self.attempt_work(handle)? else {
            return Err(cloud::work::unavailable(
                "a snapshot spool needs the attempt work port",
            ));
        };
        let reservation = work
            .reserve_spool(&spool)
            .map_err(|error| cloud::work::refusal(&error, "the snapshot spool"))?;
        spool.check(&reservation)?;
        let copied = ops::copy_retained(db, &spool.path);
        Ok(Spooling {
            spool,
            charge: (work, reservation),
            copied,
        })
    }

    /// Pins a set for a restore or drill run by this process. The pin is
    /// taken and registered as live under the live lock, which a forced
    /// removal also holds from its check to its removal: it cannot fall
    /// between the two and remove a pin this process is about to use.
    fn hold(&self, sets: &Sets, set_id: &str, reason: &str) -> Result<Held<'_>, ApiError> {
        let mut live = self
            .live
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let pin = sets.pin(set_id, reason, cloud::PinKind::Operation, now())?;
        #[cfg(test)]
        AFTER_PIN.with(|hook| hook.take().map(|hook| hook(&pin.id)));
        live.insert(pin.id.clone());
        drop(live);
        Ok(Held {
            live: &self.live,
            pin,
        })
    }

    fn workdir(&self) -> Result<tempfile::TempDir, ApiError> {
        cloud::private_dir(&self.staging(), "fetch-").map_err(internal)
    }

    /// The policy and status. While the policy is uncertain (and a reread
    /// still fails) it shows the last confirmed policy, flagged, and no next
    /// run.
    pub(super) fn view(&self) -> Result<Value, ApiError> {
        let mut loaded = lock(&self.state)?;
        let uncertain = loaded.settle(&self.dir).is_err();
        Ok(json!({
            "configured": loaded.policy.is_some(),
            "policy": loaded.policy,
            "policy_uncertain": uncertain,
            "installation_id": loaded.installation,
            "status": loaded.status,
            "running": self.busy.load(Ordering::Acquire),
            "next_run_unix_ms": if uncertain { None } else { next_run(&loaded) },
        }))
    }

    /// Archive progress as last recorded in memory (EPIC-002 serve status).
    /// Unlike `view` it never rereads `state.json`.
    pub(super) fn archive_progress(&self) -> Result<Option<ArchiveStatus>, ApiError> {
        Ok(lock(&self.state)?.status.archive.clone())
    }

    /// Applies `change` and persists the status while holding the state lock,
    /// so status writes never reorder. A status that would exceed the read
    /// limit is refused and rolled back before the durable file is replaced:
    /// an unreadable `state.json` would stop the server from starting. A
    /// fenced runtime changes and writes nothing.
    fn update(&self, change: impl FnOnce(&mut Loaded)) -> Result<(), ApiError> {
        let mut loaded = lock(&self.state)?;
        if loaded.fenced {
            return Err(closed());
        }
        // Never overwrite a policy that may differ from memory.
        loaded.settle(&self.dir)?;
        let previous = loaded.status.clone();
        change(&mut loaded);
        let bytes = match encode(loaded.policy.as_ref(), &loaded.status) {
            Ok(bytes) => bytes,
            Err(error) => {
                loaded.status = previous;
                return Err(error);
            }
        };
        // DD-009 D-S8-1 (decision 22(d)): a disposable writer attempt's
        // status write parks here holding the state lock, so only status
        // reads wait.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        if let Some(site) = &self.site {
            barrier::reach(Barrier::BeforeBackupStateWrite, site);
        }
        write_file(self.retain, &self.dir, STATE, &bytes)
    }

    /// `update` whose persistence failure is logged: the in-memory status is
    /// still current and the next write retries.
    fn note(&self, change: impl FnOnce(&mut Loaded)) {
        self.noted(change);
    }

    /// `note` that reports whether this runtime still owns the status: false
    /// once fenced, when a successor settles (and audits) the same pending
    /// publication again.
    fn noted(&self, change: impl FnOnce(&mut Loaded)) -> bool {
        let Err(error) = self.update(change) else {
            return true;
        };
        logs::stderr(
            "error",
            "cloud_backup",
            json!({"event":"cloud_backup_state_write_failed","code":error.code}).to_string(),
        );
        error.code != closed().code
    }

    /// The one authority check for remote publication writes: refused once
    /// an expired shutdown wait fenced this runtime (a successor may own the
    /// directory). The lock is held only for the check, never across the
    /// remote call that follows. Ownership only: a DD-009 writer's closed
    /// data latch or exhausted budget never stops the archive work that
    /// restores them.
    fn authorized(&self, handle: &Handle) -> Result<(), ApiError> {
        if lock(&self.state)?.fenced {
            return Err(closed());
        }
        handle.writer_fence.archive_authorized()
    }

    fn configured(&self) -> Result<(Policy, String), ApiError> {
        let mut loaded = lock(&self.state)?;
        loaded.settle(&self.dir)?;
        match (&loaded.policy, &loaded.installation) {
            (Some(policy), Some(installation)) => Ok((policy.clone(), installation.clone())),
            _ => Err(not_configured()),
        }
    }

    fn connect(&self) -> Result<(Sets, Policy, String), ApiError> {
        let (policy, installation) = self.configured()?;
        let sets = (self.connector)(&policy.target)?;
        Ok((sets, policy, installation))
    }

    /// Replaces the policy. Changing the target abandons an unresolved
    /// publication of the old target (it stays an orphan there). Policy and
    /// status are one document: a failed write whose rename may or may not
    /// have happened adopts what the file holds, so memory matches what the
    /// next start reads, and the caller is told to check. When the file
    /// cannot be read back either, the policy is uncertain: policy-dependent
    /// work is refused until a reread or a later configure succeeds.
    pub(super) fn configure(
        &self,
        policy: Policy,
        handle: &Handle,
        now: u64,
    ) -> Result<Value, ApiError> {
        handle.refusal_for_policy()?;
        policy.validate().map_err(unprocessable)?;
        policy.check_budget(handle)?;
        handle.check_authority(&policy.target, None)?;
        let _active = self.enter()?;
        let _busy = self.try_busy()?;
        let abandoned = {
            let mut loaded = lock(&self.state)?;
            if loaded.fenced {
                return Err(closed());
            }
            // A failed reread is not fatal here: this write replaces the
            // whole document, and the abandoned handle is decided against
            // the last confirmed target, which is the one it belongs to.
            let _ = loaded.settle(&self.dir);
            if loaded.installation.is_none() {
                let mut bytes = [0u8; 8];
                getrandom::fill(&mut bytes).map_err(internal)?;
                let id = hex(&bytes);
                write_file(self.retain, &self.dir, INSTALLATION, id.as_bytes())?;
                loaded.installation = Some(id);
            }
            handle.check_authority(&policy.target, loaded.installation.as_deref())?;
            let mut status = loaded.status.clone();
            let changed = loaded.policy.as_ref().map(|p| &p.target) != Some(&policy.target);
            let abandoned = if changed { status.pending.take() } else { None };
            status.policy_updated_unix_ms = Some(now);
            let bytes = encode(Some(&policy), &status)?;
            if let Err(error) = write_file(self.retain, &self.dir, STATE, &bytes) {
                logs::stderr(
                    "error",
                    "cloud_backup",
                    json!({"event":"cloud_backup_policy_write_failed","code":error.code})
                        .to_string(),
                );
                loaded.uncertain = true;
                if loaded.settle(&self.dir).is_err() {
                    logs::stderr(
                        "error",
                        "cloud_backup",
                        json!({"event":"cloud_backup_policy_uncertain"}).to_string(),
                    );
                }
                return Err(ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "cloud_backup_policy_uncertain",
                    "the policy change could not be confirmed on disk; GET /v1/admin/cloud-backup shows the policy in effect, or policy_uncertain while it cannot be read back",
                ));
            }
            loaded.policy = Some(policy.clone());
            loaded.status = status;
            loaded.retry_at = None;
            loaded.uncertain = false;
            abandoned
        };
        if let Some(pending) = abandoned {
            handle.audit(json!({"event":"cloud_backup_pending_abandoned","set_id":pending.set_id}));
        }
        handle.audit(
            json!({"event":"cloud_backup_policy_updated","enabled":policy.enabled,
            "account":policy.target.account,"container":policy.target.container,
            "prefix":policy.target.prefix,"retention_enabled":policy.retention_enabled}),
        );
        self.view()
    }

    /// Claims a due scheduled run (the caller then calls `start_claimed`).
    /// Called by the maintenance scheduler under its own lock.
    pub(super) fn claim_due(&self) -> bool {
        self.claim_due_at(now())
    }

    fn claim_due_at(&self, now: u64) -> bool {
        if self.stopping.load(Ordering::SeqCst) {
            return false;
        }
        let Ok(mut loaded) = self.state.lock() else {
            return false;
        };
        if loaded.settle(&self.dir).is_err() {
            return false;
        }
        // Saved with the next status write; a restart reconciles again.
        reconcile_clock(&mut loaded, now);
        match next_run(&loaded) {
            Some(next) if now >= next => {}
            _ => {
                // No snapshot is due: an archive checkpoint may be. A busy
                // skip simply waits for a later tick.
                if next_archive(&loaded).is_some_and(|next| now >= next)
                    && !self.busy.swap(true, Ordering::AcqRel)
                {
                    loaded
                        .status
                        .archive
                        .get_or_insert_with(Default::default)
                        .last_attempt_unix_ms = Some(now);
                    self.archive_claim.store(true, Ordering::Release);
                    return true;
                }
                return false;
            }
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            bump(&mut loaded.status.skipped_busy);
            loaded.retry_at = Some(now.saturating_add(RETRY_MS));
            return false;
        }
        loaded.status.last_attempt_unix_ms = Some(now);
        loaded.retry_at = None;
        true
    }

    /// Runs a claimed scheduled cycle on its own thread, then releases the
    /// claim. `Service::close` calls `shutdown`, which waits a bounded time
    /// for it.
    pub(super) fn start_claimed(self: &Arc<Self>, handle: Handle) {
        let Ok(active) = self.enter() else {
            self.archive_claim.store(false, Ordering::Release);
            self.busy.store(false, Ordering::Release);
            return;
        };
        let archive = self.archive_claim.swap(false, Ordering::AcqRel);
        self.spawn_claimed(active, handle, archive);
    }

    /// Runs a claimed cycle, an archive checkpoint when `archive`, on its
    /// own thread, which releases the claim. The caller holds the run slot.
    fn spawn_claimed(self: &Arc<Self>, active: Active, handle: Handle, archive: bool) {
        let runtime = self.clone();
        let spawned = std::thread::Builder::new()
            .name("vlite-cloud-backup".into())
            .spawn(move || {
                let _active = active;
                let _claim = Busy(&runtime.busy);
                if archive {
                    let _ = runtime.archive_cycle(&handle);
                } else {
                    let _ = runtime.cycle(&handle, true);
                }
            });
        if let Ok(thread) = spawned {
            *self
                .operation
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(thread);
        } else {
            self.busy.store(false, Ordering::Release);
            let at = now();
            self.note(|l| {
                bump(&mut l.status.failures);
                l.status.last_failure_unix_ms = Some(at);
                l.status.last_error = Some(LastError {
                    code: "cloud_backup_thread_failed".into(),
                    message: "the scheduled cloud backup thread could not start".into(),
                });
            });
        }
    }

    /// Refuses new operations, then waits up to `wait` for the running ones
    /// (the scheduled thread and operator requests). Returns true once none
    /// is left. Otherwise the runtime is fenced and false is returned: the
    /// operations still running finish or fail on their own (a thread cannot
    /// be stopped) but never write `state.json` again, so a runtime opened
    /// later on the directory owns it and records the unfinished job as
    /// interrupted. A scheduled run checks the flag and skips its drill and
    /// collection. Concurrent callers are serialized; each returns true only
    /// when nothing runs.
    pub(super) fn shutdown(&self, wait: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now().checked_add(wait);
        self.stopping.store(true, Ordering::SeqCst);
        let mut slot = self
            .operation
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        loop {
            let running = self.active.load(Ordering::SeqCst);
            if running == 0 && slot.as_ref().is_none_or(|t| t.is_finished()) {
                break;
            }
            if deadline.is_some_and(|at| std::time::Instant::now() >= at) {
                let first = {
                    let mut loaded = self
                        .state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    !std::mem::replace(&mut loaded.fenced, true)
                };
                if first {
                    logs::stderr(
                        "warn",
                        "cloud_backup",
                        json!({"event":"cloud_backup_shutdown_timeout",
                            "waited_ms":wait.as_millis() as u64,"running":running,
                            "fenced":true})
                        .to_string(),
                    );
                }
                return false;
            }
            std::thread::sleep(SHUTDOWN_POLL);
        }
        // A panic was already recorded by the cycle's unwinding guard.
        if let Some(thread) = slot.take() {
            let _ = thread.join();
        }
        true
    }

    /// An operator-requested run; refused while another one runs.
    pub(super) fn run_now(&self, handle: &Handle) -> Result<Value, ApiError> {
        let _active = self.enter()?;
        let _busy = self.try_busy()?;
        self.cycle(handle, false)
    }

    pub(super) fn maintenance_baseline(
        &self,
        handle: &Handle,
    ) -> Result<(authority::Observed, (String, u64)), ApiError> {
        let refused = || {
            conflict(
                "maintenance_cut_refused",
                "expected a current encrypted archive baseline for the planned writer",
            )
        };
        let key = handle.key().ok_or_else(refused)?;
        let (policy, installation) = self.configured()?;
        policy.archive_interval_ms().ok_or_else(refused)?;
        let before = handle
            .check_authority(&policy.target, Some(&installation))?
            .ok_or_else(refused)?;
        let plan = before.record.planned.as_deref().ok_or_else(refused)?;
        // The successor may already have published its exact startup baseline.
        let published = if before.record.sealed_cut().is_some() && before.record.head.is_some() {
            None
        } else {
            Some(self.run_now(handle)?)
        };
        let current = handle
            .check_authority(&policy.target, Some(&installation))?
            .ok_or_else(refused)?;
        let head = current.record.head.as_ref().ok_or_else(refused)?;
        if current.record.planned.as_deref() != Some(plan)
            || published
                .is_some_and(|report| report["set_id"].as_str() != Some(head.set_id.as_str()))
        {
            return Err(refused());
        }
        let sets = (self.connector)(&policy.target)?;
        let image = sets.verify_maintenance_baseline(
            &current.record,
            head,
            key,
            &self.dir,
            cloud::MAX_DATABASE_BYTES,
            now(),
        )?;
        Ok((current, image))
    }

    pub(super) fn initial_base(&self, handle: &Handle) {
        // DD-009 D-S8-1, S2 interface section 9 step 11: claimed, before the
        // first head and before the run slot, so an exact archive trigger
        // can still publish that head while the worker is parked here.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        if let Some(site) = handle.writer_fence.first_head_site() {
            barrier::reach(Barrier::AfterClaimBeforeFirstHead, &site);
        }
        let result: Result<bool, ApiError> = (|| {
            {
                let mut loaded = lock(&self.state)?;
                loaded.settle(&self.dir)?;
                if loaded
                    .policy
                    .as_ref()
                    .and_then(Policy::archive_interval_ms)
                    .is_none()
                {
                    return Ok(false);
                }
            }
            // DD-009 S3: a disposable writer's data latch opens only on this
            // attempt's own confirmed baseline, whatever this runtime
            // directory published before.
            if !handle.writer_fence.is_disposable()
                && !handle.writer_fence.needs_fresh_base()
                && lock(&self.state)?.status.published > 0
            {
                return Ok(false);
            }
            self.run_now(handle)?;
            Ok(true)
        })();
        match result {
            Ok(false) => {}
            Ok(true) => logs::stderr(
                "info",
                "cloud_backup",
                json!({"event":"writer_archive_initial_base_published"}).to_string(),
            ),
            Err(error) => {
                self.note(|loaded| {
                    loaded.status.last_error = Some(LastError {
                        code: error.code.into(),
                        message: error.message.clone(),
                    });
                    loaded.status.last_failure_unix_ms = Some(now());
                });
                logs::stderr(
                    "error", "cloud_backup",
                    json!({"event":"writer_archive_initial_base_failed","code":error.code,"message":error.message}).to_string(),
                );
            }
        }
    }

    /// Runs one archive checkpoint now (tests drive the scheduler path
    /// through `claim_due_at` and this).
    #[cfg(test)]
    pub(super) fn archive_now(&self, handle: &Handle) -> Result<Value, ApiError> {
        let _active = self.enter()?;
        let _busy = self.try_busy()?;
        self.archive_cycle(handle)
    }

    /// The harness's trigger: the process-wide control when one is active,
    /// or a test's stand-in.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    fn trigger(&self) -> Option<Arc<dyn ArchiveTrigger>> {
        #[cfg(test)]
        if let Some(trigger) = &self.trigger {
            return Some(trigger.clone());
        }
        barrier::control::active().map(|control| control.clone() as Arc<dyn ArchiveTrigger>)
    }

    /// DD-009 S7 hook item 5: whether this runtime polls the fault harness's
    /// archive trigger. Only a disposable writer attempt's runtime does, and
    /// only while a control is active.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(super) fn polls_ha_archive(&self) -> bool {
        self.site.is_some() && self.trigger().is_some()
    }
}

impl Runtime {
    pub(super) fn poll_admission_record(&self, handle: &Handle) {
        if !self.stopping.load(Ordering::SeqCst) {
            handle
                .writer_fence
                .retry_admission_record(Instant::now(), true);
        }
    }
}

impl Runtime {
    /// DD-009 S7 hook item 5 (decision 22(d)), polled by the ops worker on
    /// every wake, outside its lock and the database lock.
    ///
    /// The active and busy guards come before the trigger is consumed, so a
    /// closed or busy runtime leaves it pending for a later poll. A consumed
    /// trigger hands the run slot to an archive cycle on its own thread,
    /// exactly as a scheduled archive runs: the cycle keeps its admission
    /// and fence checks and records its own outcome. A control error takes
    /// the archive error path, once while the same error repeats (a
    /// poisoned control fails every poll). Returns whether a cycle started.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(super) fn poll_ha_archive(self: &Arc<Self>, handle: &Handle) -> bool {
        let Some(site) = self.site.as_ref() else {
            return false;
        };
        let Some(trigger) = self.trigger() else {
            return false;
        };
        let Ok(active) = self.enter() else {
            return false;
        };
        let Ok(busy) = self.try_busy() else {
            return false;
        };
        let consumed = trigger.consume(site);
        let repeated = {
            let mut last = self
                .poll_error
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let error = consumed.as_ref().err();
            let repeated = error.is_some() && last.as_ref() == error;
            *last = error.cloned();
            repeated
        };
        match consumed {
            Ok(true) => {
                busy.hand_over();
                self.spawn_claimed(active, handle.clone(), true);
                true
            }
            Ok(false) => false,
            Err(message) => {
                drop(busy);
                if !repeated {
                    let error = ApiError::new(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "ha_control_failed",
                        message,
                    );
                    self.archive_failed(handle, &error);
                }
                false
            }
        }
    }

    /// Ordinary builds poll no archive trigger.
    #[cfg(not(any(test, feature = "ha-fault-barriers")))]
    pub(super) fn poll_ha_archive(self: &Arc<Self>, _: &Handle) -> bool {
        false
    }

    /// One continuous-archive checkpoint of the latest published set
    /// (blob-pitr ITEM-PITR-001). Its outcome is recorded in
    /// `status.archive` and audited; snapshot counters are untouched.
    fn archive_cycle(&self, handle: &Handle) -> Result<Value, ApiError> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err(closed());
        }
        let started = now();
        let (_, installation) = self.configured()?;
        let mut admitted = None;
        let mut baseline = None;
        self.update(|l| {
            l.status
                .archive
                .get_or_insert_with(Default::default)
                .last_attempt_unix_ms = Some(started);
            baseline = l.status.last_set.clone();
            admitted = l.policy.clone().map(|policy| Admitted {
                policy,
                revision: l.status.policy_updated_unix_ms,
            });
        })?;
        let admitted = admitted.ok_or_else(not_configured)?;
        let outcome = (|| {
            let observed = handle.check_authority(&admitted.policy.target, Some(&installation))?;
            // A transferred epoch cannot extend its predecessor's archive,
            // and a disposable writer without a known archived position
            // archives only by a new confirmed snapshot (DD-009 S3).
            if handle.writer_fence.needs_snapshot()
                || observed.is_some_and(|observed| {
                    observed.record.head.is_none() && observed.record.base.is_some()
                })
            {
                return self.cycle(handle, true);
            }
            self.archive_once(handle, &admitted, &installation, baseline, started)
        })();
        match &outcome {
            Ok(report) => {
                let checkpoint = report["checkpoint"].clone();
                self.note(|l| {
                    let a = l.status.archive.get_or_insert_with(Default::default);
                    bump(&mut a.runs);
                    if a.baseline_set.as_deref() != report["set_id"].as_str() {
                        a.last_checkpoint_sequence = None;
                        a.last_checkpoint_unix_ms = None;
                    }
                    a.baseline_set = report["set_id"].as_str().map(str::to_owned);
                    a.baseline_checkpoints = report["checkpoints"].as_u64().unwrap_or(0);
                    if let Some(sequence) = checkpoint["sequence"].as_u64() {
                        bump(&mut a.checkpoints);
                        a.last_checkpoint_sequence = Some(sequence);
                        a.last_checkpoint_unix_ms = checkpoint["captured_unix_ms"].as_u64();
                    } else if let Some(sequence) = report["tip"]["sequence"].as_u64() {
                        // Not counted as this run's checkpoint: an earlier run
                        // committed it but could not confirm the commit.
                        a.last_checkpoint_sequence = Some(sequence);
                        a.last_checkpoint_unix_ms = report["tip"]["captured_unix_ms"].as_u64();
                    }
                    a.last_error = None;
                });
                if !checkpoint.is_null() {
                    handle.audit(json!({"event":"cloud_backup_archived",
                        "set_id":report["set_id"],"sequence":checkpoint["sequence"]}));
                }
            }
            Err(error) => self.archive_failed(handle, error),
        }
        outcome
    }

    /// Records a failed archive run: counted, kept as the archive's last
    /// error, audited and logged.
    fn archive_failed(&self, handle: &Handle, error: &ApiError) {
        self.note(|l| {
            let a = l.status.archive.get_or_insert_with(Default::default);
            bump(&mut a.runs);
            bump(&mut a.failures);
            a.last_error = Some(LastError {
                code: error.code.into(),
                message: clip(&error.message),
            });
        });
        handle.audit(
            json!({"event":"cloud_backup_archive_failed","code":error.code,
            "message":error.message}),
        );
        logs::stderr(
            "error",
            "cloud_backup",
            json!({"event":"cloud_backup_archive_failed","code":error.code}).to_string(),
        );
    }

    /// Cuts the log after the archive's last checkpoint (or the baseline)
    /// and the configuration captured with it, then appends the checkpoint.
    /// The baseline must be the latest published set, captured under the
    /// policy now in effect: otherwise archiving waits for the next
    /// snapshot instead of pairing a segment with another policy.
    fn archive_once(
        &self,
        handle: &Handle,
        admitted: &Admitted,
        installation: &str,
        baseline: Option<String>,
        now: u64,
    ) -> Result<Value, ApiError> {
        use cloud::archive::{MAX_SEGMENT_BYTES, pitr};
        handle.refusal()?;
        if admitted.policy.archive_interval_ms().is_none() {
            return Err(conflict(
                "pitr_archive_disabled",
                "continuous archiving needs an enabled policy with archive.enabled",
            ));
        }
        let missing_baseline = || {
            pitr(
                "pitr_baseline_missing",
                "no published snapshot to archive after; the next snapshot publishes the baseline",
            )
        };
        let capture = admitted.capture()?;
        // Legacy baselines remain status-based, including their early refusal.
        if handle.writer_fence.authority().is_none() && baseline.is_none() {
            return Err(missing_baseline());
        }
        handle.check_authority(&admitted.policy.target, Some(installation))?;
        let authorize = || self.authorized(handle);
        let sets = self.attach(handle, (self.connector)(&admitted.policy.target)?)?;
        authorize()?;
        sets.ensure_owner(installation, now)?;
        enum OpenArchive {
            Legacy(Box<cloud::archive::Archive>),
            Ha(Box<cloud::archive::HaArchive>),
        }
        let archive = match handle.writer_fence.authority() {
            Some((store, claim)) => {
                let opened = sets
                    .resolve_ha_baseline(store)
                    .map_err(|error| handle.ha_error(error))
                    .and_then(|resolved| resolved.ok_or_else(missing_baseline))
                    .and_then(|_| {
                        sets.open_archive_ha(store, claim)
                            .map_err(|error| handle.ha_error(error))
                    });
                // DD-009 S3 (e): a head that names no intact archive leaves
                // no archived position to continue, so the next archive
                // cycle takes a new snapshot instead of failing checkpoints.
                if let Err(error) = &opened
                    && matches!(error.code, "cloud_set_corrupt" | "pitr_baseline_missing")
                {
                    handle
                        .writer_fence
                        .mark_archive_unknown("archive_head_unusable");
                }
                OpenArchive::Ha(Box::new(opened?))
            }
            None => OpenArchive::Legacy(Box::new(
                sets.open_archive(&baseline.ok_or_else(missing_baseline)?)?,
            )),
        };
        let (baseline, policy, next_base, count, tip) = match &archive {
            OpenArchive::Legacy(archive) => (
                &archive.set_id,
                &archive.manifest.policy,
                archive.next_base(),
                archive.checkpoints().len(),
                archive.checkpoints().last().cloned(),
            ),
            OpenArchive::Ha(archive) => (
                &archive.set_id,
                &archive.manifest.manifest.policy,
                archive.next_base(),
                archive.checkpoints().len(),
                archive.checkpoints().last().map(|c| c.checkpoint.clone()),
            ),
        };
        if *policy != capture {
            return Err(pitr(
                "pitr_policy_changed",
                "the policy changed after the baseline snapshot; archiving resumes after the next snapshot",
            ));
        }
        let admin = handle.admin.upgrade().ok_or_else(unavailable)?;
        // As for a snapshot: the configuration is read before and after the
        // cut, and a change between the two fails this checkpoint.
        let before = recovery_bundle::capture(&admin, &handle.webhooks, now)?;
        let (segment, memory, cut) = {
            let _permit = handle.copy_permit()?;
            let database = handle.database.upgrade().ok_or_else(unavailable)?;
            // Writers and binding reloads take the write lock, so the cut and
            // the binding set read here belong together.
            let owner = database.read().map_err(internal)?;
            let db = owner.as_ref().ok_or_else(unavailable)?;
            cloud::check_database_size(db.file.0.metadata().map_err(internal)?.len())?;
            let current = handle.served.current();
            let memory = current.is_configured().then(|| current.set().clone());
            let segment = db
                .export_log(next_base, MAX_SEGMENT_BYTES)
                .map_err(|error| match error {
                    crate::Error::CursorBeforeHistory { cursor, floor } => pitr(
                        "pitr_history_floor_advanced",
                        format!(
                            "the live log no longer holds the commits after {cursor} (history starts at {floor}, e.g. after compaction); archiving resumes after the next snapshot"
                        ),
                    ),
                    crate::Error::CursorAhead { .. } | crate::Error::ReplicaDiverged(_) => pitr(
                        "pitr_source_diverged",
                        "the live database does not continue the baseline; archiving resumes after the next snapshot",
                    ),
                    error => error.into(),
                })?;
            // DD-009 S3: a disposable writer's ledger is cut with the
            // segment, under the same lock.
            let cut = if handle.writer_fence.is_disposable() {
                Some(handle.writer_fence.cut_checkpoint(db.sequence, &segment)?)
            } else {
                None
            };
            (segment, memory, cut)
        };
        let after = recovery_bundle::capture(&admin, &handle.webhooks, now)?;
        recovery_bundle::stable(&before, &after)?;
        drop(admin);
        if segment.is_empty() && segment.head_sequence == segment.base_sequence {
            // Nothing committed since the last checkpoint. The index tip is
            // still reported: a previous run may have committed it without
            // being able to confirm the commit.
            let tip =
                tip.map(|c| json!({"sequence":c.sequence,"captured_unix_ms":c.captured_unix_ms}));
            return Ok(
                json!({"set_id":baseline,"checkpoint":null,"checkpoints":count,
                "sequence":segment.base_sequence,"tip":tip}),
            );
        }
        let lineage = Some(segment.lineage);
        let bundle = |chain: &str| {
            let bundle = recovery_bundle::bundle(
                after.clone(),
                installation,
                lineage,
                chain,
                capture.clone(),
                memory.as_ref(),
                now,
            );
            serde_json::to_vec_pretty(&bundle).map_err(internal)
        };
        let checkpoint = match &archive {
            OpenArchive::Legacy(archive) => {
                sets.append_checkpoint(archive, &segment, &bundle, now, &authorize)?
            }
            OpenArchive::Ha(archive) => {
                // Roll over before dispatch, never after a checkpoint
                // outside this attempt's restore envelope becomes the head.
                if let Some(attempt) = &handle.synchronous_attempt
                    && !attempt.can_recover(&archive.checkpoint_plan(&segment)?)
                {
                    return self.cycle(handle, false);
                }
                let (store, claim) = handle.writer_fence.authority().ok_or_else(unavailable)?;
                let appended = {
                    #[cfg(any(test, feature = "ha-fault-barriers"))]
                    let _site =
                        writer_fence::barrier_site::enter(handle.writer_fence.barrier_site());
                    sets.append_checkpoint_ha_with_key(
                        archive,
                        &segment,
                        &bundle,
                        now,
                        &authorize,
                        store,
                        claim,
                        handle.key(),
                    )
                }
                .map_err(|error| {
                    if let cloud::archive::HaArchiveError::Authority(error) = &error {
                        handle.head_outcome(error);
                    }
                    handle.ha_error(error)
                })?;
                // DD-009 S3: the checkpoint releases exactly its cut. Its head
                // CAS is confirmed, so a receipt that cannot be applied leaves
                // the archived position unknown (S3 (e)).
                if let Some(cut) = &cut {
                    handle
                        .writer_fence
                        .confirm_checkpoint(
                            cut,
                            &writer_fence::admission::CheckpointReceipt {
                                set_id: archive.set_id.clone(),
                                checkpoint: appended.checkpoint.clone(),
                            },
                        )
                        .inspect_err(|_| {
                            handle
                                .writer_fence
                                .mark_archive_unknown("receipt_unapplied");
                        })?;
                }
                appended.checkpoint
            }
        };
        Ok(json!({"set_id":baseline,"checkpoint":checkpoint,"checkpoints":count + 1}))
    }

    /// Saves the job before any remote work, runs it, then clears it. A
    /// panic is recorded by the unwinding guard; a process that stops
    /// mid-run leaves the job for the next start to record.
    fn cycle(&self, handle: &Handle, scheduled: bool) -> Result<Value, ApiError> {
        if self.stopping.load(Ordering::SeqCst) {
            return Err(closed());
        }
        let started = now();
        let (_, installation) = self.configured()?;
        let mut bytes = [0u8; 8];
        getrandom::fill(&mut bytes).map_err(internal)?;
        let id = hex(&bytes);
        let job = Job {
            id: id.clone(),
            scheduled,
            started_unix_ms: started,
            phase: PHASE_PUBLISH.into(),
        };
        let mut pending = None;
        let mut admitted = None;
        let saved = self.update(|l| {
            let Some(policy) = l.policy.clone() else {
                return;
            };
            l.status.last_attempt_unix_ms = Some(started);
            l.status.job = Some(job.clone());
            pending = l.status.pending.clone();
            admitted = Some(Admitted {
                policy,
                revision: l.status.policy_updated_unix_ms,
            });
        });
        if let Err(error) = saved {
            // Not durably admitted: nothing remote was attempted.
            if let Ok(mut loaded) = self.state.lock() {
                loaded.status.job.take_if(|job| job.id == id);
            }
            return Err(error);
        }
        let admitted = admitted.ok_or_else(not_configured)?;
        let guard = Unwinding {
            runtime: self,
            handle,
            id: &id,
        };
        let result = self.run_job(handle, &job, &admitted, &installation, pending);
        drop(guard);
        self.note(|l| {
            l.status.job.take_if(|job| job.id == id);
        });
        result
    }

    /// Settles a pending publication, captures a consistent database copy and
    /// recovery bundle, publishes the set, then drills and collects as the
    /// policy asks. Every outcome is recorded in the status and audited. A
    /// failure clears the job in the same write that counts it, so a panic
    /// in the audit or log after it cannot count the run again.
    fn run_job(
        &self,
        handle: &Handle,
        job: &Job,
        admitted: &Admitted,
        installation: &str,
        pending: Option<cloud::Pending>,
    ) -> Result<Value, ApiError> {
        let (scheduled, started) = (job.scheduled, job.started_unix_ms);
        let policy = &admitted.policy;
        let outcome = self.publish(handle, admitted, installation, pending, started);
        let (sets, record, settled) = match outcome {
            Ok(done) => done,
            Err(error) if error.code == "busy" => {
                self.note(|l| {
                    l.status.job.take_if(|j| j.id == job.id);
                    bump(&mut l.status.skipped_busy);
                    if scheduled {
                        l.retry_at = Some(started.saturating_add(RETRY_MS));
                    }
                });
                return Err(error);
            }
            Err(error) => {
                let at = now();
                self.note(|l| {
                    l.status.job.take_if(|j| j.id == job.id);
                    bump(&mut l.status.runs);
                    bump(&mut l.status.failures);
                    l.status.last_failure_unix_ms = Some(at);
                    l.status.last_error = Some(LastError {
                        code: error.code.into(),
                        message: clip(&error.message),
                    });
                });
                handle.audit(json!({"event":"cloud_backup_failed","code":error.code,
                    "message":error.message,"scheduled":scheduled}));
                logs::stderr(
                    "error",
                    "cloud_backup",
                    json!({"event":"cloud_backup_failed","code":error.code,"scheduled":scheduled})
                        .to_string(),
                );
                return Err(error);
            }
        };
        let at = now();
        let mut published = 0;
        self.note(|l| {
            bump(&mut l.status.runs);
            bump(&mut l.status.published);
            l.status.last_success_unix_ms = Some(at);
            l.status.last_set = Some(record.set_id.clone());
            if let Some(job) = &mut l.status.job {
                job.phase = PHASE_AFTER_PUBLISH.into();
            }
            published = l.status.published;
        });
        handle.audit(
            json!({"event":"cloud_backup_published","set_id":record.set_id,
            "scheduled":scheduled}),
        );
        // Shutting down: the set is published; the drill and collection wait
        // for the next run.
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(
                json!({"set_id":record.set_id,"record":record,"settled":settled,
                "drill":null,"collection":null,"stopped_for_shutdown":true}),
            );
        }
        // DD-009 decision 12b and S6 slice B: a disposable writer neither
        // drills nor collects, whatever its policy says.
        let disposable = handle.writer_fence.is_disposable();
        let drill = (!disposable && policy.drill_every > 0 && published % policy.drill_every == 0)
            .then(|| match self.hold(&sets, &record.set_id, "drill") {
                Ok(held) => {
                    self.drill_pinned(handle, &sets, &record.set_id, &held.pin)
                        .0
                }
                Err(error) => self.drilled(handle, &record.set_id, Err(error), false).0,
            });
        let collection = (policy.retention_enabled && !disposable)
            .then(|| self.collect_with(handle, &sets, policy, installation).0);
        Ok(
            json!({"set_id":record.set_id,"record":record,"settled":settled,
            "drill":drill,"collection":collection}),
        )
    }

    fn publish(
        &self,
        handle: &Handle,
        admitted: &Admitted,
        installation: &str,
        pending: Option<cloud::Pending>,
        now: u64,
    ) -> Result<(Sets, cloud::Record, Option<Value>), ApiError> {
        handle.refusal()?;
        let capture = admitted.capture()?;
        let authority = handle.check_authority(&admitted.policy.target, Some(installation))?;
        let authorize = || self.authorized(handle);
        let sets = self.attach(handle, (self.connector)(&admitted.policy.target)?)?;
        // The connector can block (token, network): recheck after it returns.
        authorize()?;
        sets.ensure_owner(installation, now)?;
        let pending = if authority.is_some() {
            if let Some(pending) = pending {
                self.note(|loaded| loaded.status.pending = None);
                handle.audit(
                    json!({"event":"cloud_backup_pending_abandoned","set_id":pending.set_id}),
                );
            }
            None
        } else {
            pending
        };
        let settled = match pending {
            Some(pending) => Some(self.settle(handle, &sets, &pending, now, &authorize)?),
            None => None,
        };
        // Settling can block too: a fenced run never copies the database.
        authorize()?;
        let admin = handle.admin.upgrade().ok_or_else(unavailable)?;
        // The configuration is read before and after the copy (outside the
        // database lock, so no lock order is introduced); a change between
        // the two fails the set instead of pairing mismatched states.
        let before = recovery_bundle::capture(&admin, &handle.webhooks, now)?;
        let (staged, memory, cut) = {
            let _permit = handle.copy_permit()?;
            let database = handle.database.upgrade().ok_or_else(unavailable)?;
            let mut owner = database.write().map_err(internal)?;
            let db = owner.as_mut().ok_or_else(unavailable)?;
            let bytes = db.file.0.metadata().map_err(internal)?.len();
            cloud::check_database_size(bytes)?;
            if let Some(attempt) = &handle.synchronous_attempt {
                attempt.check_publication_space(bytes, 0)?;
            }
            // A reload installs bindings only under this lock, so the set
            // copied here matches the binding records in the snapshot.
            let current = handle.served.current();
            let memory = current.is_configured().then(|| current.set().clone());
            // DD-009 S3: a disposable writer's ledger is cut under the same
            // lock as the copy, so its receipt releases exactly the frames
            // the snapshot holds.
            let cut = if handle.writer_fence.is_disposable() {
                Some(handle.writer_fence.cut_snapshot(db.sequence)?)
            } else {
                None
            };
            // DD-009 S6 slice B2: after the cut, a disposable writer's copy is
            // its attempt's retained spool.
            let copied = if cut.is_some() {
                Copied::Spool(self.spool(handle, db)?)
            } else {
                Copied::Temp(ops::snapshot(db, &self.staging())?.1)
            };
            (copied, memory, cut)
        };
        let (staged, spooled) = staged.settle()?;
        let after = recovery_bundle::capture(&admin, &handle.webhooks, now)?;
        recovery_bundle::stable(&before, &after)?;
        drop(admin);
        let (verification, detail) = match handle.key() {
            Some(key) => verify_encrypted(staged.path(), key)?,
            None => (
                maintenance::verify(staged.path())?,
                maintenance::inspect_detail(staged.path())?,
            ),
        };
        let header_sha256 = handle
            .key()
            .map(|key| cloud::encrypted_header_sha256(staged.path(), key))
            .transpose()?;
        let database =
            Upload::file(cloud::ROLE_DATABASE, staged.path().to_path_buf()).map_err(internal)?;
        let database_sha256 = database.sha256.clone();
        // The bundle names this exact database object and admitted policy.
        let bundle = recovery_bundle::bundle(
            after,
            installation,
            detail.lineage,
            &database.sha256,
            capture.clone(),
            memory.as_ref(),
            now,
        );
        let bundle = serde_json::to_vec_pretty(&bundle).map_err(internal)?;
        if let Some(attempt) = &handle.synchronous_attempt
            && (bundle.len() as u64 > recovery_bundle::MAX_BYTES
                || !attempt.can_recover(&cloud::archive::RestorePlan {
                    database: database.bytes,
                    bundle: bundle.len() as u64,
                    segments: 0,
                }))
        {
            return Err(writer_authority::image::space_error(
                "the encrypted replacement exceeds the writer's recovery capacity",
            ));
        }
        let uploads = vec![database, Upload::bytes(cloud::ROLE_BUNDLE, bundle)];
        let set_id = cloud::new_set_id(now)?;
        let mut manifest = Manifest::new(
            &set_id,
            installation,
            now,
            &verification,
            &detail,
            &uploads,
            capture,
        );
        if header_sha256.is_some() {
            manifest.encrypted = true;
            manifest.database.header_sha256 = header_sha256;
        }
        // A run fenced by an expired shutdown wait never publishes: the set
        // protocol asks again before its first write and before every
        // commit; collection removes what it left.
        if let Some(observed) = authority {
            let (store, claim) = handle.writer_fence.authority().ok_or_else(unavailable)?;
            let ha = cloud::HaManifest {
                schema: if handle.key().is_some() {
                    cloud::HA_ENCRYPTED_MANIFEST_SCHEMA
                } else {
                    "vlite.cloud-backup-ha-manifest/1"
                }
                .into(),
                authority: cloud::HaIdentity {
                    writer_id: claim.writer_id.clone(),
                    epoch: claim.epoch,
                    scope_id: observed.record.scope_id,
                    lineage: observed.record.lineage,
                },
                manifest,
            };
            let committed = {
                #[cfg(any(test, feature = "ha-fault-barriers"))]
                let _site = writer_fence::barrier_site::enter(handle.writer_fence.barrier_site());
                sets.publish_ha_with_key(store, claim, &ha, &uploads, now, &authorize, handle.key())
            }
            .map_err(|error| {
                if let cloud::HaPublicationError::Authority(error) = &error {
                    handle.head_outcome(error);
                }
                handle.ha_error(error)
            })?;
            // DD-009 S3 (e): the head names this set now. Until its receipt
            // is applied, the archived position is not the one the authority
            // names, so a receipt that cannot be applied leaves it unknown.
            // Decision 31(c) keeps the receipt for the spool it supersedes.
            let receipt = cloud::work::Superseding::of(&set_id, &committed);
            let confirmed: Result<cloud::Record, ApiError> = (|| {
                let (_, record, _) = sets
                    .resolve_ha_baseline(store)
                    .map_err(|error| handle.ha_error(error))?
                    .filter(|(_, record, _)| record.set_id == set_id)
                    .ok_or_else(|| {
                        conflict(
                            "writer_rebase_required",
                            "the authority head moved after publication; take a new snapshot",
                        )
                    })?;
                // DD-009 S3: only this attempt's exact head CAS for this cut
                // confirms the baseline, opening the data latch the first time.
                if let Some(cut) = &cut {
                    // D-S8-1, S2 interface section 9 step 13: the first head is
                    // at the authority, its receipt not yet applied to the latch.
                    #[cfg(any(test, feature = "ha-fault-barriers"))]
                    if let Some(site) = handle.writer_fence.first_head_site() {
                        barrier::reach(Barrier::AfterFirstHeadBeforeReady, &site);
                    }
                    // The baseline spool is now in measured use. Recheck the
                    // first write before publishing the receipt that opens
                    // admission, without charging that spool a second time.
                    if let Some(attempt) = &handle.synchronous_attempt
                        && let Some(budget) = handle.writer_fence.first_write_budget()
                    {
                        attempt
                            .check_publication_space(ha.manifest.database.bytes, budget.bytes)?;
                    }
                    handle.writer_fence.confirm_snapshot(
                        cut,
                        &writer_fence::admission::SnapshotReceipt {
                            observed: committed,
                            set_id,
                            database_sha256,
                        },
                    )?;
                }
                Ok(record)
            })();
            let record = confirmed.inspect_err(|_| {
                handle
                    .writer_fence
                    .mark_archive_unknown("receipt_unapplied")
            })?;
            // DD-009 decision 31(c): a confirmed snapshot supersedes the
            // attempt's latest confirmed spool, which is reclaimed, and this
            // cycle's spool takes its place. It never changes the answer.
            if let (Some(_), Some(receipt)) = (&cut, receipt) {
                self.spools
                    .confirmed(&handle.writer_fence, receipt, spooled);
            }
            return Ok((sets, record, settled));
        }
        let publication = sets.publish(&manifest, &uploads, now, &authorize)?;
        drop(staged);
        match publication {
            Publication::Published(record) => Ok((sets, record, settled)),
            Publication::Pending(pending) => {
                let set_id = pending.set_id.clone();
                self.note(|l| l.status.pending = Some(pending));
                Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cloud_publication_unknown",
                    format!(
                        "the publication of {set_id} could not be confirmed; the next run resolves it before publishing again"
                    ),
                ))
            }
        }
    }

    /// Resolves the persisted pending publication before a new one; the
    /// commit is attempted only while `authorize` allows it.
    fn settle(
        &self,
        handle: &Handle,
        sets: &Sets,
        pending: &cloud::Pending,
        now: u64,
        authorize: cloud::Authorize<'_>,
    ) -> Result<Value, ApiError> {
        match sets.resolve_pending(pending, now, authorize) {
            Ok(Publication::Published(record)) => {
                let owned = self.noted(|l| {
                    l.status.pending = None;
                    bump(&mut l.status.published);
                    l.status.last_success_unix_ms = Some(now);
                    l.status.last_set = Some(record.set_id.clone());
                });
                if owned {
                    handle.audit(
                        json!({"event":"cloud_backup_published","set_id":record.set_id,
                        "resolved":true}),
                    );
                }
                Ok(json!({"set_id":record.set_id,"outcome":"published"}))
            }
            Ok(Publication::Pending(_)) => Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "cloud_publication_unresolved",
                format!(
                    "the earlier publication of {} is still unconfirmed; retry later",
                    pending.set_id
                ),
            )),
            Err(error) if error.code == "cloud_publication_lost" => {
                if self.noted(|l| l.status.pending = None) {
                    handle.audit(json!({"event":"cloud_backup_publication_lost",
                        "set_id":pending.set_id}));
                }
                Ok(json!({"set_id":pending.set_id,"outcome":"lost"}))
            }
            Err(error) => Err(error),
        }
    }

    /// Downloads and verifies a set pinned for the drill, restores it to a
    /// scratch copy and probes it, then records the result on the set
    /// (removing the pin). Returns the report and the failure, if any.
    fn drill_pinned(
        &self,
        handle: &Handle,
        sets: &Sets,
        set_id: &str,
        pin: &cloud::Pin,
    ) -> (Value, Option<ApiError>) {
        let result = (|| -> Result<Value, ApiError> {
            let work = self.workdir()?;
            let key = handle.key();
            let fetched =
                sets.fetch_with_key(set_id, &pin.id, work.path(), cloud::MAX_DATABASE_BYTES, key)?;
            let report = match key {
                Some(key) => maintenance::drill_with_key(&fetched.database, work.path(), key)?,
                None => maintenance::drill(&fetched.database, work.path())?,
            };
            let memory = check_memory(&fetched.bundle, &fetched.database, work.path(), key)?;
            Ok(json!({"backup":inspection(&report.backup),
                "scratch_lineage":lineage_hex(report.scratch_lineage),
                "collections":report.collections,"probes":report.probes,
                "memory":memory,
                "verified_bytes":fetched.verification.bytes,"crc32":fetched.verification.crc32}))
        })();
        let detail = match &result {
            Ok(_) => "download, verification, restore and probes passed".to_owned(),
            Err(error) => format!("{}: {}", error.code, error.message)
                .chars()
                .take(500)
                .collect(),
        };
        let drill = cloud::DrillResult {
            ok: result.is_ok(),
            unix_ms: now(),
            detail,
        };
        let recorded = match sets.record_drill(set_id, &pin.id, &drill, now()) {
            Ok(_) => true,
            Err(error) => {
                logs::stderr(
                    "warn",
                    "cloud_backup",
                    json!({"event":"cloud_drill_unrecorded","set_id":set_id,
                        "code":error.code,"message":error.message})
                    .to_string(),
                );
                // Best effort: a pin left behind only delays retention.
                let _ = sets.release(set_id, &pin.id, now());
                false
            }
        };
        self.drilled(handle, set_id, result, recorded)
    }

    fn drilled(
        &self,
        handle: &Handle,
        set_id: &str,
        result: Result<Value, ApiError>,
        recorded: bool,
    ) -> (Value, Option<ApiError>) {
        let at = now();
        let report = match &result {
            Ok(detail) => json!({"set_id":set_id,"ok":true,"unix_ms":at,"recorded":recorded,
                "detail":detail}),
            Err(error) => json!({"set_id":set_id,"ok":false,"unix_ms":at,"recorded":recorded,
                "error":{"code":error.code,"message":error.message}}),
        };
        let ok = result.is_ok();
        let mut summary = report.clone();
        if let Some(message) = summary["error"]["message"].as_str() {
            summary["error"]["message"] = json!(clip(message));
        }
        self.note(|l| {
            bump(&mut l.status.drills);
            if !ok {
                bump(&mut l.status.drill_failures);
            }
            l.status.last_drill = Some(summary);
        });
        handle.audit(
            json!({"event": if ok {"cloud_backup_drill_passed"} else {"cloud_backup_drill_failed"},
            "set_id":set_id}),
        );
        (report, result.err())
    }

    fn collect_with(
        &self,
        handle: &Handle,
        sets: &Sets,
        policy: &Policy,
        installation: &str,
    ) -> (Value, Option<ApiError>) {
        let at = now();
        let (report, summary, error) = match sets.collect(installation, &policy.retention(), at) {
            Ok(collection) => {
                for chunk in collection.deleted.chunks(AUDIT_CHUNK) {
                    handle.audit(json!({"event":"cloud_backup_sets_deleted","set_ids":chunk}));
                }
                (
                    json!({"unix_ms":at,"ok":true,
                    "retention_enabled":policy.retention_enabled,"result":collection}),
                    json!({"unix_ms":at,"ok":true,
                    "retention_enabled":policy.retention_enabled,
                    "result":summarize(&collection)}),
                    None,
                )
            }
            Err(error) => {
                let report = json!({"unix_ms":at,"ok":false,
                    "error":{"code":error.code,"message":clip(&error.message)}});
                (report.clone(), report, Some(error))
            }
        };
        let deleted = summary["result"]["deleted"]["count"].clone();
        self.note(|l| l.status.last_collection = Some(summary));
        handle.audit(json!({"event":"cloud_backup_collected","ok":report["ok"],
            "deleted":deleted}));
        (report, error)
    }

    /// Janitor (staging orphans, interrupted deletions) plus retention when
    /// enabled. Needs the janitor role; refused while a run is active.
    pub(super) fn collect(&self, handle: &Handle) -> Result<Value, ApiError> {
        handle.refuse_collection()?;
        let _active = self.enter()?;
        let _busy = self.try_busy()?;
        let (sets, policy, installation) = self.connect()?;
        match self.collect_with(handle, &sets, &policy, &installation) {
            (report, None) => Ok(report),
            (_, Some(error)) => Err(error),
        }
    }

    pub(super) fn list(&self) -> Result<Value, ApiError> {
        let (sets, _, installation) = self.connect()?;
        let listing = sets.list()?;
        let tombstoned: Vec<Value> = listing
            .tombstoned
            .iter()
            .map(|(id, objects)| json!({"set_id":id,"data_objects":objects}))
            .collect();
        Ok(json!({"installation_id":installation,"sets":listing.sets,"tombstoned":tombstoned}))
    }

    /// An operator drill. A set that cannot be pinned (absent, not published)
    /// is refused without counting a drill; any later failure is recorded on
    /// the set and in the status, then returned.
    pub(super) fn drill(&self, handle: &Handle, set_id: &str) -> Result<Value, ApiError> {
        handle.refuse_disposable("cloud_backup_drill_disabled", "drill")?;
        let _active = self.enter()?;
        let (sets, _, _) = self.connect()?;
        let held = self.hold(&sets, set_id, "drill")?;
        match self.drill_pinned(handle, &sets, set_id, &held.pin) {
            (report, None) => Ok(report),
            (_, Some(error)) => Err(error),
        }
    }

    pub(super) fn pin(
        &self,
        handle: &Handle,
        set_id: &str,
        reason: &str,
    ) -> Result<Value, ApiError> {
        let _active = self.enter()?;
        let (sets, _, _) = self.connect()?;
        let pin = sets.pin(set_id, reason, cloud::PinKind::Operator, now())?;
        handle.audit(json!({"event":"cloud_backup_pinned","set_id":set_id,"pin_id":pin.id}));
        Ok(json!({"set_id":set_id,"pin":pin}))
    }

    /// Removes an operator hold. An operation pin needs `force` and is
    /// refused while this process still runs its restore or drill; a forced
    /// removal is for an owner that crashed and is audited separately.
    pub(super) fn unpin(
        &self,
        handle: &Handle,
        set_id: &str,
        pin_id: &str,
        force: bool,
    ) -> Result<Value, ApiError> {
        let _active = self.enter()?;
        let (sets, _, _) = self.connect()?;
        // Held from the check through the removal (see `hold`).
        let live = force.then(|| {
            self.live
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        });
        if live.as_ref().is_some_and(|live| live.contains(pin_id)) {
            return Err(conflict(
                "cloud_pin_in_use",
                "a restore or drill on this server still holds the pin; it is released when that operation ends",
            ));
        }
        let kind = sets.unpin(set_id, pin_id, force, now())?;
        drop(live);
        let forced = kind == Some(cloud::PinKind::Operation);
        let event = if forced {
            "cloud_backup_pin_force_released"
        } else {
            "cloud_backup_unpinned"
        };
        handle.audit(json!({"event":event,"set_id":set_id,"pin_id":pin_id}));
        Ok(json!({"set_id":set_id,"pin_id":pin_id,"removed":true,"forced":forced}))
    }

    /// Downloads and verifies a set, then restores it (new lineage) as a new
    /// `restore-*.vlite` in the admin directory. Nothing is selected and no
    /// configuration is applied: the bundle summary lists what to re-key.
    pub(super) fn restore(
        &self,
        handle: &Handle,
        set_id: &str,
        admin_dir: &FilePath,
    ) -> Result<Value, ApiError> {
        handle.refuse_disposable("cloud_backup_restore_disabled", "restore")?;
        handle.refusal_for_restore()?;
        let _active = self.enter()?;
        let (sets, _, _) = self.connect()?;
        let held = self.hold(&sets, set_id, "restore")?;
        let result = (|| {
            let work = self.workdir()?;
            let fetched = sets.fetch(set_id, &held.pin.id, work.path())?;
            let memory = recovery_bundle::memory_set(&fetched.bundle)
                .map_err(|message| conflict("cloud_restore_memory_invalid", message))?;
            let name = admin::name("restore-");
            let destination = admin_dir.join(&name);
            let restored = maintenance::restore(&fetched.database, &destination)?;
            // A copy whose memory fails the startup checks is never offered.
            let memory = match memory
                .map(|set| verify_memory(&destination, &set, None))
                .transpose()
            {
                Ok(memory) => memory,
                Err(error) => {
                    let _ = std::fs::remove_file(&destination);
                    let _ = admin::sync_directory(admin_dir);
                    return Err(error);
                }
            };
            admin::sync_directory(admin_dir)?;
            let lineage = maintenance::inspect_detail(&destination)?.lineage;
            Ok::<_, ApiError>(json!({"name":name,"set_id":set_id,
                "inspection":inspection(&restored),"lineage":lineage_hex(lineage),
                "source_lineage":fetched.manifest.source_lineage,
                "source_installation_id":fetched.record.installation_id,
                "bundle":bundle_summary(&fetched.bundle),"memory":memory,"rekey_only":true,
                "restart_required":true,
                "next":"select the copy with POST /v1/admin/restores/select, then restart"}))
        })();
        let released = sets.release(set_id, &held.pin.id, now()).is_ok();
        drop(held);
        let mut report = result?;
        report["pin_released"] = json!(released);
        handle.audit(json!({"event":"cloud_backup_restored","set_id":set_id,
            "name":report["name"],"pin_released":released}));
        Ok(report)
    }
}

impl Handle {
    /// An encrypted database is admitted only under HA writer authority.
    fn refusal_for_policy(&self) -> Result<(), ApiError> {
        let ha = self.writer_fence.authority().is_some();
        match recovery_bundle::refusal(self.key.is_some(), ha) {
            Some((code, message)) => Err(conflict(code, message)),
            None => Ok(()),
        }
    }

    /// Restores refuse every encrypted database: the restored admin
    /// directory would need the key custody of the new server.
    fn refusal_for_restore(&self) -> Result<(), ApiError> {
        match recovery_bundle::refusal(self.key.is_some(), false) {
            Some((code, message)) => Err(conflict(code, message)),
            None => Ok(()),
        }
    }

    /// DD-009 decision 12b: a disposable writer neither drills nor restores.
    /// Either downloads a whole set into scratch on the image volume, outside
    /// S2's free-space check and S6's reservation; lift this only once that
    /// scratch is off the volume or reserved.
    fn refuse_disposable(&self, code: &'static str, operation: &str) -> Result<(), ApiError> {
        if self.writer_fence.is_disposable() {
            return Err(conflict(
                code,
                format!(
                    "a DD-009 disposable writer does not {operation} a backup set: it would download the whole set onto its image volume; {operation} it from another server"
                ),
            ));
        }
        Ok(())
    }

    /// DD-009 S6 slice B (coordinator decision 24(h)): a disposable writer's
    /// archive is quarantine-only. No collection runs for it, on request or
    /// after a run, whatever its policy says. The target's own marker also
    /// refuses every other collector ([`cloud::Sets::collect`]).
    fn refuse_collection(&self) -> Result<(), ApiError> {
        if self.writer_fence.is_disposable() {
            return Err(cloud::collection_disabled(
                "a DD-009 disposable writer never collects its archive: collection could delete a predecessor's late uploads, staging sets or pending deletions",
            ));
        }
        Ok(())
    }

    /// DD-009 S3: a disposable writer that serves no tenant data yet (before
    /// this attempt's first baseline) or any more (fenced, draining or
    /// stopped), so background data work must not start. Always false for
    /// every other writer.
    pub(super) fn data_latched(&self) -> bool {
        self.writer_fence.is_disposable() && self.writer_fence.admit_read().is_err()
    }
}

// ----------------------------------------------------------------- routes

pub(super) fn routes() -> Router<Service> {
    Router::new()
        .route("/v1/admin/cloud-backup", get(status).put(configure))
        .route("/v1/admin/cloud-backup/run", post(run))
        .route("/v1/admin/cloud-backup/collect", post(collect))
        .route("/v1/admin/cloud-backup/sets", get(list))
        .route("/v1/admin/cloud-backup/sets/{id}/drill", post(drill))
        .route("/v1/admin/cloud-backup/sets/{id}/restore", post(restore))
        .route("/v1/admin/cloud-backup/sets/{id}/pins", post(pin))
        .route(
            "/v1/admin/cloud-backup/sets/{id}/pins/{pin}",
            axum::routing::delete(unpin),
        )
}

fn runtime(s: &Service) -> Result<Arc<Runtime>, ApiError> {
    s.admin.cloud.get().cloned().ok_or_else(|| {
        conflict(
            "admin_directory_disabled",
            "configure VLITE_ADMIN_DIR to enable cloud backups",
        )
    })
}

/// One publisher per database, including scheduled snapshots and checkpoints.
/// Reserve the slot before mutating: contention is a refusal, not an unknown
/// write. The blocking worker owns the publication even after a disconnect.
pub(super) struct ArchiveAck {
    runtime: Arc<Runtime>,
    handle: Handle,
}

impl ArchiveAck {
    pub(super) fn for_write(s: &Service) -> Result<Option<Box<Self>>, ApiError> {
        if !s.archive_before_ack {
            return Ok(None);
        }
        let mut handle = Handle::new(s);
        handle.workers = None;
        Ok(Some(Box::new(Self {
            runtime: runtime(s)?,
            handle,
        })))
    }

    pub(super) fn same_runtime(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.runtime, &other.runtime)
    }

    fn head(&self) -> Result<cloud::archive::HaArchive, ApiError> {
        self.handle.refusal()?;
        let (sets, policy, installation) = self.runtime.connect()?;
        if policy.archive_interval_ms().is_none() {
            return Err(not_configured());
        }
        policy.check_budget(&self.handle)?;
        self.runtime.attempt_work(&self.handle)?;
        self.handle
            .check_authority(&policy.target, Some(&installation))?;
        if sets.owner()?.as_ref() != Some(&installation) {
            return Err(unavailable());
        }
        let (store, claim) = self
            .handle
            .writer_fence
            .authority()
            .ok_or_else(unavailable)?;
        let archive = sets
            .open_archive_ha(store, claim)
            .map_err(|e| self.handle.ha_error(e))?;
        let admitted = Admitted {
            policy,
            revision: lock(&self.runtime.state)?.status.policy_updated_unix_ms,
        };
        if !archive.manifest.manifest.encrypted
            || archive.manifest.manifest.policy != admitted.capture()?
        {
            return Err(unavailable());
        }
        if let Some(attempt) = &self.handle.synchronous_attempt
            && !attempt.can_recover(&archive.restore_plan()?)
        {
            return Err(writer_authority::image::space_error(
                "the encrypted head exceeds the writer's recovery capacity",
            ));
        }
        Ok(archive)
    }

    fn publish(&self, sequence: u64, header: &str) -> Result<(), ApiError> {
        match self.runtime.archive_cycle(&self.handle) {
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.code,
                    "pitr_archive_full" | "pitr_delta_too_large" | "pitr_history_floor_advanced"
                ) =>
            {
                self.runtime.cycle(&self.handle, false)?;
            }
            Err(error) => return Err(error),
        }
        let archive = self.head()?;
        if archive.head.sequence != sequence
            || archive.manifest.manifest.database.header_sha256.as_deref() != Some(header)
        {
            return Err(unavailable());
        }
        self.handle.writer_fence.confirm_archive(&archive.head)
    }
}

/// A group publishes its final sequence once, after its shared sync succeeds.
/// All earlier successful jobs are in that same contiguous prefix.
pub(super) fn with_archive_ack<T>(
    ack: Option<&ArchiveAck>,
    database: &RwLock<Option<Database>>,
    write: impl FnOnce(&mut Database) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let Some(ack) = ack else {
        let mut owner = database.write().map_err(internal)?;
        return write(owner.as_mut().ok_or_else(unavailable)?);
    };
    let _active = ack.runtime.enter()?;
    let _busy = ack.runtime.try_busy()?;
    let archive = ack.head()?;
    ack.runtime.authorized(&ack.handle)?;
    let key = ack.handle.key().ok_or_else(unavailable)?;
    let mut owner = database.write().map_err(internal)?;
    let db = owner.as_mut().ok_or_else(unavailable)?;
    let header = {
        let _scan = db.lock_log_scan().map_err(internal)?;
        let log =
            crate::format::read_log_header(&mut &db.file, Some(key)).map_err(|_| unavailable())?;
        cloud::sha_hex(&log.raw)
    };
    if archive.head.sequence != db.sequence
        || archive.manifest.manifest.database.header_sha256.as_ref() != Some(&header)
        || archive.manifest.manifest.source_lineage != lineage_hex(db.lineage())
    {
        return Err(unavailable());
    }
    if let Some(budget) = ack.handle.writer_fence.budget() {
        let attempt = ack.handle.synchronous_attempt.as_ref().ok_or_else(|| {
            cloud::work::unavailable("the synchronous writer has no claimed image volume")
        })?;
        attempt.check_write_space(db.file.0.metadata().map_err(internal)?.len(), budget.bytes)?;
    }
    let result = write(db);
    let sequence = db.sequence;
    let fence = &ack.handle.writer_fence;
    if db.poisoned
        || result
            .as_ref()
            .is_err_and(|e| e.code == "commit_indeterminate")
    {
        fence.archive_pending();
        return Err(fence.archive_failed());
    }
    if sequence == archive.head.sequence {
        drop(owner);
        let value = result?;
        fence
            .confirm_archive(&archive.head)
            .map_err(|_| fence.archive_failed())?;
        return Ok(value);
    }
    fence.archive_pending();
    drop(owner);
    if result.is_err() {
        return Err(fence.archive_failed());
    }
    // The local commit is durable. Even an unwinding publisher must stop
    // the writer and wake all group waiters with an ambiguous outcome.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ack.publish(sequence, &header)
    }))
    .unwrap_or_else(|_| Err(internal("archive publication interrupted")))
    .map_err(|error| {
        logs::stderr_quiet(
            "error",
            "cloud_backup",
            json!({"event":"writer_archive_ack_failed","code":error.code}).to_string(),
        );
        fence.archive_failed()
    })?;
    result
}

fn set_id(id: &str) -> Result<(), ApiError> {
    if cloud::valid_set_id(id) {
        Ok(())
    } else {
        Err(unprocessable("invalid backup set id"))
    }
}

/// Cloud requests block (and their HTTP client must not run on the async
/// runtime): every operation runs on the blocking pool.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work).await.map_err(internal)?
}

/// Parses a JSON body without echoing any of it: an unknown field name or
/// a misplaced value may be a pasted secret, so diagnostics are fixed text.
fn parsed<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    input.map(|Json(value)| value).map_err(|error| {
        let status = error.status();
        let message = match status {
            StatusCode::UNSUPPORTED_MEDIA_TYPE => {
                "the request needs Content-Type: application/json"
            }
            StatusCode::PAYLOAD_TOO_LARGE => "the request body is too large",
            StatusCode::UNPROCESSABLE_ENTITY => {
                "the request body has an unknown field or a value of the wrong type; see the API reference for the accepted fields"
            }
            _ => "the request body is not valid JSON",
        };
        ApiError::new(status, "invalid_json", message)
    })
}

/// The restore body: empty, or `{"mode": "restore" | "seed"}`. Parse
/// failures never echo the input.
fn restore_input(bytes: &[u8]) -> Result<RestoreInput, ApiError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(RestoreInput::default());
    }
    let value: Value = serde_json::from_slice(bytes).map_err(|_| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "the request body is not valid JSON",
        )
    })?;
    serde_json::from_value(value).map_err(|_| {
        unprocessable(r#"the request body may only hold "mode": "restore" (the default) or "seed""#)
    })
}

async fn status(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    Ok(Json(runtime(&s)?.view()?))
}

async fn configure(
    State(s): State<Service>,
    input: Result<Json<Policy>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    if s.admin.directory.is_none() {
        return Err(conflict(
            "admin_directory_disabled",
            "cloud backup policy updates require VLITE_ADMIN_DIR; startup archive policies are file-configured",
        ));
    }
    let policy = parsed(input)?;
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    let view = blocking(move || runtime.configure(policy, &handle, now())).await;
    // Also after a failure: the policy in effect may have changed.
    s.ops.cloud_changed();
    Ok(Json(view?))
}

async fn run(State(s): State<Service>) -> Result<(StatusCode, Json<Value>), ApiError> {
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    let report = blocking(move || runtime.run_now(&handle)).await?;
    Ok((StatusCode::CREATED, Json(report)))
}

async fn collect(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    Ok(Json(blocking(move || runtime.collect(&handle)).await?))
}

async fn list(State(s): State<Service>) -> Result<Json<Value>, ApiError> {
    let runtime = runtime(&s)?;
    Ok(Json(blocking(move || runtime.list()).await?))
}

async fn drill(State(s): State<Service>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    set_id(&id)?;
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    Ok(Json(blocking(move || runtime.drill(&handle, &id)).await?))
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    /// Restore as a new installation (new lineage, re-key everything).
    #[default]
    Restore,
    /// Same-lineage standby seeding: HA scope, not this milestone.
    Seed,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreInput {
    #[serde(default)]
    mode: Mode,
}

async fn restore(
    State(s): State<Service>,
    Path(id): Path<String>,
    bytes: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let input = restore_input(&bytes)?;
    if input.mode == Mode::Seed {
        return Err(conflict(
            "cloud_seed_mode_deferred",
            "same-lineage standby seeding is not available; restore creates a new lineage",
        ));
    }
    set_id(&id)?;
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    // Before the admin directory check, which a disposable writer never has.
    handle.refuse_disposable("cloud_backup_restore_disabled", "restore")?;
    let dir = s.admin.directory.clone().ok_or_else(unavailable)?;
    let report = blocking(move || runtime.restore(&handle, &id, &dir)).await?;
    Ok((StatusCode::CREATED, Json(report)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PinInput {
    reason: String,
}

async fn pin(
    State(s): State<Service>,
    Path(id): Path<String>,
    input: Result<Json<PinInput>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let input = parsed(input)?;
    set_id(&id)?;
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    let report = blocking(move || runtime.pin(&handle, &id, &input.reason)).await?;
    Ok((StatusCode::CREATED, Json(report)))
}

async fn unpin(
    State(s): State<Service>,
    Path((id, pin)): Path<(String, String)>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Result<Json<Value>, ApiError> {
    let force = match query.as_deref() {
        None | Some("") | Some("force=false") => false,
        Some("force=true") => true,
        Some(_) => return Err(unprocessable("the only query parameter is force=true")),
    };
    set_id(&id)?;
    if !cloud::valid_pin_id(&pin) {
        return Err(unprocessable("invalid pin id"));
    }
    let runtime = runtime(&s)?;
    let handle = Handle::new(&s);
    Ok(Json(
        blocking(move || runtime.unpin(&handle, &id, &pin, force)).await?,
    ))
}

#[cfg(test)]
#[path = "backup_policy_s3_tests.rs"]
mod s3_tests;

#[cfg(test)]
#[path = "backup_policy_legacy_tests.rs"]
mod legacy_tests;

#[cfg(test)]
#[path = "backup_policy_b2_tests.rs"]
mod b2_tests;

/// DD-009 decision 31(c): the live attempt reclaims its superseded spools.
#[path = "backup_policy_reclaim.rs"]
pub(super) mod reclaim;

#[cfg(test)]
#[path = "backup_policy_reclaim_tests.rs"]
mod reclaim_tests;

#[cfg(test)]
pub(super) mod tests {
    use super::super::cloud_backup::fake::{Fault, Memory, Op};
    use super::*;
    use axum::{body::Body, http::Request};
    use std::time::{Duration, Instant};
    use tower::ServiceExt;

    pub(super) const BASE: u64 = 1_700_000_000_000;

    pub(in crate::server) struct Env {
        _dir: tempfile::TempDir,
        pub(in crate::server) root: PathBuf,
        pub(in crate::server) meta: Arc<Memory>,
        pub(in crate::server) data: Arc<Memory>,
        pub(in crate::server) service: Service,
        pub(in crate::server) runtime: Arc<Runtime>,
    }

    fn target() -> Value {
        json!({"account":"vlitebackup","container":"vlite-data",
            "coordination_container":"vlite-meta","prefix":"vlite/prod/"})
    }

    fn policy(extra: Value) -> Policy {
        let mut value = json!({ "target": target() });
        for (key, item) in extra.as_object().unwrap() {
            value[key] = item.clone();
        }
        serde_json::from_value(value).unwrap()
    }

    fn connector(meta: &Arc<Memory>, data: &Arc<Memory>) -> Connector {
        let (meta, data) = (meta.clone(), data.clone());
        Box::new(move |target: &Target| {
            Ok(Sets::new(
                meta.clone(),
                data.clone(),
                false,
                target.prefix.clone(),
            ))
        })
    }

    /// A file-backed service, as `configured_service` leaves it.
    fn service(root: &FilePath) -> Service {
        let path = root.join("live.vlite");
        let mut database = Database::create(&path, 3).unwrap();
        for id in 1..=4u64 {
            database
                .put(id, &[id as f32, 0.5, -1.0], format!("p{id}").as_bytes())
                .unwrap();
        }
        let service = Service::new(database);
        service
            .ops
            .configure(None, Some(path), None, &ops::Schedule::default())
            .unwrap();
        service
    }

    pub(super) fn setup() -> Env {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let (meta, data) = (Arc::new(Memory::default()), Arc::new(Memory::default()));
        let service = service(&root);
        let runtime = Runtime::open_with(root.join("cloud-backup"), connector(&meta, &data));
        Env {
            _dir: dir,
            meta,
            data,
            service,
            runtime: Arc::new(runtime.unwrap()),
            root,
        }
    }

    fn reopen(env: &Env) -> Runtime {
        Runtime::open_with(
            env.root.join("cloud-backup"),
            connector(&env.meta, &env.data),
        )
        .unwrap()
    }

    fn document(policy: &Policy, status: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({"format":FORMAT,"policy":policy,"status":status})).unwrap()
    }

    fn status(runtime: &Runtime) -> Value {
        runtime.view().unwrap()["status"].clone()
    }

    fn staging_empty(runtime: &Runtime) -> bool {
        std::fs::read_dir(runtime.staging())
            .unwrap()
            .next()
            .is_none()
    }

    #[track_caller]
    pub(super) fn code<T>(result: Result<T, ApiError>) -> &'static str {
        result.err().expect("expected an error").code
    }

    fn set(listing: &Value, id: &str) -> Value {
        listing["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["set_id"] == id)
            .cloned()
            .unwrap_or(Value::Null)
    }

    #[test]
    fn policy_is_off_by_default_and_bounded() {
        let p = policy(json!({}));
        assert!(!p.enabled && !p.retention_enabled);
        assert_eq!(
            (
                p.interval_secs,
                p.keep_sets,
                p.keep_days,
                p.orphan_grace_hours,
                p.drill_every
            ),
            (3600, 3, 30, 24, 24)
        );
        p.validate().unwrap();
        for bad in [
            json!({"interval_secs":299}),
            json!({"interval_secs":604_801}),
            json!({"keep_sets":0}),
            json!({"keep_sets":2}),
            json!({"keep_sets":1001}),
            json!({"keep_days":0}),
            json!({"keep_days":29}),
            json!({"keep_days":3651}),
            json!({"orphan_grace_hours":0}),
            json!({"orphan_grace_hours":721}),
            json!({"drill_every":101}),
        ] {
            assert!(policy(bad.clone()).validate().is_err(), "{bad}");
        }
        // A secret can never be part of the persisted policy.
        for field in [
            "shared_key",
            "account_key",
            "sas_token",
            "connection_string",
        ] {
            let mut value = json!({ "target": target() });
            value[field] = json!("secret");
            assert!(serde_json::from_value::<Policy>(value).is_err(), "{field}");
            let mut value = json!({ "target": target() });
            value["target"][field] = json!("secret");
            assert!(serde_json::from_value::<Policy>(value).is_err(), "{field}");
        }
    }

    #[test]
    fn startup_clears_staging_and_fails_on_invalid_state() {
        let dir = tempfile::tempdir().unwrap();
        let cloud = dir.path().join("cloud-backup");
        let (meta, data) = (Arc::new(Memory::default()), Arc::new(Memory::default()));
        std::fs::create_dir_all(cloud.join("staging/fetch-old")).unwrap();
        std::fs::write(cloud.join("staging/fetch-old/database"), b"stale").unwrap();
        let runtime = Runtime::open_with(cloud.clone(), connector(&meta, &data)).unwrap();
        assert!(staging_empty(&runtime));
        assert_eq!(runtime.view().unwrap()["configured"], false);
        assert!(!runtime.enabled());
        drop(runtime);
        let open = || Runtime::open_with(cloud.clone(), connector(&meta, &data)).err();

        let valid = document(&policy(json!({"enabled":true})), json!({}));
        std::fs::write(cloud.join(STATE), &valid).unwrap();
        let error = open().expect("a policy without its installation id must fail");
        assert!(error.to_string().contains("installation-id"), "{error}");
        std::fs::write(cloud.join(INSTALLATION), b"0123456789abcdef").unwrap();
        assert!(open().is_none());

        let mut out_of_range = policy(json!({}));
        out_of_range.interval_secs = 1;
        std::fs::write(cloud.join(STATE), document(&out_of_range, json!({}))).unwrap();
        let error = open().expect("an out-of-range policy must fail");
        assert!(error.to_string().contains("interval_secs"), "{error}");
        for bad in [
            &b"{not json"[..],
            br#"{"format":2,"policy":null}"#,
            br#"{"policy":null}"#,
            br#"{"format":1,"policy":null,"extra":1}"#,
        ] {
            std::fs::write(cloud.join(STATE), bad).unwrap();
            assert!(open().is_some(), "{}", String::from_utf8_lossy(bad));
        }

        std::fs::write(cloud.join(STATE), &valid).unwrap();
        std::fs::write(cloud.join(INSTALLATION), b"../../etc/passwd").unwrap();
        assert!(open().is_some());
        std::fs::write(cloud.join(INSTALLATION), b"0123456789abcdef").unwrap();
        let wrong = document(&policy(json!({})), json!({"runs":"many"}));
        std::fs::write(cloud.join(STATE), wrong).unwrap();
        assert!(open().is_some());
    }

    fn job_file(env: &Env, job: Value) {
        let path = env.root.join("cloud-backup").join(STATE);
        let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file["status"]["job"] = job;
        std::fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
    }

    #[test]
    fn an_interrupted_job_is_recorded_once_at_startup() {
        // Review M5: a process that stopped mid-run left no trace of the run.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        job_file(
            &env,
            json!({"id":"00000000000000aa","scheduled":true,"started_unix_ms":BASE,
                "phase":"publish"}),
        );
        let first = status(&reopen(&env));
        assert!(first["job"].is_null(), "{first}");
        assert_eq!(first["interrupted"], 1, "{first}");
        assert_eq!(
            (first["runs"].clone(), first["failures"].clone()),
            (json!(1), json!(1))
        );
        assert_eq!(first["last_error"]["code"], "cloud_backup_interrupted");
        // Recorded durably: a second start does not count it again.
        assert_eq!(status(&reopen(&env)), first);
        // After publication only the drill or collection was cut short.
        job_file(
            &env,
            json!({"id":"00000000000000bb","scheduled":false,"started_unix_ms":BASE,
                "phase":"after_publish"}),
        );
        let second = status(&reopen(&env));
        assert_eq!(second["interrupted"], 2, "{second}");
        assert_eq!(
            (second["runs"].clone(), second["failures"].clone()),
            (json!(1), json!(1))
        );
        job_file(&env, json!({"id":"x","phase":"publish","extra":1}));
        assert!(
            Runtime::open_with(
                env.root.join("cloud-backup"),
                connector(&env.meta, &env.data)
            )
            .is_err()
        );
    }

    #[test]
    fn a_panicking_run_is_recorded_and_the_scheduled_thread_is_joined() {
        let env = setup();
        let h = Handle::new(&env.service);
        let armed = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(AtomicBool::new(true));
        let (meta, data) = (env.meta.clone(), env.data.clone());
        let (a, g) = (armed.clone(), gate.clone());
        let runtime = Arc::new(
            Runtime::open_with(
                env.root.join("cloud-backup"),
                Box::new(move |target: &Target| {
                    while !g.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    if a.swap(false, Ordering::SeqCst) {
                        panic!("injected connector panic");
                    }
                    Ok(Sets::new(
                        meta.clone(),
                        data.clone(),
                        false,
                        target.prefix.clone(),
                    ))
                }),
            )
            .unwrap(),
        );
        runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        // An operator run that panics is finalized and frees the runtime.
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.run_now(&h)));
        assert!(outcome.is_err());
        let after = status(&runtime);
        assert!(after["job"].is_null(), "{after}");
        assert_eq!(
            (after["interrupted"].clone(), after["failures"].clone()),
            (json!(1), json!(1))
        );
        assert_eq!(after["last_error"]["code"], "cloud_backup_interrupted");
        assert!(!runtime.busy.load(Ordering::Acquire));
        assert_eq!(status(&reopen(&env)), after, "recorded on disk, once");
        assert_eq!(runtime.run_now(&h).unwrap()["record"]["state"], "published");

        // A scheduled run that panics on its thread is joined at shutdown.
        armed.store(true, Ordering::SeqCst);
        gate.store(false, Ordering::SeqCst);
        runtime.busy.store(true, Ordering::Release);
        runtime.start_claimed(h.clone());
        await_admitted(&runtime);
        gate.store(true, Ordering::SeqCst);
        assert!(runtime.shutdown(Duration::from_secs(10)));
        let stopped = status(&runtime);
        assert_eq!(stopped["interrupted"], 2, "{stopped}");
        assert!(!runtime.busy.load(Ordering::Acquire));
        assert!(runtime.shutdown(Duration::ZERO));
        // Shut down: nothing new starts, and the gate is never reached.
        gate.store(false, Ordering::SeqCst);
        assert_eq!(code(runtime.run_now(&h)), "cloud_backup_closed");
        assert!(!runtime.claim_due_at(u64::MAX));
        runtime.busy.store(true, Ordering::Release);
        runtime.start_claimed(h.clone());
        assert!(!runtime.busy.load(Ordering::Acquire));
        assert!(runtime.shutdown(Duration::ZERO));
        assert_eq!(status(&runtime), stopped);
    }

    /// A runtime whose connector blocks until `gate` opens.
    fn gated(env: &Env, gate: &Arc<AtomicBool>, calls: &Arc<AtomicUsize>) -> Arc<Runtime> {
        let (meta, data) = (env.meta.clone(), env.data.clone());
        let (gate, calls) = (gate.clone(), calls.clone());
        let connector: Connector = Box::new(move |target: &Target| {
            calls.fetch_add(1, Ordering::SeqCst);
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(Sets::new(
                meta.clone(),
                data.clone(),
                false,
                target.prefix.clone(),
            ))
        });
        Arc::new(Runtime::open_with(env.root.join("cloud-backup"), connector).unwrap())
    }

    /// The saved document, read without opening a runtime (which would
    /// record a saved job as interrupted).
    fn saved(env: &Env) -> Value {
        let path = env.root.join("cloud-backup").join(STATE);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    /// Waits for the job in memory, which is set only once it is saved.
    /// (Polling the file could make Windows refuse the replacing rename.)
    fn await_admitted(runtime: &Runtime) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while status(runtime)["job"].is_null() {
            assert!(Instant::now() < deadline, "the job was never admitted");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_run_outliving_shutdown_is_fenced_from_the_state_file() {
        // Review NEW-M5-01/02: after the bounded wait the old thread kept
        // write authority and overwrote the state a later runtime recorded,
        // and a second concurrent waiter returned true while it still ran.
        let env = setup();
        let h = Handle::new(&env.service);
        let (gate, calls) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let runtime = gated(&env, &gate, &calls);
        runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        runtime.busy.store(true, Ordering::Release);
        runtime.start_claimed(h.clone());
        await_admitted(&runtime);
        let waits = std::thread::scope(|scope| {
            let waiters: Vec<_> = (0..2)
                .map(|_| scope.spawn(|| runtime.shutdown(Duration::from_millis(50))))
                .collect();
            waiters
                .into_iter()
                .map(|w| w.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(waits, [false, false]);
        // Fenced: operations are refused and nothing is written.
        assert_eq!(code(runtime.run_now(&h)), "cloud_backup_closed");
        assert_eq!(code(runtime.collect(&h)), "cloud_backup_closed");
        assert_eq!(
            code(runtime.drill(&h, "20240101T000000Z-0000000000000000")),
            "cloud_backup_closed"
        );
        assert_eq!(
            code(runtime.configure(policy(json!({})), &h, BASE)),
            "cloud_backup_closed"
        );
        // The next owner records the unfinished run once.
        let next = reopen(&env);
        let recorded = status(&next);
        assert_eq!(
            (
                recorded["interrupted"].clone(),
                recorded["runs"].clone(),
                recorded["job"].clone()
            ),
            (json!(1), json!(1), Value::Null),
            "{recorded}"
        );
        let file = std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap();
        // The old run continues, but never overwrites the new owner's file
        // and never publishes after the fence.
        gate.store(true, Ordering::SeqCst);
        assert!(runtime.shutdown(Duration::from_secs(10)));
        assert_eq!(
            std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap(),
            file
        );
        assert_eq!(status(&next), recorded);
        assert_eq!(status(&reopen(&env)), recorded);
        assert!(next.list().unwrap()["sets"].as_array().unwrap().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_panic_after_publication_counts_the_published_run_once() {
        // Review NEW-TEST-01: nothing showed that the job leaves the publish
        // phase once the set is published.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(
                policy(json!({"drill_every":0,"retention_enabled":true})),
                &h,
                BASE,
            )
            .unwrap();
        // The catalog is read only by the collection after publication.
        env.meta.hook(Op::Get, "catalog.json", || {
            panic!("injected collection panic")
        });
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| env.runtime.run_now(&h)));
        assert!(outcome.is_err());
        let after = status(&env.runtime);
        let counts = |s: &Value| {
            ["runs", "published", "failures", "interrupted"].map(|k| s[k].as_u64().unwrap())
        };
        assert_eq!(counts(&after), [1, 1, 0, 1], "{after}");
        assert!(after["job"].is_null(), "{after}");
        assert_eq!(status(&reopen(&env)), after);
    }

    #[tokio::test]
    async fn service_close_waits_for_the_running_cloud_backup() {
        // Review NEW-TEST-01: removing the wait from `Service::close` went
        // unnoticed.
        let env = setup();
        let (gate, calls) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let runtime = gated(&env, &gate, &calls);
        let mut service = env.service.clone();
        let state = admin::AdminState::default();
        let _ = state.cloud.set(runtime.clone());
        service.admin = Arc::new(state);
        let h = Handle::new(&service);
        runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        runtime.busy.store(true, Ordering::Release);
        runtime.start_claimed(h);
        await_admitted(&runtime);
        let opener = gate.clone();
        let release = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            opener.store(true, Ordering::SeqCst);
        });
        service.close().await.unwrap();
        release.join().unwrap();
        let done = saved(&env)["status"].clone();
        assert!(done["job"].is_null(), "{done}");
        assert_eq!(
            (done["published"].clone(), done["interrupted"].clone()),
            (json!(1), json!(0)),
            "{done}"
        );
    }

    #[test]
    fn admission_failures_never_reach_the_cloud() {
        // Review NEW-TEST-01: the job is saved before any remote work.
        let env = setup();
        let h = Handle::new(&env.service);
        let (gate, calls) = (Arc::new(AtomicBool::new(true)), Arc::default());
        let runtime = gated(&env, &gate, &calls);
        runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        // Not renamed: no job anywhere.
        WRITE_FAULT.with(|f| f.set(Some(false)));
        assert!(runtime.run_now(&h).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(saved(&env)["status"]["job"].is_null());
        assert!(status(&runtime)["job"].is_null());
        // A legacy runtime's failed write leaves no temp behind; only an
        // attempt runtime keeps one (S6 slice B2, decision 24(j)).
        let temps: Vec<String> = std::fs::read_dir(env.root.join("cloud-backup"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with('.'))
            .collect();
        assert!(temps.is_empty(), "{temps:?}");
        // Renamed but unconfirmed: the job is on disk, nothing remote ran,
        // and the next start records it.
        WRITE_FAULT.with(|f| f.set(Some(true)));
        assert!(runtime.run_now(&h).is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(saved(&env)["status"]["job"].is_object());
        assert!(status(&runtime)["job"].is_null());
        assert!(!runtime.busy.load(Ordering::Acquire));
        drop(runtime);
        assert_eq!(status(&reopen(&env))["interrupted"], 1);
    }

    #[test]
    fn counters_and_retry_times_saturate() {
        // Review NEW-M5-03 and SO-M4-02: an overflow in the unwinding guard
        // aborted the process; a retry near the maximum time panicked.
        let env = setup();
        let h = Handle::new(&env.service);
        let enabled = policy(json!({"enabled":true,"interval_secs":300,"drill_every":0}));
        env.runtime.configure(enabled, &h, BASE).unwrap();
        env.runtime.busy.store(true, Ordering::Release);
        assert!(!env.runtime.claim_due_at(u64::MAX - 1));
        assert_eq!(env.runtime.view().unwrap()["next_run_unix_ms"], u64::MAX);
        env.runtime.busy.store(false, Ordering::Release);

        let path = env.root.join("cloud-backup").join(STATE);
        let mut file = saved(&env);
        for key in ["runs", "failures", "interrupted", "skipped_busy"] {
            file["status"][key] = json!(u64::MAX);
        }
        file["status"]["job"] = json!({"id":"00000000000000aa","scheduled":true,
            "started_unix_ms":BASE,"phase":"publish"});
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let restarted = Runtime::open_with(
            env.root.join("cloud-backup"),
            Box::new(|_: &Target| panic!("injected connector panic")),
        )
        .unwrap();
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| restarted.run_now(&h)));
        assert!(outcome.is_err());
        let after = status(&restarted);
        for key in ["runs", "failures", "interrupted", "skipped_busy"] {
            assert_eq!(after[key], u64::MAX, "{key}: {after}");
        }
        assert!(after["job"].is_null(), "{after}");
    }

    #[test]
    fn a_corrected_clock_defers_runs_by_at_most_one_interval() {
        // Review M4: a clock that ran ahead and was corrected deferred every
        // run by the size of the error, even across a restart.
        let env = setup();
        let h = Handle::new(&env.service);
        let enabled = || policy(json!({"enabled":true,"interval_secs":300,"drill_every":0}));
        let year = 365 * 24 * 3_600_000;
        env.runtime.configure(enabled(), &h, BASE + year).unwrap();
        assert!(!env.runtime.claim_due_at(BASE));
        let view = env.runtime.view().unwrap();
        assert_eq!(view["next_run_unix_ms"], BASE + 300_000, "{view}");
        assert_eq!(view["status"]["clock_reset_unix_ms"], BASE);
        assert!(!env.runtime.claim_due_at(BASE + 299_999));
        assert!(env.runtime.claim_due_at(BASE + 300_000));
        env.runtime.busy.store(false, Ordering::Release);
        // A busy skip far in the future is capped at one retry.
        env.runtime.busy.store(true, Ordering::Release);
        assert!(!env.runtime.claim_due_at(BASE + year));
        env.runtime.busy.store(false, Ordering::Release);
        assert!(!env.runtime.claim_due_at(BASE + 600_000));
        assert!(env.runtime.claim_due_at(BASE + 600_000 + RETRY_MS));
        env.runtime.busy.store(false, Ordering::Release);

        // Persisted future times are pulled back at startup.
        env.runtime.configure(enabled(), &h, now() + year).unwrap();
        let before = now();
        let reopened = reopen(&env);
        let after = now();
        let view = reopened.view().unwrap();
        let updated = view["status"]["policy_updated_unix_ms"].as_u64().unwrap();
        assert!((before..=after).contains(&updated), "{view}");
        let next = view["next_run_unix_ms"].as_u64().unwrap();
        assert!(next <= after + 300_000, "{view}");
        let saved: Value = serde_json::from_slice(
            &std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["status"]["policy_updated_unix_ms"], updated);
        drop(reopened);

        // So is a future last attempt (review NEW-TEST-01).
        let path = env.root.join("cloud-backup").join(STATE);
        let mut file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file["status"]["policy_updated_unix_ms"] = json!(BASE);
        file["status"]["last_attempt_unix_ms"] = json!(now() + year);
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let before = now();
        let reopened = reopen(&env);
        let after = now();
        let view = reopened.view().unwrap();
        let attempt = view["status"]["last_attempt_unix_ms"].as_u64().unwrap();
        assert!((before..=after).contains(&attempt), "{view}");
        assert!(view["next_run_unix_ms"].as_u64().unwrap() <= after + 300_000);
        let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(file["status"]["last_attempt_unix_ms"], attempt);
    }

    #[test]
    fn an_unconfirmed_policy_fails_closed_until_it_can_be_reread() {
        // Review N-04: a failed policy write whose reread also failed left the
        // old policy usable in memory while the next start adopts the new one.
        let env = setup();
        let h = Handle::new(&env.service);
        let enabled = |prefix: &str| {
            let mut p = policy(json!({"enabled":true,"interval_secs":300,"drill_every":0}));
            p.target.prefix = prefix.into();
            p
        };
        env.runtime
            .configure(enabled("vlite/prod/"), &h, BASE)
            .unwrap();
        // The rename happened, but neither the write nor a reread confirms it.
        WRITE_FAULT.with(|f| f.set(Some(true)));
        READ_FAULT.with(|f| f.set(true));
        assert_eq!(
            code(env.runtime.configure(enabled("vlite/next/"), &h, BASE)),
            "cloud_backup_policy_uncertain"
        );
        let view = env.runtime.view().unwrap();
        assert_eq!(view["policy_uncertain"], true, "{view}");
        assert!(view["next_run_unix_ms"].is_null(), "{view}");
        assert!(env.runtime.enabled());
        assert!(!env.runtime.claim_due_at(BASE + 365 * 24 * 3_600_000));
        let refused = [
            code(env.runtime.run_now(&h)),
            code(env.runtime.collect(&h)),
            code(env.runtime.list()),
            code(env.runtime.drill(&h, "0123456789abcdef")),
            code(env.runtime.pin(&h, "0123456789abcdef", "hold")),
        ];
        assert_eq!(refused, ["cloud_backup_policy_uncertain"; 5]);
        assert!(env.meta.names().is_empty() && env.data.names().is_empty());
        // Nothing overwrote the new policy on disk.
        let path = env.root.join("cloud-backup").join(STATE);
        let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(file["policy"]["target"]["prefix"], "vlite/next/");

        // A successful reread adopts what the next start loads.
        READ_FAULT.with(|f| f.set(false));
        let view = env.runtime.view().unwrap();
        assert_eq!(view["policy_uncertain"], false, "{view}");
        assert_eq!(view["policy"]["target"]["prefix"], "vlite/next/");
        assert!(view["next_run_unix_ms"].is_u64());
        let reopened = reopen(&env).view().unwrap();
        assert_eq!(reopened["policy"], view["policy"]);
        env.runtime.run_now(&h).unwrap();

        // A later successful configure also settles it, even unread.
        WRITE_FAULT.with(|f| f.set(Some(false)));
        READ_FAULT.with(|f| f.set(true));
        assert_eq!(
            code(env.runtime.configure(enabled("vlite/other/"), &h, BASE)),
            "cloud_backup_policy_uncertain"
        );
        assert_eq!(env.runtime.view().unwrap()["policy_uncertain"], true);
        let view = env
            .runtime
            .configure(enabled("vlite/prod/"), &h, BASE)
            .unwrap();
        READ_FAULT.with(|f| f.set(false));
        assert_eq!(view["policy_uncertain"], false, "{view}");
        assert_eq!(view["policy"]["target"]["prefix"], "vlite/prod/");
        assert_eq!(reopen(&env).view().unwrap()["policy"], view["policy"]);
    }

    #[test]
    fn an_uncertain_enabled_policy_keeps_the_scheduler_ticking() {
        // Review FW3-TEST-01: memory holds a disabled policy while the file
        // the next start loads enables it. The scheduler must keep ticking
        // so a tick can reread, adopt and claim the run with no request.
        let env = setup();
        let h = Handle::new(&env.service);
        let schedule = json!({"interval_secs":300,"drill_every":0});
        env.runtime
            .configure(policy(schedule.clone()), &h, BASE)
            .unwrap();
        assert!(!env.runtime.enabled());
        let mut enabled = policy(schedule);
        enabled.enabled = true;
        WRITE_FAULT.with(|f| f.set(Some(true)));
        READ_FAULT.with(|f| f.set(true));
        assert_eq!(
            code(env.runtime.configure(enabled, &h, BASE)),
            "cloud_backup_policy_uncertain"
        );
        assert!(env.runtime.enabled());
        let due = BASE + 300_000;
        assert!(!env.runtime.claim_due_at(due));
        assert!(env.runtime.enabled());
        READ_FAULT.with(|f| f.set(false));
        assert!(env.runtime.claim_due_at(due));
        {
            let loaded = env.runtime.state.lock().unwrap();
            assert!(!loaded.uncertain);
            assert!(loaded.policy.as_ref().is_some_and(|p| p.enabled));
            assert_eq!(loaded.status.last_attempt_unix_ms, Some(due));
        }
        assert!(env.runtime.busy.load(Ordering::Acquire));
        // The tick itself never reaches the store.
        assert!(env.meta.names().is_empty() && env.data.names().is_empty());
    }

    #[test]
    fn policy_and_status_are_one_atomic_document() {
        // Review M3: the policy and the status were two renames; a crash or a
        // failed write between them paired a new policy with an old pending
        // handle, and memory differed from what the next start reads.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        let dir = env.root.join("cloud-backup");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(
            !names.iter().any(|n| n.ends_with(".json") && n != STATE),
            "{names:?}"
        );
        let file: Value = serde_json::from_slice(&std::fs::read(dir.join(STATE)).unwrap()).unwrap();
        assert_eq!(file["format"], FORMAT);
        assert_eq!(file["policy"]["target"]["prefix"], "vlite/prod/");
        assert!(file["status"]["pending"].is_object());

        let durable = |runtime: &Runtime| {
            let view = runtime.view().unwrap();
            (view["policy"].clone(), view["status"]["pending"].clone())
        };
        let mut moved = policy(json!({"drill_every":0}));
        moved.target.prefix = "vlite/next/".into();
        // The rename did not happen: the old policy and its handle stay.
        WRITE_FAULT.with(|f| f.set(Some(false)));
        assert_eq!(
            code(env.runtime.configure(moved.clone(), &h, BASE)),
            "cloud_backup_policy_uncertain"
        );
        let (kept, pending) = durable(&env.runtime);
        assert_eq!(kept["target"]["prefix"], "vlite/prod/");
        assert!(pending.is_object());
        assert_eq!(durable(&reopen(&env)), (kept, pending));
        // The rename happened but was not confirmed: the new policy (without
        // the old target's handle) is what memory and the next start see.
        WRITE_FAULT.with(|f| f.set(Some(true)));
        assert_eq!(
            code(env.runtime.configure(moved, &h, BASE)),
            "cloud_backup_policy_uncertain"
        );
        let (adopted, pending) = durable(&env.runtime);
        assert_eq!(adopted["target"]["prefix"], "vlite/next/");
        assert!(pending.is_null());
        assert_eq!(durable(&reopen(&env)), (adopted, pending));
    }

    /// The manifest names the policy the job ran under, read with its
    /// revision when the job was admitted.
    #[test]
    fn a_published_manifest_names_the_admitted_policy() {
        let env = setup();
        let h = Handle::new(&env.service);
        let saved = policy(json!({"drill_every":0,"keep_sets":4,"keep_days":45}));
        let view = env.runtime.configure(saved.clone(), &h, BASE).unwrap();
        let revision = view["status"]["policy_updated_unix_ms"].as_u64().unwrap();
        let id = env.runtime.run_now(&h).unwrap()["set_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let name = format!("{id}/manifest.json");
        let (store, key) = [&env.meta, &env.data]
            .into_iter()
            .find_map(|store| {
                let key = store.names().into_iter().find(|n| n.ends_with(&name))?;
                Some((store, key))
            })
            .expect("a published manifest");
        let manifest: Manifest = serde_json::from_slice(&store.raw(&key).unwrap()).unwrap();
        let digest = cloud::sha_hex(&serde_json::to_vec(&saved).unwrap());
        assert_eq!(
            manifest.policy,
            cloud::PolicyCapture {
                revision_unix_ms: Some(revision),
                sha256: digest,
                retention_enabled: false,
                keep_sets: 4,
                keep_days: 45,
            }
        );
    }

    #[test]
    fn manual_run_publishes_drills_and_persists_status() {
        let env = setup();
        let h = Handle::new(&env.service);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_backup_not_configured");
        assert_eq!(code(env.runtime.list()), "cloud_backup_not_configured");
        let view = env
            .runtime
            .configure(policy(json!({"drill_every":1})), &h, BASE)
            .unwrap();
        assert_eq!(view["configured"], true);
        assert_eq!(view["next_run_unix_ms"], Value::Null, "disabled policy");
        let installation = view["installation_id"].as_str().unwrap().to_owned();

        let report = env.runtime.run_now(&h).unwrap();
        let id = report["set_id"].as_str().unwrap().to_owned();
        assert_eq!(report["record"]["state"], "published");
        assert_eq!(report["drill"]["ok"], true, "{report}");
        assert_eq!(report["drill"]["recorded"], true);
        assert_eq!(report["drill"]["detail"]["backup"]["live_records"], 4);
        assert!(report["collection"].is_null(), "retention is off");
        assert!(report["settled"].is_null());
        let s = status(&env.runtime);
        assert_eq!(
            (&s["runs"], &s["published"], &s["failures"], &s["drills"]),
            (&json!(1), &json!(1), &json!(0), &json!(1))
        );
        assert_eq!(s["last_set"], id);
        assert!(staging_empty(&env.runtime));

        let listing = env.runtime.list().unwrap();
        assert_eq!(listing["installation_id"], installation);
        let listed = set(&listing, &id);
        assert_eq!(listed["record"]["state"], "published");
        assert_eq!(listed["record"]["installation_id"], installation);
        assert_eq!(listed["record"]["pins"], json!([]), "the drill pin is gone");
        assert_eq!(listed["record"]["last_drill"]["ok"], true);
        // Hashed database and bundle objects plus the manifest; the record,
        // pins and owner live in the coordination container.
        let data = env.data.names();
        assert_eq!(data.iter().filter(|n| n.contains("/objects/")).count(), 2);
        assert!(data.iter().any(|n| n.ends_with("/manifest.json")));
        assert!(!data.iter().any(|n| n.ends_with("record.json")));
        assert!(env.meta.names().iter().any(|n| n.ends_with("owner.json")));

        // Policy, identity and status survive a restart.
        let reopened = reopen(&env);
        let view = reopened.view().unwrap();
        assert_eq!(view["installation_id"], installation);
        assert_eq!(view["status"]["published"], 1);
        assert_eq!(view["policy"]["drill_every"], 1);
    }

    #[test]
    fn unsupported_sources_and_foreign_prefixes_are_refused() {
        let env = setup();
        let h = Handle::new(&env.service);
        let mut encrypted = h.clone();
        encrypted.key = Some(crate::EncryptionKey::from_bytes([7; 32]));
        assert_eq!(
            code(env.runtime.configure(policy(json!({})), &encrypted, BASE)),
            "encrypted_cloud_backup_unqualified"
        );
        assert_eq!(env.runtime.view().unwrap()["configured"], false);
        assert_eq!(
            code(
                env.runtime
                    .configure(policy(json!({"keep_sets":0})), &h, BASE)
            ),
            "invalid_input"
        );
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.runtime.run_now(&h).unwrap();
        let objects = env.data.names().len();

        assert_eq!(
            code(env.runtime.run_now(&encrypted)),
            "encrypted_cloud_backup_unqualified"
        );
        let memory =
            Service::new(Database::create_in_memory(3, crate::CreateOptions::default()).unwrap());
        assert_eq!(
            code(env.runtime.run_now(&Handle::new(&memory))),
            "cloud_backup_requires_database_file"
        );
        let s = status(&env.runtime);
        assert_eq!((&s["published"], &s["failures"]), (&json!(1), &json!(2)));
        assert_eq!(
            s["last_error"]["code"],
            "cloud_backup_requires_database_file"
        );

        // A second installation (for example a restored copy) may not write
        // into the prefix of the first.
        let other = Runtime::open_with(
            env.root.join("other-cloud-backup"),
            connector(&env.meta, &env.data),
        )
        .unwrap();
        other.configure(policy(json!({})), &h, BASE).unwrap();
        assert_eq!(code(other.run_now(&h)), "cloud_prefix_owned");
        assert_eq!(code(other.collect(&h)), "cloud_prefix_owned");
        assert_eq!(env.data.names().len(), objects, "refusals write nothing");
    }

    #[test]
    fn one_operation_at_a_time_and_due_claims() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"interval_secs":300})), &h, BASE)
            .unwrap();
        assert!(!env.runtime.claim_due_at(BASE + 10_000_000), "disabled");
        env.runtime
            .configure(
                policy(json!({"enabled":true,"interval_secs":300})),
                &h,
                BASE,
            )
            .unwrap();
        assert_eq!(
            env.runtime.view().unwrap()["next_run_unix_ms"],
            BASE + 300_000
        );
        assert!(!env.runtime.claim_due_at(BASE + 299_999));
        assert!(env.runtime.claim_due_at(BASE + 300_000));
        // The claim excludes every writing operation.
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_backup_busy");
        assert_eq!(code(env.runtime.collect(&h)), "cloud_backup_busy");
        assert_eq!(
            code(env.runtime.configure(policy(json!({})), &h, BASE)),
            "cloud_backup_busy"
        );
        // A due run that finds the claim held retries shortly.
        assert!(!env.runtime.claim_due_at(BASE + 600_000));
        let view = env.runtime.view().unwrap();
        assert_eq!(view["running"], true);
        assert_eq!(view["status"]["skipped_busy"], 1);
        assert_eq!(view["next_run_unix_ms"], BASE + 600_000 + RETRY_MS);
        env.runtime.busy.store(false, Ordering::Release);
        assert!(!env.runtime.claim_due_at(BASE + 600_000 + RETRY_MS - 1));
        assert!(env.runtime.claim_due_at(BASE + 600_000 + RETRY_MS));
    }

    #[test]
    fn an_unknown_publication_is_settled_before_the_next_one() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        let s = status(&env.runtime);
        let pending = s["pending"]["set_id"].as_str().unwrap().to_owned();
        assert_eq!((&s["published"], &s["failures"]), (&json!(0), &json!(1)));
        assert!(staging_empty(&env.runtime));

        // The handle is durable: a restarted process settles it first.
        let reopened = reopen(&env);
        assert_eq!(status(&reopened)["pending"]["set_id"], pending);
        let report = reopened.run_now(&h).unwrap();
        assert_eq!(
            report["settled"],
            json!({"set_id":pending,"outcome":"published"})
        );
        assert_ne!(report["set_id"], pending);
        let s = status(&reopened);
        assert_eq!(s["published"], 2);
        assert!(s["pending"].is_null());
        let listing = reopened.list().unwrap();
        assert_eq!(set(&listing, &pending)["record"]["state"], "published");
    }

    #[test]
    fn a_fenced_run_never_settles_an_older_pending_publication() {
        // Review NEW-FW3-01: the fence guarded only a fresh publication, so a
        // run blocked in its connector past shutdown still committed the
        // pending set after a successor runtime owned the directory.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        let pending = status(&env.runtime)["pending"]["set_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let (gate, calls) = (Arc::new(AtomicBool::new(false)), Arc::default());
        let old = gated(&env, &gate, &calls);
        old.busy.store(true, Ordering::Release);
        old.start_claimed(h.clone());
        await_admitted(&old);
        let deadline = Instant::now() + Duration::from_secs(10);
        while calls.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "the connector was never entered");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!old.shutdown(Duration::from_millis(50)));
        let next = reopen(&env);
        let file = std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap();

        gate.store(true, Ordering::SeqCst);
        assert!(old.shutdown(Duration::from_secs(10)));
        assert_eq!(
            std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap(),
            file
        );
        let listing = next.list().unwrap();
        assert_eq!(set(&listing, &pending)["record"]["state"], "staging");
        assert_eq!(listing["sets"].as_array().unwrap().len(), 1);
        assert_eq!(status(&next)["pending"]["set_id"], pending);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_fence_after_the_connector_blocks_settling_a_pending_publication() {
        // The settle must recheck the fence itself: a run that passed the
        // post-connector check and then blocked reading the pending record
        // past shutdown must not commit it once a successor owns the state.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        let pending = status(&env.runtime)["pending"]["set_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let (inside, gate) = (entered.clone(), release.clone());
        env.meta
            .hook(Op::Get, &format!("{pending}/record.json"), move || {
                inside.store(true, Ordering::SeqCst);
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        let old = Arc::new(reopen(&env));
        old.busy.store(true, Ordering::Release);
        old.start_claimed(h.clone());
        await_admitted(&old);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !entered.load(Ordering::SeqCst) {
            assert!(
                Instant::now() < deadline,
                "the pending record was never read"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!old.shutdown(Duration::from_millis(50)));
        let next = reopen(&env);
        let file = std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap();

        release.store(true, Ordering::SeqCst);
        assert!(old.shutdown(Duration::from_secs(10)));
        assert_eq!(
            std::fs::read(env.root.join("cloud-backup").join(STATE)).unwrap(),
            file
        );
        let listing = next.list().unwrap();
        assert_eq!(set(&listing, &pending)["record"]["state"], "staging");
        assert_eq!(listing["sets"].as_array().unwrap().len(), 1);
        assert_eq!(status(&next)["pending"]["set_id"], pending);
    }

    #[test]
    fn a_commit_that_lands_after_the_fence_is_audited_once_by_the_successor() {
        // The fenced runtime cannot record the outcome, so its successor
        // settles the same publication again; only the successor audits it.
        let mut env = setup();
        let mut admin = admin::AdminState::default();
        admin.audit_log = Some(Arc::new(audit::Log::open(&env.root).unwrap()));
        env.service.admin = Arc::new(admin);
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        let pending = status(&env.runtime)["pending"]["set_id"]
            .as_str()
            .unwrap()
            .to_owned();

        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));
        let (inside, gate) = (entered.clone(), release.clone());
        env.meta
            .hook(Op::Put, &format!("{pending}/record.json"), move || {
                inside.store(true, Ordering::SeqCst);
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
        let old = Arc::new(reopen(&env));
        old.busy.store(true, Ordering::Release);
        old.start_claimed(h.clone());
        await_admitted(&old);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !entered.load(Ordering::SeqCst) {
            assert!(Instant::now() < deadline, "the commit was never attempted");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!old.shutdown(Duration::from_millis(50)));
        let next = reopen(&env);

        release.store(true, Ordering::SeqCst);
        assert!(old.shutdown(Duration::from_secs(10)));
        let listing = next.list().unwrap();
        assert_eq!(set(&listing, &pending)["record"]["state"], "published");
        assert_eq!(listing["sets"].as_array().unwrap().len(), 1);
        assert_eq!(status(&next)["pending"]["set_id"], pending);

        let report = next.run_now(&h).unwrap();
        assert_eq!(
            report["settled"],
            json!({"set_id":pending,"outcome":"published"})
        );
        let log = std::fs::read_to_string(env.root.join("audit.jsonl")).unwrap();
        let audited = log
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|e| e["event"] == "cloud_backup_published" && e["set_id"] == pending)
            .count();
        assert_eq!(audited, 1);
    }

    #[test]
    fn a_new_target_abandons_the_pending_publication() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_publication_unknown");
        // Schedule-only edits keep it.
        env.runtime
            .configure(policy(json!({"drill_every":0,"keep_sets":5})), &h, BASE)
            .unwrap();
        assert!(status(&env.runtime)["pending"].is_object());
        let mut moved = policy(json!({"drill_every":0}));
        moved.target.prefix = "vlite/next/".into();
        env.runtime.configure(moved, &h, BASE).unwrap();
        assert!(status(&env.runtime)["pending"].is_null());
        let report = env.runtime.run_now(&h).unwrap();
        assert!(report["settled"].is_null());
        assert_eq!(status(&env.runtime)["published"], 1);
        let id = report["set_id"].as_str().unwrap();
        assert!(
            env.meta
                .names()
                .iter()
                .any(|n| n.starts_with("vlite/next/sets/") && n.contains(id))
        );
    }

    #[test]
    fn restore_writes_a_new_lineage_copy_and_releases_its_pin() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        let id = env.runtime.run_now(&h).unwrap()["set_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &id, &admin_dir).unwrap();
        let name = report["name"].as_str().unwrap();
        let path = admin::safe_file(&admin_dir, name, "restore-").unwrap();
        assert_eq!(report["rekey_only"], true);
        assert_eq!(report["pin_released"], true);
        assert_eq!(report["restart_required"], true);
        assert_eq!(report["inspection"]["live_records"], 4);
        assert_eq!(report["bundle"]["rekey_only"], true);
        assert_eq!(report["source_installation_id"], status_installation(&env));
        assert!(report["source_lineage"].is_string(), "{report}");
        assert!(report["lineage"].is_string(), "{report}");
        assert_ne!(report["lineage"], report["source_lineage"]);
        let restored = Database::open(&path).unwrap();
        assert_eq!(restored.len(), 4);
        drop(restored);
        let listing = env.runtime.list().unwrap();
        assert_eq!(set(&listing, &id)["record"]["pins"], json!([]));

        // Nothing is written for a set that cannot be pinned, nor for an
        // encrypted server.
        let missing = cloud::new_set_id(BASE).unwrap();
        assert_eq!(
            code(env.runtime.restore(&h, &missing, &admin_dir)),
            "cloud_set_not_found"
        );
        let mut encrypted = h.clone();
        encrypted.key = Some(crate::EncryptionKey::from_bytes([7; 32]));
        assert_eq!(
            code(env.runtime.restore(&encrypted, &id, &admin_dir)),
            "encrypted_cloud_backup_unqualified"
        );
        assert_eq!(std::fs::read_dir(&admin_dir).unwrap().count(), 1);
    }

    /// [`setup`] with a memory server: graph `g0` (and `g1` with the records
    /// startup writes, when `both`) exist and the service serves
    /// [`recovery_bundle::memory_bindings`].
    fn memory_setup(both: bool) -> Env {
        let env = setup();
        let path = env.root.join("memory.vlite");
        let mut database = Database::create(&path, 3).unwrap();
        database.put(1, &[1.0, 0.5, -1.0], b"p1").unwrap();
        database.create_graph("g0").unwrap();
        if both {
            database.create_graph("g1").unwrap();
            super::super::memory::write_records_to(
                &mut database,
                &recovery_bundle::memory_bindings(),
            );
        }
        let service = Service::new(database)
            .with_bindings(reserved::Bindings::new(recovery_bundle::memory_bindings()));
        service
            .ops
            .configure(None, Some(path), None, &ops::Schedule::default())
            .unwrap();
        Env { service, ..env }
    }

    #[test]
    fn a_memory_server_backup_carries_its_bindings_through_drill_and_restore() {
        let env = memory_setup(true);
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":1})), &h, BASE)
            .unwrap();
        let report = env.runtime.run_now(&h).unwrap();
        let id = report["set_id"].as_str().unwrap().to_owned();
        assert_eq!(report["drill"]["ok"], true, "{report}");
        assert_eq!(
            report["drill"]["detail"]["memory"],
            json!({"bindings":2,"active":1,"retired":1,"principals_to_rekey":1,
                "orphan_records":0})
        );

        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &id, &admin_dir).unwrap();
        assert_eq!(report["memory"]["bindings"], 2, "{report}");
        assert_eq!(report["memory"]["orphan_records"], 0);
        assert_eq!(report["bundle"]["schema"], recovery_bundle::SCHEMA_V2);
        assert_eq!(report["bundle"]["memory"]["principals_to_rekey"], 1);
        assert!(!report.to_string().contains("abcdefgh2345"), "{report}");
        assert_eq!(report["pin_released"], true);
        let name = report["name"].as_str().unwrap();
        let path = admin::safe_file(&admin_dir, name, "restore-").unwrap();
        assert_eq!(Database::open(&path).unwrap().len(), 1);
    }

    #[test]
    fn a_memory_backup_whose_bound_graph_is_missing_fails_drill_and_restore() {
        let env = memory_setup(false);
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":1})), &h, BASE)
            .unwrap();
        let report = env.runtime.run_now(&h).unwrap();
        let id = report["set_id"].as_str().unwrap().to_owned();
        assert_eq!(report["drill"]["ok"], false, "{report}");
        assert_eq!(
            report["drill"]["error"]["code"],
            "cloud_restore_memory_failed"
        );
        assert!(staging_empty(&env.runtime));

        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        assert_eq!(
            code(env.runtime.restore(&h, &id, &admin_dir)),
            "cloud_restore_memory_failed"
        );
        assert_eq!(std::fs::read_dir(&admin_dir).unwrap().count(), 0);
        let listing = env.runtime.list().unwrap();
        assert_eq!(set(&listing, &id)["record"]["pins"], json!([]));
    }

    #[test]
    fn an_orphan_only_server_backs_up_a_v1_bundle_that_keeps_the_records() {
        let env = setup();
        let path = env.root.join("orphans.vlite");
        let set = recovery_bundle::memory_bindings();
        let mut database = Database::create(&path, 3).unwrap();
        database.put(1, &[1.0, 0.5, -1.0], b"p1").unwrap();
        database.create_graph("g0").unwrap();
        database.create_graph("g1").unwrap();
        super::super::memory::write_records_to(&mut database, &set);
        let orphans: Vec<_> = set
            .bindings
            .iter()
            .map(crate::memory::binding::Recorded::of)
            .collect();
        let bindings = reserved::Bindings::new(Default::default()).with_orphans(&orphans);
        assert!(!bindings.is_empty() && !bindings.is_configured());
        let service = Service::new(database).with_bindings(bindings);
        service
            .ops
            .configure(None, Some(path), None, &ops::Schedule::default())
            .unwrap();
        let env = Env { service, ..env };
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":1})), &h, BASE)
            .unwrap();
        let report = env.runtime.run_now(&h).unwrap();
        let id = report["set_id"].as_str().unwrap().to_owned();
        assert_eq!(report["drill"]["ok"], true, "{report}");
        assert!(report["drill"]["detail"]["memory"].is_null(), "{report}");

        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &id, &admin_dir).unwrap();
        assert_eq!(report["bundle"]["schema"], recovery_bundle::SCHEMA);
        assert!(report["memory"].is_null(), "{report}");
        assert!(report["bundle"]["memory"].is_null(), "{report}");
        let name = report["name"].as_str().unwrap();
        let path = admin::safe_file(&admin_dir, name, "restore-").unwrap();
        let empty = Default::default();
        assert_eq!(
            super::super::memory::verify_restored(&path, &empty, now()),
            Ok((0, 2))
        );
    }

    fn status_installation(env: &Env) -> Value {
        env.runtime.view().unwrap()["installation_id"].clone()
    }

    /// Moves a set's creation time into the past, beyond keep_days.
    fn age(env: &Env, id: &str, created: u64) {
        let name = format!("vlite/prod/sets/{id}/record.json");
        let mut record: cloud::Record =
            serde_json::from_slice(&env.meta.raw(&name).unwrap()).unwrap();
        record.created_unix_ms = created;
        env.meta
            .set_raw(&name, &serde_json::to_vec(&record).unwrap());
    }

    #[test]
    fn retention_keeps_newest_and_pinned_sets() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(
                policy(json!({"drill_every":0,"retention_enabled":true})),
                &h,
                BASE,
            )
            .unwrap();
        let mut ids = Vec::new();
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(5));
            let report = env.runtime.run_now(&h).unwrap();
            assert_eq!(report["collection"]["ok"], true, "{report}");
            ids.push(report["set_id"].as_str().unwrap().to_owned());
            if ids.len() == 1 {
                let pinned = env.runtime.pin(&h, &ids[0], "legal hold").unwrap();
                assert_eq!(pinned["pin"]["reason"], "legal hold");
            }
        }
        // Everything is younger than keep_days: nothing was deleted.
        assert_eq!(
            env.runtime.list().unwrap()["sets"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        for (i, id) in ids.iter().enumerate() {
            age(&env, id, BASE + i as u64);
        }
        let collected = env.runtime.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([ids[1]]));
        let listing = env.runtime.list().unwrap();
        let active: Vec<&str> = listing["sets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["set_id"].as_str().unwrap())
            .collect();
        assert_eq!(active, vec![&ids[4], &ids[3], &ids[2], &ids[0]]);
        assert_eq!(listing["tombstoned"][0]["set_id"], ids[1]);
        assert_eq!(listing["tombstoned"][0]["data_objects"], 0);

        // Unpinning makes the old set collectable by the next collection.
        let pin = set(&listing, &ids[0])["record"]["pins"][0]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        env.runtime.unpin(&h, &ids[0], &pin, false).unwrap();
        let collected = env.runtime.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([ids[0]]));
        assert_eq!(
            status(&env.runtime)["last_collection"]["result"]["deleted"],
            json!({"count":1,"sample":[ids[0]],"truncated":false})
        );
    }

    #[test]
    fn delete_active_restore_pin_is_refused_and_source_survives_collect() {
        // Review M2: DELETE could remove a running restore's pin, and a
        // collection then deleted the set mid-download.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(
                policy(json!({"drill_every":0,"retention_enabled":true})),
                &h,
                BASE,
            )
            .unwrap();
        let mut ids = Vec::new();
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(5));
            let report = env.runtime.run_now(&h).unwrap();
            ids.push(report["set_id"].as_str().unwrap().to_owned());
        }
        for (i, id) in ids.iter().enumerate() {
            age(&env, id, BASE + i as u64);
        }
        // Pause the restore of the oldest (collectable) set after its pin was
        // taken: the admin and the janitor act while the download runs.
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (runtime, handle, source, out) =
            (env.runtime.clone(), h.clone(), ids[0].clone(), seen.clone());
        env.data
            .hook(Op::Get, &format!("{source}/manifest.json"), move || {
                let listing = runtime.list().unwrap();
                let pin = set(&listing, &source)["record"]["pins"][0].clone();
                let id = pin["id"].as_str().unwrap().to_owned();
                let mut out = out.lock().unwrap();
                out.push(pin["kind"].clone());
                out.push(json!(code(runtime.unpin(&handle, &source, &id, false))));
                out.push(json!(code(runtime.unpin(&handle, &source, &id, true))));
                out.push(runtime.collect(&handle).unwrap()["result"]["deleted"].clone());
            });
        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &ids[0], &admin_dir).unwrap();
        assert_eq!(report["pin_released"], true);
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                json!("operation"),
                json!("cloud_pin_owned"),
                json!("cloud_pin_in_use"),
                json!([ids[1]]),
            ]
        );
        // Released by its owner, the source is collectable again.
        let collected = env.runtime.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([ids[0]]));
    }

    #[test]
    fn a_forced_unpin_between_pin_and_registration_is_refused() {
        // Review N-03: hold wrote the pin, then registered it as live; a
        // forced removal in between removed an active restore's pin.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        let id = env.runtime.run_now(&h).unwrap()["set_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let (tx, rx) = std::sync::mpsc::channel();
        let (runtime, handle, source) = (env.runtime.clone(), h.clone(), id.clone());
        AFTER_PIN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |pin: &str| {
                let pin = pin.to_owned();
                std::thread::spawn(move || {
                    let result = runtime.unpin(&handle, &source, &pin, true);
                    tx.send(code(result)).unwrap();
                });
                // Without serialization the forced removal finishes here.
                std::thread::sleep(Duration::from_millis(300));
            }));
        });
        // The download waits for the forced removal's answer.
        let answer = Arc::new(Mutex::new(None));
        let out = answer.clone();
        env.data
            .hook(Op::Get, &format!("{id}/manifest.json"), move || {
                *out.lock().unwrap() = rx.recv_timeout(Duration::from_secs(30)).ok();
            });
        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &id, &admin_dir).unwrap();
        assert_eq!(*answer.lock().unwrap(), Some("cloud_pin_in_use"));
        assert_eq!(report["pin_released"], true);
        let listing = env.runtime.list().unwrap();
        assert_eq!(set(&listing, &id)["record"]["pins"], json!([]));
    }

    #[test]
    fn a_crashed_owners_operation_pin_needs_an_audited_force() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"drill_every":0})), &h, BASE)
            .unwrap();
        let id = env.runtime.run_now(&h).unwrap()["set_id"]
            .as_str()
            .unwrap()
            .to_owned();
        // An operation pin left by a process that is gone (not live here).
        let (sets, _, _) = env.runtime.connect().unwrap();
        let pin = sets
            .pin(&id, "restore", cloud::PinKind::Operation, BASE)
            .unwrap();
        assert_eq!(
            code(env.runtime.unpin(&h, &id, &pin.id, false)),
            "cloud_pin_owned"
        );
        let report = env.runtime.unpin(&h, &id, &pin.id, true).unwrap();
        assert_eq!(report["forced"], true);
        let listing = env.runtime.list().unwrap();
        assert_eq!(set(&listing, &id)["record"]["pins"], json!([]));
        // An operator hold needs no force and is not reported as forced.
        let hold = env.runtime.pin(&h, &id, "legal hold").unwrap();
        let hold = hold["pin"]["id"].as_str().unwrap();
        assert_eq!(
            env.runtime.unpin(&h, &id, hold, false).unwrap()["forced"],
            false
        );
    }

    #[test]
    fn a_legal_hold_survives_a_restore_restarts_and_retention_until_released() {
        // AC-002: an operator (legal) hold keeps a set that age and count
        // retention would delete. A restore of that set takes and releases
        // its own operation pin without touching the hold, and the hold lives
        // in the set's record, so a restarted server still honours it.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(
                policy(json!({"drill_every":0,"retention_enabled":true})),
                &h,
                BASE,
            )
            .unwrap();
        let mut ids = Vec::new();
        for _ in 0..5 {
            std::thread::sleep(Duration::from_millis(5));
            let report = env.runtime.run_now(&h).unwrap();
            ids.push(report["set_id"].as_str().unwrap().to_owned());
        }
        let hold = env.runtime.pin(&h, &ids[0], "legal hold").unwrap()["pin"].clone();
        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        let report = env.runtime.restore(&h, &ids[0], &admin_dir).unwrap();
        assert_eq!(report["pin_released"], true);
        let pins =
            |runtime: &Runtime| set(&runtime.list().unwrap(), &ids[0])["record"]["pins"].clone();
        assert_eq!(
            pins(&env.runtime),
            json!([hold]),
            "only the restore's pin went"
        );

        for (i, id) in ids.iter().enumerate() {
            age(&env, id, BASE + i as u64);
        }
        let collected = env.runtime.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([ids[1]]));
        let restarted = reopen(&env);
        assert_eq!(pins(&restarted), json!([hold]));
        let collected = restarted.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([]), "{collected}");
        assert_eq!(pins(&restarted), json!([hold]));

        // Released by an operator, the set is collectable again.
        restarted
            .unpin(&h, &ids[0], hold["id"].as_str().unwrap(), false)
            .unwrap();
        let collected = restarted.collect(&h).unwrap();
        assert_eq!(collected["result"]["deleted"], json!([ids[0]]));
    }

    #[test]
    fn collection_summary_is_bounded_and_restartable_at_max_sets() {
        // Review H1: a collection deleting thousands of sets persisted every
        // ID, so state.json outgrew its read limit and startup failed.
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(
                policy(json!({"drill_every":0,"retention_enabled":true})),
                &h,
                BASE,
            )
            .unwrap();
        let id = env.runtime.run_now(&h).unwrap()["set_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let template = env
            .meta
            .raw(&format!("vlite/prod/sets/{id}/record.json"))
            .unwrap();
        // The listing accepts at most MAX_SETS active sets; fill it with old
        // ones (older than keep_days) so all but keep_sets are deleted.
        for i in 0..cloud::MAX_SETS as u64 - 1 {
            let old = cloud::new_set_id(BASE + i).unwrap();
            let mut record: cloud::Record = serde_json::from_slice(&template).unwrap();
            record.set_id = old.clone();
            record.created_unix_ms = BASE + i;
            record.updated_unix_ms = BASE + i;
            env.meta.set_raw(
                &format!("vlite/prod/sets/{old}/record.json"),
                &serde_json::to_vec(&record).unwrap(),
            );
        }
        let report = env.runtime.collect(&h).unwrap();
        let deleted = report["result"]["deleted"].as_array().unwrap().len();
        assert_eq!(deleted, cloud::MAX_SETS - 3, "the response is complete");
        let state = env.root.join("cloud-backup").join(STATE);
        let bytes = std::fs::metadata(&state).unwrap().len();
        assert!(bytes <= MAX_FILE / 4, "state.json has {bytes} bytes");
        let reopened = reopen(&env);
        let last = &status(&reopened)["last_collection"]["result"];
        assert_eq!(last["deleted"]["count"], deleted);
        assert_eq!(
            last["deleted"]["sample"].as_array().unwrap().len(),
            SUMMARY_SAMPLE
        );
        assert_eq!(last["skipped"]["count"], 0);
    }

    #[test]
    fn an_oversized_status_never_replaces_the_state_file() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(policy(json!({})), &h, BASE).unwrap();
        let state = env.root.join("cloud-backup").join(STATE);
        let before = std::fs::read(&state).unwrap();
        let huge = "x".repeat(MAX_FILE as usize);
        let error = env
            .runtime
            .update(|l| l.status.last_collection = Some(json!(huge)))
            .expect_err("an oversized status must be refused");
        assert_eq!(error.code, "cloud_backup_state_too_large");
        assert_eq!(std::fs::read(&state).unwrap(), before);
        assert!(reopen(&env).view().is_ok());
    }

    #[test]
    fn the_maintenance_worker_starts_a_due_cloud_run() {
        let dir = tempfile::tempdir().unwrap();
        let cloud = dir.path().join("cloud-backup");
        std::fs::create_dir_all(&cloud).unwrap();
        let enabled = policy(json!({"enabled":true,"interval_secs":300,"drill_every":0}));
        std::fs::write(cloud.join(INSTALLATION), b"0123456789abcdef").unwrap();
        // Configured long ago: the first run is due at startup.
        let state = document(&enabled, json!({"policy_updated_unix_ms":1}));
        std::fs::write(cloud.join(STATE), state).unwrap();
        let (meta, data) = (Arc::new(Memory::default()), Arc::new(Memory::default()));
        let runtime = Arc::new(Runtime::open_with(cloud, connector(&meta, &data)).unwrap());
        let service = service(dir.path());
        service
            .ops
            .configure_cloud(runtime.clone(), Handle::new(&service));
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let view = runtime.view().unwrap();
            if view["status"]["published"] == 1 && view["running"] == false {
                break;
            }
            assert!(Instant::now() < deadline, "no scheduled run: {view}");
            std::thread::sleep(Duration::from_millis(50));
        }
        service.ops.shutdown();
        let view = runtime.view().unwrap();
        let attempt = view["status"]["last_attempt_unix_ms"].as_u64().unwrap();
        assert_eq!(view["next_run_unix_ms"], attempt + 300_000);
        assert_eq!(view["status"]["runs"], 1);
    }

    #[tokio::test]
    async fn a_failed_policy_change_still_wakes_the_maintenance_worker() {
        // Review FW3-TEST-02: the route notifies the worker after a failed
        // configure too. Here only the worker can settle the policy the
        // failed write left uncertain: no further request follows.
        let env = setup();
        let mut service = env.service.clone();
        let mut state = admin::AdminState::default();
        state.directory = Some(env.root.join("admin"));
        std::fs::create_dir(env.root.join("admin")).unwrap();
        let _ = state.cloud.set(env.runtime.clone());
        service.admin = Arc::new(state);
        service
            .ops
            .configure_cloud(env.runtime.clone(), Handle::new(&service));
        let app = routes().with_state(service.clone());
        let base = "/v1/admin/cloud-backup";
        let body = json!({"target":target(),"interval_secs":300,"drill_every":0});
        let (status, reply) = call(&app, "PUT", base, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert!(!env.runtime.enabled(), "the scheduler starts off");

        let dir = env.root.join("cloud-backup");
        DIR_FAULTS
            .lock()
            .unwrap()
            .insert(dir.clone(), (Some(true), true));
        let mut enabled = body;
        enabled["enabled"] = json!(true);
        let (status, reply) = call(&app, "PUT", base, Some(enabled)).await;
        assert_eq!(
            (status, reply["error"]["code"].as_str()),
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Some("cloud_backup_policy_uncertain")
            ),
            "{reply}"
        );
        assert!(env.runtime.state.lock().unwrap().uncertain);
        DIR_FAULTS.lock().unwrap().remove(&dir);
        let deadline = Instant::now() + Duration::from_secs(20);
        while env.runtime.state.lock().unwrap().uncertain {
            assert!(
                Instant::now() < deadline,
                "the maintenance worker never reread the policy"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let adopted = env.runtime.state.lock().unwrap().policy.clone().unwrap();
        assert!(adopted.enabled);
        service.ops.shutdown();
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let request = Request::builder().method(method).uri(uri);
        let request = match body {
            Some(body) => request
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        };
        let response = app.clone().oneshot(request.unwrap()).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value)
    }

    #[tokio::test]
    async fn routes_configure_run_list_pin_and_refuse() {
        let env = setup();
        let mut service = env.service.clone();
        let app = routes().with_state(service.clone());
        let (status, body) = call(&app, "GET", "/v1/admin/cloud-backup", None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "admin_directory_disabled");

        let mut state = admin::AdminState::default();
        state.directory = Some(env.root.join("admin"));
        std::fs::create_dir(env.root.join("admin")).unwrap();
        let _ = state.cloud.set(env.runtime.clone());
        service.admin = Arc::new(state);
        let app = routes().with_state(service);

        let (status, body) = call(&app, "GET", "/v1/admin/cloud-backup", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["configured"], false);
        let (status, _) = call(&app, "POST", "/v1/admin/cloud-backup/run", None).await;
        assert_eq!(status, StatusCode::CONFLICT);
        let base = "/v1/admin/cloud-backup";
        let mut invalid = json!({ "target": target(), "interval_secs": 1 });
        let (status, body) = call(&app, "PUT", base, Some(invalid.clone())).await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid_input"))
        );
        invalid = json!({ "target": target(), "account_key": "secret" });
        let (status, _) = call(&app, "PUT", base, Some(invalid)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let (status, body) = call(
            &app,
            "PUT",
            base,
            Some(json!({"target":target(),"drill_every":0})),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["policy"]["enabled"], false);
        let (status, body) = call(&app, "POST", &format!("{base}/run"), None).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["set_id"].as_str().unwrap().to_owned();
        let (status, body) = call(&app, "GET", &format!("{base}/sets"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["sets"][0]["set_id"], id);

        let sets = format!("{base}/sets/{id}");
        let (status, body) = call(
            &app,
            "POST",
            &format!("{sets}/pins"),
            Some(json!({"reason":"audit"})),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let pin = body["pin"]["id"].as_str().unwrap().to_owned();
        assert_eq!(body["pin"]["kind"], "operator");
        for query in ["force=maybe", "force=true&x=1", "FAKE_SECRET_REVIEW_MARKER"] {
            let (status, body) =
                call(&app, "DELETE", &format!("{sets}/pins/{pin}?{query}"), None).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
            assert!(!body.to_string().contains("MARKER"), "{body}");
        }
        let (status, body) = call(&app, "DELETE", &format!("{sets}/pins/{pin}"), None).await;
        assert_eq!((status, &body["removed"]), (StatusCode::OK, &json!(true)));
        assert_eq!(body["forced"], false);
        let (status, body) = call(
            &app,
            "POST",
            &format!("{sets}/pins"),
            Some(json!({"reason":"bad\nreason"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

        let (status, body) = call(
            &app,
            "POST",
            &format!("{sets}/restore"),
            Some(json!({"mode":"seed"})),
        )
        .await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("cloud_seed_mode_deferred"))
        );
        let (status, _) = call(
            &app,
            "POST",
            &format!("{sets}/restore"),
            Some(json!({"mode":"other"})),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, body) = call(&app, "POST", &format!("{sets}/drill"), None).await;
        assert_eq!(
            (status, &body["ok"]),
            (StatusCode::OK, &json!(true)),
            "{body}"
        );
        let (status, body) = call(&app, "POST", &format!("{sets}/restore"), None).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        assert!(body["name"].as_str().unwrap().starts_with("restore-"));

        for uri in [
            format!("{base}/sets/not-a-set/drill"),
            format!("{base}/sets/not-a-set/restore"),
            format!("{sets}/pins/not-a-pin"),
        ] {
            let method = if uri.contains("/pins/") {
                "DELETE"
            } else {
                "POST"
            };
            let (status, body) = call(&app, method, &uri, None).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{uri}: {body}");
        }
    }

    #[tokio::test]
    async fn parse_errors_never_echo_the_request_body() {
        const MARKER: &str = "FAKE_SECRET_REVIEW_MARKER";
        let env = setup();
        let mut service = env.service.clone();
        let mut state = admin::AdminState::default();
        state.directory = Some(env.root.join("admin"));
        std::fs::create_dir(env.root.join("admin")).unwrap();
        let _ = state.cloud.set(env.runtime.clone());
        service.admin = Arc::new(state);
        let app = routes().with_state(service);
        let base = "/v1/admin/cloud-backup";
        let set = format!("{base}/sets/20250101T000000Z-0123456789abcdef");
        let mut tagged = target();
        tagged[MARKER] = json!("x");
        let cases = [
            (
                "PUT",
                base.to_owned(),
                json!({"target": target(), MARKER: "x"}),
            ),
            ("PUT", base.to_owned(), json!({"target": tagged})),
            (
                "PUT",
                base.to_owned(),
                json!({"target": target(), "enabled": MARKER}),
            ),
            (
                "PUT",
                base.to_owned(),
                json!({"target": target(), "keep_sets": MARKER}),
            ),
            (
                "PUT",
                base.to_owned(),
                json!({"target": {"account": MARKER}}),
            ),
            ("POST", format!("{set}/restore"), json!({"mode": MARKER})),
            ("POST", format!("{set}/restore"), json!({MARKER: "restore"})),
            ("POST", format!("{set}/restore"), json!([MARKER])),
            (
                "POST",
                format!("{set}/pins"),
                json!({"reason": "r", MARKER: 1}),
            ),
            ("POST", format!("{set}/pins"), json!({"reason": [MARKER]})),
        ];
        for (method, uri, body) in cases {
            let (status, reply) = call(&app, method, &uri, Some(body.clone())).await;
            assert!(status.is_client_error(), "{method} {uri} {body}: {status}");
            assert!(
                !reply.to_string().contains("MARKER"),
                "{method} {uri} echoed {reply}"
            );
        }
        // Malformed JSON, the restore route's raw parser included.
        for uri in [
            base.to_owned(),
            format!("{set}/restore"),
            format!("{set}/pins"),
        ] {
            let method = if uri == base { "PUT" } else { "POST" };
            let request = Request::builder()
                .method(method)
                .uri(&uri)
                .header("content-type", "application/json")
                .body(Body::from(format!("{{\"{MARKER}\": tru")))
                .unwrap();
            let response = app.clone().oneshot(request).await.unwrap();
            // An unknown key may be refused (422) before the syntax error.
            assert!(response.status().is_client_error(), "{uri}");
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("MARKER"), "{uri} echoed {text}");
            assert!(text.contains("invalid_json"), "{uri}: {text}");
        }
    }

    pub(in crate::server) fn archiving() -> Policy {
        policy(json!({"enabled":true,"drill_every":0,
            "archive":{"enabled":true,"interval_secs":60}}))
    }

    fn put(env: &Env, ids: std::ops::RangeInclusive<u64>) {
        let mut guard = env.service.database.write().unwrap();
        let db = guard.as_mut().unwrap();
        for id in ids {
            db.put(id, &[id as f32, 0.25, 1.0], format!("a{id}").as_bytes())
                .unwrap();
        }
    }

    fn archive_index(env: &Env, set: &str) -> Option<Value> {
        env.data
            .raw(&format!("vlite/prod/sets/{set}/archive.json"))
            .map(|bytes| serde_json::from_slice(&bytes).unwrap())
    }

    pub(super) fn setup_ha() -> (Env, super::super::authority::AuthorityStore) {
        use super::super::{authority::AuthorityStore, writer_fence::WriterFence};
        let mut env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        let installation = env.runtime.configured().unwrap().1;
        let store = AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
        let prepared = store
            .create(
                &installation,
                "runtime",
                &lineage_hex(env.service.lineage).unwrap(),
            )
            .unwrap();
        let (claim, _) = store.claim(&prepared, BASE).unwrap();
        let fence = WriterFence::new(
            AuthorityStore::new(env.meta.clone(), "vlite/prod/".into()),
            claim,
        )
        .with_target(serde_json::from_value(target()).unwrap());
        fence
            .transition(super::super::writer_fence::State::Recovering)
            .unwrap();
        fence
            .transition(super::super::writer_fence::State::Serving)
            .unwrap();
        env.service.writer_fence = fence;
        (env, store)
    }

    #[test]
    fn runtime_ha_publish_and_archive_follow_authority_not_local_status() {
        let (env, store) = setup_ha();
        let h = Handle::new(&env.service);
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_baseline_missing");
        let published = env.runtime.run_now(&h).unwrap();
        let head = store.read().unwrap().record.head.unwrap();
        assert_eq!(published["set_id"], head.set_id);
        assert_eq!(head.epoch, 1);
        assert_eq!(head.sequence, 4);
        assert_eq!(published["record"]["manifest_sha256"], head.manifest_sha256);
        let manifest = env
            .data
            .raw(&format!("vlite/prod/sets/{}/manifest.json", head.set_id))
            .unwrap();
        let manifest: Value = serde_json::from_slice(&manifest).unwrap();
        assert_eq!(manifest["authority"]["epoch"], 1);
        assert_eq!(manifest["authority"]["scope_id"], "runtime");
        assert_eq!(manifest["manifest"]["set_id"], head.set_id);
        env.runtime
            .update(|loaded| loaded.status.last_set = Some("stale-status".into()))
            .unwrap();
        put(&env, 5..=6);
        let report = env.runtime.archive_now(&h).unwrap();
        assert_eq!(report["set_id"], head.set_id);
        assert_eq!(report["checkpoint"]["sequence"], 6);
        assert_eq!(report["checkpoints"], 1);
        let next = store.read().unwrap().record.head.unwrap();
        assert_eq!(next.sequence, 6);
        assert_eq!(next.manifest_sha256, head.manifest_sha256);
        assert_eq!(next.index_sha256.unwrap().len(), 64);
        assert_ne!(next.chain_sha256, head.chain_sha256);
        assert!(archive_index(&env, &head.set_id).is_none());
    }

    /// ITEM-010: the staged-copy check of an encrypted HA publication runs
    /// beside the open database, so it must not hold a second full set of
    /// payloads while it authenticates the copy.
    #[test]
    fn verify_encrypted_does_not_retain_payloads() {
        use crate::maintenance::heavy;
        let dir = tempfile::tempdir().unwrap();
        let key = heavy::key();
        let path = heavy::create(dir.path(), Some(&key), false);
        let expected = (
            maintenance::verify_with_key(&path, &key).unwrap(),
            maintenance::inspect_detail_with_key(&path, &key).unwrap(),
        );
        let (checked, peak) = heavy::peak(|| verify_encrypted(&path, &key));
        assert_eq!(checked.unwrap(), expected);
        heavy::assert_bounded(peak, "verify_encrypted");
        let other = crate::EncryptionKey::from_bytes([8; 32]);
        assert!(verify_encrypted(&path, &other).is_err());
    }

    pub(in crate::server) const ENCRYPTED_MARKER: &[u8] = b"encrypted-ha-plaintext-marker";

    /// An encrypted memory server under HA writer authority, configured with
    /// `policy` the way startup does: authority first, then the policy.
    pub(in crate::server) fn encrypted_ha(
        key: &crate::EncryptionKey,
        policy: Policy,
    ) -> (Env, super::super::authority::AuthorityStore) {
        use super::super::{
            authority::AuthorityStore,
            writer_fence::{State, WriterFence},
        };
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let (meta, data) = (Arc::new(Memory::default()), Arc::new(Memory::default()));
        let path = root.join("live.vlite");
        let mut database = Database::create_with_options(
            &path,
            3,
            crate::CreateOptions {
                encryption: Some(key.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        for id in 1..=4u64 {
            database
                .put(id, &[id as f32, 0.5, -1.0], ENCRYPTED_MARKER)
                .unwrap();
        }
        database.create_graph("g0").unwrap();
        database.create_graph("g1").unwrap();
        super::super::memory::write_records_to(&mut database, &recovery_bundle::memory_bindings());
        let mut service = Service::try_new_with_encryption_key(database, key.clone())
            .unwrap()
            .with_bindings(reserved::Bindings::new(recovery_bundle::memory_bindings()));
        service
            .ops
            .configure(None, Some(path), None, &ops::Schedule::default())
            .unwrap();
        let runtime =
            Runtime::open_with(root.join("cloud-backup"), connector(&meta, &data)).unwrap();
        let installation = "0123456789abcdef";
        runtime.seed_installation(installation).unwrap();
        let store = AuthorityStore::new(meta.clone(), "vlite/prod/".into());
        let prepared = store
            .create(
                installation,
                "runtime",
                &lineage_hex(service.lineage).unwrap(),
            )
            .unwrap();
        let (claim, _) = store.claim(&prepared, BASE).unwrap();
        let fence = WriterFence::new(
            AuthorityStore::new(meta.clone(), "vlite/prod/".into()),
            claim,
        )
        .with_target(serde_json::from_value(target()).unwrap());
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        service.writer_fence = fence;
        let env = Env {
            _dir: dir,
            meta,
            data,
            service,
            runtime: Arc::new(runtime),
            root,
        };
        env.runtime
            .configure(policy, &Handle::new(&env.service), BASE)
            .unwrap();
        (env, store)
    }

    pub(in crate::server) fn assert_ciphertext_only(env: &Env) {
        for name in env.data.names() {
            let bytes = env.data.raw(&name).unwrap();
            assert!(
                !bytes
                    .windows(ENCRYPTED_MARKER.len())
                    .any(|window| window == ENCRYPTED_MARKER),
                "{name} holds plaintext"
            );
        }
    }

    #[test]
    fn encrypted_ha_writer_publishes_archives_and_drills_with_its_key() {
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (env, store) = encrypted_ha(
            &key,
            policy(json!({"enabled":true,"drill_every":1,
                "archive":{"enabled":true,"interval_secs":60}})),
        );
        let h = Handle::new(&env.service);
        let published = env.runtime.run_now(&h).unwrap();
        assert_eq!(published["drill"]["ok"], true, "{published}");
        assert_eq!(
            published["drill"]["detail"]["memory"]["bindings"], 2,
            "{published}"
        );
        assert_eq!(published["drill"]["detail"]["memory"]["orphan_records"], 0);
        let head = store.read().unwrap().record.head.unwrap();
        assert_eq!(published["set_id"], head.set_id);
        let manifest: Value = serde_json::from_slice(
            &env.data
                .raw(&format!("vlite/prod/sets/{}/manifest.json", head.set_id))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(manifest["schema"], cloud::HA_ENCRYPTED_MANIFEST_SCHEMA);
        assert_eq!(manifest["manifest"]["encrypted"], true);
        assert_eq!(
            manifest["manifest"]["database"]["header_sha256"]
                .as_str()
                .unwrap()
                .len(),
            64
        );

        {
            let mut guard = env.service.database.write().unwrap();
            let db = guard.as_mut().unwrap();
            for id in 5..=6u64 {
                db.put(id, &[id as f32, 0.25, 1.0], ENCRYPTED_MARKER)
                    .unwrap();
            }
        }
        let archived = env.runtime.archive_now(&h).unwrap();
        assert_eq!(archived["set_id"], head.set_id, "{archived}");
        assert_eq!(archived["checkpoints"], 1, "{archived}");
        let next = store.read().unwrap().record.head.unwrap();
        assert!(next.sequence > head.sequence);
        assert_ciphertext_only(&env);

        let sets = Sets::new(
            env.meta.clone(),
            env.data.clone(),
            false,
            "vlite/prod/".into(),
        );
        let pin = sets
            .pin(&next.set_id, "check", cloud::PinKind::Operation, now())
            .unwrap();
        let keyless = tempfile::tempdir_in(&env.root).unwrap();
        assert!(sets.fetch(&next.set_id, &pin.id, keyless.path()).is_err());
        let wrong = crate::EncryptionKey::from_bytes([8; 32]);
        let mismatched = tempfile::tempdir_in(&env.root).unwrap();
        assert!(
            sets.fetch_with_key(
                &next.set_id,
                &pin.id,
                mismatched.path(),
                cloud::MAX_DATABASE_BYTES,
                Some(&wrong),
            )
            .is_err()
        );
        let work = tempfile::tempdir_in(&env.root).unwrap();
        let fetched = sets
            .fetch_with_key(
                &next.set_id,
                &pin.id,
                work.path(),
                cloud::MAX_DATABASE_BYTES,
                Some(&key),
            )
            .unwrap();
        let replayed = sets
            .restore_ha_head_with_key(&fetched, work.path(), &next, Some(&key))
            .unwrap()
            .unwrap();
        assert_eq!(replayed.checkpoint.sequence, next.sequence);
        let restored = Database::open_read_only_encrypted(&fetched.database, &key).unwrap();
        assert_eq!(restored.get(6).unwrap().unwrap().payload, ENCRYPTED_MARKER);
        restored.close().unwrap();
        assert!(Database::open_read_only(&fetched.database).is_err());
    }

    fn synchronous_writer(grouped: bool) -> (Env, authority::AuthorityStore) {
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (mut env, store) = encrypted_ha(&key, archiving());
        env.service
            .database
            .write()
            .unwrap()
            .as_mut()
            .unwrap()
            .set_durability(crate::Durability::Full)
            .unwrap();
        assert!(env.service.admin.cloud.set(env.runtime.clone()).is_ok());
        env.service = env.service.with_archive_before_ack().unwrap();
        env.service.workers = Arc::new(Semaphore::new(1));
        if grouped {
            env.service = env.service.with_group_commit(Default::default()).unwrap();
        }
        (env, store)
    }

    #[tokio::test]
    async fn encrypted_ack_requires_a_current_keyed_baseline_before_mutating() {
        let (mut env, _) = synchronous_writer(false);
        let write = |db: &mut Database| Ok(db.put(5, &[1., 2., 3.], b"a5")?);
        assert!(env.service.run(write).await.is_err());
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        env.service.encryption_key = Some(crate::EncryptionKey::from_bytes([8; 32]));
        assert!(env.service.run(write).await.is_err());
        assert!(
            env.service
                .database
                .read()
                .unwrap()
                .as_ref()
                .unwrap()
                .get(5)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn encrypted_ack_covers_the_last_frame_with_one_worker_and_no_owner_lock_during_upload() {
        for grouped in [false, true] {
            let (env, store) = synchronous_writer(grouped);
            env.runtime.run_now(&Handle::new(&env.service)).unwrap();
            let baseline = store.read().unwrap().record.head.unwrap();
            let database = env.service.database.clone();
            let fence = env.service.writer_fence.clone();
            env.meta
                .hook(Op::Put, "vlite/prod/authority.json", move || {
                    assert!(database.try_write().is_ok());
                    assert!(fence.admit_read().is_err());
                    assert!(fence.admit_mutation().is_err());
                });
            let sequence = env
                .service
                .run_mutation(256, |db| {
                    db.put(5, &[1., 2., 3.], b"a5")?;
                    db.put(6, &[1., 2., 3.], b"a6")?;
                    Ok(db.sequence)
                })
                .await
                .unwrap();
            assert_eq!(sequence, baseline.sequence + 2);
            let observed = store.read().unwrap();
            let head = observed.record.head.as_ref().unwrap();
            assert_eq!(head.sequence, sequence);
            assert!(head.index_sha256.is_some());
            assert!(env.service.writer_fence.admit_read().is_ok());
            let transfer = store
                .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
                .unwrap();
            assert_eq!(transfer.record.base.as_ref(), Some(head));
        }
    }

    #[tokio::test]
    async fn encrypted_ack_refuses_a_busy_runtime_or_changed_policy_before_commit() {
        let (env, store) = synchronous_writer(false);
        let handle = Handle::new(&env.service);
        env.runtime.run_now(&handle).unwrap();
        let baseline = store.read().unwrap().record.head.unwrap();
        let busy = env.runtime.try_busy().unwrap();
        let unexpected =
            |_: &mut Database| -> Result<(), ApiError> { panic!("unexpected mutation") };
        assert_eq!(code(env.service.run(unexpected).await), "cloud_backup_busy");
        drop(busy);
        env.runtime
            .configure(archiving(), &handle, BASE + 1)
            .unwrap();
        assert!(env.service.run(unexpected).await.is_err());
        assert_eq!(store.read().unwrap().record.head.unwrap(), baseline);
        env.runtime.run_now(&handle).unwrap();
        env.service
            .run(|db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
            .await
            .unwrap();
        let head = store.read().unwrap().record.head.unwrap();
        assert_eq!(head.sequence, baseline.sequence + 1);
        let digest = head.index_sha256.as_ref().unwrap();
        let index = env
            .data
            .names()
            .into_iter()
            .find(|n| n.ends_with(digest))
            .unwrap();
        env.data.remove(&index);
        assert!(env.service.run(unexpected).await.is_err());
        assert_eq!(store.read().unwrap().record.head.unwrap(), head);
    }

    #[tokio::test]
    async fn encrypted_ack_does_not_reclaim_a_missing_or_reassigned_prefix() {
        let (env, store) = synchronous_writer(false);
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let baseline = store.read().unwrap().record.head.unwrap();
        let owner = "vlite/prod/owner.json";
        let mut other: Value = serde_json::from_slice(&env.meta.raw(owner).unwrap()).unwrap();
        other["installation_id"] = json!("fedcba9876543210");
        env.meta.remove(owner);
        for replacement in [None, Some(serde_json::to_vec(&other).unwrap())] {
            if let Some(bytes) = &replacement {
                env.meta.set_raw(owner, bytes);
            }
            assert!(
                env.service
                    .run(|db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
                    .await
                    .is_err()
            );
            assert_eq!(env.meta.raw(owner), replacement);
            assert_eq!(store.read().unwrap().record.head.as_ref(), Some(&baseline));
            assert_eq!(
                env.service.run_read(|db| Ok(db.sequence)).await.unwrap(),
                baseline.sequence
            );
        }
    }

    #[tokio::test]
    async fn encrypted_ack_stops_if_the_publication_worker_unwinds() {
        for grouped in [false, true] {
            let (env, store) = synchronous_writer(grouped);
            env.runtime.run_now(&Handle::new(&env.service)).unwrap();
            let baseline = store.read().unwrap().record.head;
            env.meta.hook(Op::Put, "vlite/prod/authority.json", || {
                panic!("interrupted publication")
            });
            let result = env
                .service
                .run_mutation(256, |db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
                .await;
            assert_eq!(code(result), "write_outcome_unknown");
            assert!(*env.service.writer_stop_signal().unwrap().borrow());
            assert!(env.service.writer_fence.admit_read().is_err());
            assert!(env.service.writer_fence.admit_mutation().is_err());
            assert_eq!(store.read().unwrap().record.head, baseline);
        }
    }

    #[tokio::test]
    async fn encrypted_ack_publishes_one_group_even_if_a_caller_disconnects_during_upload() {
        let (mut env, store) = synchronous_writer(false);
        env.service.workers = Arc::new(Semaphore::new(3));
        env.service = env
            .service
            .with_group_commit(GroupCommitConfig {
                max_requests: 2,
                max_delay: Duration::from_millis(100),
                ..Default::default()
            })
            .unwrap();
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let baseline = store.read().unwrap().record.head.unwrap();
        let (entered, held) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel();
        env.meta
            .hook(Op::Put, "vlite/prod/authority.json", move || {
                entered.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(10)).unwrap();
            });
        let put = |id| {
            let service = env.service.clone();
            tokio::spawn(async move {
                service
                    .run_mutation(256, move |db| Ok(db.put(id, &[1., 2., 3.], b"data")?))
                    .await
            })
        };
        let first = put(5);
        let second = put(6);
        tokio::time::timeout(Duration::from_secs(10), held)
            .await
            .unwrap()
            .unwrap();
        assert!(!first.is_finished() && !second.is_finished());
        assert_eq!(store.read().unwrap().record.head.unwrap(), baseline);
        assert!(
            env.service
                .run_read_then(|db| Ok(db.sequence), Ok)
                .await
                .is_err()
        );
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        release.send(()).unwrap();
        second.await.unwrap().unwrap();
        let head = store.read().unwrap().record.head.unwrap();
        assert_eq!(head.sequence, baseline.sequence + 2);
        assert_eq!(
            env.runtime.view().unwrap()["status"]["archive"]["checkpoints"],
            1
        );
        assert_eq!(
            env.service
                .run_read_then(|db| Ok(db.sequence), Ok)
                .await
                .unwrap(),
            head.sequence
        );
    }

    #[tokio::test]
    async fn encrypted_ack_handles_applied_and_unconfirmed_head_cas_and_transfer() {
        const AUTHORITY: &str = "vlite/prod/authority.json";
        for (applied, confirmed) in [(true, true), (true, false), (false, false)] {
            let (env, store) = synchronous_writer(false);
            env.runtime.run_now(&Handle::new(&env.service)).unwrap();
            let observed = store.read().unwrap();
            let baseline = observed.record.head.clone().unwrap();
            if applied {
                env.meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
                if !confirmed {
                    let meta = env.meta.clone();
                    env.meta.hook(Op::Put, AUTHORITY, move || {
                        meta.fault(Op::Get, AUTHORITY, Fault::Before, 0, 1);
                    });
                }
            } else {
                let other = authority::AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
                env.meta.hook(Op::Put, AUTHORITY, move || {
                    other
                        .prepare_transfer(
                            &observed,
                            observed.record.epoch,
                            &observed.record.revision,
                        )
                        .unwrap();
                });
            }
            let result = env
                .service
                .run(|db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
                .await;
            if confirmed {
                result.unwrap();
                assert!(env.service.writer_fence.admit_read().is_ok());
            } else {
                assert_eq!(code(result), "write_outcome_unknown");
                assert!(*env.service.writer_stop_signal().unwrap().borrow());
                assert!(env.service.writer_fence.admit_read().is_err());
            }
            let record = store.read().unwrap().record;
            if applied {
                assert_eq!(record.head.unwrap().sequence, baseline.sequence + 1);
            } else {
                assert_eq!(record.base, Some(baseline));
                assert!(record.head.is_none());
            }
        }
    }

    #[tokio::test]
    async fn encrypted_ack_rolls_a_full_archive_into_a_confirmed_snapshot() {
        let (env, store) = synchronous_writer(false);
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let baseline = store.read().unwrap().record.head.unwrap();
        let max = cloud::archive::MAX_CHECKPOINTS as u64;
        for id in 1..=max + 1 {
            env.service
                .run(move |db| Ok(db.put(5, &[1., 2., 3.], &id.to_le_bytes())?))
                .await
                .unwrap();
            let head = store.read().unwrap().record.head.unwrap();
            assert_eq!(head.sequence, baseline.sequence + id);
            if head.set_id != baseline.set_id {
                // A metadata-size bound may also force an earlier rollover.
                assert!(head.index_sha256.is_none());
                assert!(env.service.writer_fence.admit_read().is_ok());
                return;
            }
            assert!(head.index_sha256.is_some());
        }
        panic!("archive exceeded the checkpoint limit without a fresh baseline");
    }

    #[tokio::test]
    async fn encrypted_ack_never_publishes_a_failed_group_sync() {
        let (env, store) = synchronous_writer(true);
        env.runtime.run_now(&Handle::new(&env.service)).unwrap();
        let baseline = store.read().unwrap().record.head.unwrap();
        env.service
            .database
            .write()
            .unwrap()
            .as_mut()
            .unwrap()
            .fail_next_group_sync = true;
        let result = env
            .service
            .run_mutation(256, |db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
            .await;
        assert_eq!(code(result), "write_outcome_unknown");
        assert_eq!(store.read().unwrap().record.head.unwrap(), baseline);
        assert!(*env.service.writer_stop_signal().unwrap().borrow());
    }

    #[tokio::test]
    async fn encrypted_ack_latches_unconfirmed_publication_and_never_retries_mutations() {
        for grouped in [false, true] {
            let (env, store) = synchronous_writer(grouped);
            env.runtime.run_now(&Handle::new(&env.service)).unwrap();
            let baseline = store.read().unwrap().record.head.unwrap();
            env.meta
                .fault(Op::Put, "vlite/prod/authority.json", Fault::Before, 0, 1);
            let result = env
                .service
                .run_mutation(256, |db| Ok(db.put(5, &[1., 2., 3.], b"a5")?))
                .await;
            assert_eq!(code(result), "write_outcome_unknown");
            assert_eq!(store.read().unwrap().record.head.unwrap(), baseline);
            assert!(env.service.writer_fence.admit_mutation().is_err());
            assert!(env.service.writer_fence.admit_read().is_err());
            assert!(
                env.service
                    .run(|db| Ok(db.put(6, &[1., 2., 3.], b"a6")?))
                    .await
                    .is_err()
            );
            assert_eq!(
                env.service
                    .database
                    .read()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .sequence,
                baseline.sequence + 1
            );
        }
    }

    #[test]
    fn encrypted_ha_checkpoint_publication_orders_manual_transfer() {
        use super::super::authority::AuthorityError;

        const AUTHORITY: &str = "vlite/prod/authority.json";
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        for checkpoint_wins in [true, false] {
            let (env, store) = encrypted_ha(&key, archiving());
            let h = Handle::new(&env.service);
            env.runtime.run_now(&h).unwrap();
            let observed = store.read().unwrap();
            let baseline = observed.record.head.as_ref().unwrap();
            let sequence = baseline.sequence + 1;
            put(&env, 5..=5);

            let transferred = if checkpoint_wins {
                // Publish after the operator's read, just before its transfer CAS.
                let runtime = env.runtime.clone();
                env.meta.hook(Op::Put, AUTHORITY, move || {
                    let report = runtime.archive_now(&h).unwrap();
                    assert_eq!(report["checkpoint"]["sequence"], sequence);
                });
                assert!(matches!(
                    store.prepare_transfer(
                        &observed,
                        observed.record.epoch,
                        &observed.record.revision
                    ),
                    Err(AuthorityError::Lost)
                ));
                let fresh = store.read().unwrap();
                let head = fresh.record.head.as_ref().unwrap();
                assert_eq!(head.sequence, sequence);
                assert!(head.index_sha256.is_some());
                let transferred = store
                    .prepare_transfer(&fresh, fresh.record.epoch, &fresh.record.revision)
                    .unwrap();
                assert_eq!(transferred.record.base.as_ref(), Some(head));
                transferred
            } else {
                // Transfer after the checkpoint uploads, just before its head CAS.
                let transfer = super::super::authority::AuthorityStore::new(
                    env.meta.clone(),
                    "vlite/prod/".into(),
                );
                let stale = observed.clone();
                env.meta.hook(Op::Put, AUTHORITY, move || {
                    transfer
                        .prepare_transfer(&stale, stale.record.epoch, &stale.record.revision)
                        .unwrap();
                });
                assert_eq!(
                    code(env.runtime.archive_now(&h)),
                    "writer_authority_unavailable"
                );
                let transferred = store.read().unwrap();
                assert_eq!(transferred.record.base.as_ref(), Some(baseline));
                transferred
            };
            assert_eq!(transferred.record.epoch, observed.record.epoch + 1);
            assert!(transferred.record.head.is_none());

            drop(env.service.database.write().unwrap().take().unwrap());
            std::fs::remove_file(env.root.join("live.vlite")).unwrap();
            let sets = Sets::new(
                env.meta.clone(),
                env.data.clone(),
                false,
                "vlite/prod/".into(),
            );
            let base = transferred.record.base.as_ref().unwrap();
            let pin = sets
                .pin(&base.set_id, "takeover", cloud::PinKind::Operation, now())
                .unwrap();
            let work = tempfile::tempdir_in(&env.root).unwrap();
            let fetched = sets
                .fetch_with_key(
                    &base.set_id,
                    &pin.id,
                    work.path(),
                    cloud::MAX_DATABASE_BYTES,
                    Some(&key),
                )
                .unwrap();
            let replayed = sets
                .restore_ha_head_with_key(&fetched, work.path(), base, Some(&key))
                .unwrap();
            assert_eq!(
                replayed.map(|result| result.checkpoint.sequence),
                checkpoint_wins.then_some(sequence)
            );
            let restored = Database::open_read_only_encrypted(&fetched.database, &key).unwrap();
            let record = restored.get(5).unwrap();
            assert_eq!(
                record.as_ref().map(|record| record.payload.as_slice()),
                checkpoint_wins.then_some(&b"a5"[..])
            );
            restored.close().unwrap();
        }
    }

    #[test]
    fn encrypted_ha_writer_refuses_restore_and_a_mismatched_key() {
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let (env, store) = encrypted_ha(&key, archiving());
        let h = Handle::new(&env.service);
        env.runtime.run_now(&h).unwrap();
        let head = store.read().unwrap().record.head.unwrap();
        let admin_dir = env.root.join("admin");
        std::fs::create_dir(&admin_dir).unwrap();
        assert_eq!(
            code(env.runtime.restore(&h, &head.set_id, &admin_dir)),
            "encrypted_cloud_backup_unqualified"
        );
        assert_eq!(std::fs::read_dir(&admin_dir).unwrap().count(), 0);

        let mut mismatched = h.clone();
        mismatched.key = Some(crate::EncryptionKey::from_bytes([8; 32]));
        put(&env, 5..=6);
        let before = env.data.names();
        assert!(env.runtime.run_now(&mismatched).is_err());
        assert!(env.runtime.archive_now(&mismatched).is_err());
        assert_eq!(env.data.names(), before);
        assert_eq!(store.read().unwrap().record.head.unwrap(), head);
        assert_ciphertext_only(&env);
    }

    #[test]
    fn runtime_ha_transfer_fences_publish_and_archive_without_committing() {
        for archive in [false, true] {
            let (env, store) = setup_ha();
            let h = Handle::new(&env.service);
            env.runtime.run_now(&h).unwrap();
            put(&env, 5..=5);
            let observed = store.read().unwrap();
            store
                .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
                .unwrap();
            let before = (env.meta.names(), env.data.names());
            let result = if archive {
                env.runtime.archive_now(&h)
            } else {
                env.runtime.run_now(&h)
            };
            assert_eq!(code(result), "writer_authority_unavailable");
            assert_eq!((env.meta.names(), env.data.names()), before);
            assert_eq!(
                env.service.writer_fence.state(),
                super::super::writer_fence::State::Fenced
            );
            assert!(*env.service.writer_stop_signal().unwrap().borrow());
            assert!(store.read().unwrap().record.head.is_none());
        }
    }

    #[test]
    fn runtime_ha_head_moved_requires_a_new_snapshot() {
        let (env, store) = setup_ha();
        let h = Handle::new(&env.service);
        env.runtime.run_now(&h).unwrap();
        let competing =
            super::super::authority::AuthorityStore::new(env.meta.clone(), "vlite/prod/".into());
        let claim = env.service.writer_fence.authority().unwrap().1.clone();
        let database = env.service.database.clone();
        env.meta
            .hook(Op::Put, "vlite/prod/authority.json", move || {
                let observed = competing.read().unwrap();
                competing
                    .advance_head(&claim, &observed, observed.record.head.clone().unwrap())
                    .unwrap();
                database
                    .write()
                    .unwrap()
                    .as_mut()
                    .unwrap()
                    .put(99, &[1.0, 0.5, -1.0], b"after-cut")
                    .unwrap();
            });
        assert_eq!(code(env.runtime.run_now(&h)), "writer_rebase_required");
        assert_eq!(store.read().unwrap().record.head.unwrap().sequence, 4);
        let retry = env.runtime.run_now(&h).unwrap();
        assert_eq!(
            retry["record"]["set_id"],
            store.read().unwrap().record.head.unwrap().set_id
        );
        assert_eq!(store.read().unwrap().record.head.unwrap().sequence, 5);
        assert_eq!(
            env.service.writer_fence.state(),
            super::super::writer_fence::State::Serving
        );
    }

    #[test]
    fn runtime_ha_mismatches_refuse_before_uploads() {
        for field in [
            "account",
            "container",
            "coordination_container",
            "prefix",
            "endpoint",
        ] {
            let (env, _) = setup_ha();
            let h = Handle::new(&env.service);
            let mut changed = serde_json::to_value(archiving()).unwrap();
            changed["target"][field] = json!(match field {
                "prefix" => "other/",
                "endpoint" => "https://vlitebackup.blob.core.windows.net",
                _ => "other",
            });
            let changed: Policy = serde_json::from_value(changed).unwrap();
            assert_eq!(
                code(env.runtime.configure(changed.clone(), &h, BASE)),
                "writer_authority_target_mismatch"
            );
            // Simulate a persisted policy from before authority enrollment.
            env.runtime
                .update(|loaded| loaded.policy = Some(changed))
                .unwrap();
            let before = (env.meta.names(), env.data.names());
            assert_eq!(
                code(env.runtime.run_now(&h)),
                "writer_authority_target_mismatch"
            );
            assert_eq!(
                code(env.runtime.archive_now(&h)),
                "writer_authority_target_mismatch"
            );
            assert_eq!((env.meta.names(), env.data.names()), before);
        }

        let (env, _) = setup_ha();
        let h = Handle::new(&env.service);
        env.runtime.state.lock().unwrap().installation = Some("fedcba9876543210".into());
        let before = (env.meta.names(), env.data.names());
        assert_eq!(
            code(env.runtime.configure(archiving(), &h, BASE)),
            "writer_authority_installation_mismatch"
        );
        assert_eq!(
            code(env.runtime.run_now(&h)),
            "writer_authority_installation_mismatch"
        );
        assert_eq!(
            code(env.runtime.archive_now(&h)),
            "writer_authority_installation_mismatch"
        );
        assert_eq!((env.meta.names(), env.data.names()), before);
    }

    #[test]
    fn installation_seeding_is_durable_idempotent_and_preserved_by_configure() {
        let env = setup();
        let id = "0123456789abcdef";
        assert_eq!(
            code(env.runtime.seed_installation("invalid")),
            "archive_policy_invalid"
        );
        env.runtime.seed_installation(id).unwrap();
        env.runtime.seed_installation(id).unwrap();
        assert_eq!(
            code(env.runtime.seed_installation("fedcba9876543210")),
            "writer_authority_installation_mismatch"
        );
        assert_eq!(reopen(&env).view().unwrap()["installation_id"], id);
        let h = Handle::new(&env.service);
        env.runtime.configure(policy(json!({})), &h, BASE).unwrap();
        assert_eq!(env.runtime.view().unwrap()["installation_id"], id);
        assert_eq!(reopen(&env).view().unwrap()["installation_id"], id);
    }

    #[tokio::test]
    async fn private_startup_runtime_does_not_enable_rest_policy_updates() {
        let env = setup();
        assert!(env.service.admin.directory.is_none());
        assert!(env.service.admin.cloud.set(env.runtime.clone()).is_ok());
        let result = configure(State(env.service.clone()), Ok(Json(archiving()))).await;
        assert_eq!(code(result), "admin_directory_disabled");
        assert!(env.runtime.view().unwrap()["policy"].is_null());
    }

    #[test]
    fn initial_base_runs_only_without_a_published_set_and_records_failure() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        let mut refused = h.clone();
        refused.key = Some(crate::EncryptionKey::from_bytes([7; 32]));
        env.runtime.initial_base(&refused);
        assert_eq!(status(&env.runtime)["published"], 0);
        assert!(status(&env.runtime)["last_error"]["code"].is_string());
        assert!(reopen(&env).view().unwrap()["status"]["last_error"]["code"].is_string());
        env.runtime.initial_base(&h);
        assert_eq!(status(&env.runtime)["published"], 1);
        env.runtime.initial_base(&h);
        assert_eq!(status(&env.runtime)["published"], 1);
    }

    #[tokio::test]
    async fn a_maintenance_restart_publishes_a_fresh_base_from_retained_admin_policy() {
        let (env, store) = setup_ha();
        let h = Handle::new(&env.service);
        let mut policy = archiving();
        policy.interval_secs = 604_800;
        env.runtime.configure(policy, &h, now()).unwrap();
        env.runtime.run_now(&h).unwrap();
        let first = store.read().unwrap().record.head.unwrap();
        assert!(env.runtime.shutdown(Duration::from_secs(1)));
        let admin_directory = env.root.join("admin");
        std::fs::create_dir(&admin_directory).unwrap();
        std::fs::rename(
            env.root.join("cloud-backup"),
            admin_directory.join("cloud-backup"),
        )
        .unwrap();
        let persisted = Arc::new(
            Runtime::open_with(
                admin_directory.join("cloud-backup"),
                connector(&env.meta, &env.data),
            )
            .unwrap(),
        );
        let options = admin::ServerOptions {
            admin_directory: Some(admin_directory),
            database_path: Some(env.root.join("live.vlite")),
            ..Default::default()
        };
        let control = admin::load_control(&options).unwrap();
        assert!(control.cloud.set(persisted.clone()).is_ok());
        let (service, _router) =
            admin::configured_service(env.service.clone(), options, Some(control)).unwrap();
        assert!(service.admin.directory.is_some());
        service.initialize_archive_base().await;
        assert_eq!(status(&persisted)["published"], 1);
        service.writer_fence.require_fresh_base();
        put(&env, 5..=5);
        service.initialize_archive_base().await;
        assert_eq!(status(&persisted)["published"], 2);
        let fresh = store.read().unwrap().record.head.unwrap();
        assert_ne!(fresh.set_id, first.set_id);
        assert_eq!(fresh.sequence, 5);
    }

    #[test]
    fn initial_base_preserves_persisted_policy_opt_outs_after_maintenance() {
        for policy in [
            None,
            Some(policy(json!({"enabled":false,"archive":{"enabled":true}}))),
            Some(policy(json!({"enabled":true}))),
            Some(policy(json!({"enabled":true,"archive":{"enabled":false}}))),
        ] {
            let (env, store) = setup_ha();
            let h = Handle::new(&env.service);
            env.runtime.run_now(&h).unwrap();
            let first = store.read().unwrap().record.head.unwrap();
            if let Some(policy) = policy {
                env.runtime.configure(policy, &h, BASE).unwrap();
            } else {
                env.runtime.update(|loaded| loaded.policy = None).unwrap();
            }
            assert!(env.runtime.shutdown(Duration::from_secs(1)));
            let persisted = reopen(&env);
            env.service.writer_fence.require_fresh_base();
            put(&env, 5..=5);
            let before = status(&persisted);
            persisted.initial_base(&h);
            assert_eq!(status(&persisted), before);
            assert_eq!(store.read().unwrap().record.head.unwrap(), first);
        }
    }

    #[test]
    fn runtime_ha_transfer_during_upload_never_advances_the_head() {
        for archive in [false, true] {
            let (env, store) = setup_ha();
            let h = Handle::new(&env.service);
            env.runtime.run_now(&h).unwrap();
            put(&env, 5..=5);
            let previous = store.read().unwrap().record.head;
            let transfer = super::super::authority::AuthorityStore::new(
                env.meta.clone(),
                "vlite/prod/".into(),
            );
            env.data.hook(Op::Put, "/objects/", move || {
                let observed = transfer.read().unwrap();
                transfer
                    .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
                    .unwrap();
            });
            let result = if archive {
                env.runtime.archive_now(&h)
            } else {
                env.runtime.run_now(&h)
            };
            assert_eq!(code(result), "writer_authority_unavailable");
            let transferred = store.read().unwrap();
            assert_eq!(transferred.record.base, previous);
            assert!(transferred.record.head.is_none());
            assert_eq!(
                env.service.writer_fence.state(),
                super::super::writer_fence::State::Fenced
            );
            assert!(*env.service.writer_stop_signal().unwrap().borrow());
            assert!(
                !env.data
                    .names()
                    .iter()
                    .any(|key| key.ends_with("/archive.json"))
            );
        }
    }

    #[test]
    fn runtime_ha_disabled_keeps_legacy_manifest_bytes_and_never_reads_authority() {
        let env = setup();
        let h = Handle::new(&env.service);
        assert!(h.writer_fence.authority().is_none());
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        let authority_key = "vlite/prod/authority.json";
        env.meta.set_raw(authority_key, b"not an authority record");
        env.meta.hook(Op::Get, authority_key, || {
            panic!("legacy publication consulted authority")
        });
        let (policy, installation) = env.runtime.configured().unwrap();
        let admitted = Admitted {
            policy,
            revision: Some(BASE),
        };
        let capture = admitted.capture().unwrap();
        let staged = {
            let mut owner = env.service.database.write().unwrap();
            ops::snapshot(owner.as_mut().unwrap(), &env.runtime.staging())
                .unwrap()
                .1
        };
        let verification = maintenance::verify(staged.path()).unwrap();
        let detail = maintenance::inspect_detail(staged.path()).unwrap();
        let database = Upload::file(cloud::ROLE_DATABASE, staged.path().to_path_buf()).unwrap();
        let admin = h.admin.upgrade().unwrap();
        let configuration = recovery_bundle::capture(&admin, &h.webhooks, BASE).unwrap();
        let bundle = recovery_bundle::bundle(
            configuration,
            &installation,
            detail.lineage,
            &database.sha256,
            capture.clone(),
            None,
            BASE,
        );
        let uploads = [
            database,
            Upload::bytes(
                cloud::ROLE_BUNDLE,
                serde_json::to_vec_pretty(&bundle).unwrap(),
            ),
        ];
        let (_, record, _) = env
            .runtime
            .publish(&h, &admitted, &installation, None, BASE)
            .unwrap();
        let expected = Manifest::new(
            &record.set_id,
            &installation,
            BASE,
            &verification,
            &detail,
            &uploads,
            capture,
        );
        assert_eq!(
            env.data
                .raw(&format!("vlite/prod/sets/{}/manifest.json", record.set_id))
                .unwrap(),
            serde_json::to_vec_pretty(&expected).unwrap()
        );
        env.runtime
            .update(|loaded| loaded.status.last_set = Some(record.set_id.clone()))
            .unwrap();
        put(&env, 5..=5);
        assert_eq!(
            env.runtime.archive_now(&h).unwrap()["checkpoint"]["sequence"],
            5
        );
        assert!(archive_index(&env, &record.set_id).is_some());
        assert_eq!(
            env.meta.raw(authority_key).unwrap(),
            b"not an authority record"
        );
    }

    #[test]
    fn archive_policy_is_opt_in_bounded_and_leaves_snapshot_policies_unchanged() {
        let plain = policy(json!({"enabled":true}));
        let value = serde_json::to_value(&plain).unwrap();
        // Absent, the field is not serialized: the snapshot-only policy and
        // its capture hash are byte-for-byte what they were.
        assert!(value.get("archive").is_none(), "{value}");
        assert_eq!(plain.archive_interval_ms(), None);
        let off = policy(json!({"enabled":true,"archive":{"enabled":false}}));
        assert_eq!(off.archive_interval_ms(), None);
        let on = policy(json!({"enabled":true,"archive":{"enabled":true}}));
        on.validate().unwrap();
        assert_eq!(on.archive_interval_ms(), Some(300_000));
        // Archiving follows the snapshot schedule's switch.
        assert_eq!(
            policy(json!({"archive":{"enabled":true}})).archive_interval_ms(),
            None
        );
        for bad in [0, 59, 86_401] {
            let p = policy(json!({"archive":{"enabled":true,"interval_secs":bad}}));
            assert!(p.validate().is_err(), "{bad}");
        }
        // No time target or other knob can be smuggled into the policy.
        for extra in [json!({"target_time":1}), json!({"retain_days":1})] {
            let mut archive = json!({"enabled":true});
            archive
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let value = json!({"target":target(),"archive":archive});
            assert!(serde_json::from_value::<Policy>(value).is_err(), "{extra}");
        }
    }

    #[test]
    fn archive_checkpoints_continue_the_latest_published_snapshot() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime
            .configure(policy(json!({"enabled":true,"drill_every":0})), &h, BASE)
            .unwrap();
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_archive_disabled");
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_baseline_missing");
        env.runtime.run_now(&h).unwrap();
        let baseline = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();

        // Nothing committed since the snapshot: no checkpoint, no write.
        let objects = env.data.names();
        let idle = env.runtime.archive_now(&h).unwrap();
        assert!(idle["checkpoint"].is_null(), "{idle}");
        assert_eq!(
            (idle["checkpoints"].clone(), idle["sequence"].clone()),
            (json!(0), json!(4))
        );
        assert_eq!(env.data.names(), objects, "an idle run writes nothing");
        assert!(archive_index(&env, &baseline).is_none());

        put(&env, 5..=6);
        let first = env.runtime.archive_now(&h).unwrap();
        assert_eq!(first["set_id"], baseline.as_str());
        assert_eq!(first["checkpoint"]["base_sequence"], 4);
        assert_eq!(first["checkpoint"]["sequence"], 6);
        assert_eq!(first["checkpoints"], 1);
        put(&env, 7..=7);
        let second = env.runtime.archive_now(&h).unwrap();
        assert_eq!(second["checkpoint"]["base_sequence"], 6);
        assert_eq!(second["checkpoint"]["sequence"], 7);
        assert_eq!(second["checkpoints"], 2);
        let index = archive_index(&env, &baseline).unwrap();
        assert_eq!(index["checkpoints"].as_array().unwrap().len(), 2);
        assert_eq!(index["baseline_sequence"], 4);
        // Two objects (segment and bundle) per checkpoint, plus the index,
        // all inside the baseline's set directory.
        let added: Vec<_> = env
            .data
            .names()
            .into_iter()
            .filter(|n| !objects.contains(n))
            .collect();
        assert_eq!(added.len(), 5, "{added:?}");
        let dir = format!("vlite/prod/sets/{baseline}/");
        assert!(added.iter().all(|n| n.starts_with(&dir)), "{added:?}");

        let s = status(&env.runtime);
        let a = &s["archive"];
        assert_eq!(
            (
                a["runs"].clone(),
                a["failures"].clone(),
                a["checkpoints"].clone()
            ),
            (json!(5), json!(2), json!(2)),
            "{a}"
        );
        assert_eq!(a["baseline_set"], baseline.as_str());
        assert_eq!(a["baseline_checkpoints"], 2);
        assert_eq!(a["last_checkpoint_sequence"], 7);
        assert!(a["last_error"].is_null(), "{a}");
        // Snapshot counters never see archive runs.
        assert_eq!(
            (
                s["runs"].clone(),
                s["published"].clone(),
                s["failures"].clone()
            ),
            (json!(1), json!(1), json!(0)),
            "{s}"
        );
        assert_eq!(status(&reopen(&env))["archive"], s["archive"], "durable");

        // A new snapshot is a new baseline with its own chain.
        env.runtime.run_now(&h).unwrap();
        let next = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_ne!(next, baseline);
        assert!(env.runtime.archive_now(&h).unwrap()["checkpoint"].is_null());
        let next_status = status(&env.runtime)["archive"].clone();
        assert_eq!(next_status["baseline_set"], next.as_str());
        assert_eq!(next_status["baseline_checkpoints"], 0);
        assert!(next_status["last_checkpoint_sequence"].is_null());
        assert!(next_status["last_checkpoint_unix_ms"].is_null());

        put(&env, 8..=8);
        let third = env.runtime.archive_now(&h).unwrap();
        assert_eq!(third["set_id"], next.as_str());
        assert_eq!(third["checkpoint"]["base_sequence"], 7);
        assert_eq!(third["checkpoints"], 1);
        assert_eq!(
            archive_index(&env, &baseline).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // A policy change after the baseline pauses archiving: a segment is
        // never paired with a configuration captured under another policy.
        let changed = policy(json!({"enabled":true,"drill_every":0,"keep_sets":5,
            "archive":{"enabled":true,"interval_secs":60}}));
        env.runtime.configure(changed, &h, BASE).unwrap();
        put(&env, 9..=9);
        let before = env.data.names();
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_policy_changed");
        assert_eq!(env.data.names(), before);
        env.runtime.run_now(&h).unwrap();
        assert!(env.runtime.archive_now(&h).unwrap()["checkpoint"].is_null());
    }

    #[test]
    fn the_scheduler_claims_an_archive_only_when_no_snapshot_is_due() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        assert!(!env.runtime.claim_due_at(BASE + 59_999));
        assert!(env.runtime.claim_due_at(BASE + 60_000));
        assert!(env.runtime.archive_claim.load(Ordering::Acquire));
        // The claim excludes every writing operation, as a snapshot's does.
        assert_eq!(code(env.runtime.run_now(&h)), "cloud_backup_busy");
        assert_eq!(code(env.runtime.archive_now(&h)), "cloud_backup_busy");
        env.runtime.archive_claim.store(false, Ordering::Release);
        env.runtime.busy.store(false, Ordering::Release);
        // A due snapshot has priority over a due archive.
        assert!(env.runtime.claim_due_at(BASE + 3_600_000));
        assert!(!env.runtime.archive_claim.load(Ordering::Acquire));
        env.runtime.busy.store(false, Ordering::Release);
        // The claimed archive runs on the scheduler thread and records only
        // archive status.
        assert!(env.runtime.claim_due_at(BASE + 3_660_000));
        assert!(env.runtime.archive_claim.load(Ordering::Acquire));
        env.runtime.start_claimed(h.clone());
        let deadline = Instant::now() + Duration::from_secs(30);
        while env.runtime.busy.load(Ordering::Acquire) {
            assert!(
                Instant::now() < deadline,
                "the claimed archive never finished"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(env.runtime.shutdown(Duration::from_secs(30)));
        assert!(!env.runtime.archive_claim.load(Ordering::Acquire));
        let s = status(&env.runtime);
        assert_eq!(s["archive"]["runs"], 1, "{s}");
        assert_eq!(s["archive"]["last_error"]["code"], "pitr_baseline_missing");
        assert_eq!(
            (s["runs"].clone(), s["failures"].clone()),
            (json!(0), json!(0)),
            "{s}"
        );
        // Without archiving, nothing but snapshots is ever claimed.
        let plain = setup();
        let h = Handle::new(&plain.service);
        plain
            .runtime
            .configure(policy(json!({"enabled":true})), &h, BASE)
            .unwrap();
        assert!(!plain.runtime.claim_due_at(BASE + 299_999));
        assert!(!plain.runtime.archive_claim.load(Ordering::Acquire));
    }

    #[test]
    fn an_ambiguous_index_commit_is_settled_and_a_lost_one_retried() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        env.runtime.run_now(&h).unwrap();
        let set = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();
        put(&env, 5..=5);
        // Applied, then reported unknown: confirmed by reading it back.
        env.data.fault(Op::Put, "archive.json", Fault::After, 0, 1);
        assert_eq!(
            env.runtime.archive_now(&h).unwrap()["checkpoint"]["sequence"],
            5
        );
        // Not applied and unknown: refused, and the next run cuts again.
        put(&env, 6..=6);
        env.data.fault(Op::Put, "archive.json", Fault::Before, 0, 1);
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_archive_conflict");
        assert_eq!(
            archive_index(&env, &set).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let retried = env.runtime.archive_now(&h).unwrap();
        assert_eq!(retried["checkpoint"]["base_sequence"], 5);
        assert_eq!(retried["checkpoint"]["sequence"], 6);
        // A definite segment upload failure leaves the index untouched.
        put(&env, 7..=7);
        env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
        assert!(env.runtime.archive_now(&h).is_err());
        assert_eq!(
            archive_index(&env, &set).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            env.runtime.archive_now(&h).unwrap()["checkpoint"]["sequence"],
            7
        );
    }

    #[test]
    fn an_idle_run_reports_a_checkpoint_whose_commit_was_unconfirmed() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        env.runtime.run_now(&h).unwrap();
        let set = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();
        put(&env, 5..=5);
        // The index commit is applied but reported unknown, and the
        // confirming read fails too: the run cannot claim the checkpoint.
        let data = env.data.clone();
        env.data.hook(Op::Put, "archive.json", move || {
            data.fault(Op::Get, "archive.json", Fault::Before, 0, 1);
        });
        env.data.fault(Op::Put, "archive.json", Fault::After, 0, 1);
        assert!(env.runtime.archive_now(&h).is_err());
        let index = archive_index(&env, &set).unwrap();
        assert_eq!(index["checkpoints"].as_array().unwrap().len(), 1);
        assert!(status(&env.runtime)["archive"]["last_checkpoint_sequence"].is_null());

        // The next run finds nothing new, but the committed tip is the
        // recovery point and status must say so.
        let idle = env.runtime.archive_now(&h).unwrap();
        assert!(idle["checkpoint"].is_null(), "{idle}");
        assert_eq!(idle["tip"]["sequence"], 5, "{idle}");
        let a = status(&env.runtime)["archive"].clone();
        assert_eq!(a["last_checkpoint_sequence"], 5, "{a}");
        assert_eq!(
            a["last_checkpoint_unix_ms"], index["checkpoints"][0]["captured_unix_ms"],
            "{a}"
        );
        assert_eq!(a["baseline_checkpoints"], 1, "{a}");
        assert!(a["last_error"].is_null(), "{a}");
    }

    #[test]
    fn a_compacted_or_replaced_live_database_stops_the_chain() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        env.runtime.run_now(&h).unwrap();
        let set = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();
        put(&env, 5..=5);
        env.runtime.archive_now(&h).unwrap();
        put(&env, 6..=6);

        // Offline compaction writes a new lineage whose sequences restart:
        // the commits after the last checkpoint are no longer the chain's.
        let compacted = env.root.join("compacted.vlite");
        let live = env.service.database.write().unwrap().take().unwrap();
        live.close().unwrap();
        crate::maintenance::compact(env.root.join("live.vlite"), &compacted).unwrap();
        let reopened = Database::open(&compacted).unwrap();
        drop(env.service.database.write().unwrap().replace(reopened));
        let before = env.data.names();
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_source_diverged");
        assert_eq!(env.data.names(), before);

        // Another database (another lineage) never continues the chain.
        let mut other = Database::create(env.root.join("other.vlite"), 3).unwrap();
        for id in 1..=8u64 {
            other.put(id, &[1.0, 2.0, 3.0], b"x").unwrap();
        }
        drop(env.service.database.write().unwrap().replace(other));
        assert_eq!(code(env.runtime.archive_now(&h)), "pitr_source_diverged");
        assert_eq!(env.data.names(), before);
        assert_eq!(
            archive_index(&env, &set).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let s = status(&env.runtime);
        assert_eq!(s["archive"]["last_error"]["code"], "pitr_source_diverged");
        assert_eq!(s["archive"]["last_checkpoint_sequence"], 5);
    }

    #[test]
    fn a_history_floor_past_the_last_checkpoint_stops_the_chain() {
        let env = setup();
        let h = Handle::new(&env.service);
        env.runtime.configure(archiving(), &h, BASE).unwrap();
        env.runtime.run_now(&h).unwrap();
        let set = status(&env.runtime)["last_set"]
            .as_str()
            .unwrap()
            .to_owned();
        put(&env, 5..=5);
        env.runtime.archive_now(&h).unwrap();
        put(&env, 6..=6);

        // Same lineage, but the log now starts at a checkpoint image at 6:
        // the commits after the last archived checkpoint (5) are gone.
        let live = env.service.database.write().unwrap().take().unwrap();
        let lineage = live.lineage().unwrap();
        live.close().unwrap();
        let loaded = crate::format::load_with(
            &mut std::fs::File::open(env.root.join("live.vlite")).unwrap(),
            None,
        )
        .unwrap();
        let image = env.root.join("history.vlite");
        let mut output = std::fs::File::create_new(&image).unwrap();
        crate::maintenance::write_v5_image(
            &mut output,
            &loaded,
            lineage,
            None,
            None,
            None,
            loaded.flags & crate::format::FLAG_GRAPH,
            loaded.sequence,
        )
        .unwrap();
        drop(output);
        let reopened = Database::open(&image).unwrap();
        assert_eq!(reopened.lineage(), Some(lineage));
        drop(env.service.database.write().unwrap().replace(reopened));

        let before = env.data.names();
        assert_eq!(
            code(env.runtime.archive_now(&h)),
            "pitr_history_floor_advanced"
        );
        assert_eq!(env.data.names(), before);
        assert_eq!(
            archive_index(&env, &set).unwrap()["checkpoints"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let s = status(&env.runtime);
        assert_eq!(
            s["archive"]["last_error"]["code"],
            "pitr_history_floor_advanced"
        );
        assert_eq!(s["archive"]["last_checkpoint_sequence"], 5);

        // The next snapshot is a new baseline, and archiving resumes after it.
        env.runtime.run_now(&h).unwrap();
        put(&env, 7..=7);
        assert_eq!(
            env.runtime.archive_now(&h).unwrap()["checkpoint"]["sequence"],
            7
        );
    }

    /// MEAS-003 (ITEM-033): an opt-in, local-fake measurement of the HA
    /// archive loss window under deterministic injected archive storage
    /// faults, and after recovery. Acknowledged writes are observed
    /// independently and compared with what the published authority head
    /// actually restores and with the real failover loss report.
    mod meas003 {
        use super::*;
        use crate::server::{
            authority::{AuthorityStore, HeadRef},
            failover::{FailoverAck, Loss, WriterObservation, build_report, execute},
            writer_fence::State as FenceState,
        };
        use std::collections::BTreeSet;

        const OPT_IN: &str = "VLITE_MEAS003";
        const COMMITS: &str = "VLITE_MEAS003_COMMITS";
        const ROUNDS: &str = "VLITE_MEAS003_ROUNDS";
        const AUTHORITY: &str = "vlite/prod/authority.json";

        fn opt_in(var: impl Fn(&str) -> Option<String>) -> Result<(), String> {
            if var(OPT_IN).as_deref() == Some("1") {
                Ok(())
            } else {
                Err(format!("MEAS-003 probe is opt-in; set {OPT_IN}=1"))
            }
        }

        fn bounded(
            var: &impl Fn(&str) -> Option<String>,
            name: &str,
            default: u64,
            min: u64,
            max: u64,
        ) -> Result<u64, String> {
            let Some(raw) = var(name) else {
                return Ok(default);
            };
            raw.trim()
                .parse()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .ok_or_else(|| format!("{name} must be an integer in {min}..={max}"))
        }

        /// Deterministic archive storage faults, each consumed entirely by
        /// the next archive attempt so that recovery runs without faults.
        #[derive(Clone, Copy)]
        enum Scenario {
            SegmentPutRefused,
            IndexPutUnknown,
            HeadCasNotApplied,
            HeadCasAppliedUnconfirmed,
        }

        impl Scenario {
            const ALL: [Self; 4] = [
                Self::SegmentPutRefused,
                Self::IndexPutUnknown,
                Self::HeadCasNotApplied,
                Self::HeadCasAppliedUnconfirmed,
            ];

            fn name(self) -> &'static str {
                match self {
                    Self::SegmentPutRefused => "segment_put_refused",
                    Self::IndexPutUnknown => "index_put_unknown",
                    Self::HeadCasNotApplied => "head_cas_not_applied",
                    Self::HeadCasAppliedUnconfirmed => "head_cas_applied_unconfirmed",
                }
            }

            fn arm(self, env: &Env) {
                match self {
                    // The segment is the first object upload; a refusal is definite.
                    Self::SegmentPutRefused => {
                        env.data.fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
                    }
                    // The index is the third upload. An unknown, absent create
                    // is retried once, so both attempts are lost.
                    Self::IndexPutUnknown => {
                        env.data.fault(Op::Put, "/objects/", Fault::Before, 2, 2);
                    }
                    // The head compare-and-swap is not applied.
                    Self::HeadCasNotApplied => {
                        env.meta.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1);
                    }
                    // The head compare-and-swap is applied, but both its
                    // result and the readback that would confirm it are lost.
                    Self::HeadCasAppliedUnconfirmed => {
                        env.meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
                        let meta = env.meta.clone();
                        env.meta.hook(Op::Put, AUTHORITY, move || {
                            meta.fault(Op::Get, AUTHORITY, Fault::Before, 0, 1);
                        });
                    }
                }
            }
        }

        fn api(error: ApiError) -> String {
            error.code.to_owned()
        }

        fn live_sequence(env: &Env) -> u64 {
            let guard = env.service.database.read().unwrap();
            guard.as_ref().unwrap().feed_cursor().unwrap().sequence
        }

        /// One put per id, acknowledged as the HA gateway does: admit,
        /// verify before commit, commit, verify before acknowledging.
        fn acknowledge(
            env: &Env,
            ids: std::ops::RangeInclusive<u64>,
            acknowledged: &mut BTreeSet<u64>,
        ) -> Result<(), String> {
            let fence = &env.service.writer_fence;
            for id in ids {
                fence.admit_mutation().map_err(api)?;
                fence.verify_before_commit().map_err(api)?;
                put(env, id..=id);
                fence.verify_before_ack().map_err(api)?;
                acknowledged.insert(id);
            }
            Ok(())
        }

        /// Restores `head` as a successor does (pin, fetch and verify, then
        /// replay the archive) and returns its sequence and how many
        /// acknowledged writes it lacks.
        fn restore(
            env: &Env,
            head: &HeadRef,
            acknowledged: &BTreeSet<u64>,
        ) -> Result<(u64, u64), String> {
            let sets = Sets::new(
                env.meta.clone(),
                env.data.clone(),
                false,
                "vlite/prod/".into(),
            );
            let dir = tempfile::tempdir().map_err(|error| error.kind().to_string())?;
            let pin = sets
                .pin(
                    &head.set_id,
                    "meas003 restore",
                    cloud::PinKind::Operation,
                    now(),
                )
                .map_err(api)?;
            let restored = (|| {
                let fetched = sets.fetch(&head.set_id, &pin.id, dir.path()).map_err(api)?;
                sets.restore_ha_head(&fetched, dir.path(), head)
                    .map_err(api)?;
                let db = Database::open_read_only(&fetched.database)
                    .map_err(|_| "restored_database_unreadable".to_owned())?;
                let sequence = db
                    .feed_cursor()
                    .map_err(|_| "restored_cursor_unreadable".to_owned())?
                    .sequence;
                let mut missing = 0;
                for id in acknowledged {
                    let found = db
                        .get(*id)
                        .map_err(|_| "restored_record_unreadable".to_owned())?;
                    missing += u64::from(found.is_none());
                }
                Ok((sequence, missing))
            })();
            sets.release(&head.set_id, &pin.id, now()).map_err(api)?;
            restored
        }

        struct Step {
            scenario: Scenario,
            phase: &'static str,
            outcome: Result<(), String>,
            /// Expected outcome success, authority position and lost writes.
            ok: bool,
            published: u64,
            lost: u64,
            /// The loss of the report an operator acknowledged, if any.
            acked: Option<Loss>,
        }

        /// Compares the independently observed loss (acknowledged writes
        /// missing from the restored authority position) with the real
        /// failover loss report. Only codes and positions are emitted.
        fn measure(
            env: &Env,
            store: &AuthorityStore,
            acknowledged: &BTreeSet<u64>,
            step: Step,
        ) -> Result<Value, String> {
            let observed = live_sequence(env);
            let record = store.read().map_err(|error| api(error.into()))?.record;
            let (slot, archived) = match (&record.head, &record.base) {
                (Some(head), _) => ("head", head.clone()),
                (None, Some(base)) => ("base", base.clone()),
                (None, None) => return Err(format!("{}: no authority position", step.phase)),
            };
            let restored = restore(env, &archived, acknowledged);
            let status = env.runtime.archive_progress().map_err(api)?;
            let report = |sequence: Option<u64>| {
                let observation = sequence.map(|sequence| WriterObservation {
                    sequence,
                    observed_unix_ms: now(),
                });
                build_report(store, status.as_ref(), observation)
                    .map_err(|error| error.code().to_owned())
            };
            let known = report(Some(observed))?;
            let blind = report(None)?.loss;
            let stale = report(archived.sequence.checked_sub(1))?.loss;
            // Without a readable authority record there is no report at all.
            env.meta.fault(Op::Get, AUTHORITY, Fault::Before, 0, 1);
            let unreadable = report(Some(observed)).err();
            let lost = restored.as_ref().ok().map(|(_, lost)| *lost);
            let agrees = restored
                .as_ref()
                .is_ok_and(|(sequence, _)| *sequence == archived.sequence)
                && lost.is_some_and(|lost| {
                    observed.checked_sub(archived.sequence) == Some(lost)
                        && known.loss == Loss::Known { commits: lost }
                        && step.acked.is_none_or(|acked| acked == known.loss)
                });
            let unknown = blind == Loss::Unknown && stale == Loss::Unknown && unreadable.is_some();
            let fence = env.service.writer_fence.state();
            let expected = step.outcome.is_ok() == step.ok
                && archived.sequence == step.published
                && lost == Some(step.lost)
                && (slot == "base") == step.acked.is_some()
                && (fence == FenceState::Serving) == step.acked.is_none();
            let checkpoint = status.as_ref().and_then(|s| s.last_checkpoint_sequence);
            let mut row = json!({
                "scope": "local-fake",
                "scenario": step.scenario.name(),
                "phase": step.phase,
                "outcome": step.outcome.as_ref().err().map_or("ok", String::as_str),
                "fence": format!("{fence:?}"),
                "acknowledged_sequence": observed,
                "acknowledged_writes": acknowledged.len(),
                "published_slot": slot,
                "published_sequence": archived.sequence,
                "restored_sequence": restored.as_ref().ok().map(|(sequence, _)| *sequence),
                "restore_error": restored.as_ref().err(),
                "missing_acknowledged_writes": lost,
                "report_loss": known.loss,
                "acknowledged_report_loss": step.acked,
                "report_unpublished_commits":
                    known.archive_status.as_ref().and_then(|s| s.unpublished_commits),
                "status_last_checkpoint_sequence": checkpoint,
                "status_failures": status.as_ref().map_or(0, |s| s.failures),
                "status_last_error_code":
                    status.as_ref().and_then(|s| s.last_error.as_ref()).map(|e| &e.code),
                "status_only_loss_estimate":
                    checkpoint.and_then(|checkpoint| observed.checked_sub(checkpoint)),
                "loss_without_observation": blind,
                "loss_with_stale_observation": stale,
                "report_when_authority_unreadable": unreadable,
                "report_matches_observed": agrees,
                "unknown_preserved": unknown,
                "expected": expected,
            });
            let text = row.to_string();
            let redacted = [
                archived.set_id.as_str(),
                record.revision.as_str(),
                record.lineage.as_str(),
                known.report_id.as_str(),
            ]
            .into_iter()
            .chain(record.writer_id.as_deref())
            .all(|secret| !text.contains(secret));
            let pass = agrees && unknown && expected && redacted;
            row["redacted"] = json!(redacted);
            row["verdict"] = json!(if pass { "pass" } else { "fail" });
            Ok(row)
        }

        /// A fresh HA writer: baseline at 4 and one archived checkpoint at
        /// 5, then `commits` acknowledged writes and a faulted archive
        /// attempt, one more write and a fault-free archive (recovery), and
        /// finally one unarchived write followed by an acknowledged failover.
        fn trial(scenario: Scenario, commits: u64) -> Result<Vec<Value>, String> {
            let (env, store) = setup_ha();
            let h = Handle::new(&env.service);
            let mut acknowledged: BTreeSet<u64> = (1..=4).collect();
            env.runtime.run_now(&h).map_err(api)?;
            acknowledge(&env, 5..=5, &mut acknowledged)?;
            env.runtime.archive_now(&h).map_err(api)?;
            let last = 5 + commits;
            let mut rows = Vec::new();

            acknowledge(&env, 6..=last, &mut acknowledged)?;
            scenario.arm(&env);
            let outcome = env.runtime.archive_now(&h).map(drop).map_err(api);
            let advanced = matches!(scenario, Scenario::HeadCasAppliedUnconfirmed);
            let step = Step {
                scenario,
                phase: "fault",
                outcome,
                ok: false,
                published: if advanced { last } else { 5 },
                lost: if advanced { 0 } else { commits },
                acked: None,
            };
            rows.push(measure(&env, &store, &acknowledged, step)?);

            acknowledge(&env, last + 1..=last + 1, &mut acknowledged)?;
            let outcome = env.runtime.archive_now(&h).map(drop).map_err(api);
            let step = Step {
                scenario,
                phase: "recovered",
                outcome,
                ok: true,
                published: last + 1,
                lost: 0,
                acked: None,
            };
            rows.push(measure(&env, &store, &acknowledged, step)?);

            acknowledge(&env, last + 2..=last + 2, &mut acknowledged)?;
            let status = env.runtime.archive_progress().map_err(api)?;
            let observation = WriterObservation {
                sequence: live_sequence(&env),
                observed_unix_ms: now(),
            };
            let report = build_report(&store, status.as_ref(), Some(observation))
                .map_err(|error| error.code().to_owned())?;
            let ack = FailoverAck {
                report_id: report.report_id.clone(),
                expected_epoch: report.epoch,
                expected_revision: report.revision.clone(),
                old_replicas: 0,
            };
            let outcome = execute(&store, &report, &ack)
                .map(drop)
                .map_err(|error| error.code().to_owned());
            // The old writer may no longer acknowledge anything.
            if acknowledge(&env, last + 3..=last + 3, &mut acknowledged).is_ok() {
                return Err("the old writer acknowledged a write after failover".into());
            }
            let step = Step {
                scenario,
                phase: "failover",
                outcome,
                ok: true,
                published: last + 1,
                lost: 1,
                acked: Some(report.loss),
            };
            rows.push(measure(&env, &store, &acknowledged, step)?);
            Ok(rows)
        }

        #[test]
        fn meas003_requires_opt_in_and_bounded_settings() {
            let unset = |_: &str| None;
            let set = |value: &'static str| move |_: &str| Some(value.to_owned());
            assert!(opt_in(unset).is_err());
            assert!(opt_in(set("true")).is_err());
            assert!(opt_in(set("0")).is_err());
            assert!(opt_in(set("1")).is_ok());
            assert_eq!(bounded(&unset, COMMITS, 3, 1, 64), Ok(3));
            assert_eq!(bounded(&set("64"), COMMITS, 3, 1, 64), Ok(64));
            for bad in ["0", "65", "-1", "x", ""] {
                assert!(bounded(&set(bad), COMMITS, 3, 1, 64).is_err(), "{bad}");
            }
        }

        #[test]
        #[ignore = "MEAS-003 probe; requires VLITE_MEAS003=1"]
        fn meas003_archive_fault_loss_window_probe() -> Result<(), String> {
            let var = |name: &str| std::env::var(name).ok();
            opt_in(var)?;
            let commits = bounded(&var, COMMITS, 3, 1, 64)?;
            let rounds = bounded(&var, ROUNDS, 2, 1, 8)?;
            let mut all = Vec::new();
            for _ in 0..rounds {
                let mut rows = Vec::new();
                for scenario in Scenario::ALL {
                    rows.extend(trial(scenario, commits)?);
                }
                all.push(rows);
            }
            // Deterministic faults must reproduce the same positions.
            let repeatable = all.windows(2).all(|pair| pair[0] == pair[1]);
            let rows = all.swap_remove(0);
            let failed: Vec<String> = rows
                .iter()
                .filter(|row| row["verdict"] != "pass")
                .map(|row| format!("{}/{}", row["scenario"], row["phase"]))
                .collect();
            for row in &rows {
                println!("MEAS003 {row}");
            }
            println!(
                "MEAS003 {}",
                json!({"scope":"local-fake","summary":{
                    "scenarios":Scenario::ALL.len(),"rows":rows.len(),"failed":failed.len(),
                    "rounds":rounds,"fault_commits":commits,"repeatable":repeatable},
                    "claim":"in-process fake object store with deterministic injected faults; \
                     validates loss reporting against independently observed acknowledged \
                     writes only; not an SLO, production or Azure loss bound"})
            );
            if !repeatable {
                return Err("MEAS-003 rounds disagree".into());
            }
            if !failed.is_empty() {
                return Err(format!("MEAS-003 failed rows: {}", failed.join(", ")));
            }
            Ok(())
        }
    }
}
