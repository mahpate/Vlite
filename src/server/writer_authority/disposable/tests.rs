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

const AUTHORITY: &str = "vlite/prod/authority.json";
const PREFIX: &str = "vlite/prod/";
/// Decision 26: the claim receipt of the transferred fixtures' epoch 2.
const CLAIM: &str = "vlite/prod/writer-attempts/v1/e-00000000000000000002/claim.json";
const BUDGET: Option<(u64, u64)> = Some((8, 1 << 20));
const DISPOSABLE: Option<WriterProfile> = Some(WriterProfile::DisposableV1);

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
/// private directory with plenty of injected free space.
struct Fixture {
    env: Env,
    store: AuthorityStore,
    counted: Arc<Counted>,
    _parent: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    /// A target created for `profile` whose published HA base (archived
    /// commits 5 and 6 included when `archived`) was transferred to E=2.
    fn transferred(profile: Option<WriterProfile>, archived: bool) -> Self {
        let (env, store, claim) = setup_ha_profiled(profile);
        if archived {
            checkpoint_ha(&env, &store, &claim, 5..=6);
        }
        let observed = store.read().unwrap();
        store
            .prepare_transfer(&observed, 1, &observed.record.revision)
            .unwrap();
        Self::over(env, store)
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
        Self {
            env,
            store,
            counted,
            _parent: parent,
            root,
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
        }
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

/// Opens the prepared attempt's database, as the binary does next, and
/// enrolls it.
fn enroll(authority: WriterAuthority) -> Result<Service, String> {
    let (database, _) = authority.image_paths().expect("a prepared image");
    Service::try_new(crate::Database::open(&database).unwrap())
        .unwrap()
        .with_serve_mode(ServeMode::Writer)
        .unwrap()
        .with_writer_authority(authority)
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
        (image::check_space(Path::new("."), u64::MAX).unwrap_err(), 507),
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

/// Decision 16a: a full volume reported by the download or the replay is
/// `writer_image_space_insufficient`; any other error is unchanged.
#[cfg(any(unix, windows))]
#[test]
fn a_full_volume_is_space_insufficient() {
    #[cfg(unix)]
    let codes = [libc::ENOSPC, libc::EDQUOT];
    #[cfg(windows)]
    let codes = [112, 39];
    for code in codes {
        let error = format!(
            "cloud_store_failed: the cloud store refused the request (local write failed: {})",
            std::io::Error::from_raw_os_error(code)
        );
        let mapped = image::full_volume(error.clone());
        refused(&mapped, "writer_image_space_insufficient");
        assert!(mapped.ends_with(&error), "{mapped}");
    }
    let replay = format!(
        "writer_authority_base_mismatch: the archived segments do not extend the baseline: {}",
        crate::Error::from(std::io::Error::from(std::io::ErrorKind::StorageFull))
    );
    refused(
        &image::full_volume(replay),
        "writer_image_space_insufficient",
    );
    let denied = format!(
        "writer_authority_unavailable: cannot install the archived base: {}",
        std::io::Error::from(std::io::ErrorKind::PermissionDenied)
    );
    for other in [
        "cloud_store_failed: the cloud store refused the request (injected refusal)",
        denied.as_str(),
    ] {
        assert_eq!(image::full_volume(other.to_owned()), other);
    }
    let full = image::io_refusal(
        "install the restored database",
        std::io::Error::from(std::io::ErrorKind::StorageFull),
    );
    refused(&full, "writer_image_space_insufficient");
}

#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
mod flow {
    use std::time::Duration;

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
        assert_eq!(
            layout,
            [
                fp.clone(),
                epoch.clone(),
                format!("{epoch}/a-{nonce}"),
                format!("{epoch}/a-{nonce}/database.vlite"),
                format!("{epoch}/a-{nonce}/download"),
                format!("{epoch}/a-{nonce}/image.json"),
                format!("{epoch}/intents"),
                format!("{epoch}/intents/a-{nonce}.json"),
            ]
        );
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
    }

    /// Sections 3 and 9 and CR-S5-S2a: what the one observation refuses
    /// registers no attempt, reads no set and writes nothing.
    #[test]
    fn refusals_of_the_observation_register_nothing_and_write_nothing() {
        let check = |fixture: &Fixture, code: &str| {
            let set = format!("{PREFIX}sets/{}/record.json", fixture.env.set_id);
            fixture.env.meta.hook(Op::Get, &set, || {
                panic!("a refused writer read the base set")
            });
            let before = fixture.env.meta.raw(AUTHORITY);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, code);
            assert!(fixture.root.is_dir(), "{code}");
            assert!(tree(&fixture.root).is_empty(), "{code}");
            assert_eq!(fixture.env.meta.raw(AUTHORITY), before, "{code}");
            assert_eq!((fixture.gets(), fixture.puts()), (1, 0), "{code}");
            assert!(authority.image_paths().is_none());
        };
        // Fresh install: E=1 with no base, so there is nothing to restore,
        // and a disposable writer never creates a database.
        let env = setup();
        let (objects, prefix) = env.sets.coordination();
        let store = AuthorityStore::new(objects, prefix);
        store
            .create_profiled("installation", "scope", "0123456789abcdef", DISPOSABLE)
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

    /// Section 8 and decision 24: capacity admission precedes the attempt.
    /// The free space at the root must cover the exact base's planned peak,
    /// its archived segments included, and unmeasurable free space fails
    /// closed. A refusal is 507 from the one observation, before any intent,
    /// payload read, pin or authority write: nothing is registered, so
    /// nothing is quarantined.
    #[test]
    fn space_refusals_precede_the_attempt_and_any_payload_or_pin() {
        let needed = |fixture: &Fixture| {
            let base = fixture.record().base.unwrap();
            let plan = fixture.env.sets.restore_plan(&base).unwrap();
            assert!(plan.segments > 0, "an archived base");
            restore_space_needed(plan.database + plan.segments, plan.bundle)
        };
        for (byte, short) in [(0x71, true), (0x72, false)] {
            let fixture = Fixture::transferred(DISPOSABLE, true);
            let needed = needed(&fixture);
            image::inject_free_bytes(&fixture.root, short.then(|| needed - 1));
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
            image::queue_nonce([byte; 16]);
            let mut authority = fixture.authority(BUDGET);
            let error = authority.prepare_image(&fixture.root).unwrap_err();
            refused(&error, "writer_image_space_insufficient");
            assert!(tree(&fixture.root).is_empty(), "{error}");
            assert_eq!(
                (fixture.gets(), fixture.puts(), fixture.env.pins()),
                (1, 0, 0)
            );
            assert!(authority.image_paths().is_none());
        }
        // Exactly the planned peak fits.
        let fixture = Fixture::transferred(DISPOSABLE, true);
        let needed = needed(&fixture);
        image::inject_free_bytes(&fixture.root, Some(needed));
        image::queue_nonce([0x74; 16]);
        let mut authority = fixture.authority(BUDGET);
        authority.prepare_image(&fixture.root).unwrap();
        enroll(authority).unwrap();
    }

    /// A data store whose downloads fail as a full local volume does.
    struct FullVolume(Arc<Memory>);

    impl ObjectStore for FullVolume {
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

    /// Decision 16a: a volume that fills during the download is 507 and
    /// quarantines the attempt; the pin is still released.
    #[test]
    fn a_volume_that_fills_during_the_restore_quarantines_the_attempt() {
        let fixture = Fixture::transferred(DISPOSABLE, false);
        let mut authority = fixture.authority(BUDGET);
        let (meta, _) = fixture.env.sets.coordination();
        authority.sets = Sets::new(
            meta,
            Arc::new(FullVolume(fixture.env.data.clone())),
            false,
            PREFIX.into(),
        );
        image::queue_nonce([0x81; 16]);
        let error = authority.prepare_image(&fixture.root).unwrap_err();
        refused(&error, "writer_image_space_insufficient");
        assert!(
            error.contains("the volume filled during the restore"),
            "{error}"
        );
        quarantined(
            &fixture.attempt(&hex(0x81)),
            "writer_image_space_insufficient",
            "intent",
        );
        assert_eq!((fixture.env.pins(), fixture.puts()), (0, 0));
    }

    /// Decision 22: a real `StorageFull` on a download or a replay write is
    /// 507 through the ordinary mapping and quarantines the attempt at its
    /// last durable stage, `intent`; the pin is still released.
    #[test]
    fn storage_full_on_a_download_or_replay_write_quarantines_at_intent() {
        for (byte, phase) in [(0xd1, Phase::DownloadWrite), (0xd2, Phase::ReplayWrite)] {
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
            match case {
                "rival" => meta.set_raw(CLAIM, b"{\"rival\":true}"),
                "lost" => meta.fault(Op::Put, "claim.json", Fault::Before, 0, 1),
                "refused" => meta.fault(Op::Put, "claim.json", Fault::Refuse, 0, 1),
                "unreadable" => {
                    meta.fault(Op::Put, "claim.json", Fault::After, 0, 1);
                    meta.fault(Op::Get, "claim.json", Fault::Refuse, 0, 1);
                }
                "overwritten" => {
                    let store = meta.clone();
                    meta.hook(Op::Get, "claim.json", move || {
                        store.set_raw(CLAIM, b"{\"other\":true}");
                    });
                }
                _ => meta.fault(Op::Put, "claim.json", Fault::After, 0, 1),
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
}
