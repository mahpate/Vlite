use super::bootstrap::{Publish, PublishReceipt, seed_publish};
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

struct Env {
    dir: tempfile::TempDir,
    meta: Arc<Memory>,
    data: Arc<Memory>,
    authority: AuthorityStore,
    sets: Sets,
    guards: Guards,
    config: SeedConfig,
    policy: cloud::PolicyCapture,
}

impl Env {
    fn new() -> Self {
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

    fn input(&self) -> Publish<'_> {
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
