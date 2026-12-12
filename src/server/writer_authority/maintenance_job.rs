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
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{WriterAuthority, describe, summary};
use crate::server::{
    authority::{AuthorityError, AuthorityStore, MaintenanceOutcome, MaintenanceState},
    cloud_backup::{Cond, ObjectStore, StoreError, hash_file, sha_hex},
    cloud_recovery::{rename_no_replace, sync_directory},
    gateway_mode::{flags, utf8},
};

const USAGE: &str = "vlite-server maintenance freeze|run|abort|discard|finalize|status --target-file <json> [--shared-key-file <path>] --operation-id <32 lowercase hex> [freeze only, both required: --expected-epoch <n> --expected-revision <32 lowercase hex>] [run, abort, finalize: --database <path>] [run only: --writer-stopped confirmed (required) --admin-dir <dir> --work-dir <dir on the database volume> --window HH:MM-HH:MM (UTC)] [discard only: --acknowledge-unarchived-loss discard (required)]";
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
                .filter(|journal| journal.schema == JOURNAL_SCHEMA)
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

/// Blocking operator command; call off the async runtime.
pub fn maintenance_command(args: &[OsString]) -> Result<Value, String> {
    maintenance_command_with(args, WriterAuthority::connect, || {
        crate::server::admin::now_ms() as u64
    })
}

fn maintenance_command_with(
    args: &[OsString],
    connect: impl FnOnce(&Path, Option<&Path>) -> Result<WriterAuthority, String>,
    now_ms: impl Fn() -> u64,
) -> Result<Value, String> {
    let verb = args
        .first()
        .and_then(|arg| arg.to_str())
        .filter(|verb| {
            matches!(
                *verb,
                "freeze" | "run" | "abort" | "discard" | "finalize" | "status"
            )
        })
        .unwrap_or("invalid")
        .to_owned();
    let result = (|| {
        let usage = |detail: &str| format!("invalid_arguments: {detail}; usage: {USAGE}");
        if verb == "invalid" {
            return Err(usage(
                "the verb must be freeze, run, abort, discard, finalize or status",
            ));
        }
        let mut allowed = vec!["--target-file", "--shared-key-file", "--operation-id"];
        match verb.as_str() {
            "freeze" => allowed.extend(["--expected-epoch", "--expected-revision"]),
            "run" => allowed.extend([
                "--database",
                "--writer-stopped",
                "--admin-dir",
                "--work-dir",
                "--window",
            ]),
            "abort" | "finalize" => allowed.push("--database"),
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
        if op.len() != 32
            || !op
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(usage("--operation-id must be 32 lowercase hex characters"));
        }
        let database = match verb.as_str() {
            "run" | "abort" | "finalize" => Some(PathBuf::from(required("--database")?)),
            _ => None,
        };
        let freeze = if verb == "freeze" {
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
        if verb == "run" && required("--writer-stopped")?.to_str() != Some("confirmed") {
            return Err(usage(
                "--writer-stopped confirmed is required once every writer replica has stopped",
            ));
        }
        if verb == "discard"
            && required("--acknowledge-unarchived-loss")?.to_str() != Some("discard")
        {
            return Err(usage("--acknowledge-unarchived-loss discard is required"));
        }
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
        let key = values.remove("--shared-key-file").map(PathBuf::from);
        let store = connect(&target, key.as_deref())?.store;
        let job = Job {
            log: Log::new(&store, &op),
            store,
            op,
        };
        match verb.as_str() {
            "freeze" => {
                let (epoch, revision) = freeze.expect("freeze arguments");
                job.freeze(epoch, &revision)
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

fn sha(path: &Path) -> Result<Option<String>, String> {
    if !present(path)? {
        return Ok(None);
    }
    hash_file(path)
        .map(|(sha, _)| Some(sha))
        .map_err(io("hash"))
}

/// Digest, length and sequence of a database file whose lineage must be
/// the authority's.
fn facts(path: &Path, lineage: &str) -> Result<Facts, String> {
    if !present(path)? {
        return Err(fail(
            "maintenance_state_conflict",
            format!("no database exists at {}", path.display()),
        ));
    }
    let (sha256, bytes) = hash_file(path).map_err(io("hash"))?;
    let detail = crate::maintenance::inspect_detail(path)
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
    fn handoff(
        &self,
    ) -> Result<(crate::server::authority::Observed, Option<MaintenanceState>), String> {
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

    fn freeze(&self, epoch: u64, revision: &str) -> Result<Value, String> {
        let journal = match self.log.read()? {
            Some((journal, _)) => journal,
            None => {
                let mut journal = Journal {
                    schema: JOURNAL_SCHEMA.into(),
                    operation_id: self.op.clone(),
                    step: Step::Frozen,
                    frozen_epoch: epoch.checked_add(1).ok_or_else(|| {
                        fail("invalid_arguments", "--expected-epoch is too large")
                    })?,
                    source: None,
                    candidate: None,
                    admin_sha256: None,
                    outcome: None,
                    reclaimed_bytes: None,
                    updated_unix_ms: 0,
                };
                self.log.write(&mut journal, None)?;
                journal
            }
        };
        if journal.frozen_epoch != epoch.saturating_add(1) {
            return Err(fail(
                "maintenance_state_conflict",
                "this operation was frozen at another epoch",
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
        }
        self.report(&journal)
    }

    fn run(&self, database: &Path, work: &Path, admin: Option<&Path>) -> Result<Value, String> {
        let (mut journal, mut etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        match (state, journal.step) {
            (Some(MaintenanceState::Ready), Step::Ready | Step::Aborted) => {
                return self.report(&journal);
            }
            (Some(MaintenanceState::Ready), Step::Installing)
                if observed
                    .record
                    .maintenance
                    .as_ref()
                    .and_then(|m| m.database_sha256.as_ref())
                    == journal.candidate.as_ref().map(|c| &c.sha256) =>
            {
                // The handoff landed but its journal step did not.
                journal.step = Step::Ready;
                journal.outcome = Some(MaintenanceOutcome::Compacted);
                self.log.write(&mut journal, Some(&etag))?;
                let _ = std::fs::remove_dir_all(work);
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
        let original = suffixed(database, &format!(".pre-maintenance-{}", self.op));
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
            let source = facts(database, &lineage)?;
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
            match std::fs::remove_dir_all(work) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io("clear the work directory")(error)),
            }
            std::fs::create_dir_all(work).map_err(io("create the work directory"))?;
            let report = match crate::maintenance::compact_identity_preserving(
                database,
                work.join("staging"),
                &candidate,
                true,
            ) {
                Ok(report) => report,
                Err(crate::maintenance::IdentityPreservingCompactionError::SpaceNotReclaimed {
                    ..
                }) => {
                    let _ = std::fs::remove_dir_all(work);
                    return self.hand_off_original(
                        database,
                        &mut journal,
                        &etag,
                        &lineage,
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
            let built = facts(&candidate, &lineage)?;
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
        let (at_db, at_original, at_candidate) =
            (sha(database)?, sha(&original)?, sha(&candidate)?);
        let is = |at: &Option<String>, facts: &Facts| at.as_deref() == Some(facts.sha256.as_str());
        if is(&at_db, &source) && at_original.is_none() && is(&at_candidate, &built) {
            rename_no_replace(database, &original).map_err(io("preserve the original"))?;
            rename_no_replace(&candidate, database).map_err(io("install the candidate"))?;
        } else if at_db.is_none() && is(&at_original, &source) && is(&at_candidate, &built) {
            rename_no_replace(&candidate, database).map_err(io("install the candidate"))?;
        } else if !(is(&at_db, &built) && is(&at_original, &source)) {
            return Err(fail(
                "maintenance_state_conflict",
                "the database, preserved original and candidate do not match the journal; abort to reinstall the original",
            ));
        }
        sync_directory(&parent).map_err(io("sync the database directory"))?;
        let (observed, _) = self.handoff()?;
        self.store
            .maintenance_ready(
                &observed,
                &self.op,
                built.sequence,
                &built.sha256,
                MaintenanceOutcome::Compacted,
            )
            .map_err(describe)?;
        journal.step = Step::Ready;
        journal.outcome = Some(MaintenanceOutcome::Compacted);
        self.log.write(&mut journal, Some(&etag))?;
        let _ = std::fs::remove_dir_all(work);
        self.report(&journal)
    }

    /// Hands the file now at `database` (the original source) to the next
    /// writer start.
    fn hand_off_original(
        &self,
        database: &Path,
        journal: &mut Journal,
        etag: &str,
        lineage: &str,
        reason: &str,
    ) -> Result<Value, String> {
        let at = facts(database, lineage)?;
        if journal.source.as_ref().is_some_and(|s| *s != at) {
            return Err(fail(
                "maintenance_source_changed",
                "the database is not the journaled original",
            ));
        }
        let (observed, _) = self.handoff()?;
        self.store
            .maintenance_ready(
                &observed,
                &self.op,
                at.sequence,
                &at.sha256,
                MaintenanceOutcome::Original,
            )
            .map_err(describe)?;
        journal.source = Some(at);
        journal.step = Step::Aborted;
        journal.outcome = Some(MaintenanceOutcome::Original);
        self.log.write(journal, Some(etag))?;
        let mut report = self.report(journal)?;
        report["reason"] = json!(reason);
        Ok(report)
    }

    fn abort(&self, database: &Path) -> Result<Value, String> {
        let (mut journal, etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        if state.is_none() {
            return Err(fail(
                "maintenance_already_consumed",
                "the authority holds no handoff for this operation; a writer may already have started",
            ));
        }
        let lineage = observed.record.lineage.clone();
        let original = suffixed(database, &format!(".pre-maintenance-{}", self.op));
        if present(&original)? {
            let at_original = sha(&original)?;
            if journal.source.as_ref().map(|s| &s.sha256) != at_original.as_ref() {
                return Err(fail(
                    "maintenance_state_conflict",
                    "the preserved original does not match the journal",
                ));
            }
            if let Some(at_db) = sha(database)? {
                if journal.candidate.as_ref().map(|c| &c.sha256) != Some(&at_db) {
                    return Err(fail(
                        "maintenance_state_conflict",
                        "the database is neither the original nor the journaled candidate",
                    ));
                }
                std::fs::remove_file(database).map_err(io("remove the candidate"))?;
            }
            rename_no_replace(&original, database).map_err(io("reinstall the original"))?;
            let parent = database
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            sync_directory(parent).map_err(io("sync the database directory"))?;
        }
        let work = suffixed(database, &format!(".maintenance-{}", self.op));
        let _ = std::fs::remove_dir_all(work);
        self.hand_off_original(database, &mut journal, &etag, &lineage, "aborted")
    }

    fn discard(&self) -> Result<Value, String> {
        let (mut journal, etag) = self.journal()?;
        let (observed, state) = self.handoff()?;
        if state.is_some() {
            self.store
                .maintenance_discard(&observed, &self.op)
                .map_err(describe)?;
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
        // Only a maintenance claim consumes a handoff at the frozen epoch
        // (discard moves past it), so a writer there, or any later epoch,
        // proves the installed file was taken over.
        let consumed = observed.record.epoch > journal.frozen_epoch
            || (observed.record.epoch == journal.frozen_epoch
                && observed.record.writer_id.is_some());
        if state.is_some() || !matches!(journal.step, Step::Ready | Step::Aborted) || !consumed {
            return Err(fail(
                "maintenance_not_consumed",
                "finalize needs the handoff claimed by the writer started from it",
            ));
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
        let (journal, _) = self.journal()?;
        self.report(&journal)
    }
}

#[cfg(test)]
mod tests;
