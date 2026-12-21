//! Offline maintenance job (`vlite-server maintenance`): the operator- or
//! ACA-job-driven side of the authority maintenance handoff.
//!
//! `freeze` fences the serving writer (E+1, `Frozen`); with every writer
//! replica stopped, `run` compacts the frozen file on the shared volume with
//! the identity-preserving primitive, installs the verified candidate and
//! marks the handoff `Ready`, so exactly one writer startup claims that file
//! (never an archived base) and publishes a fresh base. `abort` reinstalls
//! the original source and hands it off instead; `discard` drops the handoff
//! (the next start restores the archived base, losing unarchived writes);
//! `finalize` removes the preserved original once the handoff was consumed.
//!
//! A journal object beside the authority record (`maintenance/<op>.json`,
//! created and advanced by conditional writes) records the file facts each
//! step relies on, so a rerun after any crash resumes or refuses instead of
//! guessing which file is which.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{WriterAuthority, describe, summary};
use crate::server::{
    authority::{
        AuthorityError, AuthorityStore, MaintenanceOutcome, MaintenanceState, Observed, Planned,
    },
    cloud_backup::{Cond, ObjectStore, StoreError, hash_file, lower_hex, sha_hex},
    cloud_recovery::{complete_file_move, move_file_no_clobber, sync_directory},
    gateway_mode::{flags, utf8},
    tenant_provisioning::{Interlock, InterlockGuard, maintenance_interlock},
};

pub(super) mod measure_image;

const USAGE: &str = "vlite-server maintenance freeze|run|abort|recover-claim|discard|finalize|status --target-file <json> [--shared-key-file <path>] --operation-id <32 lowercase hex> [freeze and recover-claim, both required: --expected-epoch <n> --expected-revision <32 lowercase hex>] [freeze only: --planned-cut encrypted-v1] [run, abort, recover-claim, finalize: --database <path>] [run and recover-claim: --writer-stopped confirmed (required)] [run only: --admin-dir <dir> --work-dir <dir on the database volume> --window HH:MM-HH:MM (UTC)] [run, abort, recover-claim: --encryption-key-file <path>] [discard only: --acknowledge-unarchived-loss discard (required)]; or: vlite-server maintenance scheduled --target-file <json> [--shared-key-file <path>] --database <path> --window HH:MM-HH:MM (UTC) [--planned-cut encrypted-v1] [--admin-dir <dir>] [--work-dir <dir>] [--stop-timeout-seconds <n, default 900>] [--claim-timeout-seconds <n, default 900>] [--min-interval-hours <n, default 20>] [--encryption-key-file <path>]. An encrypted database needs its key for run, abort, recover-claim and scheduled: --encryption-key-file, VLITE_ENCRYPTION_KEY or VLITE_ENCRYPTION_KEY_HEX (exactly one)";
const SCHEDULE_SCHEMA: &str = "vlite.maintenance-schedule/1";
/// Seconds between probes of the remote handoff while a scheduled run waits
/// for the restarted writer's claim, and of a fenced writer's OS lock once
/// it has been held for `PROMPT_FOR`.
const POLL_SECONDS: u64 = 5;
/// A fenced writer usually exits within seconds of its fence and its
/// successor cannot start before the next probe sees it gone, so its local
/// OS lock is probed this often for the first `PROMPT_FOR` of a wait.
const PROMPT_POLL: Duration = Duration::from_millis(250);
const PROMPT_FOR: Duration = Duration::from_secs(10);
const JOURNAL_SCHEMA: &str = "vlite.maintenance-journal/1";
const MAX_JOURNAL_BYTES: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Facts {
    sha256: String,
    bytes: u64,
    sequence: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Frozen,
    Compacting,
    Installing,
    Publishing,
    Ready,
    Aborted,
    Discarded,
    Finalized,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: String,
    operation_id: String,
    step: Step,
    frozen_epoch: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "cut_revision"
    )]
    cut_revision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<Facts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    candidate: Option<Facts>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admin_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    outcome: Option<MaintenanceOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reclaimed_bytes: Option<u64>,
    updated_unix_ms: u64,
}

impl Journal {
    fn check_source(&self, observed: &Observed, source: Option<&Facts>) -> Result<(), String> {
        match (self.cut_revision.as_ref(), observed.record.sealed_cut()) {
            (None, None) => Ok(()),
            (Some(_), Some(cut))
                if cut.operation_id == self.operation_id
                    && observed.record.epoch == self.frozen_epoch
                    && source.is_none_or(|s| {
                        s.sha256 == cut.head.chain_sha256
                            && s.sequence == cut.head.sequence
                            && s.bytes == cut.bytes
                    }) =>
            {
                Ok(())
            }
            _ => Err(fail(
                "maintenance_state_conflict",
                "the source or operation differs from the planned maintenance cut",
            )),
        }
    }

    fn publication(&self) -> Result<(MaintenanceOutcome, &Facts), String> {
        match (self.outcome, &self.source, &self.candidate) {
            (Some(MaintenanceOutcome::Original), Some(source), _) if self.step != Step::Ready => {
                Ok((MaintenanceOutcome::Original, source))
            }
            (Some(MaintenanceOutcome::Compacted), Some(source), Some(candidate))
                if self.step != Step::Aborted && source.sequence == candidate.sequence =>
            {
                Ok((MaintenanceOutcome::Compacted, candidate))
            }
            _ => Err(fail(
                "maintenance_journal_invalid",
                "the handoff needs an outcome and matching file facts",
            )),
        }
    }
}

fn valid_operation(id: &str) -> bool {
    id.len() == 32 && lower_hex(id.as_bytes())
}

fn cut_revision<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let revision = String::deserialize(d)?;
    if !valid_operation(&revision) {
        return Err(serde::de::Error::custom("invalid planned cut revision"));
    }
    Ok(Some(revision))
}

fn planned_cut(value: Option<OsString>) -> Result<bool, String> {
    match value {
        None => Ok(false),
        Some(v) if v == "encrypted-v1" => Ok(true),
        Some(_) => Err(fail(
            "invalid_arguments",
            "--planned-cut must be encrypted-v1",
        )),
    }
}

fn fail(code: &str, message: impl std::fmt::Display) -> String {
    format!("{code}: {message}")
}

fn io(context: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |error| fail("maintenance_io_failed", format!("{context}: {error}"))
}

/// The conditional journal object for one operation.
struct Log {
    objects: std::sync::Arc<dyn ObjectStore>,
    key: String,
}

impl Log {
    fn new(store: &AuthorityStore, operation_id: &str) -> Self {
        Self {
            objects: store.objects(),
            key: format!("{}maintenance/{operation_id}.json", store.prefix()),
        }
    }

    fn read(&self) -> Result<Option<(Journal, String)>, String> {
        match self.objects.get(&self.key, MAX_JOURNAL_BYTES) {
            Ok(blob) => serde_json::from_slice::<Journal>(&blob.bytes)
                .ok()
                .filter(|journal| {
                    journal.schema == JOURNAL_SCHEMA
                        && valid_operation(&journal.operation_id)
                        && self
                            .key
                            .ends_with(&format!("/{}.json", journal.operation_id))
                })
                .map(|journal| Some((journal, blob.etag)))
                .ok_or_else(|| fail("maintenance_journal_invalid", "the journal is unreadable")),
            Err(StoreError::NotFound) => Ok(None),
            Err(error) => Err(fail(
                "maintenance_journal_unavailable",
                format!("cannot read the journal ({error:?})"),
            )),
        }
    }

    /// Creates (`etag` None) or advances the journal. An unknown outcome
    /// counts only when the exact bytes read back.
    fn write(&self, journal: &mut Journal, etag: Option<&str>) -> Result<String, String> {
        journal.updated_unix_ms = crate::server::admin::now_ms() as u64;
        let bytes = serde_json::to_vec(journal).expect("journal encodes");
        let cond = match etag {
            Some(etag) => Cond::Match(etag),
            None => Cond::Create,
        };
        match self.objects.put(&self.key, &bytes, cond) {
            Ok(etag) => Ok(etag),
            Err(StoreError::Conflict) => Err(fail(
                "maintenance_journal_conflict",
                "another job changed the journal; rerun to resume from it",
            )),
            Err(StoreError::Unknown(_)) => match self.objects.get(&self.key, MAX_JOURNAL_BYTES) {
                Ok(blob) if blob.bytes == bytes => Ok(blob.etag),
                _ => Err(fail(
                    "maintenance_unresolved",
                    "the journal update could not be confirmed; rerun to resume",
                )),
            },
            Err(error) => Err(fail(
                "maintenance_journal_unavailable",
                format!("cannot write the journal ({error:?})"),
            )),
        }
    }
}

/// The `VLITE_ENCRYPTION_KEY` (passphrase) and `VLITE_ENCRYPTION_KEY_HEX`
/// environment values, consulted only by the verbs that read the database.
#[derive(Default)]
struct KeyEnv {
    passphrase: Option<OsString>,
    hex: Option<OsString>,
}

/// The database encryption key from at most one of `--encryption-key-file`
/// and the environment, parsed as `vlite-server` startup does: a 32-byte
/// file is the raw key, any other file a passphrase (trailing CR/LF
/// stripped). Key material is never echoed.
fn encryption_key(
    file: Option<OsString>,
    env: KeyEnv,
) -> Result<Option<crate::EncryptionKey>, String> {
    let invalid = |detail: &str| fail("invalid_arguments", detail);
    if usize::from(file.is_some())
        + usize::from(env.passphrase.is_some())
        + usize::from(env.hex.is_some())
        > 1
    {
        return Err(invalid("select only one encryption key source"));
    }
    let passphrase = |bytes: &[u8]| {
        crate::EncryptionKey::from_passphrase(bytes)
            .map_err(|_| invalid("the encryption passphrase is invalid"))
    };
    if let Some(path) = file {
        let mut bytes = std::fs::read(&path).map_err(|error| {
            invalid(&format!(
                "cannot read --encryption-key-file {}: {error}",
                Path::new(&path).display()
            ))
        })?;
        let key = match <[u8; 32]>::try_from(bytes.as_slice()) {
            Ok(raw) => Ok(crate::EncryptionKey::from_bytes(raw)),
            Err(_) => {
                let end = bytes
                    .iter()
                    .rposition(|byte| !matches!(byte, b'\r' | b'\n'))
                    .map_or(0, |n| n + 1);
                passphrase(&bytes[..end])
            }
        };
        crate::crypto::wipe(&mut bytes);
        return key.map(Some);
    }
    if let Some(hex) = env.hex {
        let hex = hex.to_str().unwrap_or_default();
        let digit = |pair: &[u8]| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
        };
        let mut raw = [0u8; 32];
        if hex.len() != 64
            || !hex.bytes().all(|byte| byte.is_ascii_hexdigit())
            || raw
                .iter_mut()
                .zip(hex.as_bytes().chunks(2))
                .any(|(byte, pair)| digit(pair).map(|value| *byte = value).is_none())
        {
            return Err(invalid(
                "VLITE_ENCRYPTION_KEY_HEX must contain exactly 64 hexadecimal characters",
            ));
        }
        return Ok(Some(crate::EncryptionKey::from_bytes(raw)));
    }
    env.passphrase
        .map(|value| passphrase(value.to_string_lossy().as_bytes()))
        .transpose()
}

/// Blocking operator command; call off the async runtime.
pub fn maintenance_command(args: &[OsString]) -> Result<Value, String> {
    maintenance_command_with(
        args,
        KeyEnv {
            passphrase: std::env::var_os("VLITE_ENCRYPTION_KEY"),
            hex: std::env::var_os("VLITE_ENCRYPTION_KEY_HEX"),
        },
        WriterAuthority::connect,
        || crate::server::admin::now_ms() as u64,
    )
}

fn maintenance_command_with(
    args: &[OsString],
    key_env: KeyEnv,
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
    now_ms: impl Fn() -> u64,
) -> Result<Value, String> {
    let verb = args
        .first()
        .and_then(|arg| arg.to_str())
        .filter(|verb| {
            matches!(
                *verb,
                "freeze"
                    | "run"
                    | "abort"
                    | "recover-claim"
                    | "discard"
                    | "finalize"
                    | "status"
                    | "scheduled"
                    | "measure-image"
            )
        })
        .unwrap_or("invalid")
        .to_owned();
    let result = (|| {
        let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
        if verb == "invalid" {
            return Err(usage(
                "the verb must be freeze, run, abort, recover-claim, discard, finalize, status, scheduled or measure-image",
            ));
        }
        if verb == "scheduled" {
            return scheduled_command(&args[1..], key_env, connect, &now_ms);
        }
        if verb == "measure-image" {
            return measure_image::command(&args[1..], key_env, connect, now_ms());
        }
        let mut allowed = vec!["--target-file", "--shared-key-file", "--operation-id"];
        match verb.as_str() {
            "freeze" => {
                allowed.extend(["--expected-epoch", "--expected-revision", "--planned-cut"])
            }
            "run" => allowed.extend([
                "--database",
                "--writer-stopped",
                "--admin-dir",
                "--work-dir",
                "--window",
                "--encryption-key-file",
            ]),
            "abort" => allowed.extend(["--database", "--encryption-key-file"]),
            "recover-claim" => allowed.extend([
                "--database",
                "--encryption-key-file",
                "--writer-stopped",
                "--expected-epoch",
                "--expected-revision",
            ]),
            "finalize" => allowed.push("--database"),
            "discard" => allowed.push("--acknowledge-unarchived-loss"),
            _ => {}
        }
        let mut values = flags(&args[1..], &allowed, USAGE)?;
        let mut required = |name: &str| {
            values
                .remove(name)
                .ok_or_else(|| usage(&format!("{name} is required")))
        };
        let target = PathBuf::from(required("--target-file")?);
        let op = utf8("--operation-id", required("--operation-id")?)?;
        if !valid_operation(&op) {
            return Err(usage("--operation-id must be 32 lowercase hex characters"));
        }
        let database = match verb.as_str() {
            "run" | "abort" | "recover-claim" | "finalize" => {
                Some(PathBuf::from(required("--database")?))
            }
            _ => None,
        };
        let expected = if matches!(verb.as_str(), "freeze" | "recover-claim") {
            let epoch = utf8("--expected-epoch", required("--expected-epoch")?)?
                .parse::<u64>()
                .map_err(|_| usage("--expected-epoch must be a number"))?;
            Some((
                epoch,
                utf8("--expected-revision", required("--expected-revision")?)?,
            ))
        } else {
            None
        };
        if matches!(verb.as_str(), "run" | "recover-claim")
            && required("--writer-stopped")?.to_str() != Some("confirmed")
        {
            return Err(usage(
                "--writer-stopped confirmed is required once every writer replica has stopped",
            ));
        }
        if verb == "discard"
            && required("--acknowledge-unarchived-loss")?.to_str() != Some("discard")
        {
            return Err(usage("--acknowledge-unarchived-loss discard is required"));
        }
        let sealed = planned_cut(values.remove("--planned-cut"))?;
        let window = values
            .remove("--window")
            .map(|value| {
                utf8("--window", value).and_then(|w| {
                    parse_window(&w).ok_or_else(|| usage("--window must be HH:MM-HH:MM"))
                })
            })
            .transpose()?;
        if let Some(window) = window
            && !in_window(window, now_ms())
        {
            return Err(fail(
                "maintenance_outside_window",
                "the current UTC time is outside the configured maintenance window",
            ));
        }
        let admin = values.remove("--admin-dir").map(PathBuf::from);
        let work = values.remove("--work-dir").map(PathBuf::from);
        let database_key = if matches!(verb.as_str(), "run" | "abort" | "recover-claim") {
            encryption_key(values.remove("--encryption-key-file"), key_env)?
        } else {
            None
        };
        let key = values.remove("--shared-key-file").map(PathBuf::from);
        let WriterAuthority { store, sets, .. } = connect(&target, key.as_deref())?;
        let job = Job {
            log: Log::new(&store, &op),
            store,
            op,
            key: database_key,
        };
        match verb.as_str() {
            "freeze" => {
                let (epoch, revision) = expected.expect("freeze arguments");
                job.freeze(epoch, &revision, sealed.then_some(900))
            }
            "recover-claim" => {
                let (epoch, revision) = expected.expect("recover-claim arguments");
                job.recover_claim(
                    &database.expect("database"),
                    epoch,
                    &revision,
                    &sets,
                    now_ms(),
                )
            }
            "run" => {
                let database = database.expect("database");
                let work = work
                    .unwrap_or_else(|| suffixed(&database, &format!(".maintenance-{}", job.op)));
                job.run(&database, &work, admin.as_deref())
            }
            "abort" => job.abort(&database.expect("database")),
            "discard" => job.discard(),
            "finalize" => job.finalize(&database.expect("database")),
            _ => job.status(),
        }
    })();
    let outcome = match &result {
        Ok(_) => "ok",
        Err(error) => error.split(':').next().unwrap_or("internal_error"),
    };
    crate::server::log_stderr(
        if result.is_ok() { "info" } else { "warn" },
        "maintenance",
        json!({"event": "maintenance_command", "verb": verb, "outcome": outcome}).to_string(),
    );
    result
}

type Window = (u32, u32);

/// The schedule pointer beside the journals: the operation the cron job
/// last started, so a later execution resumes it instead of starting
/// another.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    schema: String,
    operation_id: String,
    started_unix_ms: u64,
}

struct ScheduleOptions {
    database: PathBuf,
    admin: Option<PathBuf>,
    work: Option<PathBuf>,
    window: Window,
    stop_timeout: u64,
    claim_timeout: u64,
    min_interval_ms: u64,
    sealed: bool,
    key: Option<crate::EncryptionKey>,
}

/// `maintenance scheduled`: one cron execution of the ACA maintenance job.
/// Inside the window, with a writer serving and no recent operation, it
/// freezes the authority (the serving writer fences itself, drains and
/// exits; its restarts refuse while the handoff is `Frozen`), waits until
/// the writer's exclusive database lock is free, compacts and installs the
/// candidate (`Ready`), waits for the restarted writer to claim it and
/// finalizes. Any execution resumes an unfinished operation, also outside
/// the window, so a crash or timeout is recovered by the next one.
fn scheduled_command(
    args: &[OsString],
    key_env: KeyEnv,
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
    now_ms: &impl Fn() -> u64,
) -> Result<Value, String> {
    let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
    let mut values = flags(
        args,
        &[
            "--target-file",
            "--shared-key-file",
            "--database",
            "--window",
            "--admin-dir",
            "--work-dir",
            "--stop-timeout-seconds",
            "--claim-timeout-seconds",
            "--min-interval-hours",
            "--planned-cut",
            "--encryption-key-file",
        ],
        USAGE,
    )?;
    let mut required = |name: &str| {
        values
            .remove(name)
            .ok_or_else(|| usage(&format!("{name} is required")))
    };
    let target = PathBuf::from(required("--target-file")?);
    let database = PathBuf::from(required("--database")?);
    let window = parse_window(&utf8("--window", required("--window")?)?)
        .ok_or_else(|| usage("--window must be HH:MM-HH:MM"))?;
    let mut number = |name: &str, default: u64| {
        values
            .remove(name)
            .map(|value| {
                utf8(name, value)?
                    .parse::<u64>()
                    .ok()
                    .filter(|n| *n <= 7 * 24 * 3600)
                    .ok_or_else(|| usage(&format!("{name} must be a number up to one week")))
            })
            .unwrap_or(Ok(default))
    };
    let stop_timeout = number("--stop-timeout-seconds", 900)?;
    let claim_timeout = number("--claim-timeout-seconds", 900)?;
    let min_interval_ms = number("--min-interval-hours", 20)? * 3_600_000;
    let options = ScheduleOptions {
        admin: values.remove("--admin-dir").map(PathBuf::from),
        work: values.remove("--work-dir").map(PathBuf::from),
        database,
        window,
        stop_timeout,
        claim_timeout,
        min_interval_ms,
        sealed: planned_cut(values.remove("--planned-cut"))?,
        key: encryption_key(values.remove("--encryption-key-file"), key_env)?,
    };
    if options.sealed && options.key.is_none() {
        return Err(usage("--planned-cut encrypted-v1 needs a database key"));
    }
    let key = values.remove("--shared-key-file").map(PathBuf::from);
    let store = connect(&target, key.as_deref())?.store;
    scheduled(store, &options, now_ms)
}

/// Waits (polling) until `probe` holds or `timeout` seconds pass. It probes
/// at once, then after each `interval` of the time waited so far, never
/// sleeping past the timeout; a probe error ends the wait.
fn wait_until(
    timeout: u64,
    interval: fn(Duration) -> Duration,
    mut probe: impl FnMut() -> Result<bool, String>,
) -> Result<bool, String> {
    let started = Instant::now();
    let deadline = started + Duration::from_secs(timeout);
    loop {
        if probe()? {
            return Ok(true);
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(false);
        }
        std::thread::sleep(interval(now - started).min(deadline - now));
    }
}

/// Probe intervals for a fenced writer's local OS lock: prompt at first,
/// then the remote cadence while it is still held.
fn writer_interval(waited: Duration) -> Duration {
    if waited < PROMPT_FOR {
        PROMPT_POLL
    } else {
        Duration::from_secs(POLL_SECONDS)
    }
}

/// Probe intervals for the remote handoff.
fn remote_interval(_: Duration) -> Duration {
    Duration::from_secs(POLL_SECONDS)
}

/// Whether no process holds the database's OS lock (a stopped writer).
/// The probe takes and drops the same exclusive lock a writer holds.
fn writer_released(database: &Path) -> Result<bool, String> {
    if !present(database)? {
        return Err(fail(
            "maintenance_state_conflict",
            format!("no database file exists at {}", database.display()),
        ));
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(database)
        .map_err(io("open the database for the lock probe"))?;
    match file.try_lock() {
        Ok(()) => {
            file.unlock().map_err(io("release the lock probe"))?;
            Ok(true)
        }
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => Err(io("probe the database lock")(error)),
    }
}

fn scheduled(
    store: AuthorityStore,
    options: &ScheduleOptions,
    now_ms: &impl Fn() -> u64,
) -> Result<Value, String> {
    // One scheduled execution at a time per database (overlapping cron
    // executions); the lock file lives on the database volume.
    let run_lock = suffixed(&options.database, ".maintenance.lock");
    let lock_file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&run_lock)
        .map_err(io("open the scheduled-run lock"))?;
    match lock_file.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => {
            return Ok(json!({"scheduled": "skipped", "reason": "another_execution_running"}));
        }
        Err(std::fs::TryLockError::Error(error)) => {
            return Err(io("take the scheduled-run lock")(error));
        }
    }
    let objects = store.objects();
    let key = format!("{}maintenance/scheduled.json", store.prefix());
    let pointer = match objects.get(&key, MAX_JOURNAL_BYTES) {
        Ok(blob) => Some((
            serde_json::from_slice::<Schedule>(&blob.bytes)
                .ok()
                .filter(|s| s.schema == SCHEDULE_SCHEMA && valid_operation(&s.operation_id))
                .ok_or_else(|| {
                    fail(
                        "maintenance_journal_invalid",
                        "the schedule pointer is unreadable",
                    )
                })?,
            blob.etag,
        )),
        Err(StoreError::NotFound) => None,
        Err(error) => {
            return Err(fail(
                "maintenance_journal_unavailable",
                format!("cannot read the schedule pointer ({error:?})"),
            ));
        }
    };
    let job = |store: AuthorityStore, op: String| Job {
        log: Log::new(&store, &op),
        store,
        op,
        key: options.key.clone(),
    };
    // Older schedules could publish the pointer before creating the journal.
    // Neither that gap nor an abandoned intent proves maintenance occurred.
    let completed = if let Some((schedule, _)) = &pointer {
        match Log::new(&store, &schedule.operation_id).read()? {
            Some((journal, _)) => match journal.step {
                Step::Finalized => Some(schedule),
                Step::Discarded => None,
                _ => {
                    let job = job(store, schedule.operation_id.clone());
                    return drive(&job, journal, options, "resumed");
                }
            },
            None => None,
        }
    } else {
        None
    };
    let now = now_ms();
    if !in_window(options.window, now) {
        return Ok(json!({"scheduled": "skipped", "reason": "outside_window"}));
    }
    if let Some(schedule) = completed
        && now.saturating_sub(schedule.started_unix_ms) < options.min_interval_ms
    {
        return Ok(
            json!({"scheduled": "skipped", "reason": "recently_maintained",
            "operation_id": schedule.operation_id}),
        );
    }
    let observed = store.read().map_err(describe)?;
    let record = &observed.record;
    if record.maintenance.is_some() || record.planned.is_some() {
        return Err(fail(
            "maintenance_state_conflict",
            "the authority holds a maintenance handoff the schedule did not start; recover it with its operation id",
        ));
    }
    if record.writer_id.is_none()
        || record.writer_profile.is_some()
        || (record.base.is_none() && record.head.is_none())
        || (options.sealed && record.head.is_none())
    {
        return Ok(json!({"scheduled": "skipped", "reason": "no_serving_archived_writer"}));
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| fail("internal_error", "no randomness"))?;
    let op = sha_hex(&bytes)[..32].to_owned();
    let schedule = Schedule {
        schema: SCHEDULE_SCHEMA.into(),
        operation_id: op.clone(),
        started_unix_ms: now,
    };
    let body = serde_json::to_vec(&schedule).expect("schedule encodes");
    let cond = match &pointer {
        Some((_, etag)) => Cond::Match(etag),
        None => Cond::Create,
    };
    // Persist mode and preconditions before publishing the pointer. A lost
    // pointer CAS can leave an unreferenced intent, but cannot fence a writer.
    let epoch = record.epoch;
    let revision = record.revision.clone();
    let job = job(store, op);
    let journal = job.begin(epoch, options.sealed.then_some(revision.as_str()))?;
    match objects.put(&key, &body, cond) {
        Ok(_) => {}
        Err(StoreError::Conflict) => {
            return Err(fail(
                "maintenance_journal_conflict",
                "another execution changed the schedule pointer; rerun to resume from it",
            ));
        }
        Err(StoreError::Unknown(_)) => match objects.get(&key, MAX_JOURNAL_BYTES) {
            Ok(blob) if blob.bytes == body => {}
            _ => {
                return Err(fail(
                    "maintenance_unresolved",
                    "the schedule pointer update could not be confirmed; rerun to resume",
                ));
            }
        },
        Err(error) => {
            return Err(fail(
                "maintenance_journal_unavailable",
                format!("cannot write the schedule pointer ({error:?})"),
            ));
        }
    }
    drive(&job, journal, options, "started")
}

/// Advances a scheduled operation as far as the writer allows.
fn drive(
    job: &Job,
    journal: Journal,
    options: &ScheduleOptions,
    scheduled: &str,
) -> Result<Value, String> {
    let database = &options.database;
    let finish = |mut report: Value, stage: &str| {
        report["scheduled"] = json!(scheduled);
        report["stage"] = json!(stage);
        Ok(report)
    };
    let (observed, state) = job.handoff()?;
    if state.is_none() && journal.step == Step::Frozen {
        // An absent request at a different revision can also mean the
        // operator cancelled it. Never reissue it against a newer revision.
        if observed
            .record
            .planned
            .as_ref()
            .is_some_and(|p| p.operation_id() != job.op || journal.cut_revision.is_none())
        {
            return Err(fail("maintenance_state_conflict", "another cut is pending"));
        }
        if observed.record.epoch.checked_add(1) == Some(journal.frozen_epoch)
            && observed.record.writer_id.is_some()
            && (observed.record.planned.is_some()
                || journal
                    .cut_revision
                    .as_ref()
                    .is_none_or(|r| r == &observed.record.revision))
        {
            let revision = journal
                .cut_revision
                .as_ref()
                .unwrap_or(&observed.record.revision);
            job.freeze(
                observed.record.epoch,
                revision,
                journal.cut_revision.as_ref().map(|_| options.stop_timeout),
            )?;
        } else {
            let (mut current, etag) = job.journal()?;
            if current != journal
                || observed.record.planned.is_some()
                || job.store.read().map_err(describe)? != observed
            {
                return Err(fail(
                    "maintenance_journal_conflict",
                    "the operation changed while reconciling the freeze",
                ));
            }
            current.step = Step::Discarded;
            job.log.write(&mut current, Some(&etag))?;
            return job.report(&current).and_then(|r| finish(r, "abandoned"));
        }
    }
    let (observed, state) = job.handoff()?;
    if state == Some(MaintenanceState::Frozen) {
        // In the install gap (the original saved aside, the candidate not yet
        // installed) a fenced writer still holds the original's inode; `run`
        // validates the exact files before resuming.
        let original = suffixed(database, &format!(".pre-maintenance-{}", job.op));
        let gap = journal.step == Step::Installing && !present(database)? && present(&original)?;
        let probed = if gap { &original } else { database };
        if !wait_until(options.stop_timeout, writer_interval, || {
            writer_released(probed)
        })? {
            return Err(fail(
                "maintenance_writer_running",
                "the fenced writer still holds the database lock; the next execution resumes, or abort",
            ));
        }
        let work = options
            .work
            .clone()
            .unwrap_or_else(|| suffixed(database, &format!(".maintenance-{}", job.op)));
        job.run(database, &work, options.admin.as_deref())?;
    } else if state == Some(MaintenanceState::Ready) {
        let (mut journal, etag) = job.journal()?;
        job.settle_ready(&observed, &mut journal, &etag)?;
    }
    let (journal, _) = job.journal()?;
    if matches!(journal.step, Step::Finalized | Step::Discarded) {
        return job.report(&journal).and_then(|r| finish(r, "done"));
    }
    let consumed = wait_until(options.claim_timeout, remote_interval, || {
        let (observed, state) = job.handoff()?;
        Ok(state.is_none()
            && observed
                .record
                .planned
                .as_ref()
                .is_none_or(|p| p.operation_id() != job.op))
    })?;
    if !consumed {
        return job.status().and_then(|r| finish(r, "awaiting_writer"));
    }
    job.finalize(database).and_then(|r| finish(r, "finalized"))
}

fn parse_window(text: &str) -> Option<Window> {
    let minute = |part: &str| {
        let (h, m) = part.split_once(':')?;
        let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
        (h < 24 && m < 60 && part.len() == 5).then_some(h * 60 + m)
    };
    let (start, end) = text.split_once('-')?;
    let window = (minute(start)?, minute(end)?);
    (window.0 != window.1).then_some(window)
}

/// `[start, end)` in UTC minutes; a window may wrap past midnight.
fn in_window((start, end): Window, now_ms: u64) -> bool {
    let now = ((now_ms / 60_000) % (24 * 60)) as u32;
    if start < end {
        (start..end).contains(&now)
    } else {
        now >= start || now < end
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Regular-file presence; anything else at the path refuses.
/// `path` with every existing ancestor resolved (symlinks and aliases
/// followed), so overlap checks compare real locations.
fn resolve(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(io("resolve a path"))?;
    let mut rest = Vec::new();
    let mut at = absolute.as_path();
    loop {
        match std::fs::canonicalize(at) {
            Ok(mut real) => {
                for part in rest.iter().rev() {
                    real.push(part);
                }
                return Ok(real);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let name = at.file_name().ok_or_else(|| {
                    fail(
                        "invalid_arguments",
                        format!("{} cannot be resolved", path.display()),
                    )
                })?;
                rest.push(name.to_os_string());
                at = at.parent().ok_or_else(|| {
                    fail(
                        "invalid_arguments",
                        format!("{} cannot be resolved", path.display()),
                    )
                })?;
            }
            Err(error) => return Err(io("resolve a path")(error)),
        }
    }
}

/// Refuses a work directory that is, contains or lies inside the database,
/// its preserved original or the admin directory: the job clears its work
/// directory, which must never reach data it does not own.
fn check_work(
    work: &Path,
    database: &Path,
    original: &Path,
    admin: Option<&Path>,
) -> Result<(), String> {
    let work = resolve(work)?;
    let mut guarded = vec![resolve(database)?, resolve(original)?];
    if let Some(admin) = admin {
        guarded.push(resolve(admin)?);
    }
    let fold = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    for other in &guarded {
        let overlaps = |a: &Path, b: &Path| a.starts_with(b) || b.starts_with(a);
        if overlaps(&work, other) || (cfg!(windows) && overlaps(&fold(&work), &fold(other))) {
            return Err(fail(
                "invalid_arguments",
                format!(
                    "--work-dir {} overlaps {}; use a directory of its own",
                    work.display(),
                    other.display()
                ),
            ));
        }
    }
    Ok(())
}

const WORK_MARKER: &str = ".vlite-maintenance-work";

/// Empties the work directory, but only one this operation created (it
/// holds the operation's marker); `recreate` leaves a fresh marked one.
/// An unmarked existing directory is refused, never erased.
fn reset_work(work: &Path, op: &str, recreate: bool) -> Result<(), String> {
    match std::fs::symlink_metadata(work) {
        Ok(metadata) => {
            let owned = metadata.is_dir()
                && !metadata.file_type().is_symlink()
                && std::fs::read(work.join(WORK_MARKER)).is_ok_and(|m| m == op.as_bytes());
            if !owned {
                return Err(fail(
                    "maintenance_work_dir_unowned",
                    format!(
                        "{} exists and was not created by this operation; remove it or choose another --work-dir",
                        work.display()
                    ),
                ));
            }
            std::fs::remove_dir_all(work).map_err(io("clear the work directory"))?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io("inspect the work directory")(error)),
    }
    if recreate {
        if let Some(parent) = work.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(io("create the work directory"))?;
        }
        std::fs::create_dir(work).map_err(io("create the work directory"))?;
        std::fs::write(work.join(WORK_MARKER), op).map_err(io("mark the work directory"))?;
    }
    Ok(())
}

fn present(path: &Path) -> Result<bool, String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(fail(
            "maintenance_state_conflict",
            format!("{} is not a regular file", path.display()),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io("stat")(error)),
    }
}

/// Takes the seed install interlock beside `database` for the file work of
/// a run or abort (see [`maintenance_interlock`]); `None` when no seed
/// install claimed the database. Never taken while waiting on the writer.
fn install_interlock(database: &Path) -> Result<Option<InterlockGuard>, String> {
    maintenance_interlock(database).map_err(|error| match error {
        Interlock::Busy => fail(
            "maintenance_database_busy",
            "a seed install replay (or another maintenance run) holds the install interlock beside the database; nothing was changed, rerun to resume",
        ),
        Interlock::Unsafe => fail(
            "maintenance_state_conflict",
            "the seed install claim beside the database is not a private single-link regular file; it was not followed or changed",
        ),
        Interlock::Failed(error) => io("take the seed install interlock")(error),
    })
}

fn sha(path: &Path) -> Result<Option<String>, String> {
    if !present(path)? {
        return Ok(None);
    }
    hash_file(path)
        .map(|(sha, _)| Some(sha))
        .map_err(io("hash"))
}

/// Digest, length and sequence of a database file whose lineage must be
/// the authority's. An encrypted file is authenticated with `key`; a
/// missing or wrong key, or a key for a plaintext file, refuses.
fn facts(path: &Path, lineage: &str, key: Option<&crate::EncryptionKey>) -> Result<Facts, String> {
    if !present(path)? {
        return Err(fail(
            "maintenance_state_conflict",
            format!("no database exists at {}", path.display()),
        ));
    }
    let (sha256, bytes) = hash_file(path).map_err(io("hash"))?;
    let detail = super::inspect_detail(path, key)
        .map_err(|error| fail("maintenance_database_invalid", error))?;
    if detail.lineage.map(|l| format!("{l:016x}")).as_deref() != Some(lineage) {
        return Err(fail(
            "maintenance_database_invalid",
            format!("{} does not carry the authority lineage", path.display()),
        ));
    }
    Ok(Facts {
        sha256,
        bytes,
        sequence: detail.inspection.commits,
    })
}

/// A digest of every regular file under the admin directory (relative path
/// and contents), so the job can prove it left credentials and bindings
/// untouched.
fn admin_digest(root: &Path) -> Result<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
        let mut entries = std::fs::read_dir(dir)
            .map_err(io("read the admin directory"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(io("read the admin directory"))?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let kind = entry.file_type().map_err(io("stat the admin directory"))?;
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy();
            if kind.is_dir() {
                out.push(format!("d {relative}"));
                walk(root, &path, out)?;
            } else {
                let (sha, len) = hash_file(&path).map_err(io("hash the admin directory"))?;
                out.push(format!("f {relative} {len} {sha}"));
            }
        }
        Ok(())
    }
    let mut lines = Vec::new();
    walk(root, root, &mut lines)?;
    Ok(sha_hex(lines.join("\n").as_bytes()))
}

struct Job {
    store: AuthorityStore,
    log: Log,
    op: String,
    /// The database encryption key, for an encrypted database.
    key: Option<crate::EncryptionKey>,
}

impl Job {
    fn report(&self, journal: &Journal) -> Result<Value, String> {
        let observed = self.store.read().map_err(describe)?;
        let mut authority = summary(&observed.record);
        authority["maintenance"] = json!(observed.record.maintenance);
        Ok(json!({"operation_id": self.op, "journal": journal, "authority": authority}))
    }

    fn journal(&self) -> Result<(Journal, String), String> {
        self.log.read()?.ok_or_else(|| {
            fail(
                "maintenance_not_frozen",
                "no journal exists for this operation; run freeze first",
            )
        })
    }

    /// The authority's handoff state for this operation; `None` when it
    /// holds none (consumed, discarded or never frozen).
    fn handoff(&self) -> Result<(Observed, Option<MaintenanceState>), String> {
        let observed = self.store.read().map_err(describe)?;
        let state = match &observed.record.maintenance {
            Some(m) if m.operation_id == self.op => Some(m.state),
            Some(m) => {
                return Err(fail(
                    "maintenance_state_conflict",
                    format!("the authority holds operation {}", m.operation_id),
                ));
            }
            None => None,
        };
        Ok((observed, state))
    }

    fn begin(&self, epoch: u64, cut_revision: Option<&str>) -> Result<Journal, String> {
        let mut journal = Journal {
            schema: JOURNAL_SCHEMA.into(),
            operation_id: self.op.clone(),
            step: Step::Frozen,
            cut_revision: cut_revision.map(str::to_owned),
            frozen_epoch: epoch
                .checked_add(1)
                .ok_or_else(|| fail("invalid_arguments", "--expected-epoch is too large"))?,
            source: None,
            candidate: None,
            admin_sha256: None,
            outcome: None,
            reclaimed_bytes: None,
            updated_unix_ms: 0,
        };
        self.log.write(&mut journal, None)?;
        Ok(journal)
    }

    fn freeze(
        &self,
        epoch: u64,
        revision: &str,
        cut_timeout: Option<u64>,
    ) -> Result<Value, String> {
        if cut_timeout.is_some() && !valid_operation(revision) {
            return Err(fail(
                "invalid_arguments",
                "a planned cut requires a valid authority revision",
            ));
        }
        let journal = match self.log.read()? {
            Some((journal, _)) => journal,
            None => self.begin(epoch, cut_timeout.map(|_| revision))?,
        };
        if journal.frozen_epoch != epoch.saturating_add(1)
            || journal.cut_revision.as_deref() != cut_timeout.map(|_| revision)
        {
            return Err(fail(
                "maintenance_state_conflict",
                "this operation has a different epoch or planned cut",
            ));
        }
        let (observed, state) = self.handoff()?;
        if state.is_none() {
            if journal.step != Step::Frozen {
                return Err(fail(
                    "maintenance_state_conflict",
                    "this operation already ended",
                ));
            }
            if let Some(timeout) = cut_timeout {
                if observed.record.epoch != epoch {
                    return Err(fail(
                        "maintenance_state_conflict",
                        "the requested epoch has ended",
                    ));
                }
                if observed.record.planned.is_none() {
                    if observed.record.revision != revision {
                        return Err(fail(
                            "maintenance_freeze_refused",
                            "the requested revision is no longer current",
                        ));
                    }
                    self.store
                        .request_cut(&observed, &self.op)
                        .map_err(describe)?;
                }
                if !wait_until(timeout, remote_interval, || {
                    let (current, state) = self.handoff()?;
                    match current.record.planned.as_deref() {
                        Some(Planned::Requested { operation_id })
                            if *operation_id == self.op && current.record.epoch == epoch =>
                        {
                            Ok(false)
                        }
                        Some(Planned::Sealed { .. }) if state == Some(MaintenanceState::Frozen) => {
                            journal.check_source(&current, None)?;
                            Ok(true)
                        }
                        _ => Err(fail(
                            "maintenance_state_conflict",
                            "the planned request was cancelled or superseded",
                        )),
                    }
                })? {
                    return Err(fail(
                        "maintenance_cut_pending",
                        "the writer has not sealed the cut; resume this operation or explicitly discard it",
                    ));
                }
                return self.report(&journal);
            }
            match self
                .store
                .maintenance_freeze(&observed, epoch, revision, &self.op)
            {
                Ok(_) => {}
                Err(AuthorityError::Invalid) => {
                    return Err(fail(
                        "maintenance_freeze_refused",
                        "the authority is not at the expected epoch and revision, is disposable, or already holds a handoff",
                    ));
                }
                Err(error) => return Err(describe(error)),
            }
        } else {
            journal.check_source(&observed, journal.source.as_ref())?;
        }
        self.report(&journal)
    }

    /// Persist the exact file and outcome before a writer can consume the
    /// single-use handoff. A claim can race the final journal write.
    fn publish(
        &self,
        observed: &Observed,
        journal: &mut Journal,
        etag: &str,
        outcome: MaintenanceOutcome,
    ) -> Result<(), String> {
        journal.check_source(observed, journal.source.as_ref())?;
        journal.step = Step::Publishing;
        journal.outcome = Some(outcome);
        let (_, file) = journal.publication()?;
        let file = file.clone();
        let etag = self.log.write(journal, Some(etag))?;
        let ready = self
            .store
            .maintenance_ready(observed, &self.op, file.sequence, &file.sha256, outcome)
            .map_err(describe)?;
        self.settle_ready(&ready, journal, &etag)
    }

    /// Reconcile from authority alone, never from a possibly serving file.
    fn settle_ready(
        &self,
        observed: &Observed,
        journal: &mut Journal,
        etag: &str,
    ) -> Result<(), String> {
        let conflict = || {
            fail(
                "maintenance_state_conflict",
                "the handoff differs from the journal",
            )
        };
        let ready = observed.record.maintenance.as_ref().ok_or_else(conflict)?;
        journal.check_source(observed, journal.source.as_ref())?;
        // Older jobs recorded Installing but no intent. Only a still
        // visible, exact Ready can settle that legacy publication.
        if journal.step == Step::Installing && journal.outcome.is_none() {
            journal.outcome = Some(MaintenanceOutcome::Compacted);
        }
        let (outcome, file) = journal.publication()?;
        if observed.record.epoch != journal.frozen_epoch
            || ready.operation_id != journal.operation_id
            || ready.state != MaintenanceState::Ready
            || ready.outcome != Some(outcome)
            || ready.sequence != Some(file.sequence)
            || ready.database_sha256.as_ref() != Some(&file.sha256)
        {
            return Err(conflict());
        }
        let step = match outcome {
            MaintenanceOutcome::Compacted => Step::Ready,
            MaintenanceOutcome::Original => Step::Aborted,
        };
        if journal.step != step {
            if !matches!(journal.step, Step::Publishing | Step::Installing) {
                return Err(conflict());
            }
            journal.step = step;
            self.log.write(journal, Some(etag))?;
        }
        Ok(())
    }

    fn run(&self, database: &Path, work: &Path, admin: Option<&Path>) -> Result<Value, String> {
        // Taken before the journal and handoff are read, so every decision
        // is on the state found once a replay is waited out; held across
        // inspection, compaction, the moves and the handoff.
        let _interlock = install_interlock(database)?;
        let (mut journal, mut etag) = self.journal()?;
        let original = suffixed(database, &format!(".pre-maintenance-{}", self.op));
        check_work(work, database, &original, admin)?;
        let (observed, state) = self.handoff()?;
        if state.is_some() && observed.record.epoch != journal.frozen_epoch {
            return Err(fail(
                "maintenance_state_conflict",
                "the frozen epoch differs from the journal",
            ));
        }
        if state.is_some() {
            journal.check_source(&observed, journal.source.as_ref())?;
        }
        match (state, journal.step) {
            (Some(MaintenanceState::Ready), _) => {
                self.settle_ready(&observed, &mut journal, &etag)?;
                return self.report(&journal);
            }
            (Some(MaintenanceState::Frozen), Step::Publishing) => {
                let (outcome, file) = journal.publication()?;
                if facts(database, &observed.record.lineage, self.key.as_ref())? != *file
                    || (outcome == MaintenanceOutcome::Compacted
                        && sha(&original)? != journal.source.as_ref().map(|s| s.sha256.clone()))
                {
                    return Err(fail(
                        "maintenance_state_conflict",
                        "the installed files differ from the handoff intent",
                    ));
                }
                self.publish(&observed, &mut journal, &etag, outcome)?;
                return self.report(&journal);
            }
            (
                Some(MaintenanceState::Frozen),
                Step::Frozen | Step::Compacting | Step::Installing,
            ) => {}
            _ => {
                return Err(fail(
                    "maintenance_not_frozen",
                    "the authority holds no frozen handoff for this operation",
                ));
            }
        }
        let lineage = observed.record.lineage.clone();
        let candidate = work.join("candidate.vlite");
        let parent = database
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        if journal.step != Step::Installing {
            if present(&original)? {
                return Err(fail(
                    "maintenance_state_conflict",
                    format!("{} exists before installation", original.display()),
                ));
            }
            let source = facts(database, &lineage, self.key.as_ref())?;
            journal.check_source(&observed, Some(&source))?;
            if journal.source.as_ref().is_some_and(|s| *s != source) {
                return Err(fail(
                    "maintenance_source_changed",
                    "the frozen database changed since compaction started; a writer may still be running",
                ));
            }
            journal.admin_sha256 = admin.map(admin_digest).transpose()?;
            journal.source = Some(source.clone());
            journal.step = Step::Compacting;
            etag = self.log.write(&mut journal, Some(&etag))?;
            reset_work(work, &self.op, true)?;
            let staging = work.join("staging");
            let compacted = match &self.key {
                Some(key) => crate::maintenance::compact_identity_preserving_with_key(
                    database, staging, &candidate, key, true,
                ),
                None => crate::maintenance::compact_identity_preserving(
                    database, staging, &candidate, true,
                ),
            };
            let report = match compacted {
                Ok(report) => report,
                Err(crate::maintenance::IdentityPreservingCompactionError::SpaceNotReclaimed {
                    ..
                }) => {
                    let _ = reset_work(work, &self.op, false);
                    return self.hand_off_original(
                        database,
                        &mut journal,
                        &etag,
                        &observed,
                        "space_not_reclaimed",
                    );
                }
                Err(error) => {
                    return Err(fail(
                        "maintenance_compaction_failed",
                        format!("{error}; the frozen source is unchanged, rerun or abort"),
                    ));
                }
            };
            let built = facts(&candidate, &lineage, self.key.as_ref())?;
            if built.sequence != source.sequence || report.sequence != source.sequence {
                return Err(fail(
                    "maintenance_candidate_invalid",
                    "the candidate sequence differs from the frozen source",
                ));
            }
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&candidate)
                .and_then(|file| file.sync_all())
                .map_err(io("sync the candidate"))?;
            if sha(database)?.as_deref() != Some(source.sha256.as_str()) {
                return Err(fail(
                    "maintenance_source_changed",
                    "the frozen database changed during compaction; a writer may still be running",
                ));
            }
            if let (Some(admin), Some(digest)) = (admin, &journal.admin_sha256)
                && admin_digest(admin)? != *digest
            {
                return Err(fail(
                    "maintenance_admin_changed",
                    "the admin directory changed during compaction; a writer may still be running",
                ));
            }
            journal.candidate = Some(built);
            journal.step = Step::Installing;
            etag = self.log.write(&mut journal, Some(&etag))?;
        }
        let source = journal.source.clone().expect("journaled source");
        let built = journal.candidate.clone().expect("journaled candidate");
        // An NFS link move interrupted before its unlink leaves both names on
        // one inode; finish it in this install's direction first.
        complete_file_move(database, &original).map_err(io("finish preserving the original"))?;
        complete_file_move(&candidate, database).map_err(io("finish installing the candidate"))?;
        let (at_db, at_original, at_candidate) =
            (sha(database)?, sha(&original)?, sha(&candidate)?);
        let is = |at: &Option<String>, facts: &Facts| at.as_deref() == Some(facts.sha256.as_str());
        if is(&at_db, &source) && at_original.is_none() && is(&at_candidate, &built) {
            move_file_no_clobber(database, &original).map_err(io("preserve the original"))?;
            move_file_no_clobber(&candidate, database).map_err(io("install the candidate"))?;
        } else if at_db.is_none() && is(&at_original, &source) && is(&at_candidate, &built) {
            move_file_no_clobber(&candidate, database).map_err(io("install the candidate"))?;
        } else if !(is(&at_db, &built) && is(&at_original, &source)) {
            return Err(fail(
                "maintenance_state_conflict",
                "the database, preserved original and candidate do not match the journal; abort to reinstall the original",
            ));
        }
        sync_directory(&parent).map_err(io("sync the database directory"))?;
        let _ = reset_work(work, &self.op, false);
        self.publish(
            &observed,
            &mut journal,
            &etag,
            MaintenanceOutcome::Compacted,
        )?;
        self.report(&journal)
    }

    /// Hands the file now at `database` (the original source) to the next
    /// writer start.
    fn hand_off_original(
        &self,
        database: &Path,
        journal: &mut Journal,
        etag: &str,
        observed: &Observed,
        reason: &str,
    ) -> Result<Value, String> {
        let at = facts(database, &observed.record.lineage, self.key.as_ref())?;
        journal.check_source(observed, Some(&at))?;
        if journal.source.as_ref().is_some_and(|s| *s != at) {
            return Err(fail(
                "maintenance_source_changed",
                "the database is not the journaled original",
            ));
        }
        journal.source = Some(at);
        self.publish(observed, journal, etag, MaintenanceOutcome::Original)?;
        let mut report = self.report(journal)?;
        report["reason"] = json!(reason);
        Ok(report)
    }

    fn abort(&self, database: &Path) -> Result<Value, String> {
        // Before the handoff is read: one consumed while a replay is waited
        // out must refuse, not have its serving candidate replaced.
        let _interlock = install_interlock(database)?;
        let (mut journal, etag) = self.journal()?;
        let (mut observed, state) = self.handoff()?;
        if state.is_none() {
            return Err(fail(
                "maintenance_already_consumed",
                "the authority holds no handoff for this operation; a writer may already have started",
            ));
        }
        if observed.record.epoch != journal.frozen_epoch {
            return Err(fail(
                "maintenance_state_conflict",
                "the frozen epoch differs from the journal",
            ));
        }
        journal.check_source(&observed, journal.source.as_ref())?;
        let original = suffixed(database, &format!(".pre-maintenance-{}", self.op));
        // Authenticate before even completing an interrupted link move. A
        // digest alone cannot prove that abort has the right database key.
        if present(&original)? {
            let at = facts(&original, &observed.record.lineage, self.key.as_ref())?;
            if journal.source.as_ref() != Some(&at) {
                return Err(fail(
                    "maintenance_state_conflict",
                    "the preserved original does not match the journal",
                ));
            }
            observed = self
                .store
                .maintenance_refreeze(&observed, &self.op)
                .map_err(describe)?;
        }
        // Both names on the original's inode: an interrupted NFS link move
        // (either preserving it or reinstalling it); keep the database name.
        complete_file_move(&original, database).map_err(io("finish reinstalling the original"))?;
        if present(&original)? {
            if let Some(at_db) = sha(database)? {
                if journal.candidate.as_ref().map(|c| &c.sha256) != Some(&at_db) {
                    return Err(fail(
                        "maintenance_state_conflict",
                        "the database is neither the original nor the journaled candidate",
                    ));
                }
                std::fs::remove_file(database).map_err(io("remove the candidate"))?;
            }
            move_file_no_clobber(&original, database).map_err(io("reinstall the original"))?;
            let parent = database
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            sync_directory(parent).map_err(io("sync the database directory"))?;
        }
        let work = suffixed(database, &format!(".maintenance-{}", self.op));
        let report = self.hand_off_original(database, &mut journal, &etag, &observed, "aborted")?;
        let _ = reset_work(&work, &self.op, false);
        Ok(report)
    }

    /// Explicit operator recovery only. A missing heartbeat or an elapsed
    /// timeout never authorizes replacing a claimed writer.
    fn recover_claim(
        &self,
        database: &Path,
        epoch: u64,
        revision: &str,
        sets: &super::Sets,
        now: u64,
    ) -> Result<Value, String> {
        use crate::server::{cloud_backup::Hashing, tenant_provisioning::is_opened_file};
        use std::io::Seek;

        let conflict = || {
            fail(
                "maintenance_state_conflict",
                "expected the exact stopped, sealed successor and installed database",
            )
        };
        let key = self.key.as_ref().ok_or_else(|| {
            fail(
                "invalid_arguments",
                "recover-claim requires the database key",
            )
        })?;
        let _interlock = install_interlock(database)?;
        let (journal, etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        let record = &observed.record;
        if state.is_some()
            || record.epoch != epoch
            || record.revision != revision
            || record.writer_id.is_none()
            || record.sealed_cut().is_none()
            || !matches!(journal.step, Step::Publishing | Step::Ready | Step::Aborted)
            || !present(database)?
        {
            return Err(conflict());
        }
        journal.check_source(&observed, journal.source.as_ref())?;
        let (outcome, expected) = journal.publication()?;
        let invalid = |error| fail("maintenance_database_invalid", error);
        let mut locked = crate::maintenance::source(database).map_err(invalid)?;
        let loaded = crate::format::load_with(&mut locked, Some(key)).map_err(invalid)?;
        crate::maintenance::require_complete(&loaded).map_err(invalid)?;
        if loaded.cipher.is_none()
            || loaded.sequence != expected.sequence
            || loaded.end != expected.bytes
            || loaded
                .lineage
                .map(crate::server::cloud_backup::lineage_hex)
                .as_ref()
                != Some(&record.lineage)
        {
            return Err(conflict());
        }
        drop(loaded);
        if let Some(head) = &record.head {
            let parent = database
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let restored = sets
                .verify_maintenance_baseline(
                    record,
                    head,
                    key,
                    parent,
                    super::MAX_DATABASE_BYTES,
                    now,
                )
                .map_err(|e| fail(e.code, e.message))?;
            if restored.0 != expected.sha256 || restored.1 != expected.bytes {
                return Err(conflict());
            }
        }
        // Hash the locked installation after the potentially long archive restore.
        locked.rewind().map_err(io("rewind the locked database"))?;
        let mut hash = Hashing::new(std::io::sink());
        std::io::copy(&mut locked, &mut hash).map_err(io("hash the locked database"))?;
        let (_, digest, bytes) = hash.finish();
        if digest != expected.sha256 || bytes != expected.bytes {
            return Err(conflict());
        }
        super::Guards::of(&self.store)
            .check_transfer()
            .map_err(|r| fail(r.code(), r.message()))?;
        if self.journal()?.1 != etag
            || !matches!(&locked.0, crate::Backing::Disk(file) if is_opened_file(database, file))
        {
            return Err(conflict());
        }
        self.store
            .recover_cut_claim(&observed, &self.op, &digest, outcome)
            .map_err(describe)?;
        drop(locked);
        self.report(&journal)
    }

    fn discard(&self) -> Result<Value, String> {
        let (mut journal, etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        if state.is_some() {
            self.store
                .maintenance_discard(&observed, &self.op)
                .map_err(describe)?;
        } else if let Some(revision) = journal.cut_revision.as_deref()
            && journal.step == Step::Frozen
            && observed.record.epoch.checked_add(1) == Some(journal.frozen_epoch)
        {
            if observed.record.planned.is_some() {
                self.store
                    .cancel_cut(&observed, &self.op)
                    .map_err(describe)?;
            } else if revision == observed.record.revision {
                self.store
                    .cancel_unconfirmed_cut(&observed, revision)
                    .map_err(describe)?;
            }
        } else if journal.step != Step::Discarded {
            return Err(fail(
                "maintenance_already_consumed",
                "the authority holds no handoff for this operation",
            ));
        }
        if journal.step != Step::Discarded {
            journal.step = Step::Discarded;
            self.log.write(&mut journal, Some(&etag))?;
        }
        self.report(&journal)
    }

    fn finalize(&self, database: &Path) -> Result<Value, String> {
        let (mut journal, etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        if journal.step == Step::Finalized {
            return self.report(&journal);
        }
        let unclaimed = || {
            fail(
                "maintenance_not_consumed",
                "finalize needs the handoff claimed by the writer started from it",
            )
        };
        if state.is_some()
            || observed
                .record
                .planned
                .as_ref()
                .is_some_and(|p| p.operation_id() == self.op)
            || !matches!(journal.step, Step::Publishing | Step::Ready | Step::Aborted)
        {
            return Err(unclaimed());
        }
        // Discard also advances the epoch, but cannot leave a head from
        // the frozen epoch as the next writer's base. Only its claimant can.
        let (_, file) = journal.publication()?;
        let claimed =
            observed.record.epoch == journal.frozen_epoch && observed.record.writer_id.is_some();
        let transferred = observed.record.base.as_ref().is_some_and(|base| {
            base.epoch == journal.frozen_epoch && base.sequence >= file.sequence
        });
        if !claimed && !transferred {
            return Err(unclaimed());
        }
        let original = suffixed(database, &format!(".pre-maintenance-{}", self.op));
        if let Some(at) = sha(&original)? {
            if journal.source.as_ref().map(|s| &s.sha256) != Some(&at) {
                return Err(fail(
                    "maintenance_state_conflict",
                    "the preserved original does not match the journal",
                ));
            }
            std::fs::remove_file(&original).map_err(io("remove the preserved original"))?;
        }
        journal.reclaimed_bytes = match (&journal.source, &journal.candidate, journal.outcome) {
            (Some(source), Some(built), Some(MaintenanceOutcome::Compacted)) => {
                Some(source.bytes.saturating_sub(built.bytes))
            }
            _ => Some(0),
        };
        journal.step = Step::Finalized;
        self.log.write(&mut journal, Some(&etag))?;
        self.report(&journal)
    }

    fn status(&self) -> Result<Value, String> {
        match self.log.read()? {
            Some((journal, _)) => self.report(&journal),
            // Before freeze: report the authority so the operator can read
            // the epoch and revision freeze expects.
            None => {
                let observed = self.store.read().map_err(describe)?;
                let mut authority = summary(&observed.record);
                authority["maintenance"] = json!(observed.record.maintenance);
                Ok(json!({"operation_id": self.op, "journal": null, "authority": authority}))
            }
        }
    }
}

#[cfg(test)]
mod tests;
