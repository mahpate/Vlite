use super::bootstrap::{Publish, PublishReceipt, publish_encrypted, seed_publish};
use super::*;
use crate::server::{
    authority::{AuthorityError, AuthorityStore, HeadRef, Phase, WriterProfile},
    cloud_backup::{
        self as cloud, Sets,
        fake::{Fault, Memory, Op},
    },
    tenant_provisioning::guard::Guards,
};
use std::sync::Arc;

const ID: &str = "0123456789abcdef0123456789abcdef";
const PREFIX: &str = "seed/";
const KEY: &str = "seed/authority.json";

pub(super) struct Env {
    pub(super) dir: tempfile::TempDir,
    pub(super) meta: Arc<Memory>,
    pub(super) data: Arc<Memory>,
    authority: AuthorityStore,
    sets: Sets,
    guards: Guards,
    config: SeedConfig,
    policy: cloud::PolicyCapture,
}

impl Env {
    pub(super) fn new() -> Self {
        let meta = Arc::new(Memory::default());
        let data = Arc::new(Memory::default());
        Self {
            dir: tempfile::tempdir().unwrap(),
            authority: AuthorityStore::new(meta.clone(), PREFIX.into()),
            sets: Sets::new(meta.clone(), data.clone(), false, PREFIX.into()),
            guards: Guards::new(meta.clone(), PREFIX),
            meta,
            data,
            config: SeedConfig::new(3, Encryption::None, br#"{"mode":"empty"}"#).unwrap(),
            policy: cloud::fake::policy_capture(),
        }
    }

    pub(super) fn input(&self) -> Publish<'_> {
        Publish {
            authority: &self.authority,
            sets: &self.sets,
            guards: &self.guards,
            policy: &self.policy,
            installation: "installation",
            scope: "scope",
            staging: self.dir.path(),
            seed_id: ID,
            config: &self.config,
        }
    }

    fn run(&self) -> Result<PublishReceipt, ApiError> {
        seed_publish(&self.input())
    }

    fn seed(&self) -> SeedReceipt {
        seed(self.dir.path(), ID, &self.config, None).unwrap()
    }

    fn record(&self) -> crate::server::authority::Observed {
        let receipt = self.seed();
        self.authority
            .create_profiled(
                "installation",
                "scope",
                &cloud::lineage_hex(receipt.lineage),
                Some(WriterProfile::DisposableV1),
            )
            .unwrap()
    }

    fn receipt_path(&self) -> PathBuf {
        self.dir
            .path()
            .join(format!("{ID}.seed-publish-receipt.json"))
    }

    fn refuse(&self, code: &str) {
        assert_eq!(self.run().unwrap_err().code, code);
    }
}

#[test]
fn happy_path_binds_seed_identity_head_and_create_only_receipt() {
    let env = Env::new();
    let receipt = env.run().unwrap();
    let seed = env.seed();
    let observed = env.authority.read().unwrap();
    assert_eq!(observed.record.lineage, cloud::lineage_hex(seed.lineage));
    assert_eq!(
        observed.record.writer_profile,
        Some(WriterProfile::DisposableV1)
    );
    assert_eq!(observed.record.phase, Phase::Serving);
    assert_eq!(observed.record.epoch, 1);
    assert!(observed.record.base.is_none());
    assert_eq!(observed.record.head.as_ref(), Some(&receipt.head));
    assert_eq!(observed.record.writer_id.as_ref(), Some(&receipt.writer_id));
    assert_eq!(receipt.epoch, 1);
    assert_eq!(receipt.schema, "vlite.tenant-seed-publish-receipt/1");
    let seed_bytes = std::fs::read(env.dir.path().join(format!("{ID}.seed-receipt.json"))).unwrap();
    assert_eq!(receipt.seed_receipt_digest, sha256_hex(&seed_bytes));
    let on_disk: PublishReceipt =
        serde_json::from_slice(&std::fs::read(env.receipt_path()).unwrap()).unwrap();
    assert_eq!(on_disk, receipt);
    let (_, _, ha) = env
        .sets
        .resolve_ha_baseline(&env.authority)
        .unwrap()
        .unwrap();
    assert_eq!(ha.authority.writer_id, receipt.writer_id);
    assert_eq!(ha.authority.epoch, 1);
    assert_eq!(ha.authority.scope_id, "scope");
    assert_eq!(ha.manifest.database.live_records, 0);
    assert_eq!(ha.manifest.database.format_version, 5);
    assert_eq!(ha.manifest.database.dimensions, 3);
    assert_eq!(
        ha.manifest
            .objects
            .iter()
            .find(|o| o.role == cloud::ROLE_DATABASE)
            .unwrap()
            .sha256,
        seed.database_digest
    );
    let bundle_object = ha
        .manifest
        .objects
        .iter()
        .find(|o| o.role == cloud::ROLE_BUNDLE)
        .unwrap();
    let bundle_bytes = env
        .data
        .raw(&format!(
            "{PREFIX}sets/{}/objects/{}",
            receipt.head.set_id, bundle_object.sha256
        ))
        .unwrap();
    let bundle: crate::server::recovery_bundle::Bundle =
        serde_json::from_slice(&bundle_bytes).unwrap();
    assert_eq!(bundle.database_sha256, seed.database_digest);
    assert_eq!(bundle.policy, env.policy);
    assert!(bundle.memory_bindings.is_none());
    crate::server::recovery_bundle::certify(&bundle.config).unwrap();
    let empty = crate::server::recovery_bundle::capture(
        &crate::server::admin::AdminState::default(),
        &crate::server::webhooks::Dispatcher::default(),
        0,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(bundle.config).unwrap(),
        serde_json::to_value(empty).unwrap()
    );
    assert!(
        env.meta
            .names()
            .iter()
            .all(|n| !n.contains("control-state"))
    );
}

#[test]
fn crash_during_seed_never_creates_authority() {
    let env = Env::new();
    std::fs::write(env.dir.path().join(format!("{ID}.vlite")), b"partial").unwrap();
    env.refuse("seed_artifact_unverified");
    assert!(matches!(env.authority.read(), Err(AuthorityError::Missing)));
    assert!(env.meta.names().is_empty());
}

#[test]
fn crash_after_seed_or_record_resumes() {
    for existing_record in [false, true] {
        let env = Env::new();
        if existing_record {
            env.record();
        } else {
            env.seed();
        }
        assert_eq!(env.run().unwrap().epoch, 1);
    }
}

#[test]
fn crash_after_claim_requires_headless_transfer_then_resumes_at_next_epoch() {
    let env = Env::new();
    let prepared = env.record();
    let (_, claimed) = env.authority.claim(&prepared, 1).unwrap();
    env.refuse("seed_publish_claimed");
    assert_eq!(env.authority.read().unwrap(), claimed);
    env.authority
        .prepare_transfer(&claimed, 1, &claimed.record.revision)
        .unwrap();
    let receipt = env.run().unwrap();
    assert_eq!(receipt.epoch, 2);
    assert!(env.authority.read().unwrap().record.base.is_none());
}

#[test]
fn crash_after_head_recovers_receipt_and_successful_rerun_never_claims() {
    let env = Env::new();
    let receipt = env.run().unwrap();
    let record = env.authority.read().unwrap();
    let names = env.meta.names();
    std::fs::remove_file(env.receipt_path()).unwrap();
    env.meta.fault(Op::Put, KEY, Fault::Refuse, 0, usize::MAX);
    assert_eq!(env.run().unwrap(), receipt);
    assert_eq!(env.run().unwrap(), receipt);
    assert_eq!(env.authority.read().unwrap(), record);
    assert_eq!(env.meta.names(), names);
}

#[test]
fn recovery_refuses_changes_during_manifest_readback() {
    for change in ["receipt", "reserialized", "transfer", "rewrite"] {
        let env = Env::new();
        let receipt = env.run().unwrap();
        std::fs::remove_file(env.receipt_path()).unwrap();
        let key = format!("{PREFIX}sets/{}/manifest.json", receipt.head.set_id);
        let seed_path = paths(env.dir.path(), ID).unwrap().1;
        let meta = env.meta.clone();
        env.data.hook(Op::Get, &key, move || match change {
            "receipt" => std::fs::write(seed_path, b"partial").unwrap(),
            "reserialized" => {
                let mut bytes = std::fs::read(&seed_path).unwrap();
                bytes.push(b' ');
                std::fs::write(seed_path, bytes).unwrap();
            }
            "transfer" => {
                let authority = AuthorityStore::new(meta, PREFIX.into());
                let current = authority.read().unwrap();
                authority
                    .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                    .unwrap();
            }
            _ => meta.set_raw(KEY, &meta.raw(KEY).unwrap()),
        });
        env.refuse("seed_publish_receipt_mismatch");
        assert!(!env.receipt_path().exists(), "{change}");
    }
}

#[test]
fn foreign_identity_lineage_and_legacy_marker_are_refused() {
    for field in ["installation_id", "scope_id", "lineage", "writer_profile"] {
        let env = Env::new();
        let mut observed = env.record();
        match field {
            "installation_id" => observed.record.installation_id = "other".into(),
            "scope_id" => observed.record.scope_id = "other".into(),
            "lineage" => observed.record.lineage = "fedcba9876543210".into(),
            _ => observed.record.writer_profile = None,
        }
        let bytes = serde_json::to_vec(&observed.record).unwrap();
        env.meta.set_raw(KEY, &bytes);
        env.refuse("authority_identity_mismatch");
        assert_eq!(env.meta.raw(KEY).unwrap(), bytes);
    }
}

fn head(epoch: u64) -> HeadRef {
    HeadRef {
        epoch,
        set_id: "20261118T000000Z-0123456789abcdef".into(),
        manifest_sha256: "a".repeat(64),
        index_sha256: None,
        sequence: 0,
        chain_sha256: "b".repeat(64),
    }
}

#[test]
fn base_is_never_bootstrapped_even_without_a_writer() {
    let env = Env::new();
    let mut observed = env.record();
    observed.record.epoch = 2;
    observed.record.base = Some(head(1));
    env.meta
        .set_raw(KEY, &serde_json::to_vec(&observed.record).unwrap());
    env.refuse("seed_publish_base_present");
    assert!(env.authority.read().unwrap().record.writer_id.is_none());
}

#[test]
fn guard_is_checked_before_claim_and_enabled_guard_is_not_modified() {
    let env = Env::new();
    let tenant = "00112233445566778899aabbccddeeff";
    env.guards.hold(tenant, ID).unwrap();
    env.refuse("lifecycle_write_disabled");
    assert!(env.authority.read().unwrap().record.writer_id.is_none());
    env.guards.enable_writes(tenant, ID).unwrap();
    let guard = env.guards.current().unwrap();
    env.run().unwrap();
    assert_eq!(env.guards.current().unwrap(), guard);
}

#[test]
fn encrypted_configuration_refuses_before_any_write() {
    let mut env = Env::new();
    env.config = SeedConfig::new(
        3,
        Encryption::SecretReference("seed-key".into()),
        br#"{"mode":"empty"}"#,
    )
    .unwrap();
    env.refuse("seed_configuration_unsupported");
    assert_eq!(std::fs::read_dir(env.dir.path()).unwrap().count(), 0);
    assert!(env.meta.names().is_empty());
    assert!(env.data.names().is_empty());
}

struct KeySource(&'static str, u8);

impl SeedKeySource for KeySource {
    fn resolve(&self, version: &str) -> Result<Option<ResolvedSeedKey>, ApiError> {
        assert_eq!(version, "seed-v1");
        match self.0 {
            "absent" => Ok(None),
            "outage" => Err(internal("private source error")),
            version => Ok(Some(ResolvedSeedKey {
                secret_version: version.into(),
                key: EncryptionKey::from_bytes([self.1; 32]),
            })),
        }
    }
}

const ORIGINAL: KeySource = KeySource("seed-v1", 7);

fn encrypted_seed() -> (Env, SeedReceipt) {
    let mut env = Env::new();
    env.config = SeedConfig::new(
        3,
        Encryption::SecretReference("seed-v1".into()),
        br#"{"mode":"empty"}"#,
    )
    .unwrap();
    let key = resolve_key(&env.config, &ORIGINAL).unwrap();
    let receipt = seed(env.dir.path(), ID, &env.config, key.as_ref()).unwrap();
    (env, receipt)
}

#[test]
fn encrypted_publication_requires_the_original_version_receipt_and_existing_ciphertext() {
    let plain = Env::new();
    let error = publish_encrypted(&plain.input(), &plain.seed(), &ORIGINAL).unwrap_err();
    assert_eq!(error.code, "seed_configuration_unsupported");
    for (source, code) in [
        (KeySource("absent", 0), "seed_key_unavailable"),
        (KeySource("outage", 0), "seed_key_unavailable"),
        (KeySource("seed-v2", 7), "seed_key_unavailable"),
        (KeySource("seed-v1", 8), "seed_artifact_unverified"),
    ] {
        let (env, receipt) = encrypted_seed();
        let error = publish_encrypted(&env.input(), &receipt, &source).unwrap_err();
        assert_eq!(error.code, code);
        assert!(!error.message.contains("private source error"));
        assert!(env.meta.names().is_empty() && env.data.names().is_empty());
        assert!(!env.receipt_path().exists());
    }
    for change in ["missing", "torn", "different", "oversized"] {
        let (env, mut receipt) = encrypted_seed();
        let (database, path) = paths(env.dir.path(), ID).unwrap();
        match change {
            "missing" => std::fs::remove_file(&database).unwrap(),
            "torn" => std::fs::write(&path, b"{").unwrap(),
            "different" => receipt.database_digest = "0".repeat(64),
            _ => std::fs::write(&database, vec![0; MAX_BYTES as usize + 1]).unwrap(),
        }
        let before = (std::fs::read(&database).ok(), std::fs::read(&path).unwrap());
        let error = publish_encrypted(&env.input(), &receipt, &ORIGINAL).unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(
            before,
            (std::fs::read(database).ok(), std::fs::read(path).unwrap())
        );
        assert!(env.meta.names().is_empty() && env.data.names().is_empty());
        assert!(!env.receipt_path().exists());
    }
}

#[test]
fn encrypted_seed_replays_then_transfers_to_an_empty_capacity_checked_directory() {
    use crate::server::{
        cloud_backup::{FREE_BYTES, PinKind, work::RestorePermit},
        image_quarantine::{Peak, Reservation},
        writer_fence::attempt::AttemptNonce,
    };
    let (env, seed) = encrypted_seed();
    let publish = || publish_encrypted(&env.input(), &seed, &ORIGINAL);
    let receipt = publish().unwrap();
    let observed = env.authority.read().unwrap();
    assert_eq!(observed.record.head.as_ref(), Some(&receipt.head));
    assert_eq!(receipt.head.chain_sha256, seed.database_digest);
    let key = resolve_key(&env.config, &ORIGINAL).unwrap().unwrap();
    let (path, seed_path) = paths(env.dir.path(), ID).unwrap();
    assert_eq!(
        receipt.seed_receipt_digest,
        sha256_hex(&std::fs::read(seed_path).unwrap())
    );
    let (_, _, ha) = env
        .sets
        .resolve_ha_baseline(&env.authority)
        .unwrap()
        .unwrap();
    assert_eq!(ha.schema, cloud::HA_ENCRYPTED_MANIFEST_SCHEMA);
    assert!(ha.manifest.encrypted);
    assert_eq!(
        ha.manifest.database.header_sha256,
        Some(cloud::encrypted_header_sha256(&path, &key).unwrap())
    );
    let names = (env.meta.names(), env.data.names());
    std::fs::remove_file(env.receipt_path()).unwrap();
    assert_eq!(publish().unwrap(), receipt);
    assert_eq!(publish().unwrap(), receipt);
    assert_eq!(env.authority.read().unwrap(), observed);
    assert_eq!((env.meta.names(), env.data.names()), names);
    for store in [&env.data, &env.meta] {
        for name in store.names() {
            let bytes = store.raw(&name).unwrap();
            assert!(!bytes.windows(32).any(|w| w == [7; 32]));
            assert!(!String::from_utf8_lossy(&bytes).contains(&"07".repeat(32)));
        }
    }

    env.guards.check_transfer().unwrap();
    let next = env
        .authority
        .prepare_transfer(&observed, 1, &observed.record.revision)
        .unwrap();
    let base = next.record.base.as_ref().unwrap();
    assert_eq!(base, &receipt.head);
    assert_eq!(publish().unwrap_err().code, "seed_publish_base_present");
    let plan = env.sets.restore_plan_with_key(base, Some(&key)).unwrap();
    let pin = env
        .sets
        .pin(&base.set_id, "seed restore", PinKind::Operation, 1)
        .unwrap();
    let dest = tempfile::tempdir().unwrap();
    let permit = RestorePermit::new(
        AttemptNonce::new([9; 16]),
        next.record.epoch,
        base.clone(),
        plan,
        Reservation {
            id: "seed-restore".into(),
            sample_revision: 1,
            peak: Peak {
                additional_bytes: plan.needed(),
                inodes: 2,
            },
        },
        dest.path().to_path_buf(),
    )
    .unwrap();
    let previous = FREE_BYTES.with(|bytes| bytes.replace(Some(Some(plan.needed()))));
    let result = env.sets.restore_permitted(permit, &pin.id, Some(&key));
    FREE_BYTES.with(|bytes| bytes.set(previous));
    env.sets.release(&base.set_id, &pin.id, 2).unwrap();
    let (fetched, replayed) = result.unwrap();
    assert!(replayed.is_none());
    assert_eq!(
        std::fs::read(&fetched.database).unwrap(),
        std::fs::read(path).unwrap()
    );
    assert!(Database::open_read_only(&fetched.database).is_err());
    let db = Database::open_read_only_encrypted(&fetched.database, &key).unwrap();
    assert_eq!(db.lineage(), Some(seed.lineage));
    assert!(db.is_empty());
    assert_eq!(env.authority.read().unwrap(), next);
}

#[test]
fn encrypted_recovery_rejects_profile_header_owner_or_staged_database_changes() {
    for change in [
        "header",
        "plaintext",
        "length",
        "owner",
        "rewrite",
        "database",
    ] {
        let (env, seed) = encrypted_seed();
        let publish = || publish_encrypted(&env.input(), &seed, &ORIGINAL);
        let receipt = publish().unwrap();
        std::fs::remove_file(env.receipt_path()).unwrap();
        if matches!(change, "header" | "plaintext" | "length") {
            rewrite_manifest(&env, change);
        } else {
            let manifest = format!("{PREFIX}sets/{}/manifest.json", receipt.head.set_id);
            let meta = env.meta.clone();
            let path = paths(env.dir.path(), ID).unwrap().0;
            env.data.hook(Op::Get, &manifest, move || {
                if change == "database" {
                    let mut bytes = std::fs::read(&path).unwrap();
                    bytes.push(0);
                    std::fs::write(path, bytes).unwrap();
                } else {
                    let name = format!("{PREFIX}owner.json");
                    let bytes = meta.raw(&name).unwrap();
                    if change == "rewrite" {
                        meta.set_raw(&name, &bytes);
                    } else {
                        let mut owner: Value = serde_json::from_slice(&bytes).unwrap();
                        owner["installation_id"] = json!("different");
                        meta.set_raw(&name, &serde_json::to_vec(&owner).unwrap());
                    }
                }
            });
        }
        let before = env.authority.read().unwrap();
        assert_eq!(
            publish().unwrap_err().code,
            "seed_publish_receipt_mismatch",
            "{change}"
        );
        assert_eq!(env.authority.read().unwrap(), before);
        assert!(!env.receipt_path().exists());
    }
}

#[test]
fn encrypted_recovery_requires_both_archived_objects_without_repairing_them() {
    let (env, seed) = encrypted_seed();
    let publish = || publish_encrypted(&env.input(), &seed, &ORIGINAL);
    let receipt = publish().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let (before, _, ha) = env
        .sets
        .resolve_ha_baseline(&env.authority)
        .unwrap()
        .unwrap();
    for entry in ha.manifest.objects {
        let name = format!(
            "{PREFIX}sets/{}/objects/{}",
            receipt.head.set_id, entry.sha256
        );
        let original = env.data.raw(&name).unwrap();
        env.data.remove(&name);
        assert_eq!(publish().unwrap_err().code, "seed_publish_receipt_mismatch");
        assert!(env.data.raw(&name).is_none());
        let mut damaged = original.clone();
        damaged[0] ^= 1;
        env.data.set_raw(&name, &damaged);
        assert_eq!(publish().unwrap_err().code, "seed_publish_receipt_mismatch");
        assert_eq!(env.data.raw(&name).unwrap(), damaged);
        env.data.set_raw(&name, &original);
        env.data.fault(Op::Get, &name, Fault::Before, 0, 1);
        assert_eq!(
            publish().unwrap_err().status,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert!(!env.receipt_path().exists());
        assert_eq!(env.authority.read().unwrap(), before);
    }
    assert_eq!(publish().unwrap(), receipt);
}

#[test]
fn encrypted_publication_rechecks_ownership_and_guard_before_advancing_the_head() {
    for change in ["owner", "guard", "approval"] {
        let (env, seed) = encrypted_seed();
        let meta = env.meta.clone();
        env.data
            .hook(Op::Put, "/manifest.json", move || match change {
                "guard" => {
                    Guards::new(meta, PREFIX).hold(&"1".repeat(32), ID).unwrap();
                }
                "approval" => meta.set_raw("seed/seed-origins/v1/prior", b"preserve"),
                _ => meta.set_raw("seed/owner.json", &meta.raw("seed/owner.json").unwrap()),
            });
        let error = publish_encrypted(&env.input(), &seed, &ORIGINAL).unwrap_err();
        assert_eq!(
            error.code,
            if change == "guard" {
                "lifecycle_write_disabled"
            } else {
                "seed_publish_receipt_mismatch"
            }
        );
        assert!(env.authority.read().unwrap().record.head.is_none());
        assert!(!env.receipt_path().exists());
    }
}

#[test]
fn encrypted_replay_never_recreates_missing_authority_or_ownership() {
    for missing in [KEY, "seed/owner.json"] {
        let (env, seed) = encrypted_seed();
        let publish = || publish_encrypted(&env.input(), &seed, &ORIGINAL);
        publish().unwrap();
        std::fs::remove_file(env.receipt_path()).unwrap();
        env.meta.remove(missing);
        let before = (env.meta.names(), env.data.names());
        assert_eq!(publish().unwrap_err().code, "seed_publish_receipt_mismatch");
        assert_eq!((env.meta.names(), env.data.names()), before);
        assert!(!env.receipt_path().exists());
    }
}

#[test]
fn encrypted_seed_never_claims_a_write_enabled_successor_slot() {
    for during_upload in [false, true] {
        let (env, seed) = encrypted_seed();
        let meta = env.meta.clone();
        let reserve = move || {
            let guards = Guards::new(meta, PREFIX);
            let tenant = "a".repeat(32);
            let operation = "b".repeat(32);
            guards.hold(&tenant, &operation).unwrap();
            guards.enable_writes(&tenant, &operation).unwrap();
        };
        if during_upload {
            env.data.hook(Op::Put, "/manifest.json", reserve);
        } else {
            reserve();
        }
        let result = publish_encrypted(&env.input(), &seed, &ORIGINAL);
        assert_eq!(result.unwrap_err().code, "lifecycle_reserved");
        if during_upload {
            assert!(env.authority.read().unwrap().record.head.is_none());
        } else {
            assert!(matches!(env.authority.read(), Err(AuthorityError::Missing)));
            assert!(env.data.names().is_empty());
        }
        assert!(!env.receipt_path().exists());
    }
}

/// DD-009 decision 23: each later guard check refuses a hold, and a
/// write-enabled successor slot, that lands after the first check.
#[test]
fn encrypted_seed_rechecks_the_guard_before_creation_claim_and_receipt() {
    for stage in ["create", "claim", "receipt"] {
        for (enable, code) in [
            (false, "lifecycle_write_disabled"),
            (true, "lifecycle_reserved"),
        ] {
            let (env, seed) = encrypted_seed();
            let publish = || publish_encrypted(&env.input(), &seed, &ORIGINAL);
            let mut head = None;
            let (store, op, name) = match stage {
                "create" => (&env.meta, Op::Get, "seed/owner.json".to_owned()),
                "claim" => (&env.meta, Op::Put, KEY.to_owned()),
                _ => {
                    let receipt = publish().unwrap();
                    std::fs::remove_file(env.receipt_path()).unwrap();
                    let manifest = format!("{PREFIX}sets/{}/manifest.json", receipt.head.set_id);
                    head = Some(receipt.head);
                    (&env.data, Op::Get, manifest)
                }
            };
            let meta = env.meta.clone();
            store.hook(op, &name, move || {
                let guards = Guards::new(meta, PREFIX);
                let (tenant, operation) = ("a".repeat(32), "b".repeat(32));
                guards.hold(&tenant, &operation).unwrap();
                if enable {
                    guards.enable_writes(&tenant, &operation).unwrap();
                }
            });
            let Err(error) = publish() else {
                panic!("{stage}: {code}")
            };
            assert_eq!(error.code, code, "{stage}");
            match stage {
                "create" => assert!(matches!(env.authority.read(), Err(AuthorityError::Missing))),
                "claim" => assert!(env.authority.read().unwrap().record.writer_id.is_none()),
                _ => assert_eq!(env.authority.read().unwrap().record.head, head),
            }
            if head.is_none() {
                assert!(env.data.names().is_empty(), "{stage}");
            }
            assert!(!env.receipt_path().exists());
        }
    }
}

#[test]
fn encrypted_seed_observes_the_guard_before_resolving_its_key() {
    for (enable, code) in [
        (false, "lifecycle_write_disabled"),
        (true, "lifecycle_reserved"),
    ] {
        let (env, seed) = encrypted_seed();
        let (tenant, operation) = ("a".repeat(32), "b".repeat(32));
        env.guards.hold(&tenant, &operation).unwrap();
        if enable {
            env.guards.enable_writes(&tenant, &operation).unwrap();
        }
        let outage = KeySource("outage", 0);
        let error = publish_encrypted(&env.input(), &seed, &outage).unwrap_err();
        assert_eq!(error.code, code);
        assert!(matches!(env.authority.read(), Err(AuthorityError::Missing)));
        assert!(env.data.names().is_empty());
    }
}

#[test]
fn encrypted_seed_admits_a_released_guard_and_fails_closed_on_an_unusable_one() {
    let name = "seed/lifecycle-guard.json";
    for (case, code) in [
        ("released", None),
        ("invalid", Some("lifecycle_guard_invalid")),
        ("unreadable", Some("lifecycle_guard_unavailable")),
    ] {
        let (env, seed) = encrypted_seed();
        match case {
            "released" => {
                let (tenant, operation) = ("a".repeat(32), "b".repeat(32));
                env.guards.hold(&tenant, &operation).unwrap();
                env.guards.enable_writes(&tenant, &operation).unwrap();
                env.guards.release(&tenant, &operation).unwrap();
            }
            "invalid" => env.meta.set_raw(name, b"{}"),
            _ => env.meta.fault(Op::Get, name, Fault::Refuse, 0, 1),
        }
        let result = publish_encrypted(&env.input(), &seed, &ORIGINAL);
        let Some(code) = code else {
            assert_eq!(result.unwrap().epoch, 1);
            continue;
        };
        let error = result.unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (StatusCode::SERVICE_UNAVAILABLE, code)
        );
        assert!(matches!(env.authority.read(), Err(AuthorityError::Missing)));
        assert!(env.data.names().is_empty());
        assert!(!env.receipt_path().exists());
    }
}

#[test]
fn encrypted_publication_obeys_the_authority_guard_and_excludes_approved_origins() {
    use super::no_readers_authorization::{
        AbsentSeedApproval, AuthorizationError, Code, approved_publish,
    };
    let (env, seed) = encrypted_seed();
    let approval = AbsentSeedApproval::new("1".repeat(32), "absent-v1").unwrap();
    assert_eq!(
        approved_publish(&env.input(), &approval, b"{}").unwrap_err(),
        AuthorizationError::Refused(Code::Configuration)
    );
    assert!(env.meta.names().is_empty() && env.data.names().is_empty());
    let other = Env::new();
    let input = Publish {
        guards: &other.guards,
        ..env.input()
    };
    env.guards.hold(&"1".repeat(32), ID).unwrap();
    let error = publish_encrypted(&input, &seed, &ORIGINAL).unwrap_err();
    assert_eq!(error.code, "lifecycle_write_disabled");
    assert!(matches!(env.authority.read(), Err(AuthorityError::Missing)));
    assert!(env.data.names().is_empty());
    let input = Publish {
        sets: &other.sets,
        ..env.input()
    };
    let error = publish_encrypted(&input, &seed, &ORIGINAL).unwrap_err();
    assert_eq!(error.code, "seed_publish_receipt_mismatch");
    assert!(other.meta.names().is_empty() && other.data.names().is_empty());
    env.meta.set_raw("seed/seed-origins/v1/prior", b"preserve");
    let error = publish_encrypted(&env.input(), &seed, &ORIGINAL).unwrap_err();
    assert_eq!(error.code, "seed_publish_receipt_mismatch");
    assert!(!env.receipt_path().exists());
}

#[test]
fn existing_torn_or_mismatched_publish_receipt_is_preserved_and_refused() {
    for bytes in [b"partial".to_vec(), b"{}".to_vec()] {
        let env = Env::new();
        env.run().unwrap();
        std::fs::write(env.receipt_path(), &bytes).unwrap();
        env.refuse("seed_publish_receipt_mismatch");
        assert_eq!(std::fs::read(env.receipt_path()).unwrap(), bytes);
    }
}

#[test]
fn upload_digest_is_rechecked_against_verified_seed_before_publication() {
    let env = Env::new();
    let receipt = env.seed();
    let path = env.dir.path().join(format!("{ID}.vlite"));
    env.meta.hook(Op::Put, KEY, move || {
        let mut db = Database::open(path).unwrap();
        db.put(1, &[1.0, 0.0, 0.0], b"changed").unwrap();
        db.delete(1).unwrap();
    });
    env.refuse("seed_artifact_unverified");
    assert_ne!(
        sha256_hex(&std::fs::read(env.dir.path().join(format!("{ID}.vlite"))).unwrap()),
        receipt.database_digest
    );
    assert!(env.authority.read().unwrap().record.head.is_none());
    assert!(env.data.names().is_empty());
    assert_eq!(receipt.operation_id, ID);
}

#[test]
fn claim_unknown_requires_exact_readback_and_other_errors_propagate() {
    for (fault, error) in [
        (Fault::After, None),
        (Fault::Before, Some("seed_publish_claimed")),
        (Fault::Refuse, Some("writer_authority_unavailable")),
    ] {
        let env = Env::new();
        env.record();
        env.meta.fault(Op::Put, KEY, fault, 0, 1);
        match error {
            Some(code) => env.refuse(code),
            None => {
                let receipt = env.run().unwrap();
                assert_eq!(
                    env.authority.read().unwrap().record.writer_id,
                    Some(receipt.writer_id)
                );
            }
        }
    }
}

fn rewrite_manifest(env: &Env, field: &str) {
    let mut observed = env.authority.read().unwrap();
    let head = observed.record.head.as_mut().unwrap();
    let manifest_key = format!("{PREFIX}sets/{}/manifest.json", head.set_id);
    let record_key = format!("{PREFIX}sets/{}/record.json", head.set_id);
    let mut ha: cloud::HaManifest =
        serde_json::from_slice(&env.data.raw(&manifest_key).unwrap()).unwrap();
    match field {
        "writer" => ha.authority.writer_id = "f".repeat(32),
        "epoch" => ha.authority.epoch += 1,
        "lineage" => {
            ha.authority.lineage = "fedcba9876543210".into();
            ha.manifest.source_lineage = Some(ha.authority.lineage.clone());
        }
        "scope" => ha.authority.scope_id = "another-scope".into(),
        "format" => ha.manifest.database.format_version = 4,
        "dimensions" => ha.manifest.database.dimensions += 1,
        "records" => ha.manifest.database.live_records = 1,
        "header" => ha.manifest.database.header_sha256 = Some("a".repeat(64)),
        "length" => {
            ha.manifest
                .objects
                .iter_mut()
                .find(|o| o.role == cloud::ROLE_DATABASE)
                .unwrap()
                .bytes += 1;
        }
        "plaintext" => {
            ha.schema = "vlite.cloud-backup-ha-manifest/1".into();
            ha.manifest.encrypted = false;
            ha.manifest.database.header_sha256 = None;
        }
        "database" => {
            ha.manifest
                .objects
                .iter_mut()
                .find(|object| object.role == cloud::ROLE_DATABASE)
                .unwrap()
                .sha256 = "0".repeat(64)
        }
        _ => panic!("unknown test field"),
    }
    let bytes = serde_json::to_vec_pretty(&ha).unwrap();
    head.manifest_sha256 = cloud::sha_hex(&bytes);
    let mut record: cloud::Record =
        serde_json::from_slice(&env.meta.raw(&record_key).unwrap()).unwrap();
    record.manifest_sha256.clone_from(&head.manifest_sha256);
    env.data.set_raw(&manifest_key, &bytes);
    env.meta
        .set_raw(&record_key, &serde_json::to_vec_pretty(&record).unwrap());
    env.meta
        .set_raw(KEY, &serde_json::to_vec(&observed.record).unwrap());
}

fn refuses_recovery(field: &str) {
    let env = Env::new();
    env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    rewrite_manifest(&env, field);
    let before = env.authority.read().unwrap();
    env.refuse("seed_publish_receipt_mismatch");
    assert_eq!(env.authority.read().unwrap(), before);
    assert!(!env.receipt_path().exists());
}

#[test]
fn recovery_refuses_another_writer() {
    refuses_recovery("writer");
}

#[test]
fn recovery_refuses_another_epoch() {
    refuses_recovery("epoch");
}

#[test]
fn recovery_refuses_another_lineage() {
    refuses_recovery("lineage");
}

#[test]
fn recovery_refuses_foreign_scope_or_non_seed_database_summary() {
    for field in ["scope", "format", "dimensions", "records"] {
        refuses_recovery(field);
    }
}

/// Seed review B2: recovery binds the head to the seed's exact database. A
/// manifest whose database object is not the verified seed's is refused.
#[test]
fn review_b2_recovery_refuses_a_manifest_naming_another_database() {
    refuses_recovery("database");
}

/// Seed review B2: a different, fully valid empty HA baseline published
/// under the same claim after a crash lost the publication receipt keeps the
/// lineage, the format, the dimensions and zero live records, but it is not
/// the seed. Recovery refuses it: no receipt binds the seed to its head.
#[test]
fn review_b2_recovery_refuses_a_different_valid_empty_baseline() {
    let env = Env::new();
    let original = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let path = env.dir.path().join("another-baseline.vlite");
    std::fs::copy(env.dir.path().join(format!("{ID}.vlite")), &path).unwrap();
    {
        let mut db = Database::open(&path).unwrap();
        db.put(1, &[1.0, 0.0, 0.0], b"another baseline").unwrap();
        db.delete(1).unwrap();
    }
    let replaced = publish_baseline(
        &env.meta,
        &env.data,
        &path,
        &original.writer_id,
        original.epoch,
    );
    let head = replaced.record.head.as_ref().unwrap();
    assert_ne!(head, &original.head);
    assert_ne!(head.chain_sha256, env.seed().database_digest);
    env.refuse("seed_publish_receipt_mismatch");
    assert_eq!(env.authority.read().unwrap(), replaced);
    assert!(!env.receipt_path().exists());
}

/// Publishes the database at `path` as another HA baseline under the seed's
/// claim, through the ordinary protocol, as a second publisher holding that
/// claim would. Returns the authority it leaves.
fn publish_baseline(
    meta: &Arc<Memory>,
    data: &Arc<Memory>,
    path: &std::path::Path,
    writer_id: &str,
    epoch: u64,
) -> crate::server::authority::Observed {
    use crate::server::{admin, authority::Claim, recovery_bundle, webhooks};
    use cloud::{HaManifest, Manifest, Upload};
    let authority = AuthorityStore::new(meta.clone(), PREFIX.into());
    let sets = Sets::new(meta.clone(), data.clone(), false, PREFIX.into());
    let policy = cloud::fake::policy_capture();
    let database = Upload::file(cloud::ROLE_DATABASE, path.to_path_buf()).unwrap();
    let now = admin::now_ms() as u64;
    let detail = crate::maintenance::inspect_detail(path).unwrap();
    let bundle = recovery_bundle::bundle(
        recovery_bundle::capture(
            &admin::AdminState::default(),
            &webhooks::Dispatcher::default(),
            now,
        )
        .unwrap(),
        "installation",
        detail.lineage,
        &database.sha256,
        policy.clone(),
        None,
        now,
    );
    let uploads = vec![
        database,
        Upload::bytes(
            cloud::ROLE_BUNDLE,
            serde_json::to_vec_pretty(&bundle).unwrap(),
        ),
    ];
    let observed = authority.read().unwrap();
    let (_, _, previous) = sets.resolve_ha_baseline(&authority).unwrap().unwrap();
    let manifest = HaManifest {
        schema: previous.schema,
        authority: previous.authority,
        manifest: Manifest::new(
            &cloud::new_set_id(now).unwrap(),
            "installation",
            now,
            &crate::maintenance::verify(path).unwrap(),
            &detail,
            &uploads,
            policy,
        ),
    };
    let claim = Claim {
        writer_id: writer_id.into(),
        epoch,
        revision: observed.record.revision,
    };
    sets.publish_ha(&authority, &claim, &manifest, &uploads, now, &|| Ok(()))
        .unwrap();
    authority.read().unwrap()
}

/// Seed review, test gap 1: recovery's two authority reads must agree. After
/// a crash lost the publication receipt, another baseline of the same seed is
/// published under the claim between the facade's read and the resolver's.
/// Its identity and its database both match, and it is unextended, but the
/// head moved during the readback: recovery refuses and writes no receipt.
#[test]
fn review_gap_recovery_refuses_a_head_that_moved_between_its_reads() {
    let env = Env::new();
    let original = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let (meta, data) = (env.meta.clone(), env.data.clone());
    let seed = env.dir.path().join(format!("{ID}.vlite"));
    let (writer_id, epoch) = (original.writer_id.clone(), original.epoch);
    let first = env.meta.clone();
    env.meta.hook(Op::Get, KEY, move || {
        first.hook(Op::Get, KEY, move || {
            publish_baseline(&meta, &data, &seed, &writer_id, epoch);
        });
    });
    env.refuse("seed_publish_receipt_mismatch");
    let moved = env.authority.read().unwrap();
    let head = moved.record.head.as_ref().unwrap();
    assert_ne!(head.set_id, original.head.set_id);
    assert_eq!(head.chain_sha256, original.head.chain_sha256);
    assert_eq!(head.sequence, original.head.sequence);
    assert!(head.index_sha256.is_none());
    assert!(!env.receipt_path().exists());
}

/// Seed review, test gap 2: a concurrent create of the authority record is a
/// race, not a refusal. Another operator creates it just before the facade's
/// create-only write, and the facade reads the winner back. A matching record
/// is claimed and published at E=1; another scope's refuses
/// `authority_identity_mismatch` and is never claimed.
#[test]
fn review_gap_a_concurrent_create_reads_the_winner_back() {
    for scope in ["scope", "another-scope"] {
        let env = Env::new();
        let lineage = cloud::lineage_hex(env.seed().lineage);
        let meta = env.meta.clone();
        env.meta.hook(Op::Put, KEY, move || {
            AuthorityStore::new(meta, PREFIX.into())
                .create_profiled(
                    "installation",
                    scope,
                    &lineage,
                    Some(WriterProfile::DisposableV1),
                )
                .unwrap();
        });
        if scope == "scope" {
            let receipt = env.run().unwrap();
            assert_eq!(receipt.epoch, 1);
            let observed = env.authority.read().unwrap();
            assert_eq!(observed.record.writer_id, Some(receipt.writer_id));
            assert_eq!(observed.record.head, Some(receipt.head));
        } else {
            env.refuse("authority_identity_mismatch");
            let observed = env.authority.read().unwrap();
            assert_eq!(observed.record.scope_id, "another-scope");
            assert_eq!(observed.record.writer_id, None);
            assert_eq!(observed.record.head, None);
            assert!(!env.receipt_path().exists());
        }
    }
}

/// Seed review B2: recovery binds only the seed's own, unextended baseline.
/// After a crash lost the publication receipt, the claimed writer appends a
/// genuine checkpoint: the head still names the seed's manifest and database,
/// but it is no longer the head seed publication created. Recovery refuses it.
#[test]
fn review_b2_recovery_refuses_a_head_the_writer_extended() {
    use crate::server::{admin, authority::Claim, recovery_bundle, webhooks};
    let env = Env::new();
    let original = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let claim = Claim {
        writer_id: original.writer_id,
        epoch: original.epoch,
        revision: env.authority.read().unwrap().record.revision,
    };
    let archive = env.sets.open_archive_ha(&env.authority, &claim).unwrap();
    let path = env.dir.path().join("extended.vlite");
    std::fs::copy(env.dir.path().join(format!("{ID}.vlite")), &path).unwrap();
    let segment = {
        let mut db = Database::open(&path).unwrap();
        db.put(1, &[1.0, 0.0, 0.0], b"after the seed").unwrap();
        db.export_log(archive.next_base(), 64 << 20).unwrap()
    };
    let now = admin::now_ms() as u64;
    let lineage = Some(env.seed().lineage);
    let bundle = |chain: &str| -> Result<Vec<u8>, ApiError> {
        let config = recovery_bundle::capture(
            &admin::AdminState::default(),
            &webhooks::Dispatcher::default(),
            now,
        )?;
        let bundle = recovery_bundle::bundle(
            config,
            "installation",
            lineage,
            chain,
            env.policy.clone(),
            None,
            now,
        );
        Ok(serde_json::to_vec_pretty(&bundle).unwrap())
    };
    env.sets
        .append_checkpoint_ha(
            &archive,
            &segment,
            &bundle,
            now,
            &|| Ok(()),
            &env.authority,
            &claim,
        )
        .unwrap();
    let extended = env.authority.read().unwrap();
    let head = extended.record.head.as_ref().unwrap();
    assert!(head.index_sha256.is_some());
    assert_eq!(head.manifest_sha256, original.head.manifest_sha256);
    env.refuse("seed_publish_receipt_mismatch");
    assert_eq!(env.authority.read().unwrap(), extended);
    assert!(!env.receipt_path().exists());
}

/// Seed review B3: a Published record beyond its 1 MiB metadata bound, after
/// a crash lost the publication receipt, is corrupt persisted metadata, not
/// a transient store failure: `seed_publish_receipt_mismatch`, as a
/// malformed record within the bound is. Nothing is written.
#[test]
fn review_b3_an_oversized_published_record_is_a_receipt_mismatch() {
    let env = Env::new();
    let published = env.run().unwrap();
    std::fs::remove_file(env.receipt_path()).unwrap();
    let record = format!("{PREFIX}sets/{}/record.json", published.head.set_id);
    env.meta.set_raw(&record, &vec![b'x'; 1024 * 1024 + 1]);
    let before = env.authority.read().unwrap();
    env.refuse("seed_publish_receipt_mismatch");
    assert_eq!(env.authority.read().unwrap(), before);
    assert!(!env.receipt_path().exists());
}

/// Seed review B1: a successor writer that a transfer left with a recovery
/// base is a base, not an abandoned seed claim. The base takes precedence
/// over the claimed writer, before and after the successor publishes its
/// own head; `seed_publish_claimed` stays for the headless, base-free
/// interrupted publication. Nothing is written.
#[test]
fn review_b1_a_successor_with_a_recovery_base_refuses_base_present() {
    let env = Env::new();
    env.run().unwrap();
    let seeded = env.authority.read().unwrap();
    let transferred = env
        .authority
        .prepare_transfer(&seeded, 1, &seeded.record.revision)
        .unwrap();
    let (claim, claimed) = env.authority.claim(&transferred, 2).unwrap();
    assert!(claimed.record.base.is_some());
    let before = env.meta.raw(KEY).unwrap();
    env.refuse("seed_publish_base_present");
    assert_eq!(env.meta.raw(KEY).unwrap(), before);
    env.authority
        .advance_head(&claim, &claimed, head(2))
        .unwrap();
    let before = env.meta.raw(KEY).unwrap();
    env.refuse("seed_publish_base_present");
    assert_eq!(env.meta.raw(KEY).unwrap(), before);
}

#[test]
fn valid_but_differently_bound_receipts_are_never_overwritten() {
    for field in ["seed", "writer", "epoch", "head"] {
        let env = Env::new();
        let mut receipt = env.run().unwrap();
        match field {
            "seed" => receipt.seed_receipt_digest = "0".repeat(64),
            "writer" => receipt.writer_id = "0".repeat(32),
            "epoch" => receipt.epoch += 1,
            _ => receipt.head.sequence += 1,
        }
        let bytes = serde_json::to_vec(&receipt).unwrap();
        std::fs::write(env.receipt_path(), &bytes).unwrap();
        env.refuse("seed_publish_receipt_mismatch");
        assert_eq!(std::fs::read(env.receipt_path()).unwrap(), bytes);
    }
}
