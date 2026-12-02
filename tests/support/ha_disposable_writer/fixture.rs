//! The per-case fixture. It owns a fresh container pair (with a roster that
//! is durable before each create), a private root outside the checkout, the
//! emulator key file, control capabilities, its children and their watchdog.
//! Success removes exactly the owned tree and containers. A failure retains
//! the tree, removes secret files, writes a manifest, proves a secret scan
//! and only then copies evidence for the CI artifact and deletes containers.

use super::blob::{BlobClient, ContainerApi, ContainerPair};
use super::capability::{Capability, RunId};
use super::endpoint::{self, Emulator};
use super::evidence::{self, ScanReport, SecretSet};
use super::process::{DRAIN_GRACE, WriterHandle, WriterProcess, WriterSpec};
use super::watchdog::Watchdog;
use super::{HarnessError, HarnessResult, Kind, slug};
use serde_json::{Value, json};
use std::any::Any;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Where failed cases copy their evidence for the CI artifact.
pub const EVIDENCE_VAR: &str = "VLITE_HA_S7_EVIDENCE_DIR";
pub const DEFAULT_BUDGET: Duration = Duration::from_secs(60);
const CLEANUP_BUDGET: Duration = Duration::from_secs(30);
const FINISH_TERM: Duration = Duration::from_secs(20);
const FINISH_KILL: Duration = Duration::from_secs(10);
const DROP_KILL: Duration = Duration::from_secs(5);
const ROSTER: &str = "containers.roster";
const KEY_FILE: &str = "secrets/emulator.key";

/// Called before each container create with its index, its name and the
/// roster's path.
pub type CreateObserver = dyn FnMut(usize, &str, &Path) -> HarnessResult<()>;

/// Where a failure's evidence is copied.
#[derive(Clone, Debug, Default)]
pub enum ArtifactDir {
    /// `VLITE_HA_S7_EVIDENCE_DIR`, when set and nonempty.
    #[default]
    FromEnv,
    At(PathBuf),
    Disabled,
}

impl ArtifactDir {
    fn resolve(self) -> HarnessResult<Option<PathBuf>> {
        let dir = match self {
            Self::FromEnv => match std::env::var_os(EVIDENCE_VAR) {
                Some(dir) if !dir.is_empty() => PathBuf::from(dir),
                _ => return Ok(None),
            },
            Self::At(dir) => dir,
            Self::Disabled => return Ok(None),
        };
        if !dir.is_absolute() {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("the evidence directory {} must be absolute", dir.display()),
            ));
        }
        Ok(Some(dir))
    }
}

pub struct FixtureOptions {
    /// The case's budget; the watchdog fires when it runs out.
    pub budget: Duration,
    pub artifact_dir: ArtifactDir,
    /// A preselected pair; self-tests use it to provoke a 409.
    pub pair: Option<ContainerPair>,
    pub before_create: Option<Box<CreateObserver>>,
}

impl Default for FixtureOptions {
    fn default() -> Self {
        Self {
            budget: DEFAULT_BUDGET,
            artifact_dir: ArtifactDir::FromEnv,
            pair: None,
            before_create: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerState {
    /// Recorded before its create was sent.
    Intended,
    /// Created by this fixture (201).
    Created,
    /// It already existed (409): another owner's, never deleted.
    Foreign,
    /// The create was refused with another status.
    NotCreated,
    /// The create's outcome is unknown, so cleanup must try.
    Unknown,
    /// Deleted by cleanup (202).
    Deleted,
    /// Already gone at cleanup (404).
    Missing,
    /// Cleanup failed; still owned.
    CleanupFailed,
}

impl ContainerState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Intended => "intended",
            Self::Created => "created",
            Self::Foreign => "foreign",
            Self::NotCreated => "not-created",
            Self::Unknown => "unknown",
            Self::Deleted => "deleted",
            Self::Missing => "missing",
            Self::CleanupFailed => "cleanup-failed",
        }
    }

    /// Whether cleanup must delete it.
    pub fn owned(self) -> bool {
        matches!(self, Self::Created | Self::Unknown | Self::CleanupFailed)
    }
}

#[derive(Clone, Debug)]
pub struct RosterEntry {
    pub role: &'static str,
    pub name: String,
    pub state: ContainerState,
    pub detail: Option<String>,
}

/// The durable record of the containers a fixture intends, owns and cleans.
#[derive(Debug)]
pub struct Roster {
    path: PathBuf,
    endpoint: String,
    entries: Vec<RosterEntry>,
}

impl Roster {
    pub fn new(path: PathBuf, endpoint: &str, pair: &ContainerPair) -> Self {
        let entry = |role, name: &str| RosterEntry {
            role,
            name: name.to_owned(),
            state: ContainerState::Intended,
            detail: None,
        };
        Self {
            path,
            endpoint: endpoint.to_owned(),
            entries: vec![entry("data", pair.data()), entry("coord", pair.coord())],
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn entries(&self) -> &[RosterEntry] {
        &self.entries
    }

    fn containers_json(&self) -> Value {
        self.entries
            .iter()
            .map(|entry| {
                json!({
                    "role": entry.role,
                    "name": entry.name,
                    "state": entry.state.as_str(),
                    "detail": entry.detail,
                })
            })
            .collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "schema": "vlite.ha-s7-roster/1",
            "endpoint": self.endpoint,
            "containers": self.containers_json(),
        })
    }

    pub fn persist(&self) -> HarnessResult<()> {
        evidence::write_json(&self.path, &self.to_json(), Kind::Fixture)
    }

    /// Creates each container in order. The whole intent is durable before
    /// the first create, and each outcome is durable before the next create.
    /// Any outcome but 201 refuses; a 409 container is never deleted.
    pub fn create_all(
        &mut self,
        api: &dyn ContainerApi,
        observer: &mut CreateObserver,
        deadline: Instant,
    ) -> HarnessResult<()> {
        self.persist()?;
        for index in 0..self.entries.len() {
            let name = self.entries[index].name.clone();
            observer(index, &name, &self.path)?;
            let outcome = api.create(&name, deadline);
            let entry = &mut self.entries[index];
            let refusal = match outcome {
                Ok(201) => {
                    entry.state = ContainerState::Created;
                    None
                }
                Ok(409) => {
                    entry.state = ContainerState::Foreign;
                    entry.detail = Some("create answered 409: it already existed".into());
                    Some(format!(
                        "creating container {name} answered 409 Conflict: another owner holds it, \
                         so the fixture refuses and never deletes it"
                    ))
                }
                Ok(status) => {
                    entry.state = ContainerState::NotCreated;
                    entry.detail = Some(format!("create answered {status}"));
                    Some(format!(
                        "creating container {name} answered {status}, not 201"
                    ))
                }
                Err(error) => {
                    entry.state = ContainerState::Unknown;
                    entry.detail = Some(error.message().to_owned());
                    Some(format!(
                        "creating container {name} has an unknown outcome: {}",
                        error.message()
                    ))
                }
            };
            self.persist()?;
            if let Some(refusal) = refusal {
                return Err(HarnessError::new(Kind::Containers, refusal));
            }
        }
        Ok(())
    }

    /// Deletes every owned container, and only those; 202 and 404 end
    /// ownership. The outcome is durable.
    pub fn cleanup(&mut self, api: &dyn ContainerApi, deadline: Instant) -> HarnessResult<()> {
        let mut failures = Vec::new();
        for entry in &mut self.entries {
            if !entry.state.owned() {
                continue;
            }
            match api.delete(&entry.name, deadline) {
                Ok(202) => entry.state = ContainerState::Deleted,
                Ok(404) => entry.state = ContainerState::Missing,
                Ok(status) => {
                    entry.state = ContainerState::CleanupFailed;
                    entry.detail = Some(format!("delete answered {status}"));
                    failures.push(format!("{} answered {status}", entry.name));
                }
                Err(error) => {
                    entry.state = ContainerState::CleanupFailed;
                    entry.detail = Some(error.message().to_owned());
                    failures.push(format!("{}: {}", entry.name, error.message()));
                }
            }
        }
        let persisted = self.persist();
        if !failures.is_empty() {
            return Err(HarnessError::new(
                Kind::Containers,
                format!(
                    "container cleanup failed, so they stay owned in {}: {}",
                    self.path.display(),
                    failures.join("; ")
                ),
            ));
        }
        persisted
    }
}

/// What a failure left behind.
#[derive(Debug)]
pub struct Retained {
    pub case: String,
    pub root: PathBuf,
    pub manifest: PathBuf,
    /// The copy for the CI artifact, made only after a passing secret scan.
    pub artifact: Option<PathBuf>,
    pub scan: Option<ScanReport>,
    pub problems: Vec<String>,
}

impl Retained {
    pub fn describe(&self) -> String {
        let mut text = format!(
            "S7 case {} retained its evidence at {} (manifest {})",
            self.case,
            self.root.display(),
            self.manifest.display()
        );
        if let Some(artifact) = &self.artifact {
            text.push_str(&format!("; artifact copy {}", artifact.display()));
        }
        if !self.problems.is_empty() {
            text.push_str(&format!("; problems: {}", self.problems.join("; ")));
        }
        text
    }
}

pub struct Fixture {
    case: String,
    id: String,
    root: PathBuf,
    deadline: Instant,
    emulator: Emulator,
    blob: BlobClient,
    pair: ContainerPair,
    roster: Roster,
    key_file: PathBuf,
    secrets: SecretSet,
    capabilities: Vec<Capability>,
    writers: Vec<WriterHandle>,
    watchdog: Watchdog,
    artifact_dir: Option<PathBuf>,
    removed_secret_files: Vec<String>,
    finished: bool,
}

impl fmt::Debug for Fixture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fixture")
            .field("case", &self.case)
            .field("root", &self.root)
            .field("containers", &self.pair)
            .field(
                "capabilities",
                &self
                    .capabilities
                    .iter()
                    .map(|capability| capability.run().as_str())
                    .collect::<Vec<_>>(),
            )
            .field(
                "writers",
                &self
                    .writers
                    .iter()
                    .map(|writer| writer.cell().describe())
                    .collect::<Vec<_>>(),
            )
            .field("secrets", &self.secrets)
            .finish_non_exhaustive()
    }
}

/// This crate's checkout.
pub fn checkout_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Refuses a temporary parent inside the checkout; evidence stays outside it.
pub fn outside_checkout(parent: &Path, checkout: &Path) -> HarnessResult<PathBuf> {
    let canonical = |path: &Path| {
        path.canonicalize().map_err(|error| {
            HarnessError::io(
                Kind::Fixture,
                &format!("resolve {}", path.display()),
                &error,
            )
        })
    };
    let (parent, checkout) = (canonical(parent)?, canonical(checkout)?);
    if parent.starts_with(&checkout) {
        return Err(HarnessError::new(
            Kind::Fixture,
            format!(
                "the temporary parent {} is inside the checkout {}; fixture roots and evidence \
                 must stay outside it",
                parent.display(),
                checkout.display()
            ),
        ));
    }
    Ok(parent)
}

/// The root a case's fixture uses for container pair `id`.
pub fn root_for(case: &str, id: &str) -> PathBuf {
    std::env::temp_dir().join(format!("dd009-s7-{}-{id}", slug(case, 32)))
}

fn cleanup_deadline() -> Instant {
    Instant::now() + CLEANUP_BUDGET
}

fn private_dir(path: &Path) -> HarnessResult<()> {
    DirBuilder::new().mode(0o700).create(path).map_err(|error| {
        HarnessError::io(Kind::Fixture, &format!("create {}", path.display()), &error)
    })
}

/// The root's private subdirectories and the emulator key file.
fn prepare(root: &Path, emulator: &Emulator) -> HarnessResult<PathBuf> {
    for dir in ["logs", "control", "secrets"] {
        private_dir(&root.join(dir))?;
    }
    let key_file = root.join(KEY_FILE);
    let failed = |error: std::io::Error| {
        HarnessError::io(
            Kind::Fixture,
            &format!("write {}", key_file.display()),
            &error,
        )
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(&key_file)
        .map_err(failed)?;
    file.write_all(emulator.key_text().as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(failed)?;
    Ok(key_file)
}

impl Fixture {
    pub fn with_options(case: &str, options: FixtureOptions) -> HarnessResult<Self> {
        let emulator = endpoint::gate_from_env()?;
        outside_checkout(&std::env::temp_dir(), &checkout_dir())?;
        let artifact_dir = options.artifact_dir.resolve()?;
        let pair = match options.pair {
            Some(pair) => pair,
            None => ContainerPair::fresh()?,
        };
        let deadline = Instant::now() + options.budget;
        let root = root_for(case, pair.id());
        // Never create_dir_all: a fresh root or a refusal.
        private_dir(&root)?;
        let prepared = prepare(&root, &emulator).and_then(|key_file| {
            Watchdog::start(case, deadline).map(|watchdog| (key_file, watchdog))
        });
        let (key_file, watchdog) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                let _ = fs::remove_dir_all(&root);
                return Err(error);
            }
        };
        let blob = BlobClient::new(&emulator);
        let mut roster = Roster::new(root.join(ROSTER), emulator.endpoint(), &pair);
        let mut observer = options
            .before_create
            .unwrap_or_else(|| Box::new(|_, _, _| Ok(())));
        if let Err(error) = roster.create_all(&blob, observer.as_mut(), deadline) {
            drop(watchdog);
            return Err(match roster.cleanup(&blob, cleanup_deadline()) {
                Ok(()) => {
                    let _ = fs::remove_dir_all(&root);
                    error
                }
                Err(cleanup) => HarnessError::new(
                    error.kind(),
                    format!(
                        "{}; cleanup failed too, so {} is retained: {}",
                        error.message(),
                        root.display(),
                        cleanup.message()
                    ),
                ),
            });
        }
        let mut secrets = SecretSet::default();
        secrets.add(
            "emulator key (text)",
            emulator.key_text().as_bytes().to_vec(),
        );
        secrets.add("emulator key (bytes)", emulator.key().to_vec());
        Ok(Self {
            case: case.to_owned(),
            id: pair.id().to_owned(),
            root,
            deadline,
            emulator,
            blob,
            pair,
            roster,
            key_file,
            secrets,
            capabilities: Vec::new(),
            writers: Vec::new(),
            watchdog,
            artifact_dir,
            removed_secret_files: Vec::new(),
            finished: false,
        })
    }

    pub fn case(&self) -> &str {
        &self.case
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    pub fn emulator(&self) -> &Emulator {
        &self.emulator
    }

    /// The fixture's client; clones share its request journal.
    pub fn blob(&self) -> &BlobClient {
        &self.blob
    }

    pub fn containers(&self) -> &ContainerPair {
        &self.pair
    }

    /// `secrets/emulator.key`, removed before any packaging.
    pub fn key_file(&self) -> &Path {
        &self.key_file
    }

    pub fn watchdog(&self) -> &Watchdog {
        &self.watchdog
    }

    /// A fresh capability in `control/`; its token joins the secret set.
    pub fn capability(&mut self, label: &str) -> HarnessResult<Capability> {
        let capability = Capability::create(&self.root.join("control"), RunId::fresh(label)?)?;
        for (label, bytes) in capability.needles() {
            self.secrets.add(label, bytes);
        }
        self.capabilities.push(capability.clone());
        Ok(capability)
    }

    /// Spawns a child the fixture and its watchdog own.
    pub fn spawn_writer(&mut self, label: &str, spec: WriterSpec) -> HarnessResult<WriterProcess> {
        let valid = (1..=40).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("writer label {label:?} is not 1-40 of [a-z0-9-]"),
            ));
        }
        let process = WriterProcess::spawn(
            label,
            &spec,
            &self.root,
            &self.root.join("logs"),
            &self.secrets,
        )?;
        self.writers.push(process.handle());
        self.watchdog.watch(process.cell())?;
        Ok(process)
    }

    /// Success: stops every child, removes secret files and the owned
    /// containers, then exactly the owned tree. Any problem on the way is a
    /// failure, and its evidence is retained.
    pub fn finish(mut self) -> HarnessResult<()> {
        self.finished = true;
        let mut problems = Vec::new();
        let mut all_reaped = true;
        for writer in &self.writers {
            if let Err(error) = writer.cell().terminate(FINISH_TERM, FINISH_KILL) {
                all_reaped = false;
                problems.push(error.to_string());
            }
            if !writer.drains_done(Instant::now() + DRAIN_GRACE) {
                problems.push(format!(
                    "the output drains of {} did not finish",
                    writer.cell().describe()
                ));
            }
        }
        if self.watchdog.cancel() {
            problems.push(format!(
                "the watchdog fired: {}",
                self.watchdog.actions().join("; ")
            ));
        }
        self.remove_secret_files(&mut problems);
        if all_reaped && let Err(error) = self.roster.cleanup(&self.blob, cleanup_deadline()) {
            problems.push(error.to_string());
        }
        if problems.is_empty() {
            // remove_dir_all removes a symlink, never what it points to.
            match fs::remove_dir_all(&self.root) {
                Ok(()) => return Ok(()),
                Err(error) => problems.push(format!(
                    "remove the fixture root {}: {error}",
                    self.root.display()
                )),
            }
        }
        let reason = format!(
            "cleanup failed after functional success: {}",
            problems.join("; ")
        );
        let retained = self.fail_inner(&reason, problems, false);
        Err(HarnessError::new(
            Kind::Fixture,
            format!("{reason}; {}", retained.describe()),
        ))
    }

    /// Failure: retains the tree with its evidence and cleans the containers.
    pub fn fail(mut self, reason: &str) -> Retained {
        self.fail_inner(reason, Vec::new(), false)
    }

    fn remove_secret_files(&mut self, problems: &mut Vec<String>) {
        for capability in &self.capabilities {
            match capability.remove() {
                Ok(true) => self
                    .removed_secret_files
                    .push(evidence::relative(&self.root, capability.path())),
                Ok(false) => {}
                Err(error) => problems.push(error.to_string()),
            }
        }
        match fs::remove_file(&self.key_file) {
            Ok(()) => self
                .removed_secret_files
                .push(evidence::relative(&self.root, &self.key_file)),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => problems.push(format!(
                "remove {}: {error}",
                evidence::relative(&self.root, &self.key_file)
            )),
        }
    }

    fn fail_inner(&mut self, reason: &str, mut problems: Vec<String>, kill_now: bool) -> Retained {
        self.finished = true;
        let reason = self.secrets.redact(reason).0;
        // Every child stops before packaging, so its logs are complete.
        let mut all_reaped = true;
        let mut processes = Vec::new();
        for writer in &self.writers {
            let cell = writer.cell();
            let stopped = if kill_now {
                cell.kill(DROP_KILL)
            } else {
                cell.terminate(FINISH_TERM, FINISH_KILL)
            };
            let outcome = match stopped {
                Ok(termination) => termination.describe(),
                Err(error) => {
                    all_reaped = false;
                    problems.push(error.to_string());
                    format!("not reaped: {}", error.message())
                }
            };
            if !writer.drains_done(Instant::now() + DRAIN_GRACE) {
                problems.push(format!(
                    "the output drains of {} did not finish",
                    cell.describe()
                ));
            }
            processes.push(json!({
                "label": cell.label(),
                "pid": cell.pid(),
                "outcome": outcome,
                "logs": writer
                    .logs()
                    .iter()
                    .map(|log| evidence::relative(&self.root, log))
                    .collect::<Vec<_>>(),
                "secret_hits": writer.secret_hits(),
            }));
        }
        let fired = self.watchdog.cancel();
        let actions = self.watchdog.actions();
        if fired {
            problems.push(format!("the watchdog fired: {}", actions.join("; ")));
        }
        // Secret files never reach packaging.
        self.remove_secret_files(&mut problems);
        let manifest = self.root.join("manifest.json");
        let redacted: Vec<String> = problems
            .iter()
            .map(|problem| self.secrets.redact(problem).0)
            .collect();
        let manifest_json = json!({
            "schema": "vlite.ha-s7-evidence/1",
            "case": self.case,
            "fixture": self.id,
            "outcome": "failed",
            "reason": reason,
            "root": self.root.display().to_string(),
            "emulator": self.emulator.endpoint(),
            "containers": self.roster.containers_json(),
            "processes": processes,
            "removed_secret_files": self.removed_secret_files,
            "watchdog": {"fired": fired, "actions": actions},
            "problems": redacted,
        });
        if let Err(error) = evidence::write_json(&manifest, &manifest_json, Kind::Evidence) {
            problems.push(error.to_string());
        }
        // The scan must pass before anything is copied for upload.
        let mut scan = None;
        let mut artifact = None;
        match self.scan_and_record() {
            Ok(report) => {
                scan = Some(report);
                if let Some(dir) = &self.artifact_dir {
                    match self.copy_artifact(dir) {
                        Ok(copy) => artifact = Some(copy),
                        Err(error) => problems.push(error.to_string()),
                    }
                }
            }
            Err(error) => problems.push(error.to_string()),
        }
        // Containers go only after packaging, and only once every child is
        // reaped: a live child might still use them.
        let cleanup = if all_reaped {
            self.roster.cleanup(&self.blob, cleanup_deadline()).err()
        } else {
            Some(HarnessError::new(
                Kind::Containers,
                "containers retained: a child may still be using them",
            ))
        };
        if let Some(error) = &cleanup {
            problems.push(error.to_string());
        }
        let cleanup_path = self.root.join("cleanup.json");
        let cleanup_json = json!({
            "schema": "vlite.ha-s7-cleanup/1",
            "containers": self.roster.containers_json(),
            "error": cleanup.map(|error| error.to_string()),
        });
        match evidence::write_json(&cleanup_path, &cleanup_json, Kind::Evidence) {
            Ok(()) => {
                if let Some(copy) = &artifact
                    && let Err(error) =
                        self.copy_late(copy, &[cleanup_path, self.roster.path().to_path_buf()])
                {
                    problems.push(error.to_string());
                }
            }
            Err(error) => problems.push(error.to_string()),
        }
        Retained {
            case: self.case.clone(),
            root: self.root.clone(),
            manifest,
            artifact,
            scan,
            problems,
        }
    }

    /// Scans the retained tree and records the report, scanned too.
    fn scan_and_record(&self) -> HarnessResult<ScanReport> {
        let report = self.secrets.scan_tree(&self.root)?;
        let path = self.root.join("secret-scan.json");
        let json = json!({
            "schema": "vlite.ha-s7-secret-scan/1",
            "self_check": "passed",
            "files": report.files,
            "directories": report.directories,
            "bytes": report.bytes,
            "needles": report.needles,
            "labels": self.secrets.labels(),
        });
        evidence::write_json(&path, &json, Kind::Evidence)?;
        self.secrets.scan_paths(&self.root, &[path])?;
        Ok(report)
    }

    /// Copies the evidence (never a database or a secret file) for the CI
    /// artifact, then scans the copy; a copy that fails is removed.
    fn copy_artifact(&self, dir: &Path) -> HarnessResult<PathBuf> {
        let failed = |what: &str, error: std::io::Error| {
            HarnessError::io(Kind::Evidence, &format!("{what} for the artifact"), &error)
        };
        fs::create_dir_all(dir).map_err(|error| failed("create the evidence directory", error))?;
        let name = self.root.file_name().unwrap_or_default();
        let copy = dir.join(name);
        fs::create_dir(&copy).map_err(|error| failed("create the case directory", error))?;
        match self.fill_artifact(&copy) {
            Ok(()) => Ok(copy),
            Err(error) => {
                let _ = fs::remove_dir_all(&copy);
                Err(error.context("the artifact copy was removed"))
            }
        }
    }

    fn fill_artifact(&self, copy: &Path) -> HarnessResult<()> {
        for file in ["manifest.json", "secret-scan.json", ROSTER] {
            copy_file(&self.root.join(file), &copy.join(file))?;
        }
        copy_tree(&self.root.join("logs"), &copy.join("logs"))?;
        self.secrets.scan_tree(copy).map(|_| ())
    }

    /// Adds files written after the artifact copy, once they scan clean.
    fn copy_late(&self, copy: &Path, paths: &[PathBuf]) -> HarnessResult<()> {
        self.secrets.scan_paths(&self.root, paths)?;
        for path in paths {
            let name = path.file_name().unwrap_or_default();
            copy_file(path, &copy.join(name))?;
        }
        Ok(())
    }
}

fn copy_file(from: &Path, to: &Path) -> HarnessResult<()> {
    let refused = |why: String| {
        HarnessError::new(
            Kind::Evidence,
            format!("copy {} for the artifact: {why}", from.display()),
        )
    };
    let meta = fs::symlink_metadata(from).map_err(|error| refused(error.to_string()))?;
    if !meta.file_type().is_file() {
        return Err(refused("not a regular file".into()));
    }
    fs::copy(from, to)
        .map(|_| ())
        .map_err(|error| refused(error.to_string()))
}

fn copy_tree(from: &Path, to: &Path) -> HarnessResult<()> {
    fs::create_dir(to).map_err(|error| {
        HarnessError::io(Kind::Evidence, &format!("create {}", to.display()), &error)
    })?;
    let entries = fs::read_dir(from).map_err(|error| {
        HarnessError::io(Kind::Evidence, &format!("read {}", from.display()), &error)
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            HarnessError::io(Kind::Evidence, &format!("read {}", from.display()), &error)
        })?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        let kind = fs::symlink_metadata(&path)
            .map_err(|error| {
                HarnessError::io(Kind::Evidence, &format!("stat {}", path.display()), &error)
            })?
            .file_type();
        if kind.is_dir() {
            copy_tree(&path, &target)?;
        } else {
            copy_file(&path, &target)?;
        }
    }
    Ok(())
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        // Dropped while a test unwinds or returns early: kill at once, retain
        // the evidence, never panic.
        let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
            self.fail_inner(
                "the fixture was dropped without finish or fail",
                Vec::new(),
                true,
            )
        }));
        let note = match outcome {
            Ok(retained) => retained.describe(),
            Err(_) => format!(
                "packaging panicked; the root {} is retained",
                self.root.display()
            ),
        };
        let _ = writeln!(std::io::stderr(), "S7 fixture {}: {note}", self.case);
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a non-string panic".into())
}

/// Runs `body` in a fresh fixture: success finishes it, an error or a panic
/// fails it (retaining evidence) and fails the test.
pub fn run_case(case: &str, body: impl FnOnce(&mut Fixture) -> HarnessResult<()>) {
    let mut fixture = Fixture::with_options(case, FixtureOptions::default())
        .unwrap_or_else(|error| panic!("S7 case {case}: the fixture refused: {error}"));
    match panic::catch_unwind(AssertUnwindSafe(|| body(&mut fixture))) {
        Ok(Ok(())) => {
            if let Err(error) = fixture.finish() {
                panic!("S7 case {case}: {error}");
            }
        }
        Ok(Err(error)) => {
            let retained = fixture.fail(&format!("the case failed: {error}"));
            panic!("S7 case {case} failed: {error}\n{}", retained.describe());
        }
        Err(payload) => {
            let retained = fixture.fail(&format!(
                "the case panicked: {}",
                panic_text(payload.as_ref())
            ));
            eprintln!("{}", retained.describe());
            panic::resume_unwind(payload);
        }
    }
}
