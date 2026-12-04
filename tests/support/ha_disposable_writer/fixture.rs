//! The per-case fixture. It owns a fresh container pair (with a roster that
//! is durable before each create), a private root outside the checkout, the
//! emulator key file, control capabilities, its children and their watchdog.
//! The fixture, and with it its failure path, exists before the first
//! container operation, so a setup error or panic also retains evidence,
//! removes secret files and cleans exactly the owned containers.
//! Success removes exactly the owned tree and containers. A failure retains
//! the tree, removes secret files, writes a manifest, proves a secret scan
//! and only then copies evidence for the CI artifact and deletes containers;
//! a final scan then covers every retained file, and an artifact survives
//! only if it passes. A container is deleted only when this fixture proved
//! it created it (201): an uncertain create is retained and reported as a
//! possible leak, never deleted. Every diagnostic is redacted.
//! Authority files and the real operator commands (`authority init`,
//! `show`, and through `bootstrap` `seed-publish` and `prepare-transfer`)
//! serve the self-tests and the rows; the harness never fabricates
//! authority JSON.

use super::blob::{BlobClient, BlobItem, BlobObject, BlobReader, ContainerApi, ContainerPair};
use super::capability::{Capability, RunId};
use super::capacity::{CapacityFile, CapacityOptions};
use super::endpoint::{self, Emulator};
use super::evidence::{self, ScanReport, SecretSet};
use super::frames;
use super::image_root::{self, ScratchDatabase};
use super::process::{ChildCell, DRAIN_GRACE, WriterHandle, WriterProcess, WriterSpec, exit_text};
use super::watchdog::Watchdog;
use super::{HarnessError, HarnessResult, Kind, fresh_bytes, hex, slug};
use serde_json::{Value, json};
use std::any::Any;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::Arc;
use std::time::{Duration, Instant};
use vlite::server::AttemptView;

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

/// Self-test only: wraps the fixture's container client to inject faults
/// into its creates and deletes. The wrapper forwards to the client it is
/// given, whose clones share one request journal.
pub type ContainerWrapper = dyn FnOnce(BlobClient) -> Box<dyn ContainerApi + Send>;

/// The writer profile an authority is created for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriterProfile {
    /// An unmarked record, for a legacy writer.
    Legacy,
    DisposableV1,
}

/// One writer authority's files: its target and archive policy, under
/// `authority-<label>/`, the fixture's emulator key file, and the image root
/// inside a private `a/` (the writer creates the root itself). The
/// installation is 16 lowercase hex digits, the only form a writer's archive
/// runtime accepts (`seed_installation`). `lineage` is `authority init`'s
/// input only: a seed publication's lineage is one of its outputs
/// (`bootstrap::Bootstrap::lineage`).
#[derive(Clone, Debug)]
pub struct AuthorityFiles {
    pub dir: PathBuf,
    pub target: PathBuf,
    pub policy: PathBuf,
    pub key: PathBuf,
    pub image_root: PathBuf,
    pub installation_id: String,
    pub scope_id: String,
    pub lineage: String,
}

impl AuthorityFiles {
    /// A disposable-v1 writer of this authority.
    pub fn disposable(&self) -> WriterSpec {
        WriterSpec::disposable(&self.image_root, &self.target, &self.key, &self.policy)
    }

    /// These files for another writer of the same authority, on its own
    /// image root `<root>/writer-images` beside A's `a/` (section 1:
    /// ordinary A/B cases share no image state). `root` is one to eight of
    /// `[a-z0-9]`, and is created new, owner-only, so an existing root,
    /// A's `a/` included, is refused.
    pub fn writer_root(&self, root: &str) -> HarnessResult<AuthorityFiles> {
        let valid = (1..=8).contains(&root.len())
            && root
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        if !valid {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("writer root {root:?} is not 1-8 of [a-z0-9]"),
            ));
        }
        let dir = self.dir.join(root);
        private_dir(&dir)?;
        Ok(AuthorityFiles {
            image_root: dir.join("writer-images"),
            ..self.clone()
        })
    }

    /// `--target-file <target> --shared-key-file <key>`: the store options
    /// of an operator command.
    pub fn store_args(&self) -> Vec<OsString> {
        vec![
            "--target-file".into(),
            self.target.clone().into(),
            "--shared-key-file".into(),
            self.key.clone().into(),
        ]
    }
}

/// The archive policy an authority's writers run under: snapshots and the
/// continuous archive enabled, at the given intervals, with the disposable
/// writer's caps. Retention and scheduled drills are always off, so a row
/// never sees a collection or a drill. The defaults keep every timer a day
/// away, so a row's archive operations are the ones it triggers, with the
/// caps of 32 commits and 8 MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyOptions {
    pub interval_secs: u64,
    pub archive_interval_secs: u64,
    pub max_unarchived_commits: u64,
    pub max_unarchived_bytes: u64,
}

impl Default for PolicyOptions {
    fn default() -> Self {
        Self {
            interval_secs: 86_400,
            archive_interval_secs: 86_400,
            max_unarchived_commits: 32,
            max_unarchived_bytes: 8 * 1024 * 1024,
        }
    }
}

impl PolicyOptions {
    /// The policy document for `target`.
    pub fn policy(&self, target: &Value) -> Value {
        json!({
            "target": target,
            "enabled": true,
            "interval_secs": self.interval_secs,
            "retention_enabled": false,
            "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": self.archive_interval_secs},
            "disposable_writer": {
                "max_unarchived_commits": self.max_unarchived_commits,
                "max_unarchived_bytes": self.max_unarchived_bytes,
            },
        })
    }
}

/// A live child with a barrier or park still outstanding or unresolved: it
/// is killed at finish, never terminated into a possibly paused shutdown.
fn outstanding_in_live(writer: &WriterHandle) -> Option<Vec<String>> {
    let outstanding = writer.ledger()?.outstanding();
    (!outstanding.is_empty() && matches!(writer.cell().exited(), Ok(None))).then_some(outstanding)
}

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
    pub container_api: Option<Box<ContainerWrapper>>,
}

impl Default for FixtureOptions {
    fn default() -> Self {
        Self {
            budget: DEFAULT_BUDGET,
            artifact_dir: ArtifactDir::FromEnv,
            pair: None,
            before_create: None,
            container_api: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerState {
    /// Recorded before its create was sent.
    Intended,
    /// Created by this fixture (201): owned.
    Created,
    /// It already existed (409): another owner's, never deleted.
    Foreign,
    /// The create was refused with another status, or never sent.
    NotCreated,
    /// The create may have reached the emulator but its outcome was lost.
    /// Nothing proves this fixture created it, so it is never deleted: it is
    /// retained and reported as a possible leak.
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

    /// Whether cleanup must delete it: only what this fixture proved it
    /// created.
    pub fn owned(self) -> bool {
        matches!(self, Self::Created | Self::CleanupFailed)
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

    /// The containers this fixture may have created without proof: never
    /// deleted, retained and reported for reconciliation.
    pub fn possible_leaks(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|entry| entry.state == ContainerState::Unknown)
            .map(|entry| entry.name.clone())
            .collect()
    }

    /// Creates each container in order. The whole intent is durable before
    /// the first create, and each outcome is durable before the next create.
    /// Any outcome but 201 refuses; a 409 container is never deleted, and
    /// neither is one whose create may have been sent but whose outcome was
    /// lost.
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
            // In flight: a panic during the call leaves it a possible leak.
            self.entries[index].state = ContainerState::Unknown;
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
                Err(failure) if !failure.sent => {
                    entry.state = ContainerState::NotCreated;
                    entry.detail = Some(format!("create never sent: {}", failure.error.message()));
                    Some(format!(
                        "creating container {name} failed before anything was sent: {}",
                        failure.error.message()
                    ))
                }
                Err(failure) => {
                    entry.state = ContainerState::Unknown;
                    entry.detail = Some(format!(
                        "create may have reached the emulator, but its outcome was lost: {}",
                        failure.error.message()
                    ));
                    Some(format!(
                        "creating container {name} has an unknown outcome: {}. Nothing proves \
                         this fixture created it, so it is never deleted: it is retained and \
                         reported as a possible leak",
                        failure.error.message()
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
                Err(failure) => {
                    entry.state = ContainerState::CleanupFailed;
                    entry.detail = Some(failure.error.message().to_owned());
                    failures.push(format!("{}: {}", entry.name, failure.error.message()));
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

/// What a failure left behind. Every text in it is redacted.
#[derive(Debug)]
pub struct Retained {
    pub case: String,
    pub reason: String,
    pub root: PathBuf,
    pub manifest: PathBuf,
    /// The copy for the CI artifact. It survives only after the final secret
    /// scan of every retained file passed.
    pub artifact: Option<PathBuf>,
    /// The final scan, when every scan passed.
    pub scan: Option<ScanReport>,
    /// Containers whose create outcome was lost: never deleted.
    pub possible_leaks: Vec<String>,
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
        if !self.possible_leaks.is_empty() {
            text.push_str(&format!(
                "; possible container leaks, retained for reconciliation: {}",
                self.possible_leaks.join(", ")
            ));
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
    /// What creates and deletes the containers: the client, or a self-test's
    /// wrapper of it.
    api: Box<dyn ContainerApi + Send>,
    pair: ContainerPair,
    roster: Roster,
    key_file: PathBuf,
    secrets: SecretSet,
    capabilities: Vec<Capability>,
    writers: Vec<WriterHandle>,
    /// Every child's `--writer-image-root`, if it named one, with its cell:
    /// an attempt's scratch copy waits for every child on the attempt's root.
    image_roots: Vec<(Option<PathBuf>, Arc<ChildCell>)>,
    /// Each image root's generated capacity file, by root.
    capacity_files: BTreeMap<PathBuf, CapacityFile>,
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

/// The authority directory, label and root name of an image root laid out
/// as `<fixture root>/authority-<label>/<name>/writer-images`, with a label
/// of 1-24 of [a-z0-9-] and a name of 1-8 of [a-z0-9].
fn authority_layout(fixture_root: &Path, root: &Path) -> HarnessResult<(PathBuf, String, String)> {
    fn layout(fixture_root: &Path, root: &Path) -> Option<(PathBuf, String, String)> {
        if root.file_name()? != "writer-images" {
            return None;
        }
        let parent = root.parent()?;
        let dir = parent.parent()?;
        let name = parent.file_name()?.to_str()?;
        let label = dir.file_name()?.to_str()?.strip_prefix("authority-")?;
        let label_valid = (1..=24).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        let name_valid = (1..=8).contains(&name.len())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
        (dir.parent()? == fixture_root && label_valid && name_valid)
            .then(|| (dir.to_path_buf(), label.to_owned(), name.to_owned()))
    }
    layout(fixture_root, root).ok_or_else(|| {
        HarnessError::new(
            Kind::Fixture,
            format!(
                "the image root {} is not authority-<label>/<name>/writer-images in this \
                 fixture's root, so it has no generated capacity file; give the start its own",
                root.display()
            ),
        )
    })
}

/// A failed operator command as `Kind::Refused`, with the code its error
/// line names, if any.
fn operator_failure(label: &str, tool: &WriterProcess, status: &ExitStatus) -> HarnessError {
    let error = tool
        .refusal()
        .map(|refusal| refusal.error)
        .unwrap_or_else(|| "it printed no error line".into());
    let mut failure = HarnessError::new(
        Kind::Refused,
        format!(
            "operator {label} failed ({}): {}",
            exit_text(status),
            frames::clip(&error)
        ),
    )
    .with_pid(tool.pid());
    if let Some((code, _)) = error
        .split_once(": ")
        .filter(|(code, _)| frames::valid_code(code))
    {
        failure = failure.with_code(code);
    }
    failure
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
                // Nothing remote exists yet; the key file goes with the root.
                let _ = fs::remove_dir_all(&root);
                return Err(error);
            }
        };
        let blob = BlobClient::new(&emulator);
        let api: Box<dyn ContainerApi + Send> = match options.container_api {
            Some(wrap) => wrap(blob.clone()),
            None => Box::new(blob.clone()),
        };
        let mut secrets = SecretSet::default();
        secrets.add(
            "emulator key (text)",
            emulator.key_text().as_bytes().to_vec(),
        );
        secrets.add("emulator key (bytes)", emulator.key().to_vec());
        // The guard exists before the first container operation: a setup
        // error or a panic (an observer's too) retains evidence, removes the
        // secret files and cleans exactly the owned containers.
        let mut fixture = Self {
            case: case.to_owned(),
            id: pair.id().to_owned(),
            roster: Roster::new(root.join(ROSTER), emulator.endpoint(), &pair),
            root,
            deadline,
            emulator,
            blob,
            api,
            pair,
            key_file,
            secrets,
            capabilities: Vec::new(),
            writers: Vec::new(),
            image_roots: Vec::new(),
            capacity_files: BTreeMap::new(),
            watchdog,
            artifact_dir,
            removed_secret_files: Vec::new(),
            finished: false,
        };
        let mut observer = options
            .before_create
            .unwrap_or_else(|| Box::new(|_, _, _| Ok(())));
        let created = fixture
            .roster
            .create_all(fixture.api.as_ref(), observer.as_mut(), deadline);
        if let Err(error) = created {
            let retained = fixture.fail_inner(
                &format!("the fixture's containers could not be created: {error}"),
                Vec::new(),
                false,
            );
            return Err(HarnessError::new(
                error.kind(),
                format!("{}; {}", retained.reason, retained.describe()),
            ));
        }
        Ok(fixture)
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

    /// A read-only view of this fixture's two containers, its requests
    /// journaled with the fixture's client and bounded by its deadline.
    pub fn blobs(&self) -> BlobReader {
        BlobReader::new(&self.blob, &self.pair, self.deadline)
    }

    /// Every blob under `prefix` in `container`, one of this fixture's two:
    /// [`BlobReader::list`].
    pub fn list_blobs(&self, container: &str, prefix: &str) -> HarnessResult<Vec<BlobItem>> {
        self.blobs().list(container, prefix)
    }

    /// The exact bytes and ETag of `name` in `container`, one of this
    /// fixture's two: [`BlobReader::get`].
    pub fn get_blob(&self, container: &str, name: &str) -> HarnessResult<BlobObject> {
        self.blobs().get(container, name)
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

    /// Adds a secret the fixture did not create, such as a canary child's
    /// token, to everything it redacts and scans for.
    pub fn add_secret(&mut self, label: &str, bytes: Vec<u8>) {
        self.secrets.add(label, bytes);
    }

    /// A private copy of the regular file `source`, as `copies/<name>` in
    /// this fixture's root: created new and synced, the file 0600 and the
    /// directory 0700. A row works on the copy, never the original: A02's
    /// calibration serves a copy of H1's database. `name` is 1-64 of
    /// `[a-z0-9.-]`, starting with a letter or a digit. A source that is a
    /// link or not a regular file, a taken name and any other name are
    /// refused with `Kind::Fixture`, and no copy is left.
    pub fn private_copy(&self, source: &Path, name: &str) -> HarnessResult<PathBuf> {
        let valid = name.len() <= 64
            && name
                .bytes()
                .next()
                .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
            && name.bytes().all(|byte| {
                byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'.' || byte == b'-'
            });
        if !valid {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("copy name {name:?} is not 1-64 of [a-z0-9.-] from a letter or a digit"),
            ));
        }
        let refused = |why: &str| {
            HarnessError::new(Kind::Fixture, format!("copy {}: {why}", source.display()))
        };
        match fs::symlink_metadata(source) {
            Ok(meta) if meta.is_file() => {}
            Ok(_) => return Err(refused("not a regular file")),
            Err(error) => return Err(refused(&error.to_string())),
        }
        let dir = self.root.join("copies");
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(refused("copies/ is not a directory")),
            Err(error) if error.kind() == ErrorKind::NotFound => private_dir(&dir)?,
            Err(error) => return Err(HarnessError::io(Kind::Fixture, "inspect copies/", &error)),
        }
        let path = dir.join(name);
        let io = |what: &str, error: std::io::Error| {
            HarnessError::io(Kind::Fixture, &format!("{what} {}", path.display()), &error)
        };
        let mut input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(source)
            .map_err(|error| refused(&error.to_string()))?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|error| io("create", error))?;
        if let Err(error) = std::io::copy(&mut input, &mut output).and_then(|_| output.sync_all()) {
            let _ = fs::remove_file(&path);
            return Err(io("copy into", error));
        }
        Ok(path)
    }

    /// Request 9: a scratch copy of `attempt`'s database, as `copies/<name>`
    /// ([`Self::private_copy`]), opened read-only with the library
    /// ([`ScratchDatabase`]). The copy waits for every child this fixture
    /// started on `files.image_root`: while one has not exited and been
    /// reaped, or when none ever named that root, it is refused with
    /// `Kind::Fixture` and nothing is copied. Children on other roots do
    /// not hold it back. `attempt` must be one of the authority's attempts
    /// that the server's offline reader still reads
    /// ([`image_root::attempt_database`]). Only the copy is ever opened, and
    /// the library never writes it; a copy the library refuses stays in
    /// `copies/` as evidence.
    pub fn attempt_copy(
        &self,
        files: &AuthorityFiles,
        attempt: &AttemptView,
        name: &str,
    ) -> HarnessResult<ScratchDatabase> {
        let mut used = false;
        for (root, cell) in &self.image_roots {
            if root.as_deref() != Some(files.image_root.as_path()) {
                continue;
            }
            used = true;
            if cell.exited()?.is_none() {
                return Err(HarnessError::new(
                    Kind::Fixture,
                    format!(
                        "{} still runs on the image root {}: an attempt's scratch copy waits for every child on its root to exit",
                        cell.describe(),
                        files.image_root.display()
                    ),
                ));
            }
        }
        if !used {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!(
                    "no child of this fixture used the image root {}",
                    files.image_root.display()
                ),
            ));
        }
        let (source, now) = image_root::attempt_database(files, attempt)?;
        let copy = self.private_copy(&source, name)?;
        ScratchDatabase::open(copy, now)
    }

    /// Spawns a child the fixture and its watchdog own. A disposable-v1
    /// start with no capacity file of its own gets its image root's
    /// generated one ([`Self::generated_capacity`]) first.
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
        let spec = match spec.needs_capacity().map(Path::to_path_buf) {
            Some(root) => {
                let file = self.generated_capacity(&root)?;
                spec.capacity_file(&file.path)
            }
            None => spec,
        };
        let image_root = spec.image_root().map(Path::to_path_buf);
        let process = WriterProcess::spawn(
            label,
            &spec,
            &self.root,
            &self.root.join("logs"),
            &self.secrets,
        )?;
        self.writers.push(process.handle());
        self.image_roots
            .push((image_root, Arc::clone(process.cell())));
        self.watchdog.watch(process.cell())?;
        Ok(process)
    }

    /// The capacity file every disposable-v1 start on `root` takes unless
    /// it has its own (C2d makes the flag mandatory). The first call for a
    /// root generates it with the default [`CapacityOptions`]
    /// ([`Self::capacity_file`]'s probe and checks) as `capacity-<name>.json`
    /// in the authority's directory, probed by the operator
    /// `probe-<label>-<name>`; every later call, such as a restart on the
    /// same root, returns that same file. `root` must be
    /// `authority-<label>/<name>/writer-images` in this fixture's root, as
    /// [`AuthorityFiles`] lays it out; any other root is refused before
    /// anything is probed or written.
    pub fn generated_capacity(&mut self, root: &Path) -> HarnessResult<CapacityFile> {
        if let Some(file) = self.capacity_files.get(root) {
            return Ok(file.clone());
        }
        let (dir, label, name) = authority_layout(&self.root, root)?;
        let file = self.write_capacity(
            &format!("probe-{label}-{name}"),
            &dir.join(format!("capacity-{name}.json")),
            root,
            &CapacityOptions::default(),
        )?;
        self.capacity_files.insert(root.to_path_buf(), file.clone());
        Ok(file)
    }

    /// Writes one authority's target and archive policy for this fixture's
    /// container pair, under `authority-<label>/`, and creates its private
    /// `a/`. Its prefix and scope derive from the label and this fixture;
    /// its installation and lineage are fresh. The policy is the default
    /// [`PolicyOptions`].
    pub fn authority_files(&mut self, label: &str) -> HarnessResult<AuthorityFiles> {
        self.authority_files_with(label, &PolicyOptions::default())
    }

    /// [`Self::authority_files`] with an archive policy of `options`.
    pub fn authority_files_with(
        &mut self,
        label: &str,
        options: &PolicyOptions,
    ) -> HarnessResult<AuthorityFiles> {
        let valid = (1..=24).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("authority label {label:?} is not 1-24 of [a-z0-9-]"),
            ));
        }
        let dir = self.root.join(format!("authority-{label}"));
        private_dir(&dir)?;
        private_dir(&dir.join("a"))?;
        let target = json!({
            "account": endpoint::ACCOUNT,
            "container": self.pair.data(),
            "coordination_container": self.pair.coord(),
            "prefix": format!("s7/{label}/"),
            "endpoint": self.emulator.endpoint(),
            "auth": "emulator_shared_key",
        });
        let policy = options.policy(&target);
        let files = AuthorityFiles {
            target: dir.join("target.json"),
            policy: dir.join("policy.json"),
            key: self.key_file.clone(),
            image_root: dir.join("a").join("writer-images"),
            installation_id: hex(&fresh_bytes::<8>(Kind::Fixture)?),
            scope_id: format!("s7-{label}-{}", self.id),
            lineage: hex(&fresh_bytes::<8>(Kind::Fixture)?),
            dir,
        };
        evidence::write_json(&files.target, &target, Kind::Fixture)?;
        evidence::write_json(&files.policy, &policy, Kind::Fixture)?;
        Ok(files)
    }

    /// Creates the authority at E=1 with no base through the real
    /// `vlite-server authority init`, for `profile`, and returns the summary
    /// it printed.
    pub fn init_authority(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
        profile: WriterProfile,
    ) -> HarnessResult<Value> {
        let mut args: Vec<OsString> = vec!["authority".into(), "init".into()];
        args.extend(files.store_args());
        args.extend(
            [
                "--installation-id",
                files.installation_id.as_str(),
                "--scope-id",
                files.scope_id.as_str(),
                "--lineage",
                files.lineage.as_str(),
            ]
            .map(OsString::from),
        );
        if profile == WriterProfile::DisposableV1 {
            args.extend(["--writer-profile", "disposable-v1"].map(OsString::from));
        }
        self.operator(label, &args)
    }

    /// The summary `vlite-server authority show` prints for `files`.
    pub fn show_authority(&mut self, label: &str, files: &AuthorityFiles) -> HarnessResult<Value> {
        let mut args: Vec<OsString> = vec!["authority".into(), "show".into()];
        args.extend(files.store_args());
        self.operator(label, &args)
    }

    /// Runs an operator command of the server binary as an owned, watched
    /// child and returns the JSON document it printed. A failed command is
    /// `Kind::Refused`, with the code its error line names, if any.
    pub fn operator(&mut self, label: &str, args: &[OsString]) -> HarnessResult<Value> {
        let tool = self.spawn_writer(label, WriterSpec::tool(args.iter().cloned()))?;
        let (status, stdout) = tool.wait_tool(self.deadline)?;
        if !status.success() {
            return Err(operator_failure(label, &tool, &status));
        }
        serde_json::from_str(&stdout).map_err(|error| {
            HarnessError::new(
                Kind::Protocol,
                format!("operator {label} printed no JSON document: {error}"),
            )
            .with_pid(tool.pid())
        })
    }

    /// [`Self::operator`], returning the exact bytes the command printed on
    /// stdout, for a caller that hashes them.
    pub fn operator_bytes(&mut self, label: &str, args: &[OsString]) -> HarnessResult<Vec<u8>> {
        let tool = self.spawn_writer(label, WriterSpec::tool(args.iter().cloned()))?;
        let (status, stdout) = tool.wait_tool_bytes(self.deadline)?;
        if !status.success() {
            return Err(operator_failure(label, &tool, &status));
        }
        Ok(stdout)
    }

    /// Success: stops every child, removes secret files and the owned
    /// containers, then exactly the owned tree. Any problem on the way is a
    /// failure, and its evidence is retained. A live child with an
    /// outstanding barrier or park, or a broken journal, is such a problem.
    pub fn finish(mut self) -> HarnessResult<()> {
        self.finished = true;
        let mut problems = Vec::new();
        let mut all_reaped = true;
        for writer in &self.writers {
            let stopped = match outstanding_in_live(writer) {
                Some(outstanding) => {
                    problems.push(format!(
                        "{} still had outstanding barriers or parks at finish, so it was killed: \
                         {}",
                        writer.cell().describe(),
                        outstanding.join(", ")
                    ));
                    writer.cell().kill(FINISH_KILL)
                }
                None => writer.cell().terminate(FINISH_TERM, FINISH_KILL),
            };
            if let Err(error) = stopped {
                all_reaped = false;
                problems.push(error.to_string());
            }
            if !writer.drains_done(Instant::now() + DRAIN_GRACE) {
                problems.push(format!(
                    "the output drains of {} did not finish",
                    writer.cell().describe()
                ));
            }
            if let Some(violation) = writer.stdout_violation() {
                problems.push(format!(
                    "{} broke its stdout protocol: {violation}",
                    writer.cell().describe()
                ));
            }
            let violations = writer.capture().violations();
            if !violations.is_empty() {
                problems.push(format!(
                    "{} broke the control journal or refusal line protocol: {}",
                    writer.cell().describe(),
                    violations.join("; ")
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
        if all_reaped && let Err(error) = self.roster.cleanup(self.api.as_ref(), cleanup_deadline())
        {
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
            format!("{}; {}", retained.reason, retained.describe()),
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
            let outstanding = outstanding_in_live(writer);
            if let Some(outstanding) = &outstanding {
                problems.push(format!(
                    "{} still had outstanding barriers or parks, so it was killed: {}",
                    cell.describe(),
                    outstanding.join(", ")
                ));
            }
            let stopped = if kill_now || outstanding.is_some() {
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
            if let Some(violation) = writer.stdout_violation() {
                problems.push(format!(
                    "{} broke its stdout protocol: {violation}",
                    cell.describe()
                ));
            }
            let violations = writer.capture().violations();
            if !violations.is_empty() {
                problems.push(format!(
                    "{} broke the control journal or refusal line protocol: {}",
                    cell.describe(),
                    violations.join("; ")
                ));
            }
            let logs: Vec<String> = writer
                .logs()
                .iter()
                .map(PathBuf::as_path)
                .chain(writer.control_log())
                .map(|log| evidence::relative(&self.root, log))
                .collect();
            let mut entry = json!({
                "label": cell.label(),
                "pid": cell.pid(),
                "outcome": outcome,
                "logs": logs,
                "secret_hits": writer.secret_hits(),
            });
            if let (Value::Object(entry), Value::Object(more)) =
                (&mut entry, writer.evidence(&self.root))
            {
                entry.extend(more);
            }
            processes.push(entry);
        }
        let fired = self.watchdog.cancel();
        let actions = self.watchdog.actions();
        if fired {
            problems.push(format!("the watchdog fired: {}", actions.join("; ")));
        }
        // Secret files never reach packaging.
        self.remove_secret_files(&mut problems);
        let leaks = self.roster.possible_leaks();
        if !leaks.is_empty() {
            problems.push(format!(
                "possible container leaks: the create outcome of {} was lost, so nothing proves \
                 this fixture created them; they are retained, never deleted",
                leaks.join(", ")
            ));
        }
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
            "possible_leaks": leaks,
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
        match self.scan_and_record("initial") {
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
            self.roster
                .cleanup(self.api.as_ref(), cleanup_deadline())
                .err()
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
            "possible_leaks": self.roster.possible_leaks(),
            "error": cleanup.map(|error| self.secrets.redact(&error.to_string()).0),
        });
        if let Err(error) = evidence::write_json(&cleanup_path, &cleanup_json, Kind::Evidence) {
            problems.push(error.to_string());
        }
        // The final scan covers every retained file, the late ones included,
        // with or without an artifact copy, and its report lists them. The
        // copy gets the late files only if they pass; otherwise it is
        // withdrawn, so nothing unproven is uploaded.
        if scan.is_some() {
            match self.scan_and_record("final") {
                Ok(report) => {
                    scan = Some(report);
                    if let Some(copy) = &artifact
                        && let Err(error) = self.copy_late(copy)
                    {
                        problems.push(error.to_string());
                        artifact = None;
                    }
                }
                Err(error) => {
                    problems.push(error.to_string());
                    scan = None;
                    if let Some(copy) = artifact.take()
                        && let Err(error) = fs::remove_dir_all(&copy)
                    {
                        problems.push(format!(
                            "withdraw the artifact copy {}: {error}",
                            copy.display()
                        ));
                    }
                }
            }
        }
        Retained {
            case: self.case.clone(),
            reason,
            root: self.root.clone(),
            manifest,
            artifact,
            scan,
            possible_leaks: self.roster.possible_leaks(),
            problems: problems
                .iter()
                .map(|problem| self.secrets.redact(problem).0)
                .collect(),
        }
    }

    /// Scans the retained tree and records the report (`phase`, and every
    /// file it read), which is then scanned too.
    fn scan_and_record(&self, phase: &str) -> HarnessResult<ScanReport> {
        let report = self.secrets.scan_tree(&self.root)?;
        let path = self.root.join("secret-scan.json");
        let json = json!({
            "schema": "vlite.ha-s7-secret-scan/1",
            "phase": phase,
            "self_check": "passed",
            "files": report.files,
            "directories": report.directories,
            "bytes": report.bytes,
            "needles": report.needles,
            "labels": self.secrets.labels(),
            "paths": report.paths,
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

    /// Adds the files written after the artifact copy (cleanup, the final
    /// roster and the final scan report, all covered by the final scan) and
    /// scans the copy again. A copy that fails is withdrawn.
    fn copy_late(&self, copy: &Path) -> HarnessResult<()> {
        let late = ["cleanup.json", ROSTER, "secret-scan.json"];
        let copied = late
            .iter()
            .try_for_each(|file| copy_file(&self.root.join(file), &copy.join(file)))
            .and_then(|()| self.secrets.scan_tree(copy).map(|_| ()));
        copied.map_err(|error| {
            let _ = fs::remove_dir_all(copy);
            error.context("the artifact copy was withdrawn")
        })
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

/// Runs `body` in a fresh fixture with the default options
/// ([`run_case_with`]).
pub fn run_case(case: &str, body: impl FnOnce(&mut Fixture) -> HarnessResult<()>) {
    run_case_with(case, FixtureOptions::default(), body);
}

/// Runs `body` in a fresh fixture made with `options`: success finishes it,
/// an error or a panic fails it (retaining evidence) and fails the test.
/// What it prints is redacted.
pub fn run_case_with(
    case: &str,
    options: FixtureOptions,
    body: impl FnOnce(&mut Fixture) -> HarnessResult<()>,
) {
    let mut fixture = Fixture::with_options(case, options)
        .unwrap_or_else(|error| panic!("S7 case {case}: the fixture refused: {error}"));
    match panic::catch_unwind(AssertUnwindSafe(|| body(&mut fixture))) {
        Ok(Ok(())) => {
            if let Err(error) = fixture.finish() {
                panic!("S7 case {case}: {error}");
            }
        }
        Ok(Err(error)) => {
            let retained = fixture.fail(&format!("the case failed: {error}"));
            panic!(
                "S7 case {case} failed: {}\n{}",
                retained.reason,
                retained.describe()
            );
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
