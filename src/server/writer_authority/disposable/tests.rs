//! DD-009 S2c: a disposable writer's startup (interface section 9 steps 1 to
//! 11, decisions 9, 11, 16 and 20c, CR-S3-1 and CR-S5-S2a) against the
//! in-memory stores. Flow tests need a root that validates: Linux, or the
//! test-only `ha-fault-barriers` feature elsewhere. Default builds off Linux
//! refuse every root before the authority is read.
#![cfg_attr(
    all(not(target_os = "linux"), not(feature = "ha-fault-barriers")),
    allow(dead_code)
)]

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::server::{
    ServeMode,
    authority::Record,
    cloud_backup::{
        Blob, Cond, ObjectStore, StoreError,
        fake::{Fault, Memory, Op},
        restore_space_needed,
    },
    cloud_recovery::tests::{Env, checkpoint_ha, setup_ha_profiled},
    logs,
};

/// The S7 harness's own control client, for the gate tests that drive a
/// started control channel over the wire. `barrier::control_tests` loads the
/// same file as its own private module, which is intended: each test module
/// keeps its copy private.
#[cfg(all(unix, any(target_os = "linux", feature = "ha-fault-barriers")))]
#[allow(clippy::duplicate_mod)]
#[path = "../../../../tests/support/ha_control/mod.rs"]
mod client;

const AUTHORITY: &str = "vlite/prod/authority.json";
const PREFIX: &str = "vlite/prod/";
/// Decision 26: the claim receipt of the transferred fixtures' epoch 2.
const CLAIM: &str = "vlite/prod/writer-attempts/v1/e-00000000000000000002/claim.json";
const BUDGET: Option<(u64, u64)> = Some((8, 1 << 20));
const DISPOSABLE: Option<WriterProfile> = Some(WriterProfile::DisposableV1);

thread_local! {
    /// Whether this thread's next successful restore release reports its
    /// answer lost ([`lose_next_release`]).
    static LOSE_RELEASE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes this thread's next successful restore release answer
/// `Persistence`, as when C1's readback fails after its durable write.
fn lose_next_release() {
    LOSE_RELEASE.with(|lose| lose.set(true));
}

/// Consumed by `release_restore`: whether to report this release lost.
pub(super) fn lose_release_answer() -> bool {
    LOSE_RELEASE.with(|lose| lose.replace(false))
}

/// The coordination store as this writer sees it, counting its authority
/// record reads and attempted writes.
struct Counted {
    memory: Arc<Memory>,
    gets: AtomicUsize,
    puts: AtomicUsize,
}

impl ObjectStore for Counted {
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
        if name == AUTHORITY {
            self.gets.fetch_add(1, Ordering::SeqCst);
        }
        self.memory.get(name, max)
    }

    fn download(
        &self,
        name: &str,
        out: &mut dyn std::io::Write,
        max: u64,
    ) -> Result<u64, StoreError> {
        self.memory.download(name, out, max)
    }

    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
        if name == AUTHORITY {
            self.puts.fetch_add(1, Ordering::SeqCst);
        }
        self.memory.put(name, bytes, cond)
    }

    fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
        self.put(name, &std::fs::read(path).unwrap(), cond)
    }

    fn delete(&self, name: &str) -> Result<(), StoreError> {
        self.memory.delete(name)
    }

    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
        self.memory.list(prefix)
    }
}

/// A tenant's stores and authority, and a writer image root under a fresh
/// private directory with plenty of injected free space, and a capacity
/// file that admits every fixture base on it (slice C).
struct Fixture {
    env: Env,
    store: AuthorityStore,
    counted: Arc<Counted>,
    _parent: tempfile::TempDir,
    root: PathBuf,
    /// The root's key in C1's injections: its canonical path.
    key: PathBuf,
    capacity: PathBuf,
}

impl Fixture {
    /// A target created for `profile` whose published HA base (archived
    /// commits 5 and 6 included when `archived`) was transferred to E=2.
    fn transferred(profile: Option<WriterProfile>, archived: bool) -> Self {
        Self::chained(profile, u64::from(archived))
    }

    /// [`Self::transferred`] whose base chain holds `checkpoints` archived
    /// checkpoints of two commits each (5 and 6, then 7 and 8, ...).
    fn chained(profile: Option<WriterProfile>, checkpoints: u64) -> Self {
        let (env, store, claim) = setup_ha_profiled(profile);
        for n in 0..checkpoints {
            checkpoint_ha(&env, &store, &claim, 5 + 2 * n..=6 + 2 * n);
        }
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        Self::over(env, store)
    }

    /// A disposable target whose published HA base is a genuine encrypted
    /// baseline under `key` (`vlite.cloud-backup-ha-encrypted-manifest/1`,
    /// as a keyed writer publishes it), transferred to E=2.
    fn encrypted(key: &crate::EncryptionKey) -> Self {
        Self::encrypted_base(key, false)
    }

    fn encrypted_base(key: &crate::EncryptionKey, checkpoint: bool) -> Self {
        Self::encrypted_payloads(key, b"one", checkpoint.then_some(b"two"))
    }

    fn encrypted_payloads(
        key: &crate::EncryptionKey,
        first: &[u8],
        checkpoint: Option<&[u8]>,
    ) -> Self {
        Self::encrypted_seed(
            key,
            3,
            checkpoint.map(|tail| (&[0.0, 1.0, 0.0][..], tail)),
            |db| {
                db.put(1, &[1.0, 0.0, 0.0], first).unwrap();
            },
        )
    }

    fn encrypted_seed(
        key: &crate::EncryptionKey,
        dimensions: usize,
        checkpoint: Option<(&[f32], &[u8])>,
        seed: impl FnOnce(&mut crate::Database),
    ) -> Self {
        let mut env = crate::server::cloud_recovery::tests::setup();
        let (store, set_id) =
            Self::publish_encrypted(&env.sets, env.dir.path(), key, dimensions, checkpoint, seed);
        env.set_id = set_id;
        Self::over(env, store)
    }

    fn publish_encrypted(
        sets: &crate::server::cloud_backup::Sets,
        dir: &Path,
        key: &crate::EncryptionKey,
        dimensions: usize,
        checkpoint: Option<(&[f32], &[u8])>,
        seed: impl FnOnce(&mut crate::Database),
    ) -> (AuthorityStore, String) {
        use crate::server::{
            cloud_backup::{
                HA_ENCRYPTED_MANIFEST_SCHEMA, HaIdentity, HaManifest, Manifest, ROLE_BUNDLE,
                ROLE_DATABASE, Upload, encrypted_header_sha256, fake, new_set_id,
            },
            recovery_bundle,
        };
        const INSTALL: &str = "0123456789abcdef";
        let source = dir.join("encrypted.vlite");
        let options = crate::CreateOptions {
            encryption: Some(key.clone()),
            ..Default::default()
        };
        let mut database =
            crate::Database::create_with_options(&source, dimensions, options).unwrap();
        seed(&mut database);
        database.close().unwrap();
        let snapshot = dir.join("encrypted-snapshot.vlite");
        crate::maintenance::backup_with_key(&source, &snapshot, key).unwrap();
        let verification = crate::maintenance::verify_with_key(&snapshot, key).unwrap();
        let detail = crate::maintenance::inspect_detail_with_key(&snapshot, key).unwrap();
        let database = Upload::file(ROLE_DATABASE, snapshot.clone()).unwrap();
        let config = serde_json::from_value(json!({
            "tenants": [], "accounts": [], "credentials": [],
            "webhook_subscriptions": 0, "secret_references": [],
            "excluded": recovery_bundle::EXCLUDED,
        }))
        .unwrap();
        let bundle = recovery_bundle::bundle(
            config,
            INSTALL,
            detail.lineage,
            &database.sha256,
            fake::policy_capture(),
            None,
            now(),
        );
        let uploads = [
            database,
            Upload::bytes(ROLE_BUNDLE, serde_json::to_vec(&bundle).unwrap()),
        ];
        let mut manifest = Manifest::new(
            &new_set_id(now()).unwrap(),
            INSTALL,
            now(),
            &verification,
            &detail,
            &uploads,
            fake::policy_capture(),
        );
        manifest.encrypted = true;
        manifest.database.header_sha256 = Some(encrypted_header_sha256(&snapshot, key).unwrap());
        let lineage = manifest.source_lineage.clone().unwrap();
        let (objects, prefix) = sets.coordination();
        let store = AuthorityStore::new(objects, prefix);
        let created = store
            .create_profiled(INSTALL, "scope", &lineage, DISPOSABLE)
            .unwrap();
        let (claim, _) = store.claim(&created, now()).unwrap();
        let manifest = HaManifest {
            schema: HA_ENCRYPTED_MANIFEST_SCHEMA.into(),
            authority: HaIdentity {
                writer_id: claim.writer_id.clone(),
                epoch: claim.epoch,
                scope_id: created.record.scope_id,
                lineage,
            },
            manifest,
        };
        sets.publish_ha_with_key(
            &store,
            &claim,
            &manifest,
            &uploads,
            now(),
            &fake::open,
            Some(key),
        )
        .unwrap();
        if let Some((vector, tail)) = checkpoint {
            let archive = sets.open_archive_ha(&store, &claim).unwrap();
            let mut db = crate::Database::open_encrypted(&source, key).unwrap();
            db.put(2, vector, tail).unwrap();
            let segment = db
                .export_log(
                    archive.next_base(),
                    crate::server::cloud_backup::archive::MAX_SEGMENT_BYTES,
                )
                .unwrap();
            db.close().unwrap();
            sets.append_checkpoint_ha_with_key(
                &archive,
                &segment,
                &|chain| {
                    let mut checkpoint = bundle.clone();
                    checkpoint.database_sha256 = chain.into();
                    Ok(serde_json::to_vec(&checkpoint).unwrap())
                },
                now(),
                &fake::open,
                &store,
                &claim,
                Some(key),
            )
            .unwrap();
        }
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        (store, manifest.manifest.set_id)
    }

    fn over(env: Env, store: AuthorityStore) -> Self {
        let counted = Arc::new(Counted {
            memory: env.meta.clone(),
            gets: AtomicUsize::new(0),
            puts: AtomicUsize::new(0),
        });
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("writer-images");
        image::inject_free_bytes(&root, Some(u64::MAX));
        let capacity = capacity_ready(&root, env.dir.path());
        Self {
            env,
            store,
            counted,
            key: capacity_key(&root),
            _parent: parent,
            root,
            capacity,
        }
    }

    fn target_json(&self) -> Value {
        json_file(&self.env.dir.path().join("target.json"))
    }

    /// An archive policy for this target, with a disposable budget of
    /// `(commits, bytes)` when given.
    fn policy(&self, budget: Option<(u64, u64)>) -> Policy {
        let mut policy = json!({"target": self.target_json(), "enabled": true, "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": 60}});
        if let Some((commits, bytes)) = budget {
            policy["disposable_writer"] =
                json!({"max_unarchived_commits": commits, "max_unarchived_bytes": bytes});
        }
        let policy: Policy = serde_json::from_value(policy).unwrap();
        policy.validate().unwrap();
        policy
    }

    /// A fresh startup of this tenant's writer, as `connect` and
    /// `validate_archive_policy` leave it.
    fn authority(&self, budget: Option<(u64, u64)>) -> WriterAuthority {
        WriterAuthority {
            store: AuthorityStore::new(self.counted.clone(), PREFIX.into()),
            target: serde_json::from_value(self.target_json()).unwrap(),
            sets: self.env.sets.clone(),
            prepared: None,
            policy: Some(self.policy(budget)),
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: Some(self.capacity.clone()),
            encryption_key: None,
        }
    }

    /// Rewrites this fixture's capacity file from the default with `edit`.
    fn edit_capacity(&self, edit: impl FnOnce(&mut Value)) {
        let mut value = capacity_json();
        edit(&mut value);
        std::fs::write(&self.capacity, serde_json::to_vec(&value).unwrap()).unwrap();
    }

    /// What C1 measures at this root from now on (`None`: unmeasurable).
    fn measure(&self, measured: Option<(u64, u64, u64)>) {
        image::capacity::inject_measurement(
            &self.key,
            measured.map(
                |(used, available_bytes, available_inodes)| image::capacity::Measured {
                    used,
                    available_bytes,
                    available_inodes,
                },
            ),
        );
    }

    /// The volume's capacity ledger, `capacity-v1/ledger.json`.
    fn ledger(&self) -> Value {
        json_file(
            &self
                .root
                .join(image::capacity::CAPACITY_DIR)
                .join("ledger.json"),
        )
    }

    fn record(&self) -> Record {
        self.store.read().unwrap().record
    }

    fn gets(&self) -> usize {
        self.counted.gets.load(Ordering::SeqCst)
    }

    fn puts(&self) -> usize {
        self.counted.puts.load(Ordering::SeqCst)
    }

    /// `<root>/<fp>/e-<E:020>` of the current record.
    fn epoch_dir(&self) -> PathBuf {
        let record = self.record();
        self.root
            .join(image::fingerprint(
                &record.installation_id,
                &record.scope_id,
                &record.lineage,
            ))
            .join(format!("e-{:020}", record.epoch))
    }

    fn attempt(&self, nonce: &str) -> PathBuf {
        self.epoch_dir().join(format!("a-{nonce}"))
    }
}

fn hex(byte: u8) -> String {
    format!("{byte:02x}").repeat(16)
}

/// The filesystem name C1 reports for every fixture root (injected).
const FILESYSTEM: &str = "s2-fixture-fs";

/// The SHA-256 of this test binary, which C1's `check_platform` hashes as
/// the running binary. It is C1's own once-per-process digest, so a fixture
/// pays for the hash before a startup's barrier clocks run. C1's and C2a's
/// tests hash the binary independently.
fn binary_sha256() -> String {
    image::capacity::running_binary_sha256().expect("the running test binary hashes")
}

/// The fixture capacity profile's budget C, overhead H and free reserve, and
/// its constant restore peak P (bytes and inodes).
const CAPACITY_BUDGET: u64 = 1 << 40;
const CAPACITY_OVERHEAD: u64 = 1 << 20;
const CAPACITY_RESERVE: u64 = 1 << 20;
const PEAK_BYTES: u64 = 1 << 32;
const PEAK_INODES: u64 = 64;

/// A measured capacity profile (`vlite.writer-image-capacity/1`) for this
/// test binary, OS and architecture on [`FILESYSTEM`], whose envelope and
/// peak cover every fixture base and whose budget covers the peak many
/// times over.
fn capacity_json() -> Value {
    json!({
        "schema": "vlite.writer-image-capacity/1",
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "s2-fixture.1",
        "measurement_sha256": "c".repeat(64),
        "platform": {
            "os": std::env::consts::OS, "architecture": std::env::consts::ARCH,
            "filesystem": FILESYSTEM, "binary_sha256": binary_sha256()
        },
        "budget_bytes": CAPACITY_BUDGET, "overhead_bytes": CAPACITY_OVERHEAD,
        "free_reserve_bytes": CAPACITY_RESERVE,
        "restore_envelope": {
            "max_database_bytes": 1u64 << 30, "max_bundle_bytes": 1u64 << 30,
            "max_replay_segment_bytes": 1u64 << 30, "max_restored_bytes": 1u64 << 31,
            "additional_peak_bytes": PEAK_BYTES, "additional_peak_inodes": PEAK_INODES
        }
    })
}

/// `root`'s key in C1's injections, before it exists: its canonical parent
/// joined with its name, as C1 canonicalizes the root once it exists.
fn capacity_key(root: &Path) -> PathBuf {
    std::fs::canonicalize(root.parent().unwrap())
        .unwrap()
        .join(root.file_name().unwrap())
}

/// B2's strict space checks measure a permitted restore's `download/`
/// natively, which Windows cannot (`compaction::free_bytes` is `None` off
/// Unix). There, this thread's restores get ample measured space through
/// B2's per-thread test override; Linux and macOS measure natively. Called on
/// every thread that starts a disposable writer.
fn measurable_restores() {
    #[cfg(not(unix))]
    crate::server::cloud_backup::FREE_BYTES.with(|free| free.set(Some(Some(u64::MAX))));
}

/// Slice C: makes `root` (not yet created, under an existing parent) a
/// measurable image root on [`FILESYSTEM`] with ample space, and writes the
/// matching [`capacity_json`] into `dir`; returns that file.
pub(in crate::server::writer_authority) fn capacity_ready(root: &Path, dir: &Path) -> PathBuf {
    measurable_volume(root);
    let path = dir.join("capacity.json");
    std::fs::write(&path, serde_json::to_vec(&capacity_json()).unwrap()).unwrap();
    path
}

fn measurable_volume(root: &Path) {
    measurable_restores();
    let key = capacity_key(root);
    image::capacity::inject_filesystem(&key, Some(FILESYSTEM));
    image::capacity::inject_measurement(
        &key,
        Some(image::capacity::Measured {
            used: 0,
            available_bytes: CAPACITY_BUDGET,
            available_inodes: 1 << 20,
        }),
    );
}

fn json_file(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Every path under `dir`, relative and `/`-separated, sorted; empty when
/// `dir` is absent.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            out.push(
                path.strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
            if entry.file_type().unwrap().is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    if dir.exists() {
        walk(dir, dir, &mut out);
    }
    out.sort();
    out
}

fn refused(error: &str, code: &str) {
    assert!(error.starts_with(&format!("{code}: ")), "{error}");
}

/// Slice C2d: the entries of the attempt work journal at `dir`, in order, by
/// kind, with a settled spool's outcome and an upload settlement's head
/// (`spool_settled:materialized`, `uploads_settled:advanced`). Read from its
/// first segment's lines, `<json>\t<sha256>`.
fn journal_kinds(dir: &Path) -> Vec<String> {
    let segment = std::fs::read_to_string(dir.join("journal-00000000000000000001.log")).unwrap();
    segment
        .lines()
        .map(|line| {
            let (json, _) = line.rsplit_once('\t').expect("a checksummed line");
            let line: Value = serde_json::from_str(json).unwrap();
            let entry = &line["entry"];
            let kind = entry["kind"].as_str().unwrap();
            match (&entry["outcome"]["kind"], &entry["head"]["kind"]) {
                (Value::String(outcome), _) => format!("{kind}:{outcome}"),
                (_, Value::String(head)) => format!("{kind}:{head}"),
                _ => kind.to_owned(),
            }
        })
        .collect()
}

/// Slice C (C1): what a fresh root holds once its volume's capacity ledger
/// opened, before any attempt: the ledger's directory, its ledger, its lock
/// and the volume's lifetime record.
const LEDGER: [&str; 4] = [
    "capacity-v1",
    "capacity-v1/ledger.json",
    "capacity-v1/ledger.lock",
    "capacity-v1/volume.json",
];

/// Opens the prepared attempt's database, as the binary does next, and
/// enrolls it.
fn enroll(authority: WriterAuthority) -> Result<Service, String> {
    enroll_with(authority, None)
}

/// `enroll`, with group commit configured first when `group` is set, as the
/// binary configures it before the writer authority.
fn enroll_with(
    authority: WriterAuthority,
    group: Option<crate::server::GroupCommitConfig>,
) -> Result<Service, String> {
    let (database, _) = authority.image_paths().expect("a prepared image");
    let service = Service::try_new(crate::Database::open(&database).unwrap())
        .unwrap()
        .with_serve_mode(ServeMode::Writer)
        .unwrap();
    let service = match group {
        Some(config) => service.with_group_commit(config).unwrap(),
        None => service,
    };
    service.with_writer_authority(authority)
}

/// The attempt is quarantined with `reason` at `stage` (section 7).
fn quarantined(attempt: &Path, reason: &str, stage: &str) {
    let witness = json_file(&attempt.join("quarantine.json"));
    assert_eq!(witness["reason"], reason, "{witness}");
    assert_eq!(witness["stage"], stage, "{witness}");
    assert_eq!(
        json_file(&attempt.join("image.json"))["stage"],
        "quarantined"
    );
}

fn last_seq() -> u64 {
    logs::buffer().snapshot().3
}

/// Every log line recorded after `since`.
fn logged_since(since: u64) -> Vec<logs::Entry> {
    logs::buffer()
        .snapshot()
        .0
        .into_iter()
        .filter(|entry| entry.seq > since)
        .collect()
}

/// The `writer_image` events of attempt `nonce` recorded after `since`.
fn image_events(since: u64, nonce: &str) -> Vec<logs::Entry> {
    logged_since(since)
        .into_iter()
        .filter(|entry| entry.target == "writer_image" && entry.fields["nonce"] == nonce)
        .collect()
}

/// CR-S3-1 and section 5: a missing policy or budget is refused before the
/// root is created, and an unverifiable root before the authority is read.
#[test]
fn configuration_and_root_refusals_precede_the_authority_read() {
    let fixture = Fixture::transferred(DISPOSABLE, false);
    let mut authority = fixture.authority(None);
    authority.policy = None;
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    assert_eq!(error, NEEDS_POLICY);
    let mut authority = fixture.authority(None);
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    assert_eq!(error, NEEDS_BUDGET);
    assert!(!fixture.root.exists(), "nothing is created");
    let mut authority = fixture.authority(BUDGET);
    let orphan = fixture.root.join("missing").join("writer-images");
    let error = authority.prepare_image(&orphan).unwrap_err();
    refused(&error, "writer_image_root_unverified");
    assert!(!fixture.root.exists(), "nothing is created");
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir(&fixture.root).unwrap();
        std::fs::set_permissions(&fixture.root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_root_unverified");
        assert!(tree(&fixture.root).is_empty());
    }
    assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
}

/// The measured startup profile is keyless even though the internal restore
/// permit can authenticate an encrypted database.
#[test]
fn a_disposable_image_refuses_an_encrypted_database_at_the_precheck() {
    let fixture = Fixture::transferred(DISPOSABLE, false);
    let mut authority = fixture.authority(BUDGET);
    authority.set_encryption_key(Some(crate::EncryptionKey::from_bytes([7; 32])));
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    refused(&error, "writer_authority_base_unverified");
    assert!(!fixture.root.exists(), "nothing is created");
    assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
    assert!(authority.image_paths().is_none());
}

/// Section 5: default and release builds off Linux refuse every root, before
/// the authority is read and without creating it.
#[cfg(all(not(target_os = "linux"), not(feature = "ha-fault-barriers")))]
#[test]
fn default_builds_off_linux_refuse_the_root_before_the_authority_read() {
    let fixture = Fixture::transferred(DISPOSABLE, false);
    let mut authority = fixture.authority(BUDGET);
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    refused(&error, "writer_image_root_unverified");
    assert!(!fixture.root.exists());
    assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
    assert!(authority.image_paths().is_none());
}

/// Decision 27: DD-009 v1 tenants are not memory tenants. A disposable start
/// with a memory-bindings file refuses at the precheck, before its root, the
/// authority read, the nonce or any attempt. A legacy start with one
/// prepares as before.
#[test]
fn memory_bindings_are_refused_before_the_root_or_the_authority_read() {
    let fixture = Fixture::transferred(DISPOSABLE, false);
    let mut authority = fixture.authority(BUDGET);
    authority.set_memory_bindings(true);
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    refused(&error, "writer_memory_bindings_unsupported");
    assert_eq!(WriterAuthority::refusal_line(&error)["status"], 409);
    assert!(!fixture.root.exists(), "nothing is created");
    assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
    assert!(authority.image_paths().is_none());

    let legacy = Fixture::transferred(None, false);
    let database = legacy.env.dir.path().join("writer.vlite");
    let mut authority = legacy.authority(None);
    authority.set_memory_bindings(true);
    let report = authority.prepare_database(&database).unwrap().unwrap();
    assert_eq!(report["sequence"], legacy.record().base.unwrap().sequence);
}

/// Decision 24(d), slice C: a disposable start needs its capacity file and
/// loads it at the precheck, after the memory-bindings refusal and before
/// its root is created or the authority is read. A file that is missing,
/// not a regular file, oversized, malformed or carries an unknown field is
/// `writer_image_capacity_invalid` (409).
#[test]
fn the_capacity_file_is_required_and_loaded_at_the_precheck() {
    let fixture = Fixture::transferred(DISPOSABLE, false);
    let mut authority = fixture.authority(BUDGET);
    authority.set_capacity_file(None);
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    assert_eq!(error, NEEDS_CAPACITY);
    assert_eq!(WriterAuthority::refusal_line(&error)["status"], 400);
    let dir = fixture.env.dir.path();
    let directory = dir.join("capacity-directory");
    std::fs::create_dir(&directory).unwrap();
    let oversized = dir.join("oversized.json");
    std::fs::write(&oversized, vec![b' '; 16 * 1024 + 1]).unwrap();
    let malformed = dir.join("malformed.json");
    std::fs::write(
        &malformed,
        br#"{"schema": "vlite.writer-image-capacity/1"}"#,
    )
    .unwrap();
    let unknown = dir.join("unknown.json");
    let mut value = capacity_json();
    value["restore_envelope"]["secret"] = json!(1);
    std::fs::write(&unknown, serde_json::to_vec(&value).unwrap()).unwrap();
    for path in [
        dir.join("missing.json"),
        directory,
        oversized,
        malformed,
        unknown,
    ] {
        let mut authority = fixture.authority(BUDGET);
        authority.set_capacity_file(Some(path.clone()));
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_capacity_invalid");
        assert_eq!(
            WriterAuthority::refusal_line(&error)["status"],
            409,
            "{path:?}"
        );
        assert!(authority.image_paths().is_none());
    }
    // Memory bindings are refused first; the capacity file is not read.
    let mut authority = fixture.authority(BUDGET);
    authority.set_memory_bindings(true);
    authority.set_capacity_file(Some(dir.join("missing.json")));
    let error = authority.prepare_image(&fixture.root).unwrap_err();
    refused(&error, "writer_memory_bindings_unsupported");
    assert!(!fixture.root.exists(), "nothing is created");
    assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
}

/// CR-S3-1: a legacy writer binds no enrollment, so a policy carrying a
/// disposable budget is refused before the authority is read; without the
/// budget the same writer starts as before.
#[test]
fn a_legacy_writer_refuses_a_disposable_budget_before_the_authority_read() {
    let fixture = Fixture::transferred(None, false);
    let database = fixture.env.dir.path().join("writer.vlite");
    let error = fixture
        .authority(BUDGET)
        .prepare_database(&database)
        .unwrap_err();
    assert_eq!(
        error,
        "invalid_arguments: archive_policy_invalid: disposable_writer needs a DD-009 disposable writer enrollment"
    );
    assert_eq!(fixture.gets(), 0);
    assert!(!database.exists());
    let report = fixture
        .authority(None)
        .prepare_database(&database)
        .unwrap()
        .unwrap();
    assert_eq!(report["sequence"], fixture.record().base.unwrap().sequence);
}

/// Decision 24: the exact base's restore plan comes from its authenticated
/// metadata alone (set record, manifest and HA index), with no pin and no
/// payload read, and plans an archived base's segments as replay growth.
#[test]
fn a_restore_plan_reads_only_the_bases_metadata() {
    for archived in [false, true] {
        let fixture = Fixture::transferred(DISPOSABLE, archived);
        let (env, base) = (&fixture.env, fixture.record().base.unwrap());
        let raw =
            |name: &str| -> Value { serde_json::from_slice(&env.data.raw(name).unwrap()).unwrap() };
        let sets = format!("{PREFIX}sets/{}", base.set_id);
        let manifest = raw(&format!("{sets}/manifest.json"));
        let object = |role: &str| {
            let entry = manifest["manifest"]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["role"] == role)
                .unwrap()
                .clone();
            (
                format!("{sets}/objects/{}", entry["sha256"].as_str().unwrap()),
                entry["bytes"].as_u64().unwrap(),
            )
        };
        let (database_key, database) = object("database");
        let (bundle_key, bundle) = object("recovery_bundle");
        let mut payload = vec![database_key, bundle_key];
        let mut segments = 0;
        if let Some(index) = &base.index_sha256 {
            for checkpoint in raw(&format!("{sets}/objects/{index}"))["checkpoints"]
                .as_array()
                .unwrap()
            {
                let checkpoint = &checkpoint["checkpoint"];
                let key = format!(
                    "{sets}/objects/{}",
                    checkpoint["segment_sha256"].as_str().unwrap()
                );
                let bytes = checkpoint["segment_bytes"].as_u64().unwrap();
                assert_eq!(env.data.raw(&key).unwrap().len() as u64, bytes);
                segments += bytes;
                payload.push(key);
                payload.push(format!(
                    "{sets}/objects/{}",
                    checkpoint["bundle_sha256"].as_str().unwrap()
                ));
            }
        }
        assert_eq!(segments > 0, archived);
        // A plan that read any payload object would fail.
        for key in &payload {
            env.data.fault(Op::Get, key, Fault::Refuse, 0, usize::MAX);
        }
        let plan = env.sets.restore_plan(&base).unwrap();
        assert_eq!(
            (plan.database, plan.bundle, plan.segments),
            (database, bundle, segments)
        );
        assert_eq!(
            plan.needed(),
            restore_space_needed(database + segments, bundle)
        );
        assert_eq!(env.pins(), 0);
    }

    let fixture = Fixture::transferred(DISPOSABLE, true);
    let (env, base) = (&fixture.env, fixture.record().base.unwrap());
    // An HA base is authoritative: a set it names that is absent, or an
    // index that does not match it, is corrupt, and refuses the start as a
    // base mismatch.
    let unknown = HeadRef {
        set_id: "20261118T000000Z-0123456789abcdef".into(),
        ..base.clone()
    };
    let index = format!(
        "{PREFIX}sets/{}/objects/{}",
        base.set_id,
        base.index_sha256.as_deref().unwrap()
    );
    let mut tampered = env.data.raw(&index).unwrap();
    tampered.push(b' ');
    env.data.set_raw(&index, &tampered);
    for head in [unknown, base] {
        let error = env.sets.restore_plan(&head).unwrap_err();
        assert_eq!(error.code, "cloud_set_corrupt");
        refused(&restore_error(error), "writer_authority_base_mismatch");
    }
}

/// Faults every payload object of `fixture`'s base: a start that reads
/// one fails with a store error instead of its capacity refusal.
fn refuse_payload(fixture: &Fixture) {
    let base = fixture.record().base.unwrap();
    let sets = format!("{PREFIX}sets/{}", base.set_id);
    let manifest: Value = serde_json::from_slice(
        &fixture
            .env
            .data
            .raw(&format!("{sets}/manifest.json"))
            .unwrap(),
    )
    .unwrap();
    for entry in manifest["manifest"]["objects"].as_array().unwrap() {
        let key = format!("{sets}/objects/{}", entry["sha256"].as_str().unwrap());
        fixture
            .env
            .data
            .fault(Op::Get, &key, Fault::Refuse, 0, usize::MAX);
    }
}

/// Decision 24(e): a keyless restore's plan checks the base's encryption
/// profile from the same authenticated metadata its download checks: an
/// encrypted HA base is refused as a base mismatch, with no pin and no
/// payload read, while a keyed plan sizes it as the generic plan does.
#[test]
fn a_keyless_plan_refuses_an_encrypted_base_from_its_metadata() {
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let fixture = Fixture::encrypted(&key);
    refuse_payload(&fixture);
    let (env, base) = (&fixture.env, fixture.record().base.unwrap());
    let plan = env.sets.restore_plan(&base).unwrap();
    assert_eq!(
        env.sets.restore_plan_with_key(&base, Some(&key)).unwrap(),
        plan
    );
    let error = env.sets.restore_plan_with_key(&base, None).unwrap_err();
    assert_eq!(error.code, "cloud_set_corrupt");
    assert_eq!(
        restore_error(error),
        "writer_authority_base_mismatch: the encrypted archive requires a database key"
    );
    assert_eq!(env.pins(), 0);

    // An unencrypted base: keyless plans as the generic plan; a key is
    // refused, as its download would refuse it.
    let fixture = Fixture::transferred(DISPOSABLE, true);
    refuse_payload(&fixture);
    let (env, base) = (&fixture.env, fixture.record().base.unwrap());
    assert_eq!(
        env.sets.restore_plan_with_key(&base, None).unwrap(),
        env.sets.restore_plan(&base).unwrap()
    );
    let error = env
        .sets
        .restore_plan_with_key(&base, Some(&key))
        .unwrap_err();
    assert_eq!(error.code, "cloud_set_corrupt");
    refused(&restore_error(error), "writer_authority_base_mismatch");
    assert_eq!(env.pins(), 0);
}

#[test]
fn encrypted_permitted_restore_checks_space_and_replays_the_exact_transferred_head() {
    use crate::server::cloud_backup::FREE_BYTES;
    let key = crate::EncryptionKey::from_bytes([7; 32]);
    let wrong = crate::EncryptionKey::from_bytes([8; 32]);
    for checkpoint in [false, true] {
        let fixture = Fixture::encrypted_base(&key, checkpoint);
        let observed = fixture.store.read().unwrap();
        let record = &observed.record;
        let base = record.base.as_ref().unwrap();
        let sets = &fixture.env.sets;
        let plan = sets.restore_plan_with_key(base, Some(&key)).unwrap();
        assert_eq!(plan.segments > 0, checkpoint);
        let restore = |nonce: u8, supplied: Option<&crate::EncryptionKey>, free| {
            let download = tempfile::tempdir().unwrap();
            let permit = RestorePermit::new(
                AttemptNonce::new([nonce; 16]),
                record.epoch,
                base.clone(),
                plan,
                Reservation {
                    id: format!("restore-{nonce}"),
                    sample_revision: 1,
                    peak: Peak {
                        additional_bytes: plan.needed(),
                        inodes: 2,
                    },
                },
                download.path().to_path_buf(),
            )
            .unwrap();
            let old = FREE_BYTES.with(|bytes| bytes.replace(Some(free)));
            let result = restore_permitted(sets, record, base, permit, "image restore", supplied);
            FREE_BYTES.with(|bytes| bytes.set(old));
            assert_eq!(fixture.env.pins(), 0);
            assert_eq!(fixture.store.read().unwrap(), observed);
            (download, result)
        };
        let exact = Some(plan.needed());
        let (download, result) = restore(1, Some(&key), exact);
        let (path, lineage) = result.unwrap();
        assert_eq!(path, download.path().join("database.vlite"));
        assert_eq!(format!("{lineage:016x}"), record.lineage);
        assert_eq!(
            hash_file(&path).unwrap(),
            hash_file(&fixture.env.dir.path().join("encrypted.vlite")).unwrap()
        );
        assert!(crate::Database::open_read_only(&path).is_err());
        let db = crate::Database::open_read_only_encrypted(&path, &key).unwrap();
        assert_eq!(db.sequence, base.sequence);
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"one");
        if checkpoint {
            assert_eq!(db.get(2).unwrap().unwrap().payload, b"two");
        }
        for (nonce, free) in [(2, None), (3, Some(plan.needed() - 1))] {
            let (dir, result) = restore(nonce, Some(&key), free);
            refused(&result.unwrap_err(), "writer_image_space_insufficient");
            assert!(tree(dir.path()).is_empty());
        }
        let (dir, result) = restore(4, None, exact);
        refused(&result.unwrap_err(), "writer_authority_base_mismatch");
        assert!(tree(dir.path()).is_empty());
        let (dir, result) = restore(5, Some(&wrong), exact);
        refused(&result.unwrap_err(), "writer_authority_base_mismatch");
        let baseline = hash_file(&fixture.env.dir.path().join("encrypted-snapshot.vlite")).unwrap();
        assert_eq!(
            hash_file(&dir.path().join("database.vlite")).unwrap(),
            baseline
        );
        if checkpoint {
            // Lose the space measurement after download admission, before replay.
            let object = format!("{PREFIX}sets/{}/objects/{}", base.set_id, baseline.0);
            fixture.env.data.hook(Op::Get, &object, || {
                FREE_BYTES.with(|bytes| bytes.set(Some(None)));
            });
            let (dir, result) = restore(6, Some(&key), exact);
            refused(&result.unwrap_err(), "writer_image_space_insufficient");
            assert_eq!(
                hash_file(&dir.path().join("database.vlite")).unwrap(),
                baseline
            );
        }
    }
}

/// Decision 26 I-2: an epoch's attempt objects are named under the
/// authority prefix, outside `sets/` and `reader-pins/`.
#[test]
fn attempt_objects_are_named_per_epoch_under_the_authority_prefix() {
    assert_eq!(
        image::coordination_name(PREFIX, 2, image::CLAIM_FILE),
        CLAIM
    );
    assert_eq!(
        image::coordination_name("p/", 12_345, "first-head.json"),
        "p/writer-attempts/v1/e-00000000000000012345/first-head.json"
    );
}

/// Decision 22c: a typed startup refusal's JSON line names its code and its
/// HTTP status, the status its own constructor assigns; other text names
/// neither.
#[test]
fn typed_startup_refusals_name_their_code_and_status() {
    use crate::server::{
        ApiError, authority::AuthorityError, backup_policy::check_writer_target,
        cloud_backup::check_restore_space,
    };
    let status = super::super::refusal_status;
    let mut other: Value = json!({"account":"vlitebackup","container":"data",
        "coordination_container":"meta","prefix":"vlite/prod/"});
    let ours: Target = serde_json::from_value(other.clone()).unwrap();
    other["prefix"] = json!("vlite/other/");
    let other: Target = serde_json::from_value(other).unwrap();
    let constructed = [
        AuthorityError::Missing.into(),
        AuthorityError::Exists.into(),
        AuthorityError::Lost.into(),
        AuthorityError::Fenced { observed_epoch: 2 }.into(),
        AuthorityError::Unavailable.into(),
        AuthorityError::Unresolved.into(),
        AuthorityError::Invalid.into(),
        image::space_error("full"),
        check_restore_space(Some(0), 1).unwrap_err(),
        check_writer_target(&other, &ours).unwrap_err(),
    ];
    for error in constructed {
        let error: ApiError = error;
        assert_eq!(status(error.code), Some(error.status), "{}", error.code);
    }
    let lines = [
        (image::base_missing(), 409),
        (image::root_unverified("unverified"), 409),
        (image::attempt_exists("directory"), 409),
        (image::membership::sealed_refusal(2), 409),
        (image::check_space(Path::new("."), u64::MAX).unwrap_err(), 507),
        (
            image::capacity::CapacityFile::parse(b"{}").unwrap_err(),
            409,
        ),
        (mismatch("mismatch"), 409),
        (describe(AuthorityError::Lost), 409),
        (describe(AuthorityError::Unresolved), 503),
        (
            "writer_authority_claimed: explicit failover is required before another writer starts"
                .to_owned(),
            409,
        ),
        (
            "lifecycle_write_disabled: a managed lifecycle operation has not enabled writes on this target"
                .to_owned(),
            409,
        ),
        (NEEDS_BUDGET.to_owned(), 400),
        (memory_bindings_unsupported(), 409),
        (
            "writer_archive_state_not_fresh: the attempt's backup-state holds retained backup state"
                .to_owned(),
            409,
        ),
    ];
    for (error, expected) in lines {
        let code = error.split_once(": ").unwrap().0;
        assert_eq!(
            WriterAuthority::refusal_line(&error),
            json!({"error": error, "code": code, "status": expected})
        );
    }
    for untyped in [
        "usage: vlite-server <database-path>",
        "unknown_code: not a startup refusal",
        "no code",
    ] {
        assert_eq!(
            WriterAuthority::refusal_line(untyped),
            json!({"error": untyped})
        );
    }
}

/// Decision 16a and review F5: a restore is `writer_image_space_insufficient`
/// only when one of its own local writes reported a full volume, typed, to
/// its watch: each platform code and `StorageFull`, also inside an engine
/// error. Its error text is never read: a store's message that mentions a
/// full volume, contextual or quoted, is unchanged, and so is a local write
/// that failed otherwise or a full one reported while nothing watched.
#[cfg(any(unix, windows))]
#[test]
fn only_a_typed_local_full_write_is_space_insufficient() {
    #[cfg(unix)]
    let codes = [libc::ENOSPC, libc::EDQUOT];
    #[cfg(windows)]
    let codes = [112, 39];
    let full = std::io::Error::from_raw_os_error;
    let error =
        "writer_authority_base_mismatch: the archived segments do not extend the baseline: I/O error"
            .to_owned();
    for code in codes {
        let watch = image::LocalFull::watch();
        image::note_local_write(&full(code));
        let mapped = image::full_volume(&watch, error.clone());
        refused(&mapped, "writer_image_space_insufficient");
        assert!(mapped.ends_with(&error), "{mapped}");
    }
    for engine in [
        crate::Error::from(std::io::Error::from(std::io::ErrorKind::StorageFull)),
        crate::Error::CommitIndeterminate(full(codes[0])),
    ] {
        let watch = image::LocalFull::watch();
        image::note_engine_write(&engine);
        refused(
            &image::full_volume(&watch, error.clone()),
            "writer_image_space_insufficient",
        );
    }
    let contextual = format!(
        "cloud_store_failed: the cloud store refused the request (local write failed: {})",
        full(codes[0])
    );
    let quoted = format!(
        "writer_authority_base_mismatch: the archived segments do not extend the baseline: \"{}\"",
        full(codes[1])
    );
    let remote = format!(
        "cloud_store_unavailable: the cloud store did not confirm the request (HTTP 507: {}); retry",
        std::io::Error::from(std::io::ErrorKind::StorageFull)
    );
    let watch = image::LocalFull::watch();
    for text in [contextual, quoted, remote] {
        assert_eq!(image::full_volume(&watch, text.clone()), text);
    }
    image::note_local_write(&std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    image::note_engine_write(&crate::Error::Locked);
    assert_eq!(image::full_volume(&watch, error.clone()), error);
    drop(watch);
    image::note_local_write(&full(codes[0]));
    let watch = image::LocalFull::watch();
    assert_eq!(image::full_volume(&watch, error.clone()), error);
    let installed = image::io_refusal(
        "install the restored database",
        std::io::Error::from(std::io::ErrorKind::StorageFull),
    );
    refused(&installed, "writer_image_space_insufficient");
}

/// The condition on S2d's decision 4 (the F5 watch is per thread): a full
/// write reported on another thread than the restore's watch is missed, and
/// the restore's error stays the refusal it was, never 507 and never a
/// success. The restore's own download and replay writes run on its thread:
/// a typed `StorageFull` on either is 507
/// (`storage_full_on_a_download_or_replay_write_quarantines_at_intent`).
#[test]
fn a_full_write_on_another_thread_is_missed_and_stays_the_refusal() {
    let error = "cloud_store_failed: the cloud store refused the request".to_owned();
    let watch = image::LocalFull::watch();
    std::thread::spawn(|| {
        let full = || std::io::Error::from(std::io::ErrorKind::StorageFull);
        image::note_local_write(&full());
        image::note_engine_write(&crate::Error::from(full()));
    })
    .join()
    .unwrap();
    assert_eq!(image::full_volume(&watch, error.clone()), error);
}

/// Agent decision 8: a restore reservation takes the ledger's sample again
/// only when the ledger moved between the sample and its CAS (`Changed`), at
/// most four samples in all, and nothing is charged before a CAS succeeds.
/// Every other answer, `Capacity` included, is final at once.
#[test]
fn a_reservation_resamples_only_a_moved_ledger_and_at_most_four_times() {
    fn run(answers: &[Evidence<u8>]) -> (Evidence<u8>, usize) {
        let mut calls = 0;
        let result = work::resample(|| {
            calls += 1;
            answers.get(calls - 1).cloned().unwrap_or(Ok(9))
        });
        (result, calls)
    }
    let changed = Err(Unknown::Changed);
    assert_eq!(run(&[Ok(1)]), (Ok(1), 1));
    assert_eq!(
        run(&[changed.clone(), changed.clone(), changed.clone(), Ok(1)]),
        (Ok(1), 4)
    );
    assert_eq!(
        run(&[
            changed.clone(),
            changed.clone(),
            changed.clone(),
            changed.clone(),
            Ok(1)
        ]),
        (changed, 4)
    );
    for error in [
        Unknown::Capacity,
        Unknown::Persistence,
        Unknown::Missing("ledger"),
        Unknown::Unreadable("volume"),
        Unknown::Invalid("capacity file mismatch"),
    ] {
        assert_eq!(run(&[Err(error.clone()), Ok(1)]), (Err(error), 1));
    }
}

/// Decision 3 (S2c ruling): while the io::Error still exists, a full volume
/// is recognized from its kind or its raw code, each pinned here (EDQUOT
/// is no `StorageFull` kind). Any other error still refuses, with
/// another code.
#[cfg(any(unix, windows))]
#[test]
fn an_io_error_is_full_by_its_kind_or_its_platform_code() {
    #[cfg(target_os = "linux")]
    let codes = [(libc::ENOSPC, 28), (libc::EDQUOT, 122)];
    #[cfg(target_os = "macos")]
    let codes = [(libc::ENOSPC, 28), (libc::EDQUOT, 69)];
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    let codes = [(libc::ENOSPC, libc::ENOSPC), (libc::EDQUOT, libc::EDQUOT)];
    #[cfg(windows)]
    let codes = [(112, 112), (39, 39)];
    for (code, pinned) in codes {
        assert_eq!(code, pinned);
        let error = std::io::Error::from_raw_os_error(code);
        assert!(image::is_full(&error), "{code}");
        refused(
            &image::io_refusal("write image.json", error),
            "writer_image_space_insufficient",
        );
    }
    assert!(image::is_full(&std::io::Error::from(
        std::io::ErrorKind::StorageFull
    )));
    #[cfg(unix)]
    let unrecognized = [libc::EFBIG, libc::EACCES, libc::EIO];
    // ERROR_FILE_TOO_LARGE, ERROR_ACCESS_DENIED, ERROR_WRITE_FAULT.
    #[cfg(windows)]
    let unrecognized = [223, 5, 29];
    for code in unrecognized {
        let error = std::io::Error::from_raw_os_error(code);
        assert!(!image::is_full(&error), "{code}");
        refused(
            &image::io_refusal("write image.json", error),
            "writer_authority_unavailable",
        );
    }
}

/// ITEM-010, DD-009 decision 23(c): the transferred writer's runtime
/// exercise, for the managed Create integration test.
#[cfg(all(test, target_os = "linux"))]
pub(in crate::server) use flow::exercise_transferred_writer;

#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
mod flow {
    #[cfg(target_os = "linux")]
    mod pressure;
    #[cfg(target_os = "linux")]
    mod restart;

    use std::time::Duration;

    use axum::http::StatusCode;

    use super::*;
    use crate::server::{
        cloud_backup::{
            Sets,
            inject::{self, Phase},
        },
        cloud_recovery::tests::setup,
        tenant_provisioning::guard::tests::held,
        writer_fence::admission::Budget,
    };

    /// Sections 4, 6, 7 and 9, decision 9 and CR-S3-1: the exact base is
    /// restored into a fresh attempt from one authority read; the one claim
    /// against that same observation serves ownership at once, while data,
    /// reads and readiness stay latched until the first confirmed baseline.
    #[test]
    fn a_disposable_writer_restores_into_a_fresh_attempt_and_claims_it_once() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let observed = fixture.record();
        let base = observed.base.clone().unwrap();
        assert_eq!((observed.epoch, base.epoch, base.sequence), (2, 1, 6));
        image::queue_nonce([0x31; 16]);
        let nonce = hex(0x31);
        let mut authority = fixture.authority(BUDGET);
        let report = authority.prepare_image(&fixture.root).unwrap();
        assert_eq!(
            report,
            json!({"set_id": base.set_id, "epoch": 1, "sequence": 6,
                "lineage": observed.lineage, "attempt": nonce,
                "bytes": report["bytes"].as_u64().unwrap()})
        );
        assert_eq!((fixture.gets(), fixture.puts()), (1, 0));
        assert_eq!(fixture.env.pins(), 0);

        let attempt = fixture.attempt(&nonce);
        let fp = image::fingerprint(
            &observed.installation_id,
            &observed.scope_id,
            &observed.lineage,
        );
        let epoch = format!("{fp}/e-00000000000000000002");
        let layout: Vec<String> = tree(&fixture.root)
            .into_iter()
            .filter(|path| !path.contains("/download/"))
            .collect();
        let mut expected: Vec<String> = [
            fp.clone(),
            epoch.clone(),
            format!("{epoch}/a-{nonce}"),
            format!("{epoch}/a-{nonce}/database.vlite"),
            format!("{epoch}/a-{nonce}/download"),
            format!("{epoch}/a-{nonce}/image.json"),
            // Slice C2d: the attempt's work journal, created after the
            // restore's release with its first, empty segment.
            format!("{epoch}/a-{nonce}/work"),
            format!("{epoch}/a-{nonce}/work/journal-00000000000000000001.log"),
            // Slice C2c: the attempt's registration, published out of the
            // staging directory before the intent.
            format!("{epoch}/history"),
            format!("{epoch}/history/{nonce}.json"),
            format!("{epoch}/history-staging"),
            format!("{epoch}/intents"),
            format!("{epoch}/intents/a-{nonce}.json"),
        ]
        .into_iter()
        .chain(LEDGER.map(str::to_owned))
        .collect();
        expected.sort();
        assert_eq!(layout, expected);
        // Slice C: the restore's reservation was charged before the attempt
        // and released once it restored: initialized, reserved, released.
        let ledger = fixture.ledger();
        assert_eq!(ledger["reservations"], json!([]), "{ledger}");
        assert_eq!(ledger["revision"], 3, "{ledger}");
        assert!(
            tree(&attempt.join("download"))
                .iter()
                .all(|name| !name.ends_with(".vlite")),
            "the restored database left staging"
        );
        let intent = json_file(&fixture.epoch_dir().join(format!("intents/a-{nonce}.json")));
        assert_eq!(intent["attempt"]["revision"], observed.revision);
        assert_eq!(intent["attempt"]["base"]["sequence"], 6);
        let image = json_file(&attempt.join("image.json"));
        assert_eq!(image["stage"], "restored");
        assert_eq!(image["attempt"], intent["attempt"]);
        let database = attempt.join("database.vlite");
        let (sha, bytes) = hash_file(&database).unwrap();
        assert_eq!(
            image["restored"],
            json!({"commits": 6, "bytes": bytes, "database_sha256": sha})
        );
        assert_eq!(report["bytes"], bytes);
        assert_eq!(
            authority.image_paths(),
            Some((database.clone(), attempt.join("backup-state")))
        );
        {
            let restored = crate::Database::open_read_only(&database).unwrap();
            assert_eq!(restored.feed_cursor().unwrap().sequence, 6);
            assert!(restored.get(6).unwrap().is_some());
            restored.close().unwrap();
        }

        let service = enroll(authority).unwrap();
        let fence = &service.writer_fence;
        assert_eq!(fence.epoch(), Some(2));
        assert_eq!(fence.state(), State::Serving);
        assert!(fence.is_disposable());
        assert_eq!(
            fence.budget(),
            Some(Budget {
                commits: 8,
                bytes: 1 << 20
            })
        );
        assert!(!fence.ready(), "readiness waits for the first baseline");
        assert_eq!(
            fence.admit_mutation().unwrap_err().code,
            "writer_archive_not_ready"
        );
        assert!(
            fence.begin_ledger(6).is_err(),
            "the meter began this attempt's ledger once"
        );
        assert_eq!(
            fence.authority_target().unwrap().prefix,
            fixture.target_json()["prefix"]
        );
        assert_eq!(fixture.puts(), 1, "exactly one claim");
        let claimed = fixture.record();
        let writer = claimed.writer_id.clone().unwrap();
        let receipt = json_file(&attempt.join("receipt.json"));
        assert_eq!(receipt["writer_id"], writer);
        assert_eq!(receipt["claim_epoch"], 2);
        assert_eq!(receipt["claim_revision"], claimed.revision);
        assert_eq!(receipt["attempt"], intent["attempt"]);
        assert_eq!(json_file(&attempt.join("image.json"))["stage"], "claimed");
        assert!(!attempt.join("quarantine.json").exists());
        // Slice C2c: the one claim was requested in the history first.
        let roster = history::read(&fixture.epoch_dir()).unwrap();
        assert_eq!(roster.len(), 1);
        let request = roster[0].claim.as_ref().expect("the claim was requested");
        assert_eq!(
            (request.epoch, &request.revision, &request.etag),
            (2, &observed.revision, &roster[0].registration.attempt.etag)
        );
    }

    /// Sections 3 and 9 and CR-S5-S2a: what the one observation refuses
    /// registers no attempt, reads no set and writes nothing.
    #[test]
    fn refusals_of_the_observation_register_nothing_and_write_nothing() {
        let check = |fixture: &Fixture, code: &str| -> String {
            let set = format!("{PREFIX}sets/{}/record.json", fixture.env.set_id);
            fixture.env.meta.hook(Op::Get, &set, || {
                panic!("a refused writer read the base set")
            });
            let before = fixture.env.meta.raw(AUTHORITY);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, code);
            assert!(fixture.root.is_dir(), "{code}");
            assert_eq!(tree(&fixture.root), LEDGER, "{code}");
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{code}");
            assert_eq!(fixture.env.meta.raw(AUTHORITY), before, "{code}");
            assert_eq!((fixture.gets(), fixture.puts()), (1, 0), "{code}");
            assert!(authority.image_paths().is_none());
            error
        };
        // Fresh install: E=1 with no base, so there is nothing to restore,
        // and a disposable writer never creates a database.
        let env = setup();
        let (objects, prefix) = env.sets.coordination();
        let store = AuthorityStore::new(objects, prefix);
        store
            .create_profiled("fedcba9876543210", "scope", "0123456789abcdef", DISPOSABLE)
            .unwrap();
        check(&Fixture::over(env, store), "writer_image_base_missing");
        // A writer already holds the record.
        let (env, store, _) = setup_ha_profiled(DISPOSABLE);
        check(&Fixture::over(env, store), "writer_authority_claimed");
        // The record was created for a legacy writer.
        check(
            &Fixture::transferred(None, false),
            "writer_profile_mismatch",
        );
        // An invalid base: not before the recovering epoch.
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let mut record = fixture.record();
        record.base.as_mut().unwrap().epoch = record.epoch;
        fixture
            .env
            .meta
            .set_raw(AUTHORITY, &serde_json::to_vec(&record).unwrap());
        check(&fixture, "writer_authority_base_mismatch");
        // S7a finding 1 (coordinator ruling): an installation ID the
        // attempt's archive runtime can never seed is refused before the
        // claim, as that runtime refuses it, instead of after it.
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let mut record = fixture.record();
        record.installation_id = "installation".into();
        fixture
            .env
            .meta
            .set_raw(AUTHORITY, &serde_json::to_vec(&record).unwrap());
        let error = check(&fixture, "archive_policy_invalid");
        let state = tempfile::tempdir().unwrap();
        let runtime =
            crate::server::backup_policy::Runtime::open(state.path().join("cloud-backup")).unwrap();
        let theirs = runtime.seed_installation("installation").unwrap_err();
        assert_eq!(error, format!("{}: {}", theirs.code, theirs.message));
    }

    /// Section 4: an attempt is prepared once, and a later start never
    /// re-claims or reopens it.
    #[test]
    fn an_attempt_is_prepared_once_and_never_claimed_again() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        image::queue_nonce([0x41; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let prepared = tree(&fixture.root);
        let again = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&again, "writer_authority_conflict");
        let legacy = authority
            .prepare_database(&fixture.env.dir.path().join("writer.vlite"))
            .unwrap_err();
        refused(&legacy, "writer_authority_conflict");
        assert_eq!(tree(&fixture.root), prepared);
        assert_eq!(fixture.gets(), 1);
        enroll(authority).unwrap();
        let claimed = tree(&fixture.root);
        let mut later = fixture.authority(BUDGET);
        let error = later.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_authority_claimed");
        assert_eq!(tree(&fixture.root), claimed, "no new attempt");
        assert_eq!(fixture.puts(), 1);
        let attempt = fixture.attempt(&hex(0x41));
        assert_eq!(json_file(&attempt.join("image.json"))["stage"], "claimed");
        assert!(!attempt.join("quarantine.json").exists());
    }

    /// Sections 6 and 9: the one claim is attempted exactly once. A lost,
    /// refused or unresolved claim quarantines the attempt with no ETag
    /// refresh and no second claim; an unknown outcome read back as applied
    /// is this attempt's claim.
    #[test]
    fn a_failed_claim_quarantines_the_attempt_without_a_second_claim() {
        let cases: [(u8, &str, Option<&str>); 5] = [
            (0x51, "before", Some("writer_authority_conflict")),
            (0x52, "refuse", Some("writer_authority_unavailable")),
            (0x53, "unreadable", Some("writer_authority_unresolved")),
            (0x54, "rival", Some("writer_authority_conflict")),
            (0x55, "after", None),
        ];
        for (byte, fault, expected) in cases {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let attempt = fixture.attempt(&hex(byte));
            let meta = &fixture.env.meta;
            match fault {
                "before" => meta.fault(Op::Put, AUTHORITY, Fault::Before, 0, 1),
                "refuse" => meta.fault(Op::Put, AUTHORITY, Fault::Refuse, 0, 1),
                "unreadable" => {
                    meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1);
                    meta.fault(Op::Get, AUTHORITY, Fault::Refuse, 0, 1);
                }
                "rival" => {
                    let rival = AuthorityStore::new(meta.clone(), PREFIX.into());
                    meta.hook(Op::Put, AUTHORITY, move || {
                        rival.claim(&rival.read().unwrap(), 1).unwrap();
                    });
                }
                "after" => meta.fault(Op::Put, AUTHORITY, Fault::After, 0, 1),
                _ => unreachable!(),
            }
            let result = enroll(authority);
            assert_eq!(fixture.puts(), 1, "{fault}: exactly one claim");
            match expected {
                Some(code) => {
                    refused(&result.err().unwrap(), code);
                    quarantined(&attempt, code, "restored");
                    assert!(!attempt.join("receipt.json").exists(), "{fault}");
                }
                None => {
                    let service = result.unwrap();
                    assert_eq!(service.writer_fence.state(), State::Serving);
                    let writer = fixture.record().writer_id.unwrap();
                    assert_eq!(
                        json_file(&attempt.join("receipt.json"))["writer_id"],
                        writer
                    );
                }
            }
        }
    }

    /// ITEM-007: a lifecycle hold taken during the restore refuses the claim
    /// before any authority write, and the attempt is quarantined.
    #[test]
    fn a_lifecycle_hold_quarantines_the_attempt_before_its_claim() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        image::queue_nonce([0x61; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        held(&fixture.env.meta, PREFIX, false);
        let error = enroll(authority).err().unwrap();
        refused(&error, "lifecycle_write_disabled");
        quarantined(
            &fixture.attempt(&hex(0x61)),
            "lifecycle_write_disabled",
            "restored",
        );
        assert_eq!(fixture.puts(), 0);
        assert!(fixture.record().writer_id.is_none());
    }

    /// Decision 24(d) and slice C's approved order: once the root validates,
    /// the capacity file must be the approved profile of this binary, OS and
    /// architecture and of the root's filesystem. Any drift, or a filesystem
    /// that cannot be identified, is `writer_image_capacity_invalid` (409)
    /// before the volume's ledger opens or the authority is read.
    #[test]
    fn capacity_platform_drift_refuses_before_the_ledger_and_the_authority_read() {
        for drift in [
            "os",
            "architecture",
            "filesystem",
            "binary_sha256",
            "unidentified",
        ] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            if drift == "unidentified" {
                image::capacity::inject_filesystem(&fixture.key, None);
            } else {
                fixture.edit_capacity(|value| {
                    let field = &mut value["platform"][drift];
                    *field = match drift {
                        "binary_sha256" => json!("0".repeat(64)),
                        _ => json!(format!("{}x", field.as_str().unwrap())),
                    };
                });
            }
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_capacity_invalid");
            assert_eq!(
                WriterAuthority::refusal_line(&error)["status"],
                409,
                "{drift}"
            );
            assert!(fixture.root.is_dir(), "{drift}: the root validated");
            assert!(tree(&fixture.root).is_empty(), "{drift}: no ledger");
            assert_eq!((fixture.gets(), fixture.puts()), (0, 0), "{drift}");
        }
    }

    /// C1's approved decision 3: only a fresh root initializes its volume's
    /// ledger. A root that holds entries but no `capacity-v1` cannot prove
    /// its volume's lifetime: `writer_image_root_unverified` before the
    /// authority is read, and every entry is kept as it is.
    #[test]
    fn a_root_with_entries_but_no_ledger_is_refused_before_the_authority_read() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        std::fs::create_dir(&fixture.root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&fixture.root, std::fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        std::fs::write(fixture.root.join("stray"), b"kept").unwrap();
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_root_unverified");
        assert!(error.contains("unprovable volume lifetime"), "{error}");
        assert_eq!(tree(&fixture.root), ["stray"]);
        assert_eq!(std::fs::read(fixture.root.join("stray")).unwrap(), b"kept");
        assert_eq!((fixture.gets(), fixture.puts()), (0, 0));
    }

    /// Decision 24(d): the exact base's restore plan must lie inside the
    /// capacity file's measured restore envelope, equality admitted, and the
    /// constant peak must cover the plan's need. Outside it, the start
    /// refuses with `writer_image_space_insufficient` (507) from the one
    /// observation, before any nonce, reservation or payload read: the
    /// ledger holds no charge.
    #[test]
    fn the_restore_envelope_bounds_the_plan_before_any_reservation() {
        let exact = |fixture: &Fixture| {
            let plan = fixture
                .env
                .sets
                .restore_plan(&fixture.record().base.unwrap())
                .unwrap();
            assert!(plan.segments > 0 && plan.bundle > 0, "an archived base");
            json!({
                "max_database_bytes": plan.database, "max_bundle_bytes": plan.bundle,
                "max_replay_segment_bytes": plan.segments,
                "max_restored_bytes": plan.database + plan.segments,
                "additional_peak_bytes": plan.needed(), "additional_peak_inodes": PEAK_INODES
            })
        };
        for field in [
            "max_database_bytes",
            "max_bundle_bytes",
            "max_replay_segment_bytes",
            "max_restored_bytes",
            "additional_peak_bytes",
        ] {
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let mut envelope = exact(&fixture);
            envelope[field] = json!(envelope[field].as_u64().unwrap() - 1);
            fixture.edit_capacity(|value| value["restore_envelope"] = envelope);
            refuse_payload(&fixture);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            assert!(
                error.contains("measured restore envelope"),
                "{field}: {error}"
            );
            assert_eq!(tree(&fixture.root), LEDGER, "{field}");
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{field}");
            assert_eq!(
                (fixture.gets(), fixture.puts(), fixture.env.pins()),
                (1, 0, 0),
                "{field}"
            );
        }
        // Exactly the plan fits.
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let envelope = exact(&fixture);
        fixture.edit_capacity(|value| value["restore_envelope"] = envelope);
        image::queue_nonce([0x21; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
    }

    /// Decision 24(e): a keyless start whose managed base is an encrypted HA
    /// archive is refused at its metadata-only restore plan, as the
    /// permit's keyless download would refuse it:
    /// `writer_authority_base_mismatch` (409) from the one observation,
    /// before any nonce, announcement, member, reservation, history,
    /// allocation, pin, payload read or authority write.
    #[test]
    fn a_keyless_start_refuses_an_encrypted_base_at_its_plan_before_any_effect() {
        let fixture = Fixture::encrypted(&crate::EncryptionKey::from_bytes([7; 32]));
        let members = membership(&fixture);
        let before = fixture.env.meta.raw(AUTHORITY);
        refuse_payload(&fixture);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        assert_eq!(
            error,
            "writer_authority_base_mismatch: the encrypted archive requires a database key"
        );
        assert_eq!(WriterAuthority::refusal_line(&error)["status"], 409);
        assert_eq!(tree(&fixture.root), LEDGER, "ledger: {}", fixture.ledger());
        assert_eq!(fixture.ledger()["reservations"], json!([]));
        assert_eq!(fixture.env.meta.raw(&members.head_name()), None);
        assert_eq!(fixture.env.meta.raw(AUTHORITY), before);
        assert_eq!(
            (fixture.gets(), fixture.puts(), fixture.env.pins()),
            (1, 0, 0)
        );
        assert!(authority.image_paths().is_none());
    }

    /// Decisions 24(d) and (e): after the announcement and before the attempt
    /// exists, the restore's measured peak P is reserved in the volume's
    /// ledger. Each admission holds at equality (U + R + P + H <= C,
    /// R + P + free reserve <= available bytes, reserved + peak inodes <=
    /// available inodes); one byte or inode more, or a volume that cannot be
    /// measured, refuses with `writer_image_space_insufficient` (507) before
    /// any intent, payload read, pin or authority write. Nothing is
    /// registered, quarantined or charged.
    #[test]
    fn the_restore_reservation_precedes_the_attempt_and_admits_equality() {
        let used = CAPACITY_BUDGET - PEAK_BYTES - CAPACITY_OVERHEAD;
        let free = PEAK_BYTES + CAPACITY_RESERVE;
        let cases = [
            ("budget", Some((used + 1, free, PEAK_INODES))),
            ("bytes", Some((used, free - 1, PEAK_INODES))),
            ("inodes", Some((used, free, PEAK_INODES - 1))),
            ("unmeasurable", None),
        ];
        for (byte, (case, measured)) in (0x22u8..).zip(cases) {
            let fixture = Fixture::transferred(DISPOSABLE, true);
            fixture.measure(measured);
            refuse_payload(&fixture);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            assert_eq!(
                WriterAuthority::refusal_line(&error)["status"],
                507,
                "{case}"
            );
            assert_eq!(tree(&fixture.root), LEDGER, "{case}: {error}");
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{case}");
            assert_eq!(
                (fixture.gets(), fixture.puts(), fixture.env.pins()),
                (1, 0, 0),
                "{case}"
            );
            assert!(authority.image_paths().is_none());
        }
        let fixture = Fixture::transferred(DISPOSABLE, true);
        fixture.measure(Some((used, free, PEAK_INODES)));
        image::queue_nonce([0x26; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
    }

    /// Section 8, retained after the reservation (the S6 wiring plan's
    /// section 4.1 step 5): the free space measured where the restore lands
    /// must still cover the plan's need when its `download/` is created, and
    /// unmeasurable free space fails closed. A refusal is 507 before any
    /// payload read or pin, and quarantines the attempt at `intent`; the
    /// restore's charge stays.
    #[test]
    fn a_short_volume_at_the_download_quarantines_the_attempt_before_any_payload() {
        let needed = |fixture: &Fixture| {
            let base = fixture.record().base.unwrap();
            let plan = fixture.env.sets.restore_plan(&base).unwrap();
            restore_space_needed(plan.database + plan.segments, plan.bundle)
        };
        for (byte, short) in [(0x27, Some(1)), (0x28, None)] {
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let free = short.map(|less| needed(&fixture) - less);
            image::inject_free_bytes(&fixture.root, free);
            refuse_payload(&fixture);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            quarantined(
                &fixture.attempt(&hex(byte)),
                "writer_image_space_insufficient",
                "intent",
            );
            assert_eq!(
                (fixture.gets(), fixture.puts(), fixture.env.pins()),
                (1, 0, 0)
            );
            let kept = &fixture.ledger()["reservations"];
            assert_eq!(kept.as_array().unwrap().len(), 1, "{kept}");
            assert_eq!(kept[0]["owner"], hex(byte));
        }
        // Exactly the planned need fits.
        let fixture = Fixture::transferred(DISPOSABLE, true);
        image::inject_free_bytes(&fixture.root, Some(needed(&fixture)));
        image::queue_nonce([0x29; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
    }

    /// S3's review of C1'' (3 and 4): once the restore succeeded its bytes
    /// are in U, so the attempt releases its whole restore reservation before
    /// it serves, exactly once. A restore that fails keeps its charge under
    /// its nonce, and no later start reclaims it (C1 F11: crashed remainders
    /// stay charged): the next start reserves beside it on the same volume,
    /// and a capacity file changed under that live charge is
    /// `writer_image_capacity_invalid`.
    #[test]
    fn a_restored_attempt_releases_its_charge_and_a_failed_one_keeps_it() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        image::queue_nonce([0x2a; 16]);
        let staging = fixture.attempt(&hex(0x2a)).join("download");
        inject::arm(&staging, Phase::DownloadWrite, 1).unwrap();
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        let ledger = fixture.ledger();
        let volume = ledger["volume"].clone();
        let kept = json!([{"owner": hex(0x2a), "work": "restore",
            "bytes": PEAK_BYTES, "inodes": PEAK_INODES,
            "peak_bytes": PEAK_BYTES, "peak_inodes": PEAK_INODES}]);
        let charges = |ledger: &Value| {
            let mut charges = ledger["reservations"].clone();
            for charge in charges.as_array_mut().unwrap() {
                let charge = charge.as_object_mut().unwrap();
                charge.remove("id");
                charge.remove("sample_revision");
            }
            charges
        };
        assert_eq!(charges(&ledger), kept, "{ledger}");
        assert_eq!(ledger["revision"], 2, "initialized, then reserved");

        // A capacity file changed while a charge is live is refused at the
        // reservation; the original file admits again.
        fixture.edit_capacity(|value| value["overhead_bytes"] = json!(CAPACITY_OVERHEAD + 1));
        image::queue_nonce([0x2b; 16]);
        let error = fixture
            .authority(BUDGET)
            .prepare_image(&fixture.root)
            .unwrap_err();
        refused(&error, "writer_image_capacity_invalid");
        assert!(error.contains("another capacity file"), "{error}");
        assert!(!fixture.attempt(&hex(0x2b)).exists());
        fixture.edit_capacity(|_| {});

        // The kept charge counts: one byte more than the budget left beside
        // it refuses; exactly what is left admits.
        let left = CAPACITY_BUDGET - 2 * PEAK_BYTES - CAPACITY_OVERHEAD;
        let free = 2 * PEAK_BYTES + CAPACITY_RESERVE;
        fixture.measure(Some((left + 1, free, 2 * PEAK_INODES)));
        image::queue_nonce([0x2c; 16]);
        let error = fixture
            .authority(BUDGET)
            .prepare_image(&fixture.root)
            .unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        assert!(!fixture.attempt(&hex(0x2c)).exists());
        fixture.measure(Some((left, free, 2 * PEAK_INODES)));
        image::queue_nonce([0x2d; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let ledger = fixture.ledger();
        assert_eq!(ledger["volume"], volume, "one volume lifetime");
        assert_eq!(charges(&ledger), kept, "{ledger}");
        assert_eq!(ledger["revision"], 4, "reserved, then released once");
        enroll(authority).unwrap();
    }

    /// S3's review of C1'' (ruling 6): a start whose reservation would push
    /// the volume's capacity ledger past C1's bound refuses with 503
    /// `writer_attempt_work_unavailable` (`capacity ledger full`), never 507:
    /// growing the volume would not clear it, and no retry does. The refusal
    /// comes before the attempt: nothing under the root changes, and the
    /// ledger keeps its bytes.
    #[test]
    fn a_full_capacity_ledger_refuses_the_reservation_with_503() {
        // C1's `MAX_LEDGER_BYTES`. Were it larger, the start below would
        // reserve; were it smaller, the ledger written here would not read.
        const LEDGER_BOUND: usize = 1024 * 1024;
        let fixture = Fixture::transferred(DISPOSABLE, true);
        // A restore that fails keeps its charge: a real record to copy.
        image::queue_nonce([0xd8; 16]);
        let staging = fixture.attempt(&hex(0xd8)).join("download");
        inject::arm(&staging, Phase::DownloadWrite, 1).unwrap();
        let error = fixture
            .authority(BUDGET)
            .prepare_image(&fixture.root)
            .unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        // Copies of it, of one byte and one inode each, until one more
        // charge would pass the bound: the ledger still reads, and the next
        // reservation's write cannot.
        let path = fixture
            .root
            .join(image::capacity::CAPACITY_DIR)
            .join("ledger.json");
        let mut ledger = fixture.ledger();
        let mut copy = ledger["reservations"][0].clone();
        for field in ["bytes", "inodes", "peak_bytes", "peak_inodes"] {
            copy[field] = json!(1);
        }
        let step = serde_json::to_vec(&copy).unwrap().len() + 1;
        let count = (LEDGER_BOUND - serde_json::to_vec(&ledger).unwrap().len()) / step;
        let reservations = ledger["reservations"].as_array_mut().unwrap();
        for i in 0..count {
            let mut charge = copy.clone();
            charge["id"] = json!(format!("{i:032x}"));
            reservations.push(charge);
        }
        let bytes = serde_json::to_vec(&ledger).unwrap();
        assert!(bytes.len() <= LEDGER_BOUND && bytes.len() + step > LEDGER_BOUND);
        std::fs::write(&path, &bytes).unwrap();
        let before = tree(&fixture.root);

        image::queue_nonce([0xd9; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_attempt_work_unavailable");
        assert!(error.contains("capacity ledger full"), "{error}");
        assert_eq!(WriterAuthority::refusal_line(&error)["status"], 503);
        assert_eq!(tree(&fixture.root), before);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!fixture.attempt(&hex(0xd9)).exists());
        assert!(authority.image_paths().is_none());
    }

    /// S3's review of C1'' (4): a restored attempt whose release fails is not
    /// served and is quarantined, and the release is never retried: what the
    /// ledger holds stays as it is.
    #[test]
    fn a_failed_release_quarantines_the_restored_attempt() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let ledger = fixture
            .root
            .join(image::capacity::CAPACITY_DIR)
            .join("ledger.json");
        let tampered = ledger.clone();
        fixture.env.data.hook(Op::Get, "/objects/", move || {
            std::fs::write(&tampered, b"{}").unwrap();
        });
        image::queue_nonce([0x2e; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_root_unverified");
        assert!(error.contains("release"), "{error}");
        quarantined(
            &fixture.attempt(&hex(0x2e)),
            "writer_image_root_unverified",
            "restored",
        );
        assert_eq!(std::fs::read(&ledger).unwrap(), b"{}");
        assert!(authority.image_paths().is_none());
        assert_eq!(fixture.puts(), 0);
    }

    /// S3's review of C1'' (ruling 5) and agent decision 28: a restore release
    /// that finds its record gone (`Missing`) is an error, never success. The
    /// restored attempt is not served: it is quarantined at `restored` with
    /// 409 `writer_image_root_unverified`, because the ledger lost a record
    /// this start created, and starting again would not clear that. Nothing
    /// is written to the ledger after the record went.
    #[test]
    fn a_release_that_finds_its_record_gone_quarantines_the_restored_attempt() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let ledger = fixture
            .root
            .join(image::capacity::CAPACITY_DIR)
            .join("ledger.json");
        let edited = ledger.clone();
        fixture.env.data.hook(Op::Get, "/objects/", move || {
            let mut value: Value =
                serde_json::from_slice(&std::fs::read(&edited).unwrap()).unwrap();
            value["reservations"] = json!([]);
            std::fs::write(&edited, serde_json::to_vec(&value).unwrap()).unwrap();
        });
        image::queue_nonce([0xda; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_root_unverified");
        assert!(
            error.contains("release") && error.contains("capacity reservation"),
            "{error}"
        );
        quarantined(
            &fixture.attempt(&hex(0xda)),
            "writer_image_root_unverified",
            "restored",
        );
        let ledger = fixture.ledger();
        assert_eq!(ledger["reservations"], json!([]), "{ledger}");
        assert_eq!(ledger["revision"], 2, "initialized, reserved, then nothing");
        assert!(authority.image_paths().is_none());
        assert_eq!(fixture.puts(), 0);
    }

    /// S3's review of C1'' (4): a release whose write is durable but whose
    /// answer is lost (`Persistence`) is never retried. The restored attempt
    /// is quarantined with 503 `writer_attempt_work_unavailable` and not
    /// served; the ledger holds what the one release left, with no charge and
    /// exactly one revision more. A retry would find the record gone and
    /// answer otherwise.
    #[test]
    fn a_release_whose_answer_is_lost_is_never_retried() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        lose_next_release();
        image::queue_nonce([0x2f; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_attempt_work_unavailable");
        assert!(error.contains("release"), "{error}");
        quarantined(
            &fixture.attempt(&hex(0x2f)),
            "writer_attempt_work_unavailable",
            "restored",
        );
        let ledger = fixture.ledger();
        assert_eq!(ledger["reservations"], json!([]), "{ledger}");
        assert_eq!(
            ledger["revision"], 3,
            "initialized, reserved, released once"
        );
        assert!(authority.image_paths().is_none());
        assert_eq!(fixture.puts(), 0);
    }

    /// Opens `fixture`'s image volume, as a first start does, and blocks its
    /// epoch's `intents` directory with a regular file, so each start's
    /// allocation fails after its reservation (and, since C2c, after its
    /// history registration). Returns the obstruction.
    fn obstruct_allocation(fixture: &Fixture) -> PathBuf {
        let root = image::validate_root(&fixture.root).unwrap();
        let capacity = CapacityFile::load(&fixture.capacity).unwrap();
        drop(Volume::open(&root, &capacity).unwrap());
        let intents = fixture.epoch_dir().join("intents");
        std::fs::create_dir_all(intents.parent().unwrap()).unwrap();
        std::fs::write(&intents, b"layout obstruction").unwrap();
        intents
    }

    /// Pool review `852b99d6` F1 (coordinator ruling): a reservation whose
    /// allocation fails synchronously, before any restore work could start,
    /// is released once. Two such starts leave no charge on a volume with
    /// room for exactly two peaks, and once the layout is corrected the next
    /// start is admitted. (The review's regression test, asserting the fix.)
    #[test]
    fn review_allocation_failure_does_not_leak_unused_restore_reservations() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        fixture.edit_capacity(|value| {
            value["budget_bytes"] = json!(2 * PEAK_BYTES + CAPACITY_OVERHEAD);
        });
        let epoch = obstruct_allocation(&fixture);
        for (byte, revision) in [(0x71, 3), (0x72, 5)] {
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_authority_unavailable");
            assert!(authority.image_paths().is_none());
            assert!(!fixture.attempt(&hex(byte)).exists());
            let ledger = fixture.ledger();
            assert_eq!(ledger["reservations"], json!([]), "{ledger}");
            assert_eq!(ledger["revision"], revision, "reserved, then released once");
        }
        assert_eq!((fixture.puts(), fixture.env.pins()), (0, 0));
        std::fs::remove_file(&epoch).unwrap();
        image::queue_nonce([0x74; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
    }

    /// F1's release is the one release: after a failed allocation, a release
    /// whose write is durable but whose answer is lost is never retried. The
    /// start refuses with the allocation's own code and says so; the ledger
    /// holds what the one release left. A retry would find the record gone
    /// and answer otherwise.
    #[test]
    fn a_failed_allocations_release_is_never_retried() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        obstruct_allocation(&fixture);
        lose_next_release();
        image::queue_nonce([0x75; 16]);
        let error = fixture
            .authority(BUDGET)
            .prepare_image(&fixture.root)
            .unwrap_err();
        refused(&error, "writer_authority_unavailable");
        assert!(
            error.ends_with(
                "; the restore's reservation was released once, without a confirmed answer (Persistence): the ledger holds what that release left"
            ),
            "{error}"
        );
        let ledger = fixture.ledger();
        assert_eq!(ledger["reservations"], json!([]), "{ledger}");
        assert_eq!(
            ledger["revision"], 3,
            "initialized, reserved, released once"
        );
        assert_eq!(fixture.puts(), 0);
    }

    /// Slice C2d: a claimed disposable writer's work port is its attempt's,
    /// with the fence's identity, over the volume's ledger and the attempt's
    /// own journal at `<attempt>/work/`, which each call writes before it
    /// answers.
    /// - A spool's peak is reserved under the attempt's nonce, and only for
    ///   a spool in the attempt's own staging.
    /// - A materialized spool releases its whole reservation, once, and an
    ///   unsettled one keeps its charge (ruling 1 on the C1'' review).
    /// - An upload step is journaled before its dispatch, and its settlement
    ///   keeps every object without an advanced head as debt (ruling 2).
    /// - A superseded spool's reclamation (decision 31(c)) is journaled once,
    ///   only for a materialized spool of exactly its bytes at its own path,
    ///   and changes no charge.
    #[test]
    fn a_claimed_attempt_accounts_its_work_on_its_volume_and_journal() {
        use crate::server::cloud_backup::work::{
            HeadOutcome, Reclamation, Settlement, Spool, SpoolOutcome, Superseding, UploadBatch,
            UploadEntry, UploadKind,
        };
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let nonce = hex(0x3a);
        image::queue_nonce([0x3a; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let (_, backup_state) = authority.image_paths().unwrap();
        let service = enroll(authority).unwrap();
        let work = &service
            .writer_attempt
            .as_ref()
            .expect("the attempt's port")
            .work;
        assert_eq!(Some(work.attempt().clone()), service.writer_fence.attempt());
        let journal = || image::journal::read(&fixture.attempt(&nonce).join("work")).unwrap();
        assert_eq!(journal(), image::journal::OpenState::default());
        let charges = || {
            let mut charges: Vec<(String, String, u64)> = fixture.ledger()["reservations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|charge| {
                    let text = |key: &str| charge[key].as_str().unwrap().to_owned();
                    (
                        text("owner"),
                        text("work"),
                        charge["bytes"].as_u64().unwrap(),
                    )
                })
                .collect();
            charges.sort();
            charges
        };

        let staging = backup_state.join("staging");
        let (kept, settled) = (
            Spool::new(&staging, 4096).unwrap(),
            Spool::new(&staging, 8192).unwrap(),
        );
        let kept_charge = work.reserve_spool(&kept).unwrap();
        let settled_charge = work.reserve_spool(&settled).unwrap();
        let mut both = vec![
            (nonce.clone(), kept.name.clone(), 4096),
            (nonce.clone(), settled.name.clone(), 8192),
        ];
        both.sort();
        assert_eq!(charges(), both);
        let reserved = journal().reserved;
        assert_eq!(reserved.len(), 2, "{reserved:?}");
        assert_eq!(reserved[&settled.name].reservation.id, settled_charge.id);
        work.settle_spool(
            &settled,
            &settled_charge,
            SpoolOutcome::Materialized { bytes: 8192 },
        )
        .unwrap();
        work.settle_spool(
            &kept,
            &kept_charge,
            SpoolOutcome::Unsettled {
                reason: "copy failed",
            },
        )
        .unwrap();
        assert_eq!(charges(), [(nonce.clone(), kept.name.clone(), 4096)]);
        let state = journal();
        assert!(state.reserved.is_empty(), "{state:?}");
        assert_eq!(
            state.materialized,
            std::collections::BTreeMap::from([(settled.name.clone(), 8192)])
        );

        let set_id = "20231114T221320Z-00000000000000aa";
        let object = |digit: char, role| UploadEntry {
            name: format!(
                "vlite/prod/sets/{set_id}/objects/{}",
                digit.to_string().repeat(64)
            ),
            role,
            sha256: digit.to_string().repeat(64),
            bytes: 10,
        };
        let batch = UploadBatch {
            set_id: set_id.into(),
            kind: UploadKind::Baseline,
            objects: vec![object('a', "database"), object('b', "bundle")],
        };
        let ticket = work.register_uploads(&batch).unwrap();
        assert!(journal().tickets.contains_key(&ticket.0));
        let confirmed = batch.objects[0].name.clone();
        work.settle_uploads(
            &ticket,
            &Settlement {
                confirmed: vec![confirmed.clone()],
                head: HeadOutcome::NotAdvanced,
            },
        )
        .unwrap();
        let state = journal();
        assert!(state.tickets.is_empty(), "{state:?}");
        let owed: Vec<_> = state.debt[&ticket.0]
            .objects
            .iter()
            .map(|debt| (debt.object.name.as_str(), debt.confirmed))
            .collect();
        assert_eq!(
            owed,
            [
                (confirmed.as_str(), true),
                (batch.objects[1].name.as_str(), false)
            ]
        );
        assert_eq!(
            state.debt[&ticket.0].head,
            image::journal::HeadRecord::NotAdvanced
        );
        // A step whose head outcome is unknown keeps it so.
        let unknown = UploadBatch {
            set_id: "20231114T221320Z-00000000000000ab".into(),
            kind: UploadKind::Checkpoint,
            objects: vec![object('c', "segment")],
        };
        let unknown = work.register_uploads(&unknown).unwrap();
        work.settle_uploads(
            &unknown,
            &Settlement {
                confirmed: vec![],
                head: HeadOutcome::Unknown,
            },
        )
        .unwrap();
        let state = journal();
        assert_eq!(
            state.debt[&unknown.0].head,
            image::journal::HeadRecord::Unknown
        );
        assert_eq!(state.last_seq, 8, "{state:?}");

        // A spool outside the attempt's staging is refused before any charge
        // or record.
        let fresh = Spool::new(&staging, 1024).unwrap();
        let stray = Spool {
            path: backup_state.join(&fresh.name),
            ..fresh
        };
        assert_eq!(
            work.reserve_spool(&stray),
            Err(Unknown::Invalid("spool path"))
        );
        assert_eq!(charges(), [(nonce.clone(), kept.name.clone(), 4096)]);
        assert_eq!(journal().last_seq, 8);

        let base = fixture.record().base.unwrap();
        let reclamation = |spool: &Spool, bytes: u64| Reclamation {
            spool: spool.name.clone(),
            path: spool.path.clone(),
            bytes,
            set_id: base.set_id.clone(),
            head: base.clone(),
            superseded_by: Superseding {
                set_id: base.set_id.clone(),
                head: base.clone(),
                revision: "e".repeat(32),
                etag: "\"0x8DC0000000000001\"".into(),
            },
        };
        let moved = Reclamation {
            path: backup_state.join(&settled.name),
            ..reclamation(&settled, 8192)
        };
        for (refused, error) in [
            (reclamation(&settled, 8191), "reclaim: bytes differ"),
            (moved, "reclaim: path differs"),
            (
                reclamation(&kept, 4096),
                "reclaim: not an open materialized spool",
            ),
        ] {
            assert_eq!(work.reclaim_spool(&refused), Err(Unknown::Invalid(error)));
        }
        assert_eq!(journal().last_seq, 8);
        work.reclaim_spool(&reclamation(&settled, 8192)).unwrap();
        assert_eq!(
            work.reclaim_spool(&reclamation(&settled, 8192)),
            Err(Unknown::Invalid("reclaim: not an open materialized spool")),
            "once"
        );
        let state = journal();
        assert!(state.materialized.is_empty(), "{state:?}");
        assert_eq!(state.last_seq, 9, "{state:?}");
        assert_eq!(charges(), [(nonce.clone(), kept.name.clone(), 4096)]);
        assert_eq!(
            journal_kinds(&fixture.attempt(&nonce).join("work")).last(),
            Some(&"spool_reclaimed".to_owned())
        );
    }

    /// Slice C2d: a restored attempt whose `work/` already exists, planted
    /// during its restore, refuses its journal with
    /// `writer_image_attempt_exists` and is quarantined at `restored`. The
    /// planted directory is kept and never opened or used, and the restore's
    /// reservation was already released.
    #[test]
    fn a_planted_work_directory_quarantines_the_restored_attempt() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let attempt = fixture.attempt(&hex(0x3b));
        let planted = attempt.join("work");
        let plant = planted.clone();
        fixture.env.data.hook(Op::Get, "/objects/", move || {
            let _ = std::fs::create_dir(&plant);
        });
        image::queue_nonce([0x3b; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_attempt_exists");
        assert!(error.contains("work journal"), "{error}");
        quarantined(&attempt, "writer_image_attempt_exists", "restored");
        assert!(tree(&planted).is_empty(), "{:?}", tree(&planted));
        assert_eq!(fixture.ledger()["reservations"], json!([]));
        assert!(authority.image_paths().is_none());
        assert_eq!(fixture.puts(), 0);
    }

    /// The charges of `ledger`, each as `(owner, work, id)`.
    fn charges(ledger: &Value) -> Vec<(String, String, String)> {
        ledger["reservations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|charge| {
                let field = |name: &str| charge[name].as_str().unwrap().to_owned();
                (field("owner"), field("work"), field("id"))
            })
            .collect()
    }

    /// Slice C2c (coordinator amendments 1 to 3): a start registers its
    /// attempt in its epoch's history after the restore's reservation and
    /// before its intent. The registration names the start operation, the
    /// attempt as its intent names it, its directory, S6's context with the
    /// measurement, the volume's lifetime and the reservation, the replica,
    /// the process and the binary. A registration that cannot be published
    /// (one already there, a staging name taken, or one that does not read
    /// back) refuses before the intent: no intent or attempt directory is
    /// made, and the reservation is released once (review F1).
    #[test]
    fn a_start_registers_its_history_after_its_reservation_and_before_its_intent() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let observed = fixture.record();
        let epoch = fixture.epoch_dir();
        image::queue_nonce([0xc2; 16]);
        let nonce = hex(0xc2);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let roster = history::read(&epoch).unwrap();
        assert_eq!(roster.len(), 1);
        assert_eq!(roster[0].claim, None, "no claim request before the claim");
        let registration = &roster[0].registration;
        let intent = json_file(&epoch.join(format!("intents/a-{nonce}.json")));
        assert_eq!(
            serde_json::to_value(&registration.attempt).unwrap(),
            intent["attempt"]
        );
        assert!(registration.registered_unix_ms <= intent["created_unix_ms"].as_u64().unwrap());
        assert_eq!(registration.operation_id, format!("start-{nonce}"));
        assert_eq!(
            fixture.attempt(&nonce).file_name().unwrap(),
            registration.child.as_str()
        );
        let volume = json_file(
            &fixture
                .root
                .join(image::capacity::CAPACITY_DIR)
                .join("volume.json"),
        );
        assert_eq!(registration.volume, volume["volume"].as_str().unwrap());
        let reservation = &registration.reservation;
        assert_eq!(
            (reservation.additional_bytes, reservation.inodes),
            (PEAK_BYTES, PEAK_INODES)
        );
        let context = &registration.context;
        assert_eq!(
            (
                context.writer_profile.as_str(),
                &context.incarnation,
                &context.scope,
                &context.lineage,
                context.store_prefix.as_str(),
            ),
            (
                "disposable-v1",
                &observed.installation_id,
                &observed.scope_id,
                &observed.lineage,
                PREFIX,
            )
        );
        let measurement = context.measurement.as_ref().unwrap();
        assert_eq!(measurement.measurement_profile_id, "s2-fixture.1");
        assert_eq!(
            measurement.capacity_profile_digest,
            sha_hex(&std::fs::read(&fixture.capacity).unwrap())
        );
        assert_eq!(registration.binary_sha256, binary_sha256());
        assert_eq!(
            registration.replica,
            std::env::var("CONTAINER_APP_REPLICA_NAME").ok()
        );
        #[cfg(target_os = "linux")]
        match &registration.process {
            history::Process::Linux { pid, boot_id, .. } => {
                assert_eq!(*pid, std::process::id());
                let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
                assert_eq!(boot_id, boot.trim_end());
            }
            other => panic!("{other:?}"),
        }
        #[cfg(not(target_os = "linux"))]
        assert_eq!(registration.process, history::Process::Unavailable);
        // Unclaimed, the attempt is quarantined, and E is still free.
        drop(authority);

        // A failed restore keeps its charge: the registration names it.
        image::queue_nonce([0xc3; 16]);
        let staging = fixture.attempt(&hex(0xc3)).join("download");
        inject::arm(&staging, Phase::DownloadWrite, 1).unwrap();
        let error = fixture
            .authority(BUDGET)
            .prepare_image(&fixture.root)
            .unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        let roster = history::read(&epoch).unwrap();
        assert_eq!(roster.len(), 2);
        let kept = &roster[1].registration.reservation;
        assert_eq!(
            charges(&fixture.ledger()),
            [(hex(0xc3), "restore".to_owned(), kept.id.clone())]
        );

        // A registration that cannot be published refuses before the
        // intent, and its reservation is released once (review F1); the
        // failed restore's charge stays.
        let history = epoch.join(history::HISTORY);
        let staged = epoch.join(history::STAGING);
        for (byte, code) in [
            (0xc4, "writer_image_attempt_exists"),
            (0xc5, "writer_image_attempt_exists"),
            (0xc6, "writer_authority_unavailable"),
        ] {
            let nonce = hex(byte);
            let planted = match byte {
                0xc4 => Some(history.join(format!("{nonce}.json"))),
                0xc5 => Some(staged.join(format!("{nonce}.json"))),
                _ => {
                    history::tamper_next_publication();
                    None
                }
            };
            if let Some(planted) = &planted {
                std::fs::write(planted, b"planted").unwrap();
            }
            image::queue_nonce([byte; 16]);
            let error = fixture
                .authority(BUDGET)
                .prepare_image(&fixture.root)
                .unwrap_err();
            refused(&error, code);
            assert!(
                !epoch.join(format!("intents/a-{nonce}.json")).exists(),
                "{nonce}: no intent"
            );
            assert!(!fixture.attempt(&nonce).exists(), "{nonce}: no attempt");
            if let Some(planted) = &planted {
                assert_eq!(std::fs::read(planted).unwrap(), b"planted");
            }
            assert_eq!(
                charges(&fixture.ledger()),
                [(hex(0xc3), "restore".to_owned(), kept.id.clone())],
                "{nonce}: its reservation is released"
            );
        }
        assert_eq!(fixture.puts(), 0);
    }

    /// Slice C2c (coordinator amendment 3): the claim request is published
    /// in the history before the attempt's one claim CAS, which the
    /// authority's write observes.
    #[test]
    fn the_claim_request_is_published_before_the_one_claim_cas() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let observed = fixture.record();
        let epoch = fixture.epoch_dir();
        image::queue_nonce([0xc7; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(None));
        let sees = seen.clone();
        let reads = epoch.clone();
        fixture.env.meta.hook(Op::Put, AUTHORITY, move || {
            *sees.lock().unwrap() = Some(history::read(&reads));
        });
        enroll(authority).unwrap();
        assert_eq!(fixture.puts(), 1, "exactly one claim");
        let at_the_cas = seen
            .lock()
            .unwrap()
            .take()
            .expect("the claim CAS ran")
            .unwrap();
        let request = at_the_cas[0]
            .claim
            .clone()
            .expect("requested before the CAS");
        assert_eq!(request.nonce, hex(0xc7));
        assert_eq!(request.operation_id, format!("start-{}", hex(0xc7)));
        assert_eq!(
            (request.epoch, &request.revision, &request.etag),
            (
                2,
                &observed.revision,
                &at_the_cas[0].registration.attempt.etag
            )
        );
        assert_eq!(history::read(&epoch).unwrap(), at_the_cas);
    }

    /// Slice C2c (coordinator amendment 3): a claim request that cannot be
    /// published (one already there, or one that does not read back) sends
    /// no claim CAS, and the attempt is quarantined at `restored`.
    #[test]
    fn a_claim_request_that_cannot_be_published_sends_no_claim() {
        for (byte, code) in [
            (0xc8, "writer_image_attempt_exists"),
            (0xc9, "writer_authority_unavailable"),
        ] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            image::queue_nonce([byte; 16]);
            let nonce = hex(byte);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            if byte == 0xc8 {
                let request = fixture
                    .epoch_dir()
                    .join(history::HISTORY)
                    .join(format!("{nonce}.claim.json"));
                std::fs::write(request, b"planted").unwrap();
            } else {
                history::tamper_next_publication();
            }
            let error = enroll(authority).err().unwrap();
            refused(&error, code);
            let attempt = fixture.attempt(&nonce);
            quarantined(&attempt, code, "restored");
            assert_eq!(fixture.puts(), 0, "{code}: no claim CAS");
            assert!(fixture.record().writer_id.is_none(), "{code}");
            assert!(!attempt.join("receipt.json").exists(), "{code}");
        }
    }

    /// Decision 38 (producer 1): epoch E's membership ledger in the
    /// authority store, under `writer-attempts/v1/e-<E:020>/members/`.
    fn membership(fixture: &Fixture) -> image::membership::Membership<'_> {
        image::membership::Membership::open(&*fixture.env.meta, PREFIX, fixture.record().epoch)
            .unwrap()
    }

    /// ITEM-010 (S8 section 6): a keyed restore whose first publication or
    /// first write cannot fit beside its materialized database is refused
    /// from authenticated metadata and one volume sample, before its nonce,
    /// member, reservation, history, pin or payload. Existing use is charged
    /// plus the database and future startup files, with their inodes,
    /// and equality is admitted on each limit.
    #[test]
    fn encrypted_restore_refuses_an_impossible_first_publication_or_write_before_payload() {
        use std::sync::atomic::AtomicBool;
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let fixture = Fixture::encrypted_base(&key, true);
        let observed = fixture.store.read().unwrap();
        let base = observed.record.base.clone().unwrap();
        let plan = fixture
            .env
            .sets
            .restore_plan_with_key(&base, Some(&key))
            .unwrap();
        // Include the largest replacement bundle, still below the startup peak.
        let rebase = RestorePlan {
            database: plan.database + plan.segments,
            bundle: crate::server::recovery_bundle::MAX_BYTES,
            segments: 0,
        };
        fixture.edit_capacity(|value| {
            value["restore_envelope"]["additional_peak_bytes"] = json!(rebase.needed());
            value["restore_envelope"]["additional_peak_inodes"] = json!(1);
        });
        let database = plan.database + plan.segments;
        let growth = BUDGET.unwrap().1;
        let [first, write] = ClaimedAttempt::startup_peaks(database, growth).unwrap();
        let write_bytes = write.additional_bytes
            + database
            + BEFORE_CLAIM.additional_bytes
            + BEFORE_WRITE.additional_bytes;
        let first_inodes = write.inodes + 1 + BEFORE_CLAIM.inodes + BEFORE_WRITE.inodes;
        assert!(write_bytes > first.additional_bytes + database && write_bytes > rebase.needed());
        assert!(first_inodes > first.inodes + 1 + BEFORE_CLAIM.inodes);
        let baseline = hash_file(&fixture.env.dir.path().join("encrypted-snapshot.vlite")).unwrap();
        let payload = format!("{PREFIX}sets/{}/objects/{}", base.set_id, baseline.0);
        let ample = (u64::MAX, 1 << 20);
        let cases = [
            // U + database + setup + first write + H <= C.
            (
                "budget",
                (
                    CAPACITY_BUDGET - CAPACITY_OVERHEAD - write_bytes,
                    ample.0,
                    ample.1,
                ),
                (1, 0, 0),
            ),
            // Database + setup + first write + reserve <= available.
            (
                "free",
                (0, write_bytes + CAPACITY_RESERVE, ample.1),
                (0, 1, 0),
            ),
            // Database, attempt layout, baseline and first write.
            ("inodes", (0, ample.0, first_inodes), (0, 0, 1)),
        ];
        let mut members = 0;
        for (n, (dimension, (used, free, inodes), (over, under, fewer))) in
            cases.into_iter().enumerate()
        {
            let byte = 0x3c + n as u8;
            let restore = |measured: (u64, u64, u64)| {
                fixture.measure(Some(measured));
                let mut authority = fixture.authority(BUDGET);
                authority.set_encryption_key(Some(key.clone()));
                let capacity = CapacityFile::load(&fixture.capacity).unwrap();
                let root = image::validate_root(&fixture.root).unwrap();
                capacity.check_platform(&root).unwrap();
                let volume = Volume::open(&root, &capacity).unwrap();
                authority
                    .restore_attempt(root, volume, observed.clone())
                    .map(|(image, _)| image)
            };
            let downloaded = Arc::new(AtomicBool::new(false));
            let seen = downloaded.clone();
            fixture.env.data.hook(Op::Get, &payload, move || {
                seen.store(true, Ordering::SeqCst);
            });
            image::queue_nonce([byte; 16]);
            let ledger = fixture.root.join(image::capacity::CAPACITY_DIR);
            let before = ledger.exists().then(|| fixture.ledger());
            let entries = history::read(&fixture.epoch_dir())
                .unwrap_or_default()
                .len();
            let error = restore((used + over, free - under, inodes - fewer))
                .err()
                .unwrap_or_else(|| panic!("{dimension}: one short was admitted"));
            refused(&error, "writer_image_space_insufficient");
            assert!(
                error.contains("first publication and first write"),
                "{error}"
            );
            assert!(
                !downloaded.load(Ordering::SeqCst),
                "{dimension}: payload read"
            );
            assert_eq!(fixture.env.pins(), 0, "{dimension}");
            assert_eq!(fixture.puts(), 0, "{dimension}");
            assert!(!fixture.attempt(&hex(byte)).exists(), "{dimension}");
            assert_eq!(
                history::read(&fixture.epoch_dir())
                    .unwrap_or_default()
                    .len(),
                entries,
                "{dimension}"
            );
            assert!(
                fixture
                    .env
                    .meta
                    .raw(&membership(&fixture).member_name(members + 1))
                    .is_none(),
                "{dimension}: registered a member"
            );
            if let Some(before) = before {
                assert_eq!(fixture.ledger(), before, "{dimension}: charged the ledger");
            }
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{dimension}");
            // Exact fit: the same nonce, never drawn above, restores.
            let image = restore((used, free, inodes))
                .unwrap_or_else(|error| panic!("{dimension}: exact fit refused: {error}"));
            members += 1;
            assert_eq!(image.nonce.hex(), hex(byte), "{dimension}");
            assert!(downloaded.load(Ordering::SeqCst), "{dimension}: no payload");
            assert!(
                fixture
                    .env
                    .meta
                    .raw(&membership(&fixture).member_name(members))
                    .is_some()
            );
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{dimension}");
            assert_eq!(fixture.env.pins(), 0, "{dimension}");
            drop(image);
        }
    }

    /// The pre-restore admission's sums are checked: a database whose
    /// startup arithmetic overflows is refused, never wrapped into a fit.
    #[test]
    fn encrypted_restore_admission_refuses_overflow() {
        let sample = CapacitySample {
            writer_profile: "disposable-v1".into(),
            volume: "v".into(),
            used: 0,
            reserved: 0,
            overhead: 0,
            budget: u64::MAX,
            available_bytes: u64::MAX,
            available_inodes: u64::MAX,
            reserved_inodes: 0,
            free_reserve: 0,
            revision: 1,
            measurement: None,
        };
        assert!(ClaimedAttempt::admit_planned(&sample, 1 << 20, 1 << 20).is_ok());
        for (database, growth) in [(u64::MAX, 0), (0, u64::MAX), (u64::MAX / 2, 1)] {
            assert!(matches!(
                ClaimedAttempt::admit_planned(&sample, database, growth),
                Err(Unknown::Capacity)
            ));
        }
        let used = CapacitySample {
            used: u64::MAX - (1 << 30),
            ..sample
        };
        assert!(matches!(
            ClaimedAttempt::admit_planned(&used, 1 << 30, 0),
            Err(Unknown::Capacity)
        ));
    }

    #[test]
    fn encrypted_attempts_account_for_failed_downloads_and_install_only_the_transferred_head() {
        use crate::server::cloud_backup::FREE_BYTES;

        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let wrong = crate::EncryptionKey::from_bytes([8; 32]);
        for checkpoint in [false, true] {
            let fixture = Fixture::encrypted_base(&key, checkpoint);
            let observed = fixture.store.read().unwrap();
            let base = observed.record.base.clone().unwrap();
            let baseline =
                hash_file(&fixture.env.dir.path().join("encrypted-snapshot.vlite")).unwrap();
            let head = hash_file(&fixture.env.dir.path().join("encrypted.vlite")).unwrap();
            let members = membership(&fixture);
            let restore = |seq, supplied: &crate::EncryptionKey| {
                let mut authority = fixture.authority(BUDGET);
                authority.set_encryption_key(Some(supplied.clone()));
                let capacity = CapacityFile::load(&fixture.capacity).unwrap();
                let root = image::validate_root(&fixture.root).unwrap();
                capacity.check_platform(&root).unwrap();
                let volume = Volume::open(&root, &capacity).unwrap();
                let result = authority.restore_attempt(root, volume, observed.clone());
                assert!(authority.image_paths().is_none());
                assert_eq!(fixture.env.pins(), 0);
                assert_eq!(fixture.store.read().unwrap(), observed);
                assert_eq!(fixture.puts(), 0);
                assert!(fixture.env.meta.raw(CLAIM).is_none());
                let member: image::membership::Member = serde_json::from_slice(
                    &fixture.env.meta.raw(&members.member_name(seq)).unwrap(),
                )
                .unwrap();
                assert_eq!(member.expected.etag, observed.etag);
                assert_eq!(member.expected.revision, observed.record.revision);
                let registration = history::read(&fixture.epoch_dir())
                    .unwrap()
                    .into_iter()
                    .find(|entry| entry.registration.attempt.nonce == member.nonce)
                    .unwrap()
                    .registration;
                assert_eq!(registration.attempt.base, member.expected.base);
                assert_eq!(registration.context, member.context);
                assert_eq!(registration.volume, member.volume);
                (member.nonce, result)
            };
            for (seq, supplied, code, retained) in [
                (1, &wrong, "writer_authority_base_mismatch", &baseline),
                (2, &key, "writer_image_space_insufficient", &head),
            ] {
                if seq == 2 {
                    // Lose the measurement after the last preflight, even
                    // when replay has already appended the entire checkpoint.
                    let objects = format!("{PREFIX}sets/{}/objects/", base.set_id);
                    let object = if let Some(index) = &base.index_sha256 {
                        let bytes = fixture.env.data.raw(&format!("{objects}{index}")).unwrap();
                        let index: crate::server::cloud_backup::archive::HaIndex =
                            serde_json::from_slice(&bytes).unwrap();
                        format!("{objects}{}", index.checkpoints[0].checkpoint.bundle_sha256)
                    } else {
                        format!("{objects}{}", baseline.0)
                    };
                    fixture.env.data.hook(Op::Get, &object, || {
                        FREE_BYTES.with(|free| free.set(Some(None)));
                    });
                }
                let old = FREE_BYTES.with(|free| free.get());
                let (nonce, result) = restore(seq, supplied);
                FREE_BYTES.with(|free| free.set(old));
                refused(&result.err().expect("failed restore"), code);
                let failed = fixture.attempt(&nonce);
                quarantined(&failed, code, "intent");
                assert!(!failed.join("database.vlite").exists());
                assert_eq!(
                    &hash_file(&failed.join("download/database.vlite")).unwrap(),
                    retained
                );
                let ledger = fixture.ledger();
                let kept = ledger["reservations"].as_array().unwrap();
                assert!(kept.iter().any(|charge| charge["owner"] == nonce
                    && charge["work"] == "restore"
                    && charge["bytes"] == PEAK_BYTES));
            }
            let ledger = fixture.ledger();
            assert_eq!(ledger["revision"], 3);
            assert_eq!(ledger["reservations"].as_array().unwrap().len(), 2);
            let (nonce, result) = restore(3, &key);
            let (image, report) = result.unwrap();
            let attempt = fixture.attempt(&nonce);
            let database = attempt.join("database.vlite");
            let (sha, bytes) = hash_file(&database).unwrap();
            assert_eq!((sha.as_str(), bytes), (head.0.as_str(), head.1));
            assert_eq!(report["sequence"], base.sequence);
            assert_eq!(report["lineage"], observed.record.lineage);
            assert_eq!(image.attempt.database(), database);
            assert!(
                attempt
                    .join("work/journal-00000000000000000001.log")
                    .is_file()
            );
            assert!(!attempt.join("download/database.vlite").exists());
            assert_eq!(
                json_file(&attempt.join("image.json"))["restored"],
                json!({"commits":base.sequence,"bytes":bytes,"database_sha256":sha})
            );
            let after = fixture.ledger();
            assert_eq!(after["revision"], 5);
            assert_eq!(after["reservations"], ledger["reservations"]);
            assert_eq!(history::read(&fixture.epoch_dir()).unwrap().len(), 3);
            assert!(crate::Database::open_read_only(&database).is_err());
            let db = crate::Database::open_read_only_encrypted(&database, &key).unwrap();
            assert_eq!(db.sequence, base.sequence);
            assert_eq!(db.get(1).unwrap().unwrap().payload, b"one");
            if checkpoint {
                assert_eq!(db.get(2).unwrap().unwrap().payload, b"two");
            }
            drop(db);
            drop(image);
            quarantined(&attempt, "internal_error", "restored");
            assert_eq!(fixture.ledger(), after);
            assert_eq!(fixture.store.read().unwrap(), observed);
        }
    }

    /// Decision 38: a start registers its attempt in its epoch's membership
    /// ledger after its nonce and before its reservation, its first effect
    /// on the volume. The member names what the history registration names.
    #[test]
    fn a_start_registers_its_member_before_its_reservation() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let observed = fixture.record();
        let epoch = fixture.epoch_dir();
        let members = membership(&fixture);
        image::queue_nonce([0x6a; 16]);
        let nonce = hex(0x6a);
        let seen = Arc::new(std::sync::Mutex::new(None));
        let sees = seen.clone();
        let ledger = fixture
            .root
            .join(image::capacity::CAPACITY_DIR)
            .join("ledger.json");
        let registered = epoch.join(history::HISTORY).join(format!("{nonce}.json"));
        fixture
            .env
            .meta
            .hook(Op::Put, &members.member_name(1), move || {
                *sees.lock().unwrap() = Some((
                    json_file(&ledger)["reservations"].clone(),
                    registered.exists(),
                ));
            });
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let (reservations, registered) =
            seen.lock().unwrap().take().expect("the member was written");
        assert_eq!(
            reservations,
            json!([]),
            "the member precedes the reservation"
        );
        assert!(!registered, "the member precedes the history registration");
        let bytes = fixture
            .env
            .meta
            .raw(&members.member_name(1))
            .expect("member 1");
        let head: image::membership::Head =
            serde_json::from_slice(&fixture.env.meta.raw(&members.head_name()).expect("a head"))
                .unwrap();
        assert_eq!(
            head,
            image::membership::Head {
                schema: image::membership::HEAD_SCHEMA.into(),
                epoch: 2,
                tip: Some(sha_hex(&bytes)),
                count: 1,
                seal: None,
            }
        );
        let member: image::membership::Member = serde_json::from_slice(&bytes).unwrap();
        let registration = history::read(&epoch).unwrap().remove(0).registration;
        assert_eq!(
            member,
            image::membership::Member {
                schema: image::membership::MEMBER_SCHEMA.into(),
                seq: 1,
                prior: None,
                epoch: 2,
                nonce: nonce.clone(),
                operation_id: registration.operation_id.clone(),
                child: registration.child.clone(),
                context: registration.context.clone(),
                volume: registration.volume.clone(),
                replica: registration.replica.clone(),
                process: registration.process.clone(),
                binary_sha256: registration.binary_sha256.clone(),
                expected: image::membership::Expected {
                    revision: observed.revision.clone(),
                    etag: registration.attempt.etag.clone(),
                    base: registration.attempt.base.clone(),
                },
                registered_unix_ms: member.registered_unix_ms,
            }
        );
        assert!(member.registered_unix_ms <= registration.registered_unix_ms);
        assert_eq!(fixture.puts(), 0, "no claim");
    }

    /// Decision 38: a start in an epoch whose membership is sealed refuses
    /// with 409 `writer_image_membership_sealed` before any effect: nothing
    /// is reserved, registered or allocated, no member is written, and the
    /// authority is unchanged.
    #[test]
    fn a_start_in_a_sealed_epoch_refuses_before_any_effect() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let members = membership(&fixture);
        let sealed = serde_json::to_vec(&image::membership::Head {
            schema: image::membership::HEAD_SCHEMA.into(),
            epoch: 2,
            tip: None,
            count: 0,
            seal: Some(image::membership::Seal {
                operation_id: "op-retired".into(),
                lifecycle_generation: 1,
                fence: 1,
                transfer_digest: "d".repeat(64),
                successor_epoch: 3,
                sealed_unix_ms: 1,
            }),
        })
        .unwrap();
        fixture.env.meta.set_raw(&members.head_name(), &sealed);
        let before = fixture.env.meta.raw(AUTHORITY);
        image::queue_nonce([0x6c; 16]);
        let mut authority = fixture.authority(BUDGET);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_membership_sealed");
        assert_eq!(tree(&fixture.root), LEDGER);
        assert_eq!(fixture.ledger()["reservations"], json!([]));
        assert_eq!(fixture.env.meta.raw(&members.head_name()), Some(sealed));
        assert_eq!(fixture.env.meta.raw(&members.member_name(1)), None);
        assert_eq!(fixture.env.meta.raw(AUTHORITY), before);
        assert_eq!((fixture.gets(), fixture.puts()), (1, 0));
        assert!(authority.image_paths().is_none());
    }

    /// Decision 38: a registration the ledger cannot settle, refused or
    /// unknown, refuses with 503 `writer_authority_unavailable` before any
    /// effect.
    #[test]
    fn a_member_that_cannot_be_registered_refuses_before_any_effect() {
        // One nonce per start: a barrier build registers each attempt's
        // restore once per test process (`inject::register`).
        for (byte, fault) in [(0x6d, Fault::Refuse), (0x6e, Fault::Before)] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            let members = membership(&fixture);
            fixture
                .env
                .meta
                .fault(Op::Put, "/members/", fault, 0, usize::MAX);
            let before = fixture.env.meta.raw(AUTHORITY);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_authority_unavailable");
            assert_eq!(tree(&fixture.root), LEDGER, "{fault:?}");
            assert_eq!(fixture.ledger()["reservations"], json!([]), "{fault:?}");
            assert_eq!(
                fixture.env.meta.raw(&members.head_name()),
                None,
                "{fault:?}"
            );
            assert_eq!(fixture.env.meta.raw(AUTHORITY), before, "{fault:?}");
            assert_eq!(fixture.puts(), 0, "{fault:?}");
        }
    }

    /// Decision 38: the central claim request is published with exactly the
    /// local request's bytes, after the local one and before the one claim
    /// CAS.
    #[test]
    fn the_central_claim_request_precedes_the_claim_cas_with_the_local_bytes() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let epoch = fixture.epoch_dir();
        let members = membership(&fixture);
        image::queue_nonce([0x6f; 16]);
        let nonce = hex(0x6f);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let central = members.claim_name(&nonce);
        let seen = Arc::new(std::sync::Mutex::new(None));
        let sees = seen.clone();
        let meta = fixture.env.meta.clone();
        let name = central.clone();
        fixture.env.meta.hook(Op::Put, AUTHORITY, move || {
            *sees.lock().unwrap() = Some(meta.raw(&name));
        });
        enroll(authority).unwrap();
        assert_eq!(fixture.puts(), 1, "exactly one claim");
        let at_the_cas = seen.lock().unwrap().take().expect("the claim CAS ran");
        let local = std::fs::read(
            epoch
                .join(history::HISTORY)
                .join(format!("{nonce}.claim.json")),
        )
        .unwrap();
        assert_eq!(at_the_cas, Some(local.clone()), "published before the CAS");
        assert_eq!(fixture.env.meta.raw(&central), Some(local));
    }

    /// Decision 38: a central claim request that cannot be published sends
    /// no claim CAS, and the attempt is quarantined at `restored`, as for
    /// its local twin: other bytes already there are
    /// `writer_image_attempt_exists`, and a refused write is
    /// `writer_authority_unavailable`.
    #[test]
    fn a_central_claim_request_that_cannot_be_published_sends_no_claim() {
        for (byte, code) in [
            (0x8a, "writer_image_attempt_exists"),
            (0x8b, "writer_authority_unavailable"),
        ] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            let members = membership(&fixture);
            image::queue_nonce([byte; 16]);
            let nonce = hex(byte);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let central = members.claim_name(&nonce);
            if byte == 0x8a {
                fixture.env.meta.set_raw(&central, b"planted");
            } else {
                fixture
                    .env
                    .meta
                    .fault(Op::Put, &central, Fault::Refuse, 0, usize::MAX);
            }
            let error = enroll(authority).err().unwrap();
            refused(&error, code);
            let attempt = fixture.attempt(&nonce);
            quarantined(&attempt, code, "restored");
            assert_eq!(fixture.puts(), 0, "{code}: no claim CAS");
            assert!(fixture.record().writer_id.is_none(), "{code}");
            assert!(!attempt.join("receipt.json").exists(), "{code}");
            if byte == 0x8a {
                assert_eq!(
                    fixture.env.meta.raw(&central).as_deref(),
                    Some(&b"planted"[..])
                );
            }
        }
    }

    /// Decision 41 (P2a): after its restore's release and before its claim
    /// request, local or central, a start publishes its capacity record: its
    /// exact capacity file and one sample of its volume with nothing
    /// reserved, which reads back verified against its member.
    #[test]
    fn a_start_publishes_its_capacity_record_before_its_claim_request() {
        use base64::{Engine as _, prelude::BASE64_STANDARD};
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let epoch = fixture.epoch_dir();
        let members = membership(&fixture);
        image::queue_nonce([0x9a; 16]);
        let nonce = hex(0x9a);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let capacity = members.capacity_name(&nonce);
        let central = members.claim_name(&nonce);
        let local = epoch
            .join(history::HISTORY)
            .join(format!("{nonce}.claim.json"));
        let at_capacity = Arc::new(std::sync::Mutex::new(None));
        let at_central = Arc::new(std::sync::Mutex::new(None));
        let (first, second) = (at_capacity.clone(), at_central.clone());
        let meta = fixture.env.meta.clone();
        let (capacity_name, central_name) = (capacity.clone(), central.clone());
        fixture.env.meta.hook(Op::Put, &capacity, move || {
            *first.lock().unwrap() = Some((local.exists(), meta.raw(&central_name).is_some()));
            let next = meta.clone();
            meta.hook(Op::Put, &central_name, move || {
                *second.lock().unwrap() = Some(next.raw(&capacity_name).is_some());
            });
        });
        enroll(authority).unwrap();
        assert_eq!(fixture.puts(), 1, "exactly one claim");
        assert_eq!(
            at_capacity.lock().unwrap().take(),
            Some((false, false)),
            "the record precedes the local and the central claim request"
        );
        assert_eq!(
            at_central.lock().unwrap().take(),
            Some(true),
            "the record is there at the central claim request"
        );
        let record: image::membership::ClaimCapacity =
            serde_json::from_slice(&fixture.env.meta.raw(&capacity).expect("the record")).unwrap();
        let (member, _) = members.lookup(&nonce).unwrap();
        assert_eq!(members.capacity(&member), Ok(Some(record.clone())));
        let file = std::fs::read(&fixture.capacity).unwrap();
        assert_eq!(BASE64_STANDARD.decode(&record.capacity_file).unwrap(), file);
        assert_eq!(record.capacity_file_sha256, sha_hex(&file));
        assert_eq!(
            (record.epoch, record.nonce.as_str(), record.volume.as_str()),
            (2, nonce.as_str(), member.volume.as_str())
        );
        assert_eq!(
            (record.sample.reserved, record.sample.reserved_inodes),
            (0, 0),
            "the restore's reservation was released"
        );
        assert_eq!(
            (
                record.sample.used,
                record.sample.available_bytes,
                record.sample.available_inodes
            ),
            (0, CAPACITY_BUDGET, 1 << 20)
        );
        let receipt = image::decode_claim_receipt(
            &fixture
                .env
                .meta
                .raw(&image::coordination_name(PREFIX, 2, image::CLAIM_FILE))
                .expect("the claim receipt"),
        )
        .unwrap();
        assert!(record.sampled_unix_ms <= receipt.claimed_unix_ms);
    }

    /// Decision 41 (P2a): a capacity record that cannot be published sends
    /// no claim request and no claim CAS, and the attempt is quarantined at
    /// `restored`: other bytes already there are
    /// `writer_image_attempt_exists`, and a refused write is
    /// `writer_authority_unavailable`.
    #[test]
    fn a_capacity_record_that_cannot_be_published_sends_no_claim() {
        for (byte, code) in [
            (0x9b, "writer_image_attempt_exists"),
            (0x9c, "writer_authority_unavailable"),
        ] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            let epoch = fixture.epoch_dir();
            let members = membership(&fixture);
            image::queue_nonce([byte; 16]);
            let nonce = hex(byte);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let capacity = members.capacity_name(&nonce);
            if byte == 0x9b {
                fixture.env.meta.set_raw(&capacity, b"planted");
            } else {
                fixture
                    .env
                    .meta
                    .fault(Op::Put, &capacity, Fault::Refuse, 0, usize::MAX);
            }
            let error = enroll(authority).err().unwrap();
            refused(&error, code);
            quarantined(&fixture.attempt(&nonce), code, "restored");
            assert_eq!(fixture.puts(), 0, "{code}: no claim CAS");
            assert!(fixture.record().writer_id.is_none(), "{code}");
            assert!(
                !epoch
                    .join(history::HISTORY)
                    .join(format!("{nonce}.claim.json"))
                    .exists(),
                "{code}: no local claim request"
            );
            assert_eq!(
                fixture.env.meta.raw(&members.claim_name(&nonce)),
                None,
                "{code}: no central claim request"
            );
        }
    }

    /// Decision 41 (P2a): a volume that cannot be measured for the capacity
    /// record fails closed, 507 `writer_image_space_insufficient`, before any
    /// claim request or claim.
    #[test]
    fn a_volume_that_cannot_be_sampled_before_the_claim_sends_no_claim() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let members = membership(&fixture);
        image::queue_nonce([0x9d; 16]);
        let nonce = hex(0x9d);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        fixture.measure(None);
        let error = enroll(authority).err().unwrap();
        refused(&error, "writer_image_space_insufficient");
        quarantined(
            &fixture.attempt(&nonce),
            "writer_image_space_insufficient",
            "restored",
        );
        assert_eq!(fixture.puts(), 0, "no claim CAS");
        assert_eq!(fixture.env.meta.raw(&members.capacity_name(&nonce)), None);
        assert_eq!(fixture.env.meta.raw(&members.claim_name(&nonce)), None);
    }

    /// A data store whose downloads fail with the text of a full local
    /// volume, though no local write failed.
    struct SaysFullVolume(Arc<Memory>);

    impl ObjectStore for SaysFullVolume {
        fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
            self.0.get(name, max)
        }

        fn download(
            &self,
            _name: &str,
            _out: &mut dyn std::io::Write,
            _max: u64,
        ) -> Result<u64, StoreError> {
            #[cfg(unix)]
            let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
            #[cfg(not(unix))]
            let full = std::io::Error::from_raw_os_error(112);
            Err(StoreError::Failed(format!("local write failed: {full}")))
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            self.0.put(name, bytes, cond)
        }

        fn put_file(&self, name: &str, path: &Path, cond: Cond<'_>) -> Result<String, StoreError> {
            self.0.put_file(name, path, cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            self.0.delete(name)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            self.0.list(prefix)
        }
    }

    /// Review F5: a store error that only says a local write failed for a
    /// full volume, while none of this restore's local writes failed, is no
    /// full volume. The start refuses with the store's own code and
    /// quarantines the attempt under it; the pin is still released.
    #[test]
    fn a_store_error_that_only_mentions_a_full_volume_is_not_space_insufficient() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let mut authority = fixture.authority(BUDGET);
        let (meta, _) = fixture.env.sets.coordination();
        authority.sets = Sets::new(
            meta,
            Arc::new(SaysFullVolume(fixture.env.data.clone())),
            false,
            PREFIX.into(),
        );
        image::queue_nonce([0x81; 16]);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "cloud_store_failed");
        assert!(error.contains("(local write failed: "), "{error}");
        quarantined(&fixture.attempt(&hex(0x81)), "cloud_store_failed", "intent");
        assert_eq!((fixture.env.pins(), fixture.puts()), (0, 0));
    }

    /// Decision 22: a real `StorageFull` on a download or a replay write is
    /// 507 through the ordinary mapping and quarantines the attempt at its
    /// last durable stage, `intent`; the pin is still released.
    #[test]
    fn storage_full_on_a_download_or_replay_write_quarantines_at_intent() {
        for (byte, phase) in [(0xe3, Phase::DownloadWrite), (0xe4, Phase::ReplayWrite)] {
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let attempt = fixture.attempt(&hex(byte));
            let staging = attempt.join("download");
            inject::arm(&staging, phase, 1).unwrap();
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            assert!(
                error.contains("the volume filled during the restore"),
                "{error}"
            );
            quarantined(&attempt, "writer_image_space_insufficient", "intent");
            assert!(!attempt.join("database.vlite").exists(), "{phase:?}");
            assert_eq!((fixture.env.pins(), fixture.puts()), (0, 0), "{phase:?}");
            assert!(!inject::disarm(&staging, phase), "{phase:?}: spent");
        }
    }

    /// Section 9: the claim needs the exact image the restore verified. A
    /// database changed after the restore (its sequence, or its lineage at
    /// the same sequence) is refused before the claim and quarantines the
    /// attempt.
    #[test]
    fn the_opened_database_must_be_the_restored_image() {
        for (byte, replace_lineage) in [(0x91, false), (0x92, true)] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            let sequence = fixture.record().base.unwrap().sequence;
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let (database, _) = authority.image_paths().unwrap();
            if replace_lineage {
                std::fs::remove_file(&database).unwrap();
                let mut other =
                    crate::Database::create_with_format(&database, 3, crate::FormatVersion::V4)
                        .unwrap();
                for id in 1..=sequence {
                    other.put(id, &[1.0, 2.0, 3.0], b"other lineage").unwrap();
                }
                assert_eq!(other.sequence, sequence);
                other.close().unwrap();
            } else {
                let mut changed = crate::Database::open(&database).unwrap();
                changed
                    .put(99, &[1.0, 2.0, 3.0], b"after the restore")
                    .unwrap();
                changed.close().unwrap();
            }
            let error = enroll(authority).err().unwrap();
            refused(&error, "writer_authority_base_mismatch");
            quarantined(
                &fixture.attempt(&hex(byte)),
                "writer_authority_base_mismatch",
                "restored",
            );
            assert_eq!(fixture.puts(), 0);
            assert!(fixture.record().writer_id.is_none());
        }
    }

    /// Section 9 step 6 (CR-S3-7): the permitted restore is verified as the
    /// authority's base. A base whose HA scope is not the record's (its
    /// installation or its scope ID) is refused as a base mismatch after its
    /// download, before anything is installed or claimed: the attempt is
    /// quarantined at its intent and keeps its charge.
    #[test]
    fn a_restored_base_of_another_scope_is_refused_and_quarantined() {
        for (byte, installation) in [(0x93, true), (0x94, false)] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            let mut record = fixture.record();
            if installation {
                // Another installation the archive runtime could seed, so
                // the start reaches the restore (S7a finding 1).
                record.installation_id = "fedcba9876543210".into();
            } else {
                record.scope_id = "other".into();
            }
            fixture
                .env
                .meta
                .set_raw(AUTHORITY, &serde_json::to_vec(&record).unwrap());
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_authority_base_mismatch");
            let attempt = fixture.attempt(&hex(byte));
            quarantined(&attempt, "writer_authority_base_mismatch", "intent");
            assert!(!attempt.join("database.vlite").exists());
            let charges = fixture.ledger()["reservations"].clone();
            assert_eq!(charges.as_array().unwrap().len(), 1, "{charges}");
            assert_eq!(charges[0]["owner"], hex(byte), "{charges}");
            assert_eq!((fixture.env.pins(), fixture.puts()), (0, 0));
            assert!(fixture.record().writer_id.is_none());
        }
    }

    /// A startup that stops between the restore and the claim leaves the
    /// attempt quarantined, never resumable.
    #[test]
    fn a_prepared_image_dropped_before_its_claim_is_quarantined() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        image::queue_nonce([0xa1; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        drop(authority);
        quarantined(&fixture.attempt(&hex(0xa1)), "internal_error", "restored");
        assert_eq!(fixture.puts(), 0);
    }

    /// Decisions 20c and 25c: writing `receipt.json` emits one info event
    /// `writer_image_receipt`, and writing `quarantine.json` one warn event
    /// `writer_image_quarantined`. Each carries exactly the attempt record
    /// without its storage target and its own fields (S8's collector refuses
    /// any other), the writer ID only by its 8 character prefix, and never a
    /// key.
    #[test]
    fn startup_events_name_the_attempt_and_only_the_writer_id_prefix() {
        const IDENTITY: [&str; 9] = [
            "event",
            "installation_id",
            "scope_id",
            "lineage",
            "epoch",
            "nonce",
            "revision",
            "etag",
            "base",
        ];
        let keys = |value: &Value| {
            let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
            keys.sort();
            keys
        };
        let exactly = |own: &[&str]| {
            let mut keys: Vec<String> = IDENTITY.iter().chain(own).map(|k| k.to_string()).collect();
            keys.sort();
            keys
        };
        // The attempt record without its target, as the intent holds it.
        let identity = |fixture: &Fixture, nonce: &str, event: &str| {
            let intent = json_file(&fixture.epoch_dir().join(format!("intents/a-{nonce}.json")));
            let mut fields = intent["attempt"].clone();
            assert!(fields.as_object_mut().unwrap().remove("target").is_some());
            fields["event"] = json!(event);
            fields
        };
        let never_logged = |since: u64, writer: &str| {
            for entry in logged_since(since) {
                assert!(!entry.message.contains(writer), "{}", entry.message);
            }
        };
        let quarantine_event = |fixture: &Fixture, nonce: &str, attempt: &Path| {
            let witness = json_file(&attempt.join("quarantine.json"));
            let mut expected = identity(fixture, nonce, "writer_image_quarantined");
            expected["reason"] = witness["reason"].clone();
            expected["stage"] = witness["stage"].clone();
            expected["quarantined_unix_ms"] = witness["quarantined_unix_ms"].clone();
            expected
        };

        // Claimed: one info receipt event.
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let since = last_seq();
        image::queue_nonce([0xb1; 16]);
        let nonce = hex(0xb1);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
        let receipt = json_file(&fixture.attempt(&nonce).join("receipt.json"));
        let writer = receipt["writer_id"].as_str().unwrap().to_owned();
        let events = image_events(since, &nonce);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, "info");
        let mut expected = identity(&fixture, &nonce, "writer_image_receipt");
        expected["writer_id_prefix"] = json!(&writer[..8]);
        for field in ["claim_epoch", "claim_revision", "claimed_unix_ms"] {
            expected[field] = receipt[field].clone();
        }
        assert_eq!(events[0].fields, expected);
        assert_eq!(
            keys(&events[0].fields),
            exactly(&[
                "writer_id_prefix",
                "claim_epoch",
                "claim_revision",
                "claimed_unix_ms"
            ])
        );
        assert_eq!(
            keys(&events[0].fields["base"]),
            ["epoch", "manifest_sha256", "sequence", "set_id"]
        );
        never_logged(since, &writer);

        // Quarantined after its claim (its receipt cannot be written): one
        // warn event, at stage claimed, with no claim fields.
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let since = last_seq();
        image::queue_nonce([0xb2; 16]);
        let nonce = hex(0xb2);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let attempt = fixture.attempt(&nonce);
        std::fs::write(attempt.join("receipt.json"), b"occupied").unwrap();
        let error = enroll(authority).err().unwrap();
        refused(&error, "writer_authority_unavailable");
        quarantined(&attempt, "writer_authority_unavailable", "claimed");
        let writer = fixture.record().writer_id.unwrap();
        let events = image_events(since, &nonce);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, "warn");
        assert_eq!(
            events[0].fields,
            quarantine_event(&fixture, &nonce, &attempt)
        );
        assert_eq!(
            keys(&events[0].fields),
            exactly(&["reason", "stage", "quarantined_unix_ms"])
        );
        never_logged(since, &writer);

        // Quarantined before its claim.
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let since = last_seq();
        image::queue_nonce([0xb3; 16]);
        let nonce = hex(0xb3);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        held(&fixture.env.meta, PREFIX, false);
        enroll(authority).err().unwrap();
        let attempt = fixture.attempt(&nonce);
        quarantined(&attempt, "lifecycle_write_disabled", "restored");
        let events = image_events(since, &nonce);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].level, "warn");
        assert_eq!(
            events[0].fields,
            quarantine_event(&fixture, &nonce, &attempt)
        );
    }

    /// Decision 26 I-1 and I-2: after its confirmed claim the attempt
    /// publishes `claim.json` in the authority store, holding exactly the
    /// `receipt.json` bytes, and the server-visible decoder reads it
    /// strictly.
    #[test]
    fn the_claim_receipt_is_published_with_the_exact_receipt_bytes() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        image::queue_nonce([0xd1; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        assert!(
            fixture.env.meta.raw(CLAIM).is_none(),
            "nothing before the claim"
        );
        enroll(authority).unwrap();
        let attempt = fixture.attempt(&hex(0xd1));
        let bytes = std::fs::read(attempt.join("receipt.json")).unwrap();
        assert_eq!(fixture.env.meta.raw(CLAIM).as_deref(), Some(&bytes[..]));

        let receipt = image::decode_claim_receipt(&bytes).unwrap();
        let record = fixture.record();
        assert_eq!(Some(&receipt.writer_id), record.writer_id.as_ref());
        assert_eq!(receipt.claim_epoch, 2);
        assert_eq!(receipt.claim_revision, record.revision);
        let intent = json_file(
            &fixture
                .epoch_dir()
                .join(format!("intents/a-{}.json", hex(0xd1))),
        );
        assert_eq!(
            serde_json::to_value(&receipt.attempt).unwrap(),
            intent["attempt"]
        );
        let altered = |field: &str, value: Value| {
            let mut altered: Value = serde_json::from_slice(&bytes).unwrap();
            altered[field] = value;
            image::decode_claim_receipt(&serde_json::to_vec(&altered).unwrap())
        };
        assert!(altered("unknown", json!(1)).is_err());
        assert!(altered("schema", json!("vlite.writer-image-receipt/2")).is_err());
        assert!(altered("claim_epoch", json!(3)).is_err());
        assert!(altered("writer_id", json!("not-a-writer")).is_err());
        assert!(image::decode_claim_receipt(b"").is_err());
    }

    /// Decision 26 I-1: a claim receipt that cannot be confirmed by its
    /// exact-bytes readback (a rival object, a lost, refused or unreadable
    /// write, a readback that differs) quarantines the attempt at stage
    /// `claimed`, before its first head: it never serves. A write whose
    /// outcome is unknown but whose readback matches is published.
    #[test]
    fn an_unconfirmed_claim_receipt_quarantines_the_attempt() {
        let cases: [(u8, &str, Option<&str>); 6] = [
            (0xd2, "rival", Some("writer_authority_conflict")),
            (0xd3, "lost", Some("writer_authority_unresolved")),
            (0xd4, "refused", Some("writer_authority_unavailable")),
            (0xd5, "unreadable", Some("writer_authority_unresolved")),
            (0xd6, "overwritten", Some("writer_authority_conflict")),
            (0xd7, "applied", None),
        ];
        for (byte, case, expected) in cases {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let meta = fixture.env.meta.clone();
            // The receipt's exact name: the central claim request
            // (`members/<nonce>.claim.json`) also ends in `claim.json`.
            match case {
                "rival" => meta.set_raw(CLAIM, b"{\"rival\":true}"),
                "lost" => meta.fault(Op::Put, CLAIM, Fault::Before, 0, 1),
                "refused" => meta.fault(Op::Put, CLAIM, Fault::Refuse, 0, 1),
                "unreadable" => {
                    meta.fault(Op::Put, CLAIM, Fault::After, 0, 1);
                    meta.fault(Op::Get, CLAIM, Fault::Refuse, 0, 1);
                }
                "overwritten" => {
                    let store = meta.clone();
                    meta.hook(Op::Get, CLAIM, move || {
                        store.set_raw(CLAIM, b"{\"other\":true}");
                    });
                }
                _ => meta.fault(Op::Put, CLAIM, Fault::After, 0, 1),
            }
            let attempt = fixture.attempt(&hex(byte));
            let result = enroll(authority);
            let receipt = std::fs::read(attempt.join("receipt.json")).unwrap();
            match expected {
                Some(code) => {
                    let error = result.err().unwrap();
                    refused(&error, code);
                    quarantined(&attempt, code, "claimed");
                }
                None => {
                    result.unwrap();
                    assert_eq!(meta.raw(CLAIM).as_deref(), Some(&receipt[..]), "{case}");
                    assert!(!attempt.join("quarantine.json").exists());
                }
            }
            assert_eq!(fixture.puts(), 1, "{case}: exactly one claim");
        }
    }

    /// Decision 26 I-4 and decision 27: the fence hands this attempt's first
    /// head its claim linkage. Confirming the first baseline publishes a
    /// `first-head.json` whose `claim_receipt_sha256` is the SHA-256 of the
    /// exact published `claim.json` bytes and whose
    /// `memory_binding_generation` is the Service's at the claim: 0 without
    /// bindings (a disposable writer under decision 27), and the Service's
    /// own generation when it has bindings.
    #[test]
    fn the_first_head_binds_the_claim_receipt_and_the_claim_time_generation() {
        use crate::server::{
            cloud_backup::sha_hex,
            reserved::Bindings,
            writer_fence::{admission::tests::receipt, first_head},
        };
        const BINDINGS: &str = r#"{"version":"memory-bindings-v1","bindings":[{"binding":"notes","tenant":"@root","generation":1,"state":"active","graph":"notes_graph","evidence_collection":"notes_ev","schema_version":"memory-schema-v1","ranking_version":"memory-ranking-v1","digest_version":"memory-request-v1","receipt_window_ms":86400000,"grants":[{"principal":"abcdefghij27","scopes":[{"agent":"a"}]}]}]}"#;
        for (byte, bound) in [(0xe1, false), (0xe2, true)] {
            let fixture = Fixture::transferred(DISPOSABLE, false);
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            authority.prepare_image(&fixture.root).unwrap();
            let (database, _) = authority.image_paths().unwrap();
            let mut service = Service::try_new(crate::Database::open(&database).unwrap()).unwrap();
            if bound {
                let set = crate::memory::binding::parse(BINDINGS.as_bytes()).unwrap();
                service = service.with_bindings(Bindings::new(set));
            }
            let generation = service.memory_bindings.current().binding_generation();
            assert_eq!(generation != 0, bound);
            let service = service
                .with_serve_mode(ServeMode::Writer)
                .unwrap()
                .with_writer_authority(authority)
                .unwrap();
            let fence = &service.writer_fence;
            let (store, claim) = fence.authority().unwrap();
            let sequence = fixture.record().base.unwrap().sequence;
            let cut = fence.cut_snapshot(sequence).unwrap();
            fence
                .confirm_snapshot(&cut, &receipt(store, claim, sequence, 1))
                .unwrap();
            let name = first_head::first_head_name(PREFIX, 2);
            let first =
                first_head::decode_first_head(&fixture.env.meta.raw(&name).unwrap()).unwrap();
            let published = fixture.env.meta.raw(CLAIM).unwrap();
            assert_eq!(first.claim_receipt_sha256, sha_hex(&published));
            assert_eq!(first.memory_binding_generation, generation);
            assert_eq!(first.attempt_nonce, hex(byte));
        }
    }

    /// Section 9 and D-S8-1: the startup barriers pause exactly this
    /// attempt, in order: during the replay (the base pinned, nothing
    /// installed), after the restore (no claim yet) and after the claim
    /// (receipt written and published, before the first head).
    #[test]
    fn startup_barriers_pause_the_restore_and_the_claim_in_order() {
        const RUN: &str = "s2c-startup-barriers";
        const WAIT: Duration = Duration::from_secs(30);
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let nonce = hex(0xc1);
        let site = Site {
            tenant: fixture.record().scope_id,
            attempt: nonce.clone(),
            epoch: 2,
            request: None,
        };
        let barriers = [
            Barrier::DuringRestoreReplay,
            Barrier::AfterRestoreBeforeClaim,
            Barrier::AfterClaimBeforeFirstHead,
        ];
        for barrier in barriers {
            barrier::arm(RUN, barrier, site.clone(), 1).unwrap();
        }
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        let startup = std::thread::spawn(move || {
            measurable_restores();
            image::queue_nonce([0xc1; 16]);
            authority.prepare_image(&root)?;
            enroll(authority).map(|service| service.writer_fence.epoch())
        });
        let attempt = fixture.attempt(&nonce);
        let stage = || json_file(&attempt.join("image.json"))["stage"].clone();
        let pause = |barrier: Barrier| {
            if let Err(error) = barrier::wait_arrival(RUN, barrier, &site, WAIT) {
                for armed in barriers {
                    barrier::disarm(RUN, armed, &site);
                }
                panic!("{barrier:?}: {error}");
            }
        };

        pause(Barrier::DuringRestoreReplay);
        assert_eq!(stage(), "intent");
        assert!(!attempt.join("database.vlite").exists());
        assert_eq!(
            fixture.env.pins(),
            1,
            "the base stays pinned while it replays"
        );
        barrier::release(RUN, Barrier::DuringRestoreReplay, &site, WAIT).unwrap();

        pause(Barrier::AfterRestoreBeforeClaim);
        assert_eq!(stage(), "restored");
        assert!(attempt.join("database.vlite").is_file());
        assert_eq!((fixture.env.pins(), fixture.puts()), (0, 0));
        assert!(fixture.record().writer_id.is_none());
        assert!(fixture.env.meta.raw(CLAIM).is_none());
        barrier::release(RUN, Barrier::AfterRestoreBeforeClaim, &site, WAIT).unwrap();

        pause(Barrier::AfterClaimBeforeFirstHead);
        assert_eq!(stage(), "claimed");
        let receipt = std::fs::read(attempt.join("receipt.json")).unwrap();
        assert_eq!(
            fixture.env.meta.raw(CLAIM).as_deref(),
            Some(&receipt[..]),
            "the claim receipt is published before the first head"
        );
        assert_eq!(fixture.puts(), 1);
        assert!(fixture.record().writer_id.is_some());
        barrier::release(RUN, Barrier::AfterClaimBeforeFirstHead, &site, WAIT).unwrap();

        assert_eq!(startup.join().unwrap(), Ok(Some(2)));
    }

    const S2D_WAIT: Duration = Duration::from_secs(30);

    /// The attempt site of nonce `byte` at the transferred fixtures' E=2.
    fn site_of(fixture: &Fixture, byte: u8) -> Site {
        Site {
            tenant: fixture.record().scope_id,
            attempt: hex(byte),
            epoch: 2,
            request: None,
        }
    }

    /// `prepare_image` of nonce `byte` on its own thread. The receiver gets
    /// its outcome with the writer itself: an unclaimed prepared image is
    /// quarantined when its writer drops, so the test decides when that
    /// happens, never the thread racing its reads.
    fn prepare_on_thread(
        fixture: &Fixture,
        byte: u8,
    ) -> std::sync::mpsc::Receiver<(Result<(), String>, WriterAuthority)> {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        std::thread::spawn(move || {
            measurable_restores();
            image::queue_nonce([byte; 16]);
            let prepared = authority.prepare_image(&root).map(drop);
            let _ = tx.send((prepared, authority));
        });
        rx
    }

    /// Waits for `done`, which must come without a pause at `barrier`; a
    /// paused thread is resumed before the failure is reported.
    #[track_caller]
    fn done_unpaused<T>(
        done: &std::sync::mpsc::Receiver<T>,
        run: &str,
        barrier: Barrier,
        site: &Site,
    ) -> T {
        match done.recv_timeout(S2D_WAIT) {
            Ok(value) => value,
            Err(error) => {
                let paused = barrier::wait_arrival(run, barrier, site, Duration::ZERO).is_ok();
                barrier::disarm(run, barrier, site);
                panic!("{barrier:?} paused: {paused} ({error})");
            }
        }
    }

    /// Decision 22(d), as the coordinator confirmed it: a replay frame is
    /// one archived checkpoint of the base's chain, so `during-restore-replay`
    /// is reached once per checkpoint, verified and not yet applied, before
    /// the restored witness. Three checkpoints reach it exactly three times.
    #[test]
    fn the_replay_barrier_is_reached_once_per_archived_checkpoint() {
        const RUN: &str = "s2d-replay-frames";
        let fixture = Fixture::chained(DISPOSABLE, 3);
        assert_eq!(fixture.record().base.unwrap().sequence, 10);
        let third = site_of(&fixture, 0xf1);
        barrier::arm(RUN, Barrier::DuringRestoreReplay, third.clone(), 3).unwrap();
        let startup = prepare_on_thread(&fixture, 0xf1);
        if let Err(error) =
            barrier::wait_arrival(RUN, Barrier::DuringRestoreReplay, &third, S2D_WAIT)
        {
            barrier::disarm(RUN, Barrier::DuringRestoreReplay, &third);
            panic!("the third checkpoint was not reached: {error}");
        }
        let attempt = fixture.attempt(&hex(0xf1));
        assert_eq!(json_file(&attempt.join("image.json"))["stage"], "intent");
        assert!(!attempt.join("database.vlite").exists());
        barrier::release(RUN, Barrier::DuringRestoreReplay, &third, S2D_WAIT).unwrap();
        startup.recv_timeout(S2D_WAIT).unwrap().0.unwrap();

        let fourth = site_of(&fixture, 0xf2);
        barrier::arm(RUN, Barrier::DuringRestoreReplay, fourth.clone(), 4).unwrap();
        let startup = prepare_on_thread(&fixture, 0xf2);
        done_unpaused(&startup, RUN, Barrier::DuringRestoreReplay, &fourth)
            .0
            .unwrap();
        assert!(
            barrier::disarm(RUN, Barrier::DuringRestoreReplay, &fourth),
            "a fourth occurrence never came"
        );
    }

    /// A snapshot-only base has no archived checkpoint to replay, so its
    /// restore never reaches `during-restore-replay`. The writer stays held
    /// until the stage is read: its drop would quarantine the attempt.
    #[test]
    fn a_snapshot_base_reaches_no_replay_barrier() {
        const RUN: &str = "s2d-replay-snapshot";
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let site = site_of(&fixture, 0xf3);
        barrier::arm(RUN, Barrier::DuringRestoreReplay, site.clone(), 1).unwrap();
        let startup = prepare_on_thread(&fixture, 0xf3);
        let (prepared, _writer) = done_unpaused(&startup, RUN, Barrier::DuringRestoreReplay, &site);
        prepared.unwrap();
        assert!(barrier::disarm(RUN, Barrier::DuringRestoreReplay, &site));
        assert_eq!(
            json_file(&fixture.attempt(&hex(0xf3)).join("image.json"))["stage"],
            "restored"
        );
    }

    /// Only the disposable restore enters its site. On a thread whose
    /// disposable restore just used the site (now armed), a legacy startup
    /// restore, a cloud recovery replay and a reader's follow of chains
    /// with checkpoints reach nothing.
    #[test]
    fn only_the_disposable_restore_reaches_the_replay_barrier() {
        use crate::server::cloud_backup::{
            PinKind,
            archive::{ArchiveTarget, Follow},
        };
        const RUN: &str = "s2d-replay-others";
        let fixture = Fixture::chained(DISPOSABLE, 2);
        let legacy = Fixture::chained(None, 2);
        let base = fixture.record().base.unwrap();
        let site = site_of(&fixture, 0xf4);
        let (armed, arming) = std::sync::mpsc::channel::<()>();
        let (done, finished) = std::sync::mpsc::channel();
        let mut disposable = fixture.authority(BUDGET);
        let mut startup = legacy.authority(None);
        let (root, sets) = (fixture.root.clone(), fixture.env.sets.clone());
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path().to_path_buf();
        let worker = std::thread::spawn(move || {
            measurable_restores();
            image::queue_nonce([0xf4; 16]);
            disposable.prepare_image(&root).unwrap();
            done.send("disposable").unwrap();
            arming.recv().unwrap();
            let restored = startup.prepare_database(&dir.join("legacy.vlite")).unwrap();
            assert_eq!(restored.unwrap()["sequence"], 8);
            let pin = sets
                .pin(&base.set_id, "s2d replay", PinKind::Operation, now())
                .unwrap();
            let fetch = |name: &str| {
                let at = dir.join(name);
                create_private_subdir(&at).unwrap();
                (sets.fetch(&base.set_id, &pin.id, &at).unwrap(), at)
            };
            let (fetched, at) = fetch("recovery");
            let replayed = sets
                .replay_archive_ha(&fetched, ArchiveTarget::Sequence(8), &at, &base)
                .unwrap();
            assert_eq!(replayed.segments, 2);
            let (fetched, _) = fetch("reader");
            let followed = sets
                .follow_archive_ha(&fetched.record, &fetched.manifest, &fetched.database, &base)
                .unwrap();
            assert_eq!(
                followed,
                Follow::Applied {
                    sequence: 8,
                    segments: 2
                }
            );
            sets.release(&base.set_id, &pin.id, now()).unwrap();
            done.send("others").unwrap();
        });
        assert_eq!(finished.recv_timeout(S2D_WAIT).unwrap(), "disposable");
        barrier::arm(RUN, Barrier::DuringRestoreReplay, site.clone(), 1).unwrap();
        armed.send(()).unwrap();
        assert_eq!(
            done_unpaused(&finished, RUN, Barrier::DuringRestoreReplay, &site),
            "others"
        );
        worker.join().unwrap();
        assert!(barrier::disarm(RUN, Barrier::DuringRestoreReplay, &site));
    }

    /// The archive runtime a disposable writer's archive policy installs, as
    /// `admin::configured_service` does: opened through `open_attempt` with
    /// the claimed attempt's identity on its private backup-state (decision
    /// 22a), seeded and configured, over this fixture's stores.
    fn archive_runtime(
        fixture: &Fixture,
        service: &Service,
        database: &Path,
        backup_state: &Path,
    ) -> Arc<crate::server::backup_policy::Runtime> {
        use crate::server::{
            backup_policy::{Handle, Runtime},
            ops::Schedule,
        };
        service
            .ops
            .configure(
                None,
                Some(database.to_path_buf()),
                None,
                &Schedule::default(),
            )
            .unwrap();
        let (meta, data) = (fixture.env.meta.clone(), fixture.env.data.clone());
        let work = service
            .writer_attempt
            .as_ref()
            .expect("a claimed attempt")
            .work
            .clone();
        let runtime = Runtime::open_attempt_with(
            backup_state.to_path_buf(),
            work.attempt(),
            Box::new(move |target: &Target| {
                Ok(Sets::new(
                    meta.clone(),
                    data.clone(),
                    false,
                    target.prefix.clone(),
                ))
            }),
        )
        .unwrap()
        .with_attempt_work(work);
        let handle = Handle::new(service);
        let installation = fixture.record().installation_id;
        runtime.seed_installation(&installation).unwrap();
        runtime
            .configure(fixture.policy(BUDGET), &handle, now())
            .unwrap();
        Arc::new(runtime)
    }

    /// Decision 22(h): `after-claim-before-first-head` has two ordered
    /// placements with one site identity. Armed for occurrence 1 before the
    /// attempt continues, the startup's pre-bind placement pauses with the
    /// claim receipt published and no first head, before the startup has
    /// returned a service, so before any listener can bind. The release
    /// ends the arming, so the post-bind first-head worker's occurrence
    /// passes unarmed and publishes this attempt's first head.
    #[test]
    fn the_pre_bind_claim_barrier_parks_before_any_service_and_the_worker_passes_unarmed() {
        use crate::server::backup_policy::Handle;
        const RUN: &str = "s2d-22h";
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let site = site_of(&fixture, 0xf5);
        barrier::arm(RUN, Barrier::AfterClaimBeforeFirstHead, site.clone(), 1).unwrap();
        let (tx, started) = std::sync::mpsc::channel();
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        std::thread::spawn(move || {
            measurable_restores();
            image::queue_nonce([0xf5; 16]);
            let service = authority.prepare_image(&root).and_then(|_| {
                let paths = authority.image_paths().unwrap();
                enroll(authority).map(|service| (service, paths))
            });
            let _ = tx.send(service);
        });
        if let Err(error) =
            barrier::wait_arrival(RUN, Barrier::AfterClaimBeforeFirstHead, &site, S2D_WAIT)
        {
            barrier::disarm(RUN, Barrier::AfterClaimBeforeFirstHead, &site);
            panic!("the pre-bind placement was not reached: {error}");
        }
        assert!(started.try_recv().is_err(), "no service while paused");
        assert!(fixture.env.meta.raw(CLAIM).is_some());
        assert!(fixture.record().head.is_none());
        barrier::release(RUN, Barrier::AfterClaimBeforeFirstHead, &site, S2D_WAIT).unwrap();
        let (service, (database, backup_state)) = started.recv_timeout(S2D_WAIT).unwrap().unwrap();
        assert_eq!(service.writer_fence.first_head_site(), Some(site.clone()));
        assert!(!service.writer_fence.ready());

        let runtime = archive_runtime(&fixture, &service, &database, &backup_state);
        let handle = Handle::new(&service);
        let (tx, worked) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            runtime.initial_base(&handle);
            let _ = tx.send(());
        });
        done_unpaused(&worked, RUN, Barrier::AfterClaimBeforeFirstHead, &site);
        assert!(service.writer_fence.ready());
        let head = fixture.record().head.unwrap();
        assert_eq!((head.epoch, head.index_sha256), (2, None));
    }

    /// Decision 22(e): a disposable writer's first baseline publication runs
    /// on a post-bind worker. Spawning it returns at once while the worker
    /// waits at its `after-claim-before-first-head` placement, so the served
    /// router answers before any baseline: data and `/ready` are 503
    /// `writer_archive_not_ready`, while the exact run trigger is admitted
    /// on ownership and its run publishes the first head (A01). Released,
    /// the worker finishes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_first_head_worker_runs_beside_the_served_router() {
        use crate::server::{admin::AdminState, backup_policy::Handle};
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        const RUN: &str = "s2d-22e";
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        let (mut service, (database, backup_state)) = tokio::task::spawn_blocking(move || {
            measurable_restores();
            image::queue_nonce([0xf6; 16]);
            authority.prepare_image(&root).unwrap();
            let paths = authority.image_paths().unwrap();
            (enroll(authority).unwrap(), paths)
        })
        .await
        .unwrap();
        let runtime = archive_runtime(&fixture, &service, &database, &backup_state);
        let state = AdminState::default();
        let _ = state.cloud.set(runtime.clone());
        service.admin = Arc::new(state);
        service.ops.configure_cloud(runtime, Handle::new(&service));
        let site = service.writer_fence.first_head_site().unwrap();
        assert_eq!(site, site_of(&fixture, 0xf6));
        let _armed = Disarming::arm(RUN, &[Barrier::AfterClaimBeforeFirstHead], &site);
        let worker = service.spawn_initial_archive_base();
        let arrived = {
            let site = site.clone();
            tokio::task::spawn_blocking(move || {
                barrier::wait_arrival(RUN, Barrier::AfterClaimBeforeFirstHead, &site, S2D_WAIT)
            })
            .await
            .unwrap()
        };
        if let Err(error) = arrived {
            barrier::disarm(RUN, Barrier::AfterClaimBeforeFirstHead, &site);
            panic!("no post-bind worker reached its placement: {error}");
        }
        assert!(!worker.is_finished());
        let router = crate::server::configured_routes(service.clone());
        let call = |method: &str, path: &str, body: &str| {
            let request = Request::builder()
                .method(method)
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(body.to_owned()))
                .unwrap();
            let router = router.clone();
            async move {
                let response = router.oneshot(request).await.unwrap();
                let status = response.status();
                let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
                    .await
                    .unwrap();
                let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                (status, body["error"]["code"].as_str().map(str::to_owned))
            }
        };
        let not_ready = (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("writer_archive_not_ready".to_owned()),
        );
        assert_eq!(call("GET", "/ready", "").await, not_ready);
        assert_eq!(
            call("PUT", "/v1/vectors/10", r#"{"vector":[1.0,0.5,-1.0]}"#).await,
            not_ready
        );
        assert_eq!(
            call("POST", "/v1/admin/cloud-backup/run", "").await,
            (StatusCode::CREATED, None)
        );
        assert!(service.writer_fence.ready());
        assert_eq!(call("GET", "/ready", "").await, (StatusCode::OK, None));
        // Slice C2d: the run's work went through the attempt's port. Its
        // spool was reserved on the volume's ledger and journaled, then
        // materialized and released; its upload step was journaled before
        // its dispatch and settled with its head advanced, owing nothing.
        let ledger = fixture.ledger();
        assert_eq!(ledger["reservations"], json!([]), "{ledger}");
        let journal = fixture.attempt(&hex(0xf6)).join("work");
        assert_eq!(
            journal_kinds(&journal),
            [
                "spool_reserved",
                "spool_settled:materialized",
                "uploads_registered",
                "uploads_settled:advanced"
            ]
        );
        let state = image::journal::read(&journal).unwrap();
        assert!(state.reserved.is_empty(), "{state:?}");
        assert_eq!(state.materialized.len(), 1, "{state:?}");
        assert!(
            state.tickets.is_empty() && state.debt.is_empty(),
            "{state:?}"
        );
        tokio::task::spawn_blocking(move || {
            barrier::release(RUN, Barrier::AfterClaimBeforeFirstHead, &site, S2D_WAIT)
        })
        .await
        .unwrap()
        .unwrap();
        tokio::time::timeout(S2D_WAIT, worker)
            .await
            .unwrap()
            .unwrap();
    }

    const VECTOR: &str = r#"{"vector":[1.0,0.5,-1.0]}"#;

    // Fixture capacity exercises the runtime, not production admission.
    async fn encrypted_restore() -> (Fixture, WriterAuthority, crate::EncryptionKey) {
        encrypted_restore_with(|_, _| {}).await
    }

    async fn encrypted_restore_with(
        configure: impl FnOnce(&Fixture, &crate::EncryptionKey),
    ) -> (Fixture, WriterAuthority, crate::EncryptionKey) {
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let fixture = Fixture::encrypted_base(&key, true);
        configure(&fixture, &key);
        let mut authority = fixture.authority(BUDGET);
        authority.set_encryption_key(Some(key.clone()));
        let root = fixture.root.clone();
        let capacity = fixture.capacity.clone();
        let authority = tokio::task::spawn_blocking(move || {
            measurable_restores();
            let capacity = CapacityFile::load(&capacity).unwrap();
            let root = image::validate_root(&root).unwrap();
            capacity.check_platform(&root).unwrap();
            let volume = Volume::open(&root, &capacity).unwrap();
            let observed = authority.store.read().unwrap();
            check_profile(&observed.record, DISPOSABLE).unwrap();
            assert!(observed.record.writer_id.is_none());
            assert_eq!(
                observed.record.phase,
                crate::server::authority::Phase::Recovering
            );
            let base = observed.record.base.clone().unwrap();
            assert_eq!(
                (base.epoch, observed.record.epoch, base.sequence),
                (1, 2, 2)
            );
            let (image, _) = authority.restore_attempt(root, volume, observed).unwrap();
            authority.image = Some(image);
            authority
        })
        .await
        .unwrap();
        (fixture, authority, key)
    }

    async fn encrypted_claim(
        archive_before_ack: bool,
        grouped: bool,
    ) -> (Fixture, Service, PathBuf, PathBuf, crate::EncryptionKey) {
        let (fixture, authority, key) = encrypted_restore().await;
        let (database, backup_state) = authority.image_paths().unwrap();
        let supplied = key.clone();
        let path = database.clone();
        let service = tokio::task::spawn_blocking(move || {
            let mut db = crate::Database::open_encrypted(&path, &supplied).unwrap();
            db.set_durability(crate::Durability::Full).unwrap();
            let mut service = Service::try_new_with_encryption_key(db, supplied).unwrap();
            if archive_before_ack {
                service = service.with_archive_before_ack().unwrap();
            }
            if grouped {
                service = service.with_group_commit(Default::default()).unwrap();
            }
            service
                .with_serve_mode(ServeMode::Writer)
                .unwrap()
                .with_writer_authority(authority)
                .unwrap()
        })
        .await
        .unwrap();
        assert_eq!(fixture.puts(), 1);
        assert_eq!(
            fixture.env.meta.raw(CLAIM).unwrap(),
            std::fs::read(database.parent().unwrap().join("receipt.json")).unwrap()
        );
        assert!(fixture.record().head.is_none());
        (fixture, service, database, backup_state, key)
    }

    #[tokio::test]
    async fn synchronous_start_rejects_a_substituted_key_or_policy_before_claim() {
        for change in ["key", "authority_key", "policy", "image"] {
            let (fixture, mut authority, key) = encrypted_restore().await;
            let (database, _) = authority.image_paths().unwrap();
            let nonce = authority.image.as_ref().unwrap().nonce.hex();
            if change == "image" {
                // Same key, lineage and sequence, but a different second commit.
                std::fs::copy(
                    fixture.env.dir.path().join("encrypted-snapshot.vlite"),
                    &database,
                )
                .unwrap();
                let mut db = crate::Database::open_encrypted(&database, &key).unwrap();
                db.put(99, &[1.0, 2.0, 3.0], b"unarchived").unwrap();
                assert_eq!(db.sequence, 2);
                db.close().unwrap();
            }
            let mut db = crate::Database::open_encrypted(&database, &key).unwrap();
            db.set_durability(crate::Durability::Full).unwrap();
            let mut supplied = key;
            match change {
                "key" => supplied = crate::EncryptionKey::from_bytes([8; 32]),
                "authority_key" => {
                    authority.set_encryption_key(Some(crate::EncryptionKey::from_bytes([8; 32])))
                }
                "policy" => authority.policy.as_mut().unwrap().interval_secs += 1,
                "image" => {}
                _ => unreachable!(),
            }
            let error = Service::try_new_with_encryption_key(db, supplied)
                .unwrap()
                .with_archive_before_ack()
                .unwrap()
                .with_serve_mode(ServeMode::Writer)
                .unwrap()
                .with_writer_authority(authority)
                .err()
                .expect("a different startup must not consume the epoch");
            refused(&error, "writer_authority_base_mismatch");
            assert_eq!(fixture.puts(), 0);
            assert!(fixture.env.meta.raw(CLAIM).is_none());
            assert!(
                fixture
                    .env
                    .meta
                    .raw(&membership(&fixture).capacity_name(&nonce))
                    .is_none()
            );
            quarantined(
                database.parent().unwrap(),
                "writer_authority_base_mismatch",
                "restored",
            );
        }
    }

    async fn encrypted_writer(
        archive_before_ack: bool,
        grouped: bool,
    ) -> (Fixture, Service, axum::Router, crate::EncryptionKey) {
        use crate::server::{admin::AdminState, backup_policy::Handle};
        let (fixture, mut service, database, backup_state, key) =
            encrypted_claim(archive_before_ack, grouped).await;
        let runtime = archive_runtime(&fixture, &service, &database, &backup_state);
        let state = AdminState::default();
        state.cloud.set(runtime.clone()).ok().unwrap();
        service.admin = Arc::new(state);
        service.ops.configure_cloud(runtime, Handle::new(&service));
        let router = crate::server::configured_routes(service.clone());
        (fixture, service, router, key)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_start_requires_the_claimed_policy_and_paths_before_the_first_head() {
        use crate::server::admin::configured_service;
        let (fixture, service, database, state, _) = encrypted_claim(true, false).await;
        for change in [
            "database",
            "other_database",
            "state",
            "policy",
            "identity",
            "work",
            "grpc",
            "maintenance",
        ] {
            let mut options = archive_options(&fixture, &database, &state);
            let mut candidate = service.clone();
            match change {
                "database" => options.database_path = None,
                "other_database" => {
                    options.database_path = Some(database.with_file_name("other.vlite"))
                }
                "state" => options.archive_runtime_directory = Some(state.with_file_name("other")),
                "policy" | "identity" => {
                    let mut policy = fixture.policy(BUDGET);
                    if change == "policy" {
                        policy.interval_secs += 1;
                    } else {
                        policy.target.auth = crate::server::cloud_backup::AuthMode::ManagedIdentity;
                        policy.target.endpoint = None;
                        policy.target.client_id =
                            Some("01234567-89ab-cdef-0123-456789abcdef".into());
                    }
                    policy.validate().unwrap();
                    std::fs::write(
                        options.archive_policy_file.as_ref().unwrap(),
                        serde_json::to_vec(&policy).unwrap(),
                    )
                    .unwrap();
                }
                "work" => candidate.writer_attempt = None,
                "grpc" => options.grpc_enabled = true,
                "maintenance" => options.auto_maintenance_interval = Some(Duration::from_secs(60)),
                _ => unreachable!(),
            }
            let error = tokio::task::spawn_blocking(move || {
                configured_service(candidate, options, None).map(|_| ())
            })
            .await
            .unwrap()
            .unwrap_err();
            assert!(
                error.to_string().contains("--archive-before-ack"),
                "{change}: {error}"
            );
            assert!(!state.exists() && !state.with_file_name("other").exists());
            assert!(fixture.record().head.is_none());
        }
        let options = archive_options(&fixture, &database, &state);
        let (router, initial) =
            crate::server::configure_then_bind(service.clone(), options, || async {
                Ok(fixture.record())
            })
            .await
            .unwrap();
        let head = initial.head.as_ref().unwrap();
        assert_eq!((head.epoch, head.sequence), (2, 2));
        assert_eq!(
            fixture.env.sets.installed_manifest(&initial).unwrap(),
            head.manifest_sha256
        );
        assert!(service.writer_fence.ready());
        assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
        assert_eq!(
            call(&router, "PUT", "/v1/vectors/3", VECTOR).await.0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(fixture.record().head.unwrap().sequence, 3);
        assert_eq!(fixture.ledger()["reservations"], json!([]));
        service.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_start_rechecks_first_write_space_after_the_baseline_upload() {
        use crate::server::writer_fence::{admission_record, first_head};
        for (short_bytes, short_inodes) in [(1, 0), (0, 1), (0, 0)] {
            let (fixture, service, database, state, _) = encrypted_claim(true, false).await;
            let options = archive_options(&fixture, &database, &state);
            let bytes = std::fs::metadata(&database).unwrap().len();
            let growth = service.writer_fence.budget().unwrap().bytes;
            let write = publication_peak(bytes, growth).unwrap();
            let root = fixture.key.clone();
            // The baseline is already on disk. A competing allocation at
            // the head CAS leaves just enough for the first write, or not.
            fixture.env.meta.hook(Op::Put, AUTHORITY, move || {
                image::capacity::inject_measurement(
                    &root,
                    Some(image::capacity::Measured {
                        used: 2 * bytes,
                        available_bytes: write.additional_bytes + CAPACITY_RESERVE - short_bytes,
                        available_inodes: write.inodes - short_inodes,
                    }),
                );
            });
            let mut bound = false;
            let result = crate::server::configure_then_bind(service.clone(), options, || {
                bound = true;
                async { Ok(()) }
            })
            .await;
            let head = fixture.record().head.unwrap();
            assert_eq!((head.epoch, head.sequence), (2, 2));
            let fits = short_bytes == 0 && short_inodes == 0;
            assert_eq!(bound, fits, "incorrect first-write admission at bind");
            assert_eq!(service.writer_fence.ready(), bound);
            for name in [
                first_head::first_head_name(PREFIX, 2),
                admission_record::admission_name(PREFIX, 2),
            ] {
                assert_eq!(fixture.env.meta.raw(&name).is_some(), bound, "{name}");
            }
            if fits {
                let (router, ()) = result.unwrap();
                assert_eq!(
                    call(&router, "PUT", "/v1/vectors/3", VECTOR).await.0,
                    StatusCode::NO_CONTENT
                );
            } else {
                refused(
                    &result.err().unwrap().to_string(),
                    "writer_image_space_insufficient",
                );
                assert!(service.writer_fence.admit_read().is_err());
                assert!(service.writer_fence.admit_mutation().is_err());
            }
            service.close().await.unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_start_returns_no_router_if_the_encrypted_baseline_fails() {
        let (fixture, service, database, state, _) = encrypted_claim(true, false).await;
        let options = archive_options(&fixture, &database, &state);
        fixture
            .env
            .data
            .fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
        let error =
            crate::server::configure_then_bind::<(), _>(service.clone(), options, || async {
                panic!("bound before the encrypted baseline")
            })
            .await
            .map(|_| ())
            .unwrap_err();
        refused(&error.to_string(), "cloud_store_failed");
        assert!(fixture.record().head.is_none());
        assert!(state.join("state.json").is_file());
        service.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn encrypted_attempt_claims_and_refills_its_write_budget_only_from_confirmed_heads() {
        use crate::server::writer_authority::restore_base;
        let (fixture, service, router, key) = encrypted_writer(false, false).await;
        for (method, path, body) in [
            ("GET", "/ready", ""),
            ("GET", "/v1/vectors/2", ""),
            ("PUT", "/v1/vectors/3", VECTOR),
        ] {
            let (status, _, reply) = call(&router, method, path, body).await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(reply["error"]["code"], "writer_archive_not_ready");
        }
        service.spawn_initial_archive_base().await.unwrap();
        for path in ["/ready", "/v1/collections"] {
            let (status, _, body) = call(&router, "GET", path, "").await;
            assert_eq!(status, StatusCode::OK);
            assert!(body.get("claim_receipt_sha256").is_none());
        }
        let initial = fixture.record();
        let first = initial.head.as_ref().expect("encrypted first head");
        assert_eq!((first.epoch, first.sequence), (2, 2));
        let sets = &fixture.env.sets;
        assert_eq!(
            sets.installed_manifest(&initial).unwrap(),
            first.manifest_sha256
        );
        assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
        for id in 3..=10 {
            let (status, _, reply) =
                call(&router, "PUT", &format!("/v1/vectors/{id}"), VECTOR).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
        }
        let (status, _, reply) = call(&router, "PUT", "/v1/vectors/11", VECTOR).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reply["error"]["code"], "writer_unarchived_budget_exceeded");
        assert_eq!(fixture.record().head.as_ref(), Some(first));
        fixture
            .env
            .data
            .fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
        let (status, _, reply) = call(&router, "POST", "/v1/admin/cloud-backup/run", "").await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{reply}");
        assert_eq!(reply["error"]["code"], "cloud_store_failed");
        assert_eq!(fixture.record().head.as_ref(), Some(first));
        let (status, _, reply) = call(&router, "PUT", "/v1/vectors/11", VECTOR).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(reply["error"]["code"], "writer_unarchived_budget_exceeded");
        assert_eq!(sequence(&service), 10);
        let (status, _, reply) = call(&router, "POST", "/v1/admin/cloud-backup/run", "").await;
        assert_eq!(status, StatusCode::CREATED, "{reply}");
        let confirmed = fixture.record();
        let head = confirmed.head.as_ref().unwrap();
        assert_eq!((head.epoch, head.sequence), (2, 10));
        assert_eq!(
            sets.installed_manifest(&confirmed).unwrap(),
            head.manifest_sha256
        );
        assert_eq!(
            call(&router, "PUT", "/v1/vectors/11", VECTOR).await.0,
            StatusCode::NO_CONTENT
        );
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = restore_base(
            sets,
            &confirmed,
            head,
            dir.path(),
            "image restore",
            crate::server::cloud_backup::MAX_DATABASE_BYTES,
            Some(&key),
        )
        .unwrap();
        assert!(crate::Database::open_read_only(&path).is_err());
        let wrong = crate::EncryptionKey::from_bytes([8; 32]);
        assert!(crate::Database::open_read_only_encrypted(&path, &wrong).is_err());
        let db = crate::Database::open_read_only_encrypted(&path, &key).unwrap();
        assert_eq!(db.sequence, head.sequence);
        assert_eq!(db.get(1).unwrap().unwrap().payload, b"one");
        assert_eq!(db.get(2).unwrap().unwrap().payload, b"two");
        for id in 3..=10 {
            assert!(db.get(id).unwrap().is_some());
        }
        assert!(db.get(11).unwrap().is_none());
        assert_eq!(fixture.ledger()["reservations"], json!([]));
        assert_eq!(fixture.env.pins(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_start_requires_headroom_for_the_first_write_before_claim() {
        let (fixture, authority, key) = encrypted_restore().await;
        let (database, _) = authority.image_paths().unwrap();
        let bytes = std::fs::metadata(&database).unwrap().len();
        let policy = authority
            .policy
            .as_ref()
            .unwrap()
            .disposable_writer
            .unwrap();
        let write = publication_peak(bytes, policy.max_unarchived_bytes).unwrap();
        let available = bytes + write.additional_bytes + BEFORE_WRITE.additional_bytes - 1;
        assert!(
            available
                >= ClaimedAttempt::first_publication_peak(bytes)
                    .unwrap()
                    .additional_bytes
        );
        fixture.measure(Some((bytes, available + CAPACITY_RESERVE, 64)));
        let mut db = crate::Database::open_encrypted(&database, &key).unwrap();
        db.set_durability(crate::Durability::Full).unwrap();
        let error = Service::try_new_with_encryption_key(db, key)
            .unwrap()
            .with_archive_before_ack()
            .unwrap()
            .with_serve_mode(ServeMode::Writer)
            .unwrap()
            .with_writer_authority(authority)
            .err()
            .expect("a writer that cannot replace the first spool must not claim");
        refused(&error, "writer_image_space_insufficient");
        assert_eq!(fixture.puts(), 0);
        assert!(fixture.record().writer_id.is_none());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_start_refuses_a_restored_volume_without_room_to_publish_before_claim() {
        let (fixture, authority, key) = encrypted_restore().await;
        let (database, _) = authority.image_paths().unwrap();
        let nonce = authority.image.as_ref().unwrap().nonce.hex();
        let mut db = crate::Database::open_encrypted(&database, &key).unwrap();
        db.set_durability(crate::Durability::Full).unwrap();
        // The restore was released, but the remaining budget cannot even
        // hold its first retained copy. Do not strand the epoch without a head.
        fixture.measure(Some((CAPACITY_BUDGET - CAPACITY_OVERHEAD, u64::MAX, 64)));
        let error = Service::try_new_with_encryption_key(db, key)
            .unwrap()
            .with_archive_before_ack()
            .unwrap()
            .with_serve_mode(ServeMode::Writer)
            .unwrap()
            .with_writer_authority(authority)
            .err()
            .expect("insufficient room for synchronous publication");
        refused(&error, "writer_image_space_insufficient");
        assert_eq!(fixture.puts(), 0);
        assert!(fixture.record().writer_id.is_none());
        let members = membership(&fixture);
        for name in [members.capacity_name(&nonce), members.claim_name(&nonce)] {
            assert!(fixture.env.meta.raw(&name).is_none());
        }
        quarantined(
            database.parent().unwrap(),
            "writer_image_space_insufficient",
            "restored",
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_writes_recheck_capacity_before_mutation_and_can_resume() {
        for grouped in [false, true] {
            let (fixture, service, router, _) = encrypted_writer(true, grouped).await;
            service.spawn_initial_archive_base().await.unwrap();
            let before = fixture.record();
            let ledger = fixture.ledger();
            let full = StatusCode::INSUFFICIENT_STORAGE;
            for (measurement, expected) in [
                (
                    Some((CAPACITY_BUDGET - CAPACITY_OVERHEAD, u64::MAX, 64)),
                    full,
                ),
                (Some((0, CAPACITY_RESERVE, 64)), full),
                (Some((0, u64::MAX, 1)), full),
                (None, StatusCode::SERVICE_UNAVAILABLE),
            ] {
                fixture.measure(measurement);
                let (status, _, body) = call(&router, "PUT", "/v1/vectors/3", VECTOR).await;
                assert_eq!(status, expected, "{body}");
                let code = if expected == full {
                    "writer_image_space_insufficient"
                } else {
                    "writer_attempt_work_unavailable"
                };
                assert_eq!(body["error"]["code"], code);
                assert_eq!(sequence(&service), 2);
                assert_eq!(fixture.record(), before);
                assert_eq!(fixture.ledger(), ledger);
                assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
                assert!(!*service.writer_stop_signal().unwrap().borrow());
            }
            fixture.measure(Some((0, CAPACITY_BUDGET, 64)));
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/3", VECTOR).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
            assert_eq!(fixture.record().head.unwrap().sequence, 3);
        }
    }

    async fn snapshot_cycle(service: &Service) -> Result<Value, crate::server::ApiError> {
        let runtime = service.admin.cloud.get().unwrap().clone();
        let handle = crate::server::backup_policy::Handle::new(service);
        tokio::task::spawn_blocking(move || runtime.run_now(&handle))
            .await
            .unwrap()
    }

    async fn start_synchronous(
        fixture: &Fixture,
        authority: WriterAuthority,
        key: &crate::EncryptionKey,
        grouped: bool,
    ) -> (Service, axum::Router) {
        let (path, state) = authority.image_paths().unwrap();
        let mut db = crate::Database::open_encrypted(&path, key).unwrap();
        db.set_durability(crate::Durability::Full).unwrap();
        let mut service = Service::try_new_with_encryption_key(db, key.clone())
            .unwrap()
            .with_archive_before_ack()
            .unwrap();
        if grouped {
            service = service.with_group_commit(Default::default()).unwrap();
        }
        let service = service
            .with_serve_mode(ServeMode::Writer)
            .unwrap()
            .with_writer_authority(authority)
            .unwrap();
        let options = archive_options(fixture, &path, &state);
        let (router, ()) =
            crate::server::configure_then_bind(service.clone(), options, || async { Ok(()) })
                .await
                .unwrap();
        (service, router)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_writes_roll_over_at_replay_limit_and_stop_before_snapshot_limit() {
        for (grouped, rollover) in [(false, false), (true, false), (false, true), (true, true)] {
            let (fixture, authority, key) = encrypted_restore_with(|f, key| {
                // Size one real checkpoint, not just its frame. Leave room
                // for exactly one more full growth budget after that write.
                let source = f.env.dir.path().join("encrypted.vlite");
                let mut db = crate::Database::open_encrypted(&source, key).unwrap();
                db.put(3, &[1.0, 0.5, -1.0], b"").unwrap();
                let segment = db.export_log(2, 1 << 20).unwrap();
                let encoded = segment.to_bytes().len() as u64;
                assert!(encoded > segment.frames.len() as u64);
                db.close().unwrap();
                let limit = std::fs::metadata(&source).unwrap().len() + BUDGET.unwrap().1;
                f.edit_capacity(|file| {
                    file["restore_envelope"]["max_database_bytes"] = json!(limit);
                    file["restore_envelope"]["max_replay_segment_bytes"] =
                        json!(encoded * 2 - u64::from(rollover));
                });
            })
            .await;
            let (path, _) = authority.image_paths().unwrap();
            let (service, router) = start_synchronous(&fixture, authority, &key, grouped).await;
            let first = fixture.record().head.unwrap();
            let file = CapacityFile::load(&fixture.capacity).unwrap();
            let plan = |head: &HeadRef| {
                fixture
                    .env
                    .sets
                    .restore_plan_with_key(head, Some(&key))
                    .unwrap()
            };
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/3", VECTOR).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
            let checkpoint = fixture.record().head.unwrap();
            assert_eq!(checkpoint.set_id, first.set_id);
            let tail = plan(&checkpoint);
            assert_eq!(
                tail.segments * 2,
                file.restore_envelope.max_replay_segment_bytes + u64::from(rollover)
            );
            file.restore_peak(&tail).unwrap();
            assert_eq!(
                std::fs::metadata(&path).unwrap().len() + BUDGET.unwrap().1,
                file.restore_envelope.max_database_bytes
            );
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/4", VECTOR).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
            let replacement = fixture.record().head.unwrap();
            assert_eq!(replacement.set_id != first.set_id, rollover);
            assert_eq!(replacement.sequence, 4);
            assert_eq!(replacement.index_sha256.is_none(), rollover);
            file.restore_peak(&plan(&replacement)).unwrap();
            let before = fixture.store.read().unwrap();
            let ledger = fixture.ledger();
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/5", VECTOR).await;
            assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
            assert_eq!(body["error"]["code"], "writer_image_space_insufficient");
            assert_eq!(sequence(&service), 4);
            assert_eq!(fixture.store.read().unwrap(), before);
            assert_eq!(fixture.ledger(), ledger);
            assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
            assert!(!*service.writer_stop_signal().unwrap().borrow());
            service.close().await.unwrap();
            drop(router);
            drop(service);

            // A full writer must still be replaceable with its original file.
            let transferred = fixture
                .store
                .prepare_transfer(&before, 2, &before.record.revision)
                .unwrap();
            let fresh = tempfile::tempdir().unwrap();
            let path = fresh.path().join("writer-images");
            measurable_volume(&path);
            image::inject_free_bytes(&path, Some(u64::MAX));
            let root = image::validate_root(&path).unwrap();
            let original = CapacityFile::load(&fixture.capacity).unwrap();
            assert_eq!(original.bytes(), file.bytes());
            original.check_platform(&root).unwrap();
            let volume = Volume::open(&root, &original).unwrap();
            let mut next = fixture.authority(BUDGET);
            next.set_encryption_key(Some(key.clone()));
            assert_eq!(transferred.record.base.as_ref(), Some(&replacement));
            next.image = Some(next.restore_attempt(root, volume, transferred).unwrap().0);
            let (next, router) = start_synchronous(&fixture, next, &key, grouped).await;
            assert_eq!(sequence(&next), 4);
            let head = fixture.record().head.unwrap();
            assert_eq!((head.epoch, head.sequence), (3, 4));
            assert!(head.index_sha256.is_none());
            original.restore_peak(&plan(&head)).unwrap();
            assert_eq!(call(&router, "GET", "/ready", "").await.0, StatusCode::OK);
            assert_eq!(
                call(&router, "GET", "/v1/vectors/4", "").await.0,
                StatusCode::OK
            );
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/5", VECTOR).await;
            assert_eq!(status, StatusCode::INSUFFICIENT_STORAGE, "{body}");
            assert_eq!(body["error"]["code"], "writer_image_space_insufficient");
            assert_eq!(fixture.record().head.unwrap(), head);
            assert_eq!(sequence(&next), 4);
            assert!(!*next.writer_stop_signal().unwrap().borrow());
            next.close().await.unwrap();
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn synchronous_publication_needs_growth_and_the_grown_spool_but_not_the_previous_one() {
        use crate::server::cloud_backup::MAX_DATABASE_BYTES;
        let (fixture, service, router, _) = encrypted_writer(true, false).await;
        service.spawn_initial_archive_base().await.unwrap();
        let before = fixture.record();
        let ledger = fixture.ledger();
        let attempt = service.writer_attempt.as_ref().unwrap();
        let database = std::fs::metadata(&attempt.database).unwrap().len();
        let growth = service.writer_fence.budget().unwrap().bytes;
        let snapshot = publication_peak(database, 0).unwrap();
        let available = snapshot.additional_bytes + CAPACITY_RESERVE;
        let (status, _, body) = call(&router, "POST", "/v1/admin/cloud-backup/run", "").await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(body["error"]["code"], "archive_ack_unsupported");
        // Enough bytes and one inode for the raw spool is not enough to
        // rotate the journal and persist the associated accounting.
        for (free, inodes) in [
            (available - 1, snapshot.inodes),
            (available, snapshot.inodes - 1),
        ] {
            fixture.measure(Some((0, free, inodes)));
            let error = snapshot_cycle(&service).await.unwrap_err();
            assert_eq!(error.code, "writer_image_space_insufficient");
            assert_eq!(fixture.record(), before);
            assert_eq!(fixture.ledger(), ledger);
        }
        fixture.measure(Some((0, available, snapshot.inodes)));
        snapshot_cycle(&service).await.unwrap();
        assert_ne!(fixture.record().head, before.head);

        let write_bytes = available + 2 * growth;
        for (free, expected) in [
            (write_bytes - 1, StatusCode::INSUFFICIENT_STORAGE),
            (write_bytes, StatusCode::NO_CONTENT),
        ] {
            fixture.measure(Some((0, free, snapshot.inodes)));
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/3", VECTOR).await;
            assert_eq!(status, expected, "{body}");
        }
        assert_eq!(fixture.record().head.unwrap().sequence, 3);
        assert!(publication_peak(MAX_DATABASE_BYTES - growth, growth).is_ok());
        for bytes in [MAX_DATABASE_BYTES - growth + 1, u64::MAX] {
            assert!(matches!(
                publication_peak(bytes, growth),
                Err(Unknown::Capacity)
            ));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn encrypted_attempt_cannot_acknowledge_a_head_after_losing_its_confirmed_position() {
        let (fixture, service, router, _) = encrypted_writer(true, false).await;
        service.spawn_initial_archive_base().await.unwrap();
        let meta = fixture.env.meta.clone();
        let fence = service.writer_fence.clone();
        fixture.env.meta.hook(Op::Put, AUTHORITY, move || {
            // The last owner read follows checkpoint confirmation but precedes the reply.
            meta.hook(Op::Get, "owner.json", move || {
                assert!(!fence.needs_snapshot());
                assert!(fence.admit_read().is_err());
                fence.mark_archive_unknown("receipt_unapplied");
            });
        });
        let (status, _, body) = call(&router, "PUT", "/v1/vectors/3", VECTOR).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
        assert_eq!(body["error"]["code"], "write_outcome_unknown");
        assert_eq!(fixture.record().head.unwrap().sequence, 3);
        assert!(service.writer_fence.needs_snapshot());
        assert!(*service.writer_stop_signal().unwrap().borrow());
        assert!(service.writer_fence.admit_read().is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn encrypted_attempt_acknowledges_only_recoverable_writes_across_manual_transfer() {
        use crate::server::writer_authority::restore_base;
        for grouped in [false, true] {
            let (fixture, service, router, key) = encrypted_writer(true, grouped).await;
            service.spawn_initial_archive_base().await.unwrap();
            let first = fixture.record().head.unwrap();
            assert_eq!(first.sequence, 2);
            for id in 3..=11 {
                let (status, _, body) =
                    call(&router, "PUT", &format!("/v1/vectors/{id}"), VECTOR).await;
                assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
                let head = fixture.record().head.unwrap();
                assert_eq!(head.sequence, id);
                assert_eq!(head.set_id, first.set_id);
                assert!(head.index_sha256.is_some());
            }
            let confirmed = fixture.record().head.unwrap();
            fixture
                .env
                .data
                .fault(Op::Put, "/objects/", Fault::Refuse, 0, 1);
            let (status, _, body) = call(&router, "PUT", "/v1/vectors/12", VECTOR).await;
            assert_eq!(status, StatusCode::BAD_GATEWAY, "{body}");
            assert_eq!(body["error"]["code"], "write_outcome_unknown");
            assert_eq!(sequence(&service), 12);
            assert!(*service.writer_stop_signal().unwrap().borrow());
            assert!(service.writer_fence.admit_read().is_err());
            assert!(service.writer_fence.admit_mutation().is_err());
            let current = fixture.store.read().unwrap();
            assert_eq!(current.record.head.as_ref(), Some(&confirmed));
            let transferred = fixture
                .store
                .prepare_transfer(&current, 2, &current.record.revision)
                .unwrap();
            assert_eq!(transferred.record.base.as_ref(), Some(&confirmed));
            let dir = tempfile::tempdir().unwrap();
            let (path, _) = restore_base(
                &fixture.env.sets,
                &transferred.record,
                &confirmed,
                dir.path(),
                "image restore",
                crate::server::cloud_backup::MAX_DATABASE_BYTES,
                Some(&key),
            )
            .unwrap();
            let db = crate::Database::open_read_only_encrypted(&path, &key).unwrap();
            assert_eq!(db.sequence, 11);
            for id in 1..=11 {
                assert!(db.get(id).unwrap().is_some());
            }
            assert!(db.get(12).unwrap().is_none());
            assert_eq!(fixture.ledger()["reservations"], json!([]));
            assert_eq!(fixture.env.pins(), 0);
        }
    }

    #[cfg(target_os = "linux")]
    impl ClaimedAttempt {
        // Two growth windows for the fixture, with a separate encoded
        // replay allowance. A full tail can always roll over to a snapshot.
        pub(in crate::server) fn trial_envelope(
            restored: u64,
            segments: u64,
            growth: u64,
        ) -> image::capacity::RestoreEnvelope {
            let largest = RestorePlan {
                database: restored + 2 * growth,
                bundle: crate::server::recovery_bundle::MAX_BYTES,
                segments: segments.max(growth),
            };
            image::capacity::RestoreEnvelope {
                max_database_bytes: largest.database,
                max_bundle_bytes: largest.bundle,
                max_replay_segment_bytes: largest.segments,
                max_restored_bytes: largest.database + largest.segments,
                additional_peak_bytes: largest.needed(),
                additional_peak_inodes: 64,
            }
        }
    }

    /// ITEM-010, DD-009 decision 23(c): the writer a managed Create's real
    /// transfer hands to, run once over `sets`. They must hold an unclaimed
    /// `disposable-v1` target already transferred to E=2, whose E1 base is
    /// an encrypted baseline under `key`, behind a write-enabled lifecycle
    /// guard. This restores a fresh attempt from one authority read through
    /// the private `restore_attempt`, claims it into a metered keyed Service
    /// with archive-before-ack, and checks the latch until this attempt's
    /// first E2 baseline. One PUT of vector 42 through the router must be
    /// archived before it is acknowledged. `mount` can add the tenant's
    /// configuration beside the actual capacity and policy files. `live`
    /// gets the configured writer's `/ready` body and runs on this thread
    /// while that writer, its archive runtime and router are still up. Its
    /// `put` sends one more synchronous PUT of vector 42 with every
    /// component set to the given value. That PUT must be acknowledged only
    /// once the authority head confirms it in the current set. `snapshot`
    /// replaces that set at the confirmed position and reclaims its spool.
    /// After shutdown the confirmed archive is recovered
    /// independently with `key` and must hold the last value written.
    /// `policy` is the exact managed writer policy. Its target names the
    /// original managed identity, so it is never connected: every store is
    /// `sets`. Leaves the authority claimed at E2 with those confirmed
    /// writes and nothing transferred. Synchronous and called outside any
    /// tokio runtime, and so is `put`: `sets` may block, so stores run on
    /// this thread or in `spawn_blocking`. The image root is measured
    /// natively under an unqualified, test-only capacity envelope derived
    /// from `base`'s exact restore plan and the real platform, and its used
    /// accounting, reservations and journal are checked from the restore to
    /// shutdown.
    #[cfg(all(test, target_os = "linux"))]
    pub(in crate::server) fn exercise_transferred_writer(
        sets: crate::server::cloud_backup::Sets,
        policy: crate::server::backup_policy::Policy,
        key: crate::EncryptionKey,
        mount: impl FnOnce(&Path) -> Option<crate::server::secret_projection::SecretProjection>,
        after_claim: impl FnOnce(),
        live: impl FnOnce(
            &Value,
            &Service,
            &Path,
            &mut dyn FnMut(f32) -> u64,
            &mut dyn FnMut() -> HeadRef,
        ),
        check_recovered: impl FnOnce(&crate::Database),
    ) {
        use crate::server::{
            admin::configured_service,
            tenant_provisioning::guard::{Guards, State as GuardState},
            writer_authority::restore_base,
        };
        assert!(
            tokio::runtime::Handle::try_current().is_err(),
            "exercise_transferred_writer runs outside any tokio runtime"
        );
        let (objects, prefix) = sets.coordination();
        let store = AuthorityStore::new(objects.clone(), prefix.clone());
        let guard = Guards::of(&store)
            .current()
            .unwrap()
            .expect("a lifecycle guard");
        assert_eq!(guard.state, GuardState::WriteEnabled);

        // The transferred target, from the one read the restore and claim use.
        let observed = store.read().unwrap();
        let transferred = observed.record.clone();
        check_profile(&transferred, DISPOSABLE).unwrap();
        assert!(transferred.writer_id.is_none());
        assert_eq!(
            transferred.phase,
            crate::server::authority::Phase::Recovering
        );
        let base = transferred.base.clone().expect("a transferred base");
        assert_eq!((transferred.epoch, base.epoch), (2, 1));
        let scope = |record: &Record| {
            (
                record.installation_id.clone(),
                record.scope_id.clone(),
                record.lineage.clone(),
            )
        };

        // An unqualified, test-only capacity envelope, not a measured
        // profile and no approval: the exact restore plan of `base` with
        // `key`, this binary's real Linux platform and filesystem as the
        // read-only probe reports it, and that probe line's digest. The
        // volume is measured natively, nothing injected.
        let images = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let root = images.path().join("writer-images");
        let capacity_file = config.path().join("writer-image-capacity.json");
        let policy_file = config.path().join("archive-policy.json");
        let projection = mount(config.path());
        if projection.is_none() {
            std::fs::write(&policy_file, serde_json::to_vec(&policy).unwrap()).unwrap();
            image::validate_root(&root).unwrap();
            let plan = sets.restore_plan_with_key(&base, Some(&key)).unwrap();
            let measured =
                image::probe::command(&["--writer-image-root".into(), root.clone().into()])
                    .unwrap();
            assert_eq!(measured["volume"]["measured"], "root");
            let overhead = 2u64 << 20;
            let recovery = ClaimedAttempt::trial_envelope(
                plan.database + plan.segments,
                plan.segments,
                policy.disposable_writer.unwrap().max_unarchived_bytes,
            );
            let envelope = json!({
                "schema": "vlite.writer-image-capacity/1",
                "writer_profile": "disposable-v1",
                "measurement_profile_id": "unqualified-test-only.item-010-linux-rehearsal",
                "measurement_sha256": sha_hex(&serde_json::to_vec(&measured).unwrap()),
                "platform": measured["platform"],
                "budget_bytes": overhead + 2 * plan.needed(),
                "overhead_bytes": overhead,
                "free_reserve_bytes": 0,
                "restore_envelope": recovery
            });
            std::fs::write(&capacity_file, serde_json::to_vec(&envelope).unwrap()).unwrap();
        }
        let mounted = crate::server::backup_policy::read_writer_policy(&policy_file).unwrap();
        assert_eq!(mounted, policy);
        let policy = mounted;
        let capacity = CapacityFile::load(&capacity_file).unwrap();
        let valid = image::validate_root(&root).unwrap();
        capacity.check_platform(&valid).unwrap();
        let recoverable = |head: &HeadRef| {
            let plan = sets.restore_plan_with_key(head, Some(&key)).unwrap();
            capacity.restore_peak(&plan).unwrap_or_else(|_| {
                panic!(
                    "mounted capacity cannot recover sequence {} (database {}, bundle {}, segments {})",
                    head.sequence, plan.database, plan.bundle, plan.segments
                )
            });
        };
        let volume = Volume::open(&valid, &capacity).unwrap();
        let probe = volume.clone();

        let mut authority = WriterAuthority {
            store: AuthorityStore::new(objects.clone(), prefix.clone()),
            target: policy.target.clone(),
            sets: sets.clone(),
            prepared: None,
            policy: Some(policy.clone()),
            image: None,
            memory_bindings: false,
            binding: None,
            capacity_file: Some(capacity_file),
            encryption_key: Some(key.clone()),
        };
        let (image, _) = authority.restore_attempt(valid, volume, observed).unwrap();
        let nonce = image.nonce.hex();
        authority.image = Some(image);
        let (database, backup_state) = authority.image_paths().unwrap();
        let work = database.parent().unwrap().join("work");
        let staging = backup_state.join("staging");
        assert!(staging.starts_with(&root), "staging is on the image volume");

        // Nothing charged or owed: the volume's ledger holds no reservation
        // and the attempt's journal no reserved spool, open upload ticket or
        // debt, while the volume's measured use counts the image. Never its
        // free space: the volume is shared.
        let revision = std::cell::Cell::new(0);
        let settled = |when: &str| {
            let sample = probe.sample().unwrap();
            assert!(sample.used > 0, "{when}: {sample:?}");
            assert_eq!(
                (sample.reserved, sample.reserved_inodes),
                (0, 0),
                "{when}: {sample:?}"
            );
            assert_eq!(sample.measurement, Some(capacity.measurement()), "{when}");
            assert!(sample.revision >= revision.get(), "{when}: {sample:?}");
            revision.set(sample.revision);
            let state = image::journal::read(&work).unwrap();
            assert!(
                state.reserved.is_empty() && state.tickets.is_empty() && state.debt.is_empty(),
                "{when}: {state:?}"
            );
            (sample, state)
        };
        let allocated = |path: &Path| {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(path).unwrap().blocks() * 512
        };
        // The restore's reservation and its release, then the restored image
        // counted as used.
        let (restored, state) = settled("restore");
        assert!(restored.revision >= 3, "{restored:?}");
        assert!(restored.used >= allocated(&database), "{restored:?}");
        assert!(state.materialized.is_empty(), "{state:?}");
        let mut db = crate::Database::open_encrypted(&database, &key).unwrap();
        db.set_durability(crate::Durability::Full).unwrap();
        assert_eq!(db.sequence, base.sequence);
        let dimensions = db.dimensions();
        // The one claim, and the meter it installs.
        let service = Service::try_new_with_encryption_key(db, key.clone())
            .unwrap()
            .with_archive_before_ack()
            .unwrap()
            .with_serve_mode(ServeMode::Writer)
            .unwrap()
            .with_writer_authority(authority)
            .unwrap();
        assert!(service.writer_fence.is_disposable());
        assert!(service.writer_fence.budget().is_some(), "a metered attempt");
        assert!(
            !service.writer_fence.ready(),
            "latched until the first baseline"
        );
        let claimed = store.read().unwrap().record;
        let writer = claimed.writer_id.clone().expect("the claim");
        assert_eq!(claimed.epoch, 2);
        assert_eq!(claimed.base.as_ref(), Some(&base));
        assert!(claimed.head.is_none());
        assert_eq!(scope(&claimed), scope(&transferred));
        after_claim();
        let receipt = image::coordination_name(&prefix, 2, image::CLAIM_FILE);
        assert_eq!(
            objects.get(&receipt, 1 << 20).unwrap().bytes,
            std::fs::read(database.parent().unwrap().join("receipt.json")).unwrap()
        );
        // Its capacity record reads back against its member: this volume,
        // this capacity file, and the restored image used with nothing
        // reserved, sampled after the restore's release.
        let members = image::membership::Membership::open(&*objects, &prefix, 2).unwrap();
        let (member, _) = members.lookup(&nonce).unwrap();
        let record = members
            .capacity(&member)
            .unwrap()
            .expect("the capacity record");
        assert_eq!(
            (
                record.nonce.as_str(),
                record.volume.as_str(),
                member.volume.as_str()
            ),
            (nonce.as_str(), probe.id(), probe.id())
        );
        assert_eq!(record.capacity_file_sha256, capacity.file_sha256);
        assert!(record.sample.used > 0, "{:?}", record.sample);
        assert_eq!(
            (record.sample.reserved, record.sample.reserved_inodes),
            (0, 0)
        );
        assert_eq!(record.sample.revision, restored.revision);
        assert_eq!(record.sample.measurement, Some(capacity.measurement()));

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let path = "/v1/vectors/42";
        let body = json!({"vector": vec![0.5_f32; dimensions]}).to_string();
        // Probe the latch without publishing a router or installing an archive runtime.
        rt.block_on(async {
            let router = crate::server::routes(service.clone());
            for (method, path, body) in [
                ("GET", "/ready", ""),
                ("GET", path, ""),
                ("PUT", path, body.as_str()),
            ] {
                let (status, _, reply) = call(&router, method, path, body).await;
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{method} {path}");
                assert_eq!(reply["error"]["code"], "writer_archive_not_ready");
            }
        });
        let service = service.with_secret_projection(projection);
        let options = crate::server::ServerOptions {
            database_path: Some(database.clone()),
            archive_policy_file: Some(policy_file),
            archive_runtime_directory: Some(backup_state),
            ..Default::default()
        };
        options.validate().unwrap();
        let (service, router) = configured_service(service, options, None).unwrap();
        assert!(service.writer_fence.ready());
        let initial = store.read().unwrap().record;
        let first = initial.head.clone().expect("the first E2 baseline");
        assert_eq!((first.epoch, first.sequence), (2, base.sequence));
        assert_ne!(first.set_id, base.set_id);
        assert_eq!(
            sets.installed_manifest(&initial).unwrap(),
            first.manifest_sha256
        );
        assert_eq!(initial.writer_id.as_ref(), Some(&writer));
        // The baseline's spool was reserved, materialized and released, and
        // its uploads settled.
        let (baseline, state) = settled("first baseline");
        assert!(baseline.revision > restored.revision, "{baseline:?}");
        assert_eq!(state.materialized.len(), 1, "{state:?}");

        // Archive before ack: one write, acknowledged once confirmed.
        let ((ready, _, witness), (status, _, reply)) = rt.block_on(async {
            let ready = call(&router, "GET", "/ready", "").await;
            (ready, call(&router, "PUT", path, &body).await)
        });
        assert_eq!(ready, StatusCode::OK);
        assert_eq!(
            witness["claim_receipt_sha256"],
            crate::server::cloud_backup::sha_hex(&objects.get(&receipt, 65_536).unwrap().bytes)
        );
        assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
        assert_eq!(sequence(&service), first.sequence + 1);
        recoverable(store.read().unwrap().record.head.as_ref().unwrap());
        settled("first checkpoint");

        // Still live: each further write is confirmed before it is acked.
        let mut written = 0.5_f32;
        let mut expected = first.sequence + 1;
        let mut put = |value| {
            // The connected rehearsal can also write through the gateway
            // between these direct probes.
            let prior = store.read().unwrap().record.head.unwrap();
            assert_eq!(sequence(&service), prior.sequence);
            let body = json!({"vector": vec![value; dimensions]}).to_string();
            let (status, _, reply) = rt.block_on(call(&router, "PUT", path, &body));
            assert_eq!(status, StatusCode::NO_CONTENT, "{reply}");
            expected = prior.sequence + 1;
            assert_eq!(sequence(&service), expected);
            let head = store.read().unwrap().record.head.expect("a confirmed head");
            assert_eq!((head.epoch, head.sequence), (2, expected));
            assert_eq!(head.set_id, prior.set_id);
            recoverable(&head);
            settled(&format!("checkpoint {expected}"));
            written = value;
            expected
        };
        // Exercise the writer's full snapshot cycle without waiting for the
        // scheduler. Reclamation removes the old spool, not a second charge.
        let mut snapshot = || {
            let from = store.read().unwrap().record;
            let current = from.head.as_ref().unwrap();
            let (before, state) = settled("before rollover");
            assert_eq!(state.materialized.len(), 1);
            let (old, &bytes) = state.materialized.iter().next().unwrap();
            let old = staging.join(old);
            assert_eq!(std::fs::metadata(&old).unwrap().len(), bytes);
            assert_eq!(
                sets.restore_plan_with_key(current, Some(&key))
                    .unwrap()
                    .database,
                bytes
            );
            assert!(before.used >= allocated(&database) + allocated(&old));
            let mut kinds = journal_kinds(&work);
            let report = rt.block_on(snapshot_cycle(&service)).unwrap();
            let latest = store.read().unwrap().record;
            let second = latest.head.clone().unwrap();
            assert_ne!(second.set_id, current.set_id);
            assert_eq!((second.epoch, second.sequence), (2, current.sequence));
            recoverable(&second);
            let mut unchanged = from;
            unchanged.head = latest.head.clone();
            unchanged.revision.clone_from(&latest.revision);
            assert_eq!(latest, unchanged);
            assert_eq!(report["set_id"], second.set_id);
            assert_eq!(
                sets.installed_manifest(&latest).unwrap(),
                second.manifest_sha256
            );
            let (after, state) = settled("replacement baseline");
            assert_eq!(after.revision, before.revision + 2);
            assert_eq!(state.materialized.len(), 1);
            let kept = staging.join(state.materialized.keys().next().unwrap());
            assert_ne!(old, kept);
            assert_eq!(
                std::fs::symlink_metadata(&old).unwrap_err().kind(),
                std::io::ErrorKind::NotFound
            );
            assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 1);
            assert!(after.used >= allocated(&database) + allocated(&kept));
            kinds.extend(
                [
                    "spool_reserved",
                    "spool_settled:materialized",
                    "uploads_registered",
                    "uploads_settled:advanced",
                    "spool_reclaimed",
                ]
                .map(String::from),
            );
            assert_eq!(journal_kinds(&work), kinds);
            second
        };
        live(&witness, &service, config.path(), &mut put, &mut snapshot);
        let second = snapshot();
        assert_ne!(second.set_id, first.set_id);
        assert_eq!(second.sequence, expected);
        let latest = store.read().unwrap().record;
        assert_eq!(latest.head.as_ref(), Some(&second));
        drop(router);
        rt.block_on(service.close()).unwrap();
        drop(service);
        drop(rt);
        // After shutdown: still nothing charged or owed, and the baseline's
        // retained spool is materialized in the attempt's real staging with
        // its set's database bytes, all counted as used.
        let (closed, state) = settled("shutdown");
        assert_eq!(state.materialized.len(), 1, "{state:?}");
        let mut retained = allocated(&database);
        for (name, &bytes) in &state.materialized {
            let spool = staging.join(name);
            assert_eq!(std::fs::metadata(&spool).unwrap().len(), bytes, "{name}");
            assert_eq!(
                bytes,
                sets.restore_plan_with_key(&second, Some(&key))
                    .unwrap()
                    .database,
                "{name}"
            );
            retained += allocated(&spool);
        }
        assert!(closed.used >= retained, "{closed:?}");

        let confirmed = store.read().unwrap().record;
        let head = confirmed.head.as_ref().expect("the confirmed write");
        assert_eq!(
            (confirmed.epoch, head.epoch, head.sequence),
            (2, 2, expected)
        );
        assert_eq!(confirmed, latest);
        // No second transfer: still E=2 over the same E1 base and claim.
        assert_eq!(confirmed.base.as_ref(), Some(&base));
        assert_eq!(confirmed.writer_id.as_ref(), Some(&writer));
        assert!(matches!(
            objects.get(
                &image::coordination_name(&prefix, 3, image::CLAIM_FILE),
                1 << 20
            ),
            Err(StoreError::NotFound)
        ));
        assert_eq!(scope(&confirmed), scope(&transferred));
        assert_eq!(
            sets.installed_manifest(&confirmed).unwrap(),
            head.manifest_sha256
        );
        assert_eq!(Guards::of(&store).current().unwrap(), Some(guard));

        // Recovered independently, and only with the key.
        let restored = tempfile::tempdir().unwrap();
        let (recovered, _) = restore_base(
            &sets,
            &confirmed,
            head,
            restored.path(),
            "image restore",
            crate::server::cloud_backup::MAX_DATABASE_BYTES,
            Some(&key),
        )
        .unwrap();
        assert!(crate::Database::open_read_only(&recovered).is_err());
        let db = crate::Database::open_read_only_encrypted(&recovered, &key).unwrap();
        assert_eq!(db.sequence, head.sequence);
        assert_eq!(
            db.get(42).unwrap().expect("vector 42").vector,
            vec![written; dimensions]
        );
        check_recovered(&db);
        let ledger = json_file(&root.join(image::capacity::CAPACITY_DIR).join("ledger.json"));
        assert_eq!(ledger["reservations"], json!([]));
    }

    /// ITEM-010, DD-009 decision 23(c): [`exercise_transferred_writer`] over
    /// the transferred encrypted fixture behind a write-enabled guard. Its
    /// policy names a managed identity this test cannot reach, so the writer
    /// can only have used the supplied stores. While it is live, a second
    /// write of a changed value is confirmed before its acknowledgement, and
    /// that last value is what recovers.
    #[cfg(target_os = "linux")]
    #[test]
    fn encrypted_transferred_writer_claims_archives_and_recovers_its_live_writes() {
        use crate::server::{
            cloud_backup::AuthMode,
            tenant_provisioning::guard::{Guards, State as GuardState},
        };
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        let fixture = Fixture::encrypted_base(&key, true);
        held(&fixture.env.meta, PREFIX, true);
        let transferred = fixture.record();
        let mut policy = fixture.policy(BUDGET);
        policy.target.endpoint = None;
        policy.target.auth = AuthMode::ManagedIdentity;
        policy.target.client_id = Some("01234567-89ab-cdef-0123-456789abcdef".into());
        policy.validate().unwrap();

        let mut live = false;
        crate::server::writer_authority::exercise_transferred_writer(
            fixture.env.sets.clone(),
            policy,
            key,
            |_| None,
            || {},
            |ready, _, _, put, snapshot| {
                assert!(ready.get("secret_projection").is_none());
                let claimed = fixture.record();
                assert!(claimed.writer_id.is_some(), "called while claimed");
                assert_eq!(claimed.head.as_ref().unwrap().sequence, 3);
                let rolled = snapshot();
                assert_ne!(rolled.set_id, claimed.head.unwrap().set_id);
                assert_eq!((rolled.epoch, rolled.sequence), (2, 3));
                assert_eq!(put(0.25), 4);
                assert_eq!(fixture.record().head.unwrap().set_id, rolled.set_id);
                live = true;
            },
            |_| {},
        );
        assert!(live);

        let record = fixture.record();
        let head = record.head.as_ref().expect("the confirmed write");
        assert_eq!((record.epoch, head.epoch, head.sequence), (2, 2, 4));
        assert!(record.writer_id.is_some());
        assert_eq!(record.base, transferred.base);
        assert_eq!(
            (&record.installation_id, &record.scope_id, &record.lineage),
            (
                &transferred.installation_id,
                &transferred.scope_id,
                &transferred.lineage
            )
        );
        let guards = Guards::of(&fixture.store);
        assert_eq!(
            guards.current().unwrap().unwrap().state,
            GuardState::WriteEnabled
        );
        assert_eq!(fixture.env.pins(), 0);
    }

    /// One request through `router`: its status, headers and JSON body.
    async fn call(
        router: &axum::Router,
        method: &str,
        path: &str,
        body: &str,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt;
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    /// A disposable writer of nonce `byte` that serves: its first baseline
    /// was published by an exact run and confirmed, and its router.
    async fn serving(byte: u8) -> (Fixture, Service, axum::Router) {
        serving_with(byte, None).await
    }

    /// `serving`, with group commit on when `group` is set.
    async fn serving_with(
        byte: u8,
        group: Option<crate::server::GroupCommitConfig>,
    ) -> (Fixture, Service, axum::Router) {
        use crate::server::{admin::AdminState, backup_policy::Handle};
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        let (mut service, (database, backup_state)) = tokio::task::spawn_blocking(move || {
            measurable_restores();
            image::queue_nonce([byte; 16]);
            authority.prepare_image(&root).unwrap();
            let paths = authority.image_paths().unwrap();
            (enroll_with(authority, group).unwrap(), paths)
        })
        .await
        .unwrap();
        let runtime = archive_runtime(&fixture, &service, &database, &backup_state);
        let state = AdminState::default();
        let _ = state.cloud.set(runtime.clone());
        service.admin = Arc::new(state);
        let handle = Handle::new(&service);
        tokio::task::spawn_blocking(move || runtime.run_now(&handle))
            .await
            .unwrap()
            .unwrap();
        assert!(service.writer_fence.ready());
        let router = crate::server::configured_routes(service.clone());
        (fixture, service, router)
    }

    /// Decision 31(c) through the claimed attempt's own port: a later
    /// confirmed snapshot supersedes the first baseline's spool, and the
    /// runtime reclaims it. The attempt's journal records the reclamation
    /// after the later set's uploads settle, the file is gone, the latest
    /// spool stays, and the ledger holds no charge.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_later_confirmed_snapshot_reclaims_the_superseded_spool() {
        let (fixture, _service, router) = serving(0xeb).await;
        let attempt = fixture.attempt(&hex(0xeb));
        let staging = attempt.join("backup-state").join("staging");
        let spools = || -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(&staging)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("snapshot-"))
                .collect();
            names.sort();
            names
        };
        let first = spools();
        assert_eq!(first.len(), 1, "{first:?}");
        let (status, _, body) = call(&router, "PUT", "/v1/vectors/10", VECTOR).await;
        assert!(status.is_success(), "{status} {body}");
        let (status, _, body) = call(&router, "POST", "/v1/admin/cloud-backup/run", "").await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let latest = spools();
        assert_eq!(latest.len(), 1, "{latest:?}");
        assert_ne!(latest, first, "the superseded spool is gone");
        let journal = attempt.join("work");
        let snapshot = [
            "spool_reserved",
            "spool_settled:materialized",
            "uploads_registered",
            "uploads_settled:advanced",
        ];
        let expected: Vec<&str> = snapshot
            .iter()
            .chain(snapshot.iter())
            .copied()
            .chain(["spool_reclaimed"])
            .collect();
        assert_eq!(journal_kinds(&journal), expected);
        let state = image::journal::read(&journal).unwrap();
        assert_eq!(
            state.materialized.keys().cloned().collect::<Vec<_>>(),
            latest
        );
        assert_eq!(fixture.ledger()["reservations"], json!([]));
    }

    fn sequence(service: &Service) -> u64 {
        service.database.read().unwrap().as_ref().unwrap().sequence
    }

    /// The site of the next request on `router`, whose generated id follows
    /// that of one more request answered now (S7: arm the next counter).
    async fn next_request_site(router: &axum::Router, service: &Service) -> Site {
        let (status, headers, _) = call(router, "GET", "/health", "").await;
        assert_eq!(status, StatusCode::OK);
        let (pid, counter) = headers["x-request-id"]
            .to_str()
            .unwrap()
            .split_once('-')
            .unwrap();
        Site {
            request: Some(format!("{pid}-{}", counter.parse::<u64>().unwrap() + 1)),
            ..service.writer_fence.barrier_site().unwrap()
        }
    }

    async fn wait_arrival_async(run: &'static str, barrier: Barrier, site: &Site) {
        let at = site.clone();
        let arrived =
            tokio::task::spawn_blocking(move || barrier::wait_arrival(run, barrier, &at, S2D_WAIT))
                .await
                .unwrap();
        if let Err(error) = arrived {
            barrier::disarm(run, barrier, site);
            panic!("{barrier:?} was not reached: {error}");
        }
    }

    async fn release_async(run: &'static str, barrier: Barrier, site: &Site) {
        let at = site.clone();
        tokio::task::spawn_blocking(move || barrier::release(run, barrier, &at, S2D_WAIT))
            .await
            .unwrap()
            .unwrap();
    }

    /// Barriers a test armed, all disarmed when it ends, also when it fails:
    /// a request or worker paused at one would otherwise never resume, and a
    /// tokio test's runtime waits for its blocking threads.
    struct Disarming(&'static str, Vec<(Barrier, Site)>);

    impl Disarming {
        fn arm(run: &'static str, barriers: &[Barrier], site: &Site) -> Self {
            for &barrier in barriers {
                barrier::arm(run, barrier, site.clone(), 1).unwrap();
            }
            Self(
                run,
                barriers
                    .iter()
                    .map(|&barrier| (barrier, site.clone()))
                    .collect(),
            )
        }
    }

    impl Drop for Disarming {
        fn drop(&mut self) {
            for (barrier, site) in &self.1 {
                barrier::disarm(self.0, *barrier, site);
            }
        }
    }

    /// Moves the authority to E+1 with the exact observation, as a transfer
    /// does while the old writer is paused.
    fn transfer(fixture: &Fixture) {
        let observed = fixture.store.read().unwrap();
        fixture
            .store
            .prepare_transfer(&observed, observed.record.epoch, &observed.record.revision)
            .unwrap();
    }

    /// Decision 22(d): a selected write reaches its request-scoped barriers
    /// at its own generated request id, in order: at admission (nothing
    /// committed, no lock), after the pre-commit verification and at its
    /// frame's flush (both inside the commit section, which holds the owner
    /// lock), and after its last authority verification (committed, lock
    /// released). Released, it succeeds (204) under that id.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_selected_write_reaches_its_request_barriers_in_order() {
        request_barriers_in_order("s2d-request-order", 0xf7, None).await;
    }

    /// The group-commit leg of decision 22(d): with group commit on, the
    /// request's site is captured in its task and moved into its job, so the
    /// job reaches the same barriers in the same order on the committing
    /// thread, after the job's own pre-commit verification.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_committed_write_reaches_its_request_barriers_in_order() {
        let group = Some(crate::server::GroupCommitConfig::default());
        request_barriers_in_order("s2d-group-order", 0xe6, group).await;
    }

    async fn request_barriers_in_order(
        run: &'static str,
        byte: u8,
        group: Option<crate::server::GroupCommitConfig>,
    ) {
        let grouped = group.is_some();
        let (_fixture, service, router) = serving_with(byte, group).await;
        assert_eq!(service.group_commit.is_some(), grouped);
        let site = next_request_site(&router, &service).await;
        let order = [
            Barrier::BeforeNewWriteAdmission,
            Barrier::AfterCommitCheckBeforeLocalMutation,
            Barrier::BeforeLocalFlush,
            Barrier::AfterFinalAuthorityCheckBeforeAck,
        ];
        let _armed = Disarming::arm(run, &order, &site);
        let c0 = sequence(&service);
        let pending = tokio::spawn({
            let router = router.clone();
            async move { call(&router, "PUT", "/v1/vectors/10", VECTOR).await }
        });
        for barrier in order {
            wait_arrival_async(run, barrier, &site).await;
            let locked = service.database.try_read().is_err();
            let committing = matches!(
                barrier,
                Barrier::AfterCommitCheckBeforeLocalMutation | Barrier::BeforeLocalFlush
            );
            assert_eq!(locked, committing, "{barrier:?}");
            if !committing {
                let committed = barrier == Barrier::AfterFinalAuthorityCheckBeforeAck;
                assert_eq!(sequence(&service), c0 + u64::from(committed), "{barrier:?}");
            }
            release_async(run, barrier, &site).await;
        }
        let (status, headers, body) = pending.await.unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(
            headers["x-request-id"],
            site.request.clone().unwrap().as_str()
        );
        assert_eq!(sequence(&service), c0 + 1);
    }

    /// `after-commit-check-before-local-mutation` (S7 B08): the pause comes
    /// after the pre-commit verification, so a transfer during it still lets
    /// the old attempt commit into its own database, and the final
    /// verification answers 502 `write_outcome_unknown`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_transfer_after_the_commit_check_leaves_the_outcome_unknown() {
        transfer_after_the_commit_check("s2d-b08", 0xf8, None).await;
    }

    /// B08 on the group-commit leg: the job's pause also comes after its own
    /// pre-commit verification.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_group_committed_transfer_after_the_commit_check_leaves_the_outcome_unknown() {
        let group = Some(crate::server::GroupCommitConfig::default());
        transfer_after_the_commit_check("s2d-group-b08", 0xe7, group).await;
    }

    async fn transfer_after_the_commit_check(
        run: &'static str,
        byte: u8,
        group: Option<crate::server::GroupCommitConfig>,
    ) {
        let barrier = Barrier::AfterCommitCheckBeforeLocalMutation;
        let grouped = group.is_some();
        let (fixture, service, router) = serving_with(byte, group).await;
        assert_eq!(service.group_commit.is_some(), grouped);
        let site = next_request_site(&router, &service).await;
        let _armed = Disarming::arm(run, &[barrier], &site);
        let c0 = sequence(&service);
        let pending = tokio::spawn({
            let router = router.clone();
            async move { call(&router, "PUT", "/v1/vectors/10", VECTOR).await }
        });
        wait_arrival_async(run, barrier, &site).await;
        transfer(&fixture);
        release_async(run, barrier, &site).await;
        let (status, _, body) = pending.await.unwrap();
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (StatusCode::BAD_GATEWAY, Some("write_outcome_unknown")),
            "{body}"
        );
        assert_eq!(
            sequence(&service),
            c0 + 1,
            "committed into its own database"
        );
    }

    /// `after-final-authority-check-before-ack` (S7 B02): the pause comes
    /// after the selected write's last authority verification, so a transfer
    /// during it is the permitted residual: the write still succeeds (204).
    /// The next write is checked again and refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_transfer_after_the_final_check_is_the_permitted_residual() {
        const RUN: &str = "s2d-b02";
        let barrier = Barrier::AfterFinalAuthorityCheckBeforeAck;
        let (fixture, service, router) = serving(0xf9).await;
        let site = next_request_site(&router, &service).await;
        let _armed = Disarming::arm(RUN, &[barrier], &site);
        let c0 = sequence(&service);
        let pending = tokio::spawn({
            let router = router.clone();
            async move { call(&router, "PUT", "/v1/vectors/10", VECTOR).await }
        });
        wait_arrival_async(RUN, barrier, &site).await;
        transfer(&fixture);
        release_async(RUN, barrier, &site).await;
        let (status, _, body) = pending.await.unwrap();
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(sequence(&service), c0 + 1);
        let (status, _, body) = call(&router, "PUT", "/v1/vectors/11", VECTOR).await;
        assert_eq!(
            (status, body["error"]["code"].as_str()),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("writer_authority_unavailable")
            ),
            "{body}"
        );
    }

    /// S2d `inject-storage-full` (decision 22(b)): the restore registers its
    /// staging directory under its nonce before the announcement and closes
    /// it when the restore ends. An injection armed while the attempt
    /// replays fails that replay's write with 507 and is reported consumed
    /// (S7 F02); one armed after the restore ended is late.
    #[test]
    fn an_attempt_injection_lives_exactly_as_long_as_its_restore() {
        const RUN: &str = "s2d-inject";
        let fixture = Fixture::chained(DISPOSABLE, 2);
        let nonce = hex(0xfa);
        let site = site_of(&fixture, 0xfa);
        barrier::arm(RUN, Barrier::DuringRestoreReplay, site.clone(), 2).unwrap();
        let startup = prepare_on_thread(&fixture, 0xfa);
        if let Err(error) =
            barrier::wait_arrival(RUN, Barrier::DuringRestoreReplay, &site, S2D_WAIT)
        {
            barrier::disarm(RUN, Barrier::DuringRestoreReplay, &site);
            panic!("the second checkpoint was not reached: {error}");
        }
        let (consumed, consumption) = std::sync::mpsc::channel();
        let armed = inject::arm_attempt(
            &nonce,
            Phase::ReplayWrite,
            1,
            Box::new(move || consumed.send(()).unwrap()),
        );
        barrier::release(RUN, Barrier::DuringRestoreReplay, &site, S2D_WAIT).unwrap();
        armed.unwrap();
        let error = startup.recv_timeout(S2D_WAIT).unwrap().0.unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        consumption
            .try_recv()
            .expect("the consumption was reported");
        let attempt = fixture.attempt(&nonce);
        quarantined(&attempt, "writer_image_space_insufficient", "intent");
        assert!(!attempt.join("database.vlite").exists());
        let late = inject::arm_attempt(&nonce, Phase::ReplayWrite, 1, Box::new(|| {}));
        assert!(
            late.as_ref()
                .is_err_and(|error| error.starts_with("storage_full_late: ")),
            "{late:?}"
        );
    }

    /// The router options the binary passes a disposable writer: this
    /// target's archive policy file, the attempt's database, and its
    /// private backup-state as the archive runtime directory (decision 22a).
    fn archive_options(
        fixture: &Fixture,
        database: &Path,
        backup_state: &Path,
    ) -> crate::server::ServerOptions {
        let file = fixture.root.with_file_name("archive-policy.json");
        std::fs::write(&file, serde_json::to_vec(&fixture.policy(BUDGET)).unwrap()).unwrap();
        crate::server::ServerOptions {
            database_path: Some(database.to_path_buf()),
            archive_policy_file: Some(file),
            archive_runtime_directory: Some(backup_state.to_path_buf()),
            ..Default::default()
        }
    }

    /// S3's `Runtime::open_attempt` CR: a disposable writer's archive
    /// runtime is opened on its attempt's own backup-state only while that
    /// directory is fresh. Anything already there, such as a retained
    /// staging download, refuses the start with
    /// `writer_archive_state_not_fresh` and is kept byte for byte, where a
    /// legacy runtime would clear it.
    #[test]
    fn a_disposable_start_refuses_retained_backup_state_and_keeps_it() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        image::queue_nonce([0xfe; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        let (database, backup_state) = authority.image_paths().unwrap();
        let service = enroll(authority).unwrap();
        let retained = backup_state.join("staging").join("database.vlite");
        std::fs::create_dir_all(retained.parent().unwrap()).unwrap();
        std::fs::write(&retained, b"a retained download").unwrap();
        let options = archive_options(&fixture, &database, &backup_state);
        let error = crate::server::configured_admin_router(service, options)
            .map(|_| ())
            .unwrap_err()
            .to_string();
        refused(&error, "writer_archive_state_not_fresh");
        assert_eq!(WriterAuthority::refusal_line(&error)["status"], 409);
        assert_eq!(std::fs::read(&retained).unwrap(), b"a retained download");
        assert_eq!(tree(&backup_state), ["staging", "staging/database.vlite"]);
    }

    /// The same start on a fresh attempt: the runtime is opened on the
    /// attempt's backup-state, which it creates, with the identity the
    /// fence was built with, and the router reports the configured policy.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_disposable_start_opens_its_runtime_on_its_fresh_backup_state() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        let (service, (database, backup_state)) = tokio::task::spawn_blocking(move || {
            measurable_restores();
            image::queue_nonce([0xe5; 16]);
            authority.prepare_image(&root).unwrap();
            let paths = authority.image_paths().unwrap();
            (enroll(authority).unwrap(), paths)
        })
        .await
        .unwrap();
        let work = &service
            .writer_attempt
            .as_ref()
            .expect("the claimed attempt")
            .work;
        assert_eq!(
            Some(work.attempt().barrier_site(None)),
            service.writer_fence.barrier_site()
        );
        assert!(!backup_state.exists());
        let options = archive_options(&fixture, &database, &backup_state);
        let configuring = service.clone();
        let router = tokio::task::spawn_blocking(move || {
            crate::server::configured_admin_router(configuring, options)
        })
        .await
        .unwrap()
        .unwrap();
        let state = tree(&backup_state);
        for name in ["installation-id", "staging", "state.json"] {
            assert!(state.iter().any(|path| path == name), "{state:?}");
        }
        let (status, _, body) = call(&router, "GET", "/v1/admin/cloud-backup", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["configured"], true, "{body}");
        assert_eq!(
            body["installation_id"],
            json!(fixture.record().installation_id)
        );
        let _ = service.close().await;
    }

    /// A claimed disposable writer on `byte`'s attempt, with its database
    /// and backup-state paths, prepared and enrolled off the runtime.
    async fn claimed(fixture: &Fixture, byte: u8) -> (Service, PathBuf, PathBuf) {
        let mut authority = fixture.authority(BUDGET);
        let root = fixture.root.clone();
        tokio::task::spawn_blocking(move || {
            measurable_restores();
            image::queue_nonce([byte; 16]);
            authority.prepare_image(&root).unwrap();
            let (database, backup_state) = authority.image_paths().unwrap();
            (enroll(authority).unwrap(), database, backup_state)
        })
        .await
        .unwrap()
    }

    /// Review F1 (decision 22c): the binary configures a disposable writer's
    /// router before it binds. A refusal while configuring, here retained
    /// backup-state, returns without running the bind step, so no listener
    /// is bound, and the retained bytes are kept.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_disposable_configuration_never_reaches_its_bind() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let (service, database, backup_state) = claimed(&fixture, 0xe8).await;
        let retained = backup_state.join("staging").join("database.vlite");
        std::fs::create_dir_all(retained.parent().unwrap()).unwrap();
        std::fs::write(&retained, b"a retained download").unwrap();
        let options = archive_options(&fixture, &database, &backup_state);
        let binds = Arc::new(AtomicUsize::new(0));
        let counted = binds.clone();
        let error =
            crate::server::configure_then_bind(service.clone(), options, move || async move {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
            .await
            .map(|_| ())
            .unwrap_err()
            .to_string();
        refused(&error, "writer_archive_state_not_fresh");
        assert_eq!(
            binds.load(Ordering::SeqCst),
            0,
            "a refused start bound a listener"
        );
        assert_eq!(std::fs::read(&retained).unwrap(), b"a retained download");
        assert_eq!(tree(&backup_state), ["staging", "staging/database.vlite"]);
        let _ = service.close().await;
    }

    /// Review F1: on a fresh attempt the bind step runs once, only after the
    /// configuration opened the attempt's archive runtime (its backup-state
    /// is then populated), and its value comes back with the router.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_disposable_start_binds_only_after_its_runtime_is_open() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let (service, database, backup_state) = claimed(&fixture, 0xe9).await;
        assert!(!backup_state.exists());
        let options = archive_options(&fixture, &database, &backup_state);
        let observed = backup_state.clone();
        let (router, at_bind) =
            crate::server::configure_then_bind(service.clone(), options, move || async move {
                Ok(tree(&observed))
            })
            .await
            .unwrap();
        for name in ["installation-id", "staging", "state.json"] {
            assert!(
                at_bind.iter().any(|path| path == name),
                "bound before the runtime opened: {at_bind:?}"
            );
        }
        let (status, _, body) = call(&router, "GET", "/v1/admin/cloud-backup", "").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["configured"], true, "{body}");
        drop(router);
        let _ = service.close().await;
    }

    /// Review F1: a bind that fails after the router is configured closes
    /// the configured service before the error returns: its scheduler is
    /// stopped and its database closed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_failed_bind_after_configuration_closes_the_service() {
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let (service, database, backup_state) = claimed(&fixture, 0xea).await;
        let options = archive_options(&fixture, &database, &backup_state);
        let error = crate::server::configure_then_bind(service.clone(), options, || async {
            Err::<(), _>(std::io::Error::new(
                std::io::ErrorKind::AddrInUse,
                "the data address is in use",
            ))
        })
        .await
        .map(|_| ())
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse, "{error}");
        assert!(service.ops.stopped(), "the scheduler still runs");
        assert!(
            service.database.read().unwrap().is_none(),
            "the database is still open"
        );
    }

    /// Review G6 and the D7 asks, through the real control channel: a
    /// startup is announced, with its restore registered for injection,
    /// before its attempt is allocated. Each test runs again in a child
    /// process whose control channel starts as the binary starts it (one
    /// run per process); the parent then checks the child's journal.
    #[cfg(unix)]
    mod gate {
        use std::{os::unix::fs::PermissionsExt, time::Instant};

        use super::super::client::{Client, Site as WireSite};
        use super::*;

        const TOKEN: &str = "5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0";
        const CHILD: &str = "VLITE_S2D_GATE_CHILD";

        /// In the parent: runs this module's `test` again in a child process
        /// whose `VLITE_HA_CONTROL` names a 0600 capability file for `run`,
        /// and returns the child's stderr (its control journal) once that one
        /// test passed there. `None` in the child.
        fn in_child(test: &str, run: &str) -> Option<String> {
            if std::env::var_os(CHILD).is_some() {
                return None;
            }
            let dir = tempfile::tempdir().unwrap();
            let file = dir.path().join("control.json");
            std::fs::write(&file, format!(r#"{{"run":"{run}","token":"{TOKEN}"}}"#)).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    &format!("server::writer_authority::disposable::tests::flow::gate::{test}"),
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(CHILD, "1")
                .env("VLITE_HA_CONTROL", &file)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
            assert!(output.status.success(), "{stdout}\n{stderr}");
            assert!(
                stdout.contains("1 passed"),
                "the child ran {test}: {stdout}"
            );
            Some(stderr)
        }

        /// In the child: the control channel, started as the binary starts
        /// it, with its `go` gate opened over the wire.
        fn started(run: &str) -> Client {
            let starting = std::thread::spawn(|| {
                barrier::control::start()
                    .map(|control| control.is_some())
                    .map_err(|error| error.to_string())
            });
            let deadline = Instant::now() + S2D_WAIT;
            let control = loop {
                if let Some(control) = barrier::control::active() {
                    break control;
                }
                assert!(Instant::now() < deadline, "the control did not start");
                std::thread::sleep(Duration::from_millis(10));
            };
            let client =
                Client::new(control.address().port(), run.into(), TOKEN.into(), S2D_WAIT).unwrap();
            client.go().unwrap();
            assert_eq!(starting.join().unwrap(), Ok(true));
            client
        }

        /// `prepare_image` of `fixture` on its own thread, and the site its
        /// startup announced, as the wire reports it.
        fn announced(
            client: &Client,
            fixture: &Fixture,
        ) -> (std::thread::JoinHandle<Result<(), String>>, Value, WireSite) {
            let mut authority = fixture.authority(BUDGET);
            let root = fixture.root.clone();
            let startup = std::thread::spawn(move || authority.prepare_image(&root).map(drop));
            let reply: Value = serde_json::from_str(&client.wait_attempt(10_000).unwrap()).unwrap();
            let site = WireSite {
                tenant: reply["tenant"].as_str().unwrap().into(),
                attempt: reply["attempt"].as_str().unwrap().into(),
                epoch: reply["epoch"].as_u64().unwrap(),
                request: None,
            };
            (startup, reply, site)
        }

        /// Review G6 (S7 N01): the startup is announced before its attempt
        /// is allocated, so a harness at the continue gate can occupy it. An
        /// occupied attempt refuses with `writer_image_attempt_exists`, keeps
        /// every byte there, and closes its restore's registration.
        #[test]
        fn an_attempt_occupied_at_the_continue_gate_is_refused_and_kept() {
            const RUN: &str = "s2d-g6-occupied";
            if let Some(journal) = in_child(
                "an_attempt_occupied_at_the_continue_gate_is_refused_and_kept",
                RUN,
            ) {
                for event in ["attempt_announced", "continue_gate"] {
                    assert!(
                        journal.contains(&format!(r#""event":"{event}""#)),
                        "{journal}"
                    );
                }
                return;
            }
            let client = started(RUN);
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let (startup, _, site) = announced(&client, &fixture);
            let attempt = fixture.attempt(&site.attempt);
            let intent = fixture
                .epoch_dir()
                .join(format!("intents/a-{}.json", site.attempt));
            assert!(!attempt.exists(), "announced before the allocation");
            assert!(!intent.exists(), "announced before the intent");
            std::fs::create_dir_all(&attempt).unwrap();
            std::fs::write(attempt.join("foreign"), b"occupied").unwrap();
            client.continue_attempt(&site).unwrap();
            let error = startup.join().unwrap().unwrap_err();
            refused(&error, "writer_image_attempt_exists");
            assert_eq!(tree(&attempt), ["foreign"]);
            assert_eq!(std::fs::read(attempt.join("foreign")).unwrap(), b"occupied");
            assert!(intent.is_file(), "the intent still precedes the directory");
            assert_eq!(fixture.puts(), 0);
            let late = inject::arm_attempt(&site.attempt, Phase::DownloadWrite, 1, Box::new(|| {}));
            assert!(
                late.as_ref()
                    .is_err_and(|error| error.starts_with("storage_full_late: ")),
                "the registration closed with the start: {late:?}"
            );
        }

        /// Slice C's approved order: the restore's reservation follows the
        /// continue gate, so a volume a harness fills there refuses it, and
        /// no intent, attempt or charge is made.
        #[test]
        fn a_volume_filled_at_the_continue_gate_refuses_the_reservation() {
            const RUN: &str = "s2-c2-filled";
            if let Some(journal) = in_child(
                "a_volume_filled_at_the_continue_gate_refuses_the_reservation",
                RUN,
            ) {
                assert!(journal.contains(r#""event":"continue_gate""#), "{journal}");
                return;
            }
            let client = started(RUN);
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let (startup, _, site) = announced(&client, &fixture);
            fixture.measure(Some((CAPACITY_BUDGET, CAPACITY_BUDGET, 1 << 20)));
            client.continue_attempt(&site).unwrap();
            let error = startup.join().unwrap().unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            assert_eq!(tree(&fixture.root), LEDGER);
            assert_eq!(fixture.ledger()["reservations"], json!([]));
            assert_eq!(fixture.puts(), 0);
        }

        /// In the child: an `inject-storage-full` of `phase`, armed over the
        /// wire at the continue gate before the attempt exists, is accepted,
        /// and the restore's real write of that phase consumes it: the
        /// attempt is quarantined at `intent` with
        /// `writer_image_space_insufficient`.
        #[cfg(feature = "ha-fault-barriers")]
        fn filled_at_the_gate(run: &str, fixture: Fixture, phase: &str) {
            let client = started(run);
            let (startup, wire, site) = announced(&client, &fixture);
            let attempt = fixture.attempt(&site.attempt);
            assert!(!attempt.exists(), "armed before the attempt is allocated");
            client
                .command(&format!(
                    r#""op":"inject-storage-full","site":{wire},"phase":"{phase}","occurrence":1"#
                ))
                .unwrap();
            client.continue_attempt(&site).unwrap();
            let error = startup.join().unwrap().unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            quarantined(&attempt, "writer_image_space_insufficient", "intent");
            assert!(!attempt.join("database.vlite").exists());
        }

        /// In the parent: the child's journal armed the injection, then
        /// consumed it, once each, at the same announced site.
        #[cfg(feature = "ha-fault-barriers")]
        fn armed_then_consumed(journal: &str, phase: &str) {
            let events: Vec<Value> = journal
                .lines()
                .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                .filter(|event| {
                    matches!(
                        event["event"].as_str(),
                        Some("storage_full_armed" | "storage_full_consumed")
                    )
                })
                .collect();
            assert_eq!(events.len(), 2, "{journal}");
            for (event, name) in events
                .iter()
                .zip(["storage_full_armed", "storage_full_consumed"])
            {
                assert_eq!(event["event"], name, "{journal}");
                assert_eq!(event["detail"], json!({"phase": phase, "occurrence": 1}));
            }
            assert!(events[0]["site"]["attempt"].is_string(), "{journal}");
            assert_eq!(events[0]["site"], events[1]["site"]);
        }

        /// S7 F01 through the wire: a download write fills the volume.
        #[cfg(feature = "ha-fault-barriers")]
        #[test]
        fn a_download_write_injection_armed_at_the_continue_gate_is_consumed() {
            const RUN: &str = "s2d-g6-f01";
            if let Some(journal) = in_child(
                "a_download_write_injection_armed_at_the_continue_gate_is_consumed",
                RUN,
            ) {
                armed_then_consumed(&journal, "download-write");
                return;
            }
            filled_at_the_gate(
                RUN,
                Fixture::transferred(DISPOSABLE, true),
                "download-write",
            );
        }

        /// S7 F02 through the wire: a replay write fills the volume.
        #[cfg(feature = "ha-fault-barriers")]
        #[test]
        fn a_replay_write_injection_armed_at_the_continue_gate_is_consumed() {
            const RUN: &str = "s2d-g6-f02";
            if let Some(journal) = in_child(
                "a_replay_write_injection_armed_at_the_continue_gate_is_consumed",
                RUN,
            ) {
                armed_then_consumed(&journal, "replay-write");
                return;
            }
            filled_at_the_gate(RUN, Fixture::chained(DISPOSABLE, 2), "replay-write");
        }
    }
}
