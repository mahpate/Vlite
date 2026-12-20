//! ITEM-010 seed engine and create-only receipt (DD-001/DD-003), offline.
use super::seed::{self, Encryption, SeedConfig};
use super::*;
use crate::{Database, EncryptionKey};
use std::path::Path;

const OP: &str = "0123456789abcdef0123456789abcdef";
const EMPTY: &[u8] = br#"{"mode":"empty"}"#;

fn config(dimensions: usize) -> SeedConfig {
    SeedConfig::new(dimensions, Encryption::None, EMPTY).unwrap()
}

fn encrypted(dimensions: usize) -> SeedConfig {
    SeedConfig::new(
        dimensions,
        Encryption::SecretReference("tenant-database-key".into()),
        EMPTY,
    )
    .unwrap()
}

fn key(byte: u8) -> EncryptionKey {
    EncryptionKey::from_bytes([byte; 32])
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn database(dir: &Path) -> std::path::PathBuf {
    dir.join(format!("{OP}.vlite"))
}

fn receipt(dir: &Path) -> std::path::PathBuf {
    dir.join(format!("{OP}.seed-receipt.json"))
}

/// A new temporary directory, owner-only (0700) on Unix. `tempfile` leaves
/// a directory's mode to the umask (typically 0755), and staging that
/// others can reach is refused (`seed_staging_unavailable`), so every
/// fixture directory is made private; a test of a reachable directory sets
/// that mode itself.
pub(super) fn private_dir() -> tempfile::TempDir {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tempfile::Builder::new()
            .permissions(std::fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap()
    }
    #[cfg(not(unix))]
    tempfile::tempdir().unwrap()
}
#[test]
fn an_empty_seed_is_pinned_and_receipted() {
    let dir = private_dir();
    let config = config(3);
    let made = seed::seed(dir.path(), OP, &config, None).unwrap();

    let bytes = std::fs::read(database(dir.path())).unwrap();
    assert_eq!(made.database_digest, sha256_hex(&bytes));
    assert_eq!(made.operation_id, OP);
    assert_eq!(made.configuration_digest, config.digest());
    assert!(is_hex(&made.configuration_digest, 64));
    let db = Database::open(database(dir.path())).unwrap();
    assert_eq!(db.format_version(), 5);
    assert_eq!(db.lineage(), Some(made.lineage));
    assert_ne!(made.lineage, 0);
    assert_eq!(db.dimensions(), 3);
    assert!(!db.has_commit_timestamps());
    assert!(!db.is_encrypted());
    assert!(db.is_empty());
    drop(db);

    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(receipt(dir.path())).unwrap()).unwrap();
    assert_eq!(stored["schema"], "vlite.tenant-seed-receipt/1");
    assert_eq!(stored["operation_id"], OP);
    assert_eq!(stored["configuration_digest"], config.digest());
    assert_eq!(stored["lineage"], made.lineage);
    assert_eq!(stored["database_digest"], made.database_digest);
    assert_eq!(
        made.seed(),
        Seed {
            lineage: made.lineage,
            digest: made.database_digest.clone()
        }
    );
    assert_eq!(seed::verify(dir.path(), OP, &config, None).unwrap(), made);
}

#[test]
fn a_rerun_returns_the_same_receipt_without_rewriting() {
    let dir = private_dir();
    let first = seed::seed(dir.path(), OP, &config(3), None).unwrap();
    let bytes = std::fs::read(database(dir.path())).unwrap();
    let stored = std::fs::read(receipt(dir.path())).unwrap();
    let again = seed::seed(dir.path(), OP, &config(3), None).unwrap();
    assert_eq!(again, first);
    assert_eq!(std::fs::read(database(dir.path())).unwrap(), bytes);
    assert_eq!(std::fs::read(receipt(dir.path())).unwrap(), stored);
}

#[test]
fn only_the_strict_empty_manifest_is_accepted() {
    for manifest in [
        br#"{"mode":"copy"}"#.as_slice(),
        br#"{"mode":"empty","source":"x"}"#,
        br#"{"mode":"empty","mode":"empty"}"#,
        br#"{}"#,
        br#"[]"#,
        br#"{"mode":"EMPTY"}"#,
        br#"{"dimension":"from-approved-profile"}"#,
        b"",
    ] {
        let error = SeedConfig::new(3, Encryption::None, manifest).unwrap_err();
        assert_eq!(error.code, "seed_configuration_unsupported", "{manifest:?}");
    }
    // Insignificant whitespace is still the same manifest.
    SeedConfig::new(3, Encryption::None, b" { \"mode\" : \"empty\" }\n").unwrap();
}

#[test]
fn unsupported_configuration_refuses_before_side_effects() {
    for dimensions in [0, crate::MAX_DIMENSIONS + 1] {
        let error = SeedConfig::new(dimensions, Encryption::None, EMPTY).unwrap_err();
        assert_eq!(error.code, "seed_configuration_unsupported");
    }
    for reference in ["", " key", "a\nb", &"k".repeat(257)] {
        let error =
            SeedConfig::new(3, Encryption::SecretReference(reference.into()), EMPTY).unwrap_err();
        assert_eq!(
            error.code, "seed_configuration_unsupported",
            "{reference:?}"
        );
    }
    SeedConfig::new(crate::MAX_DIMENSIONS, Encryption::None, EMPTY).unwrap();

    let dir = private_dir();
    // A key reference with no resolved key, or a key without a reference.
    let error = seed::seed(dir.path(), OP, &encrypted(3), None).unwrap_err();
    assert_eq!(error.code, "seed_key_unavailable");
    let error = seed::seed(dir.path(), OP, &config(3), Some(&key(7))).unwrap_err();
    assert_eq!(error.code, "seed_configuration_unsupported");
    // The staging path is explicit: never created, never escaped.
    let missing = dir.path().join("absent");
    let error = seed::seed(&missing, OP, &config(3), None).unwrap_err();
    assert_eq!(error.code, "seed_staging_unavailable");
    assert!(!missing.exists());
    for id in ["../escape", "0123456789ABCDEF0123456789ABCDEF", "abc"] {
        let error = seed::seed(dir.path(), id, &config(3), None).unwrap_err();
        assert_eq!(error.code, "operation_request_invalid", "{id}");
    }
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn the_configuration_digest_binds_every_choice() {
    let base = config(3).digest();
    assert_ne!(config(4).digest(), base);
    assert_ne!(encrypted(3).digest(), base);
    let other = SeedConfig::new(3, Encryption::SecretReference("other-key".into()), EMPTY)
        .unwrap()
        .digest();
    assert_ne!(other, encrypted(3).digest());
    // Whitespace in the retained manifest is part of its content digest.
    let spaced = SeedConfig::new(3, Encryption::None, b"{ \"mode\":\"empty\" }").unwrap();
    assert_ne!(spaced.digest(), base);
    assert_eq!(config(3).digest(), base);
}

#[test]
fn an_encrypted_seed_needs_its_key_and_never_records_it() {
    let dir = private_dir();
    let config = encrypted(2);
    let made = seed::seed(dir.path(), OP, &config, Some(&key(7))).unwrap();
    let bytes = std::fs::read(database(dir.path())).unwrap();
    assert_eq!(made.database_digest, sha256_hex(&bytes));
    assert!(Database::open(database(dir.path())).is_err());
    let db = Database::open_encrypted(database(dir.path()), &key(7)).unwrap();
    assert!(db.is_encrypted());
    assert!(!db.has_commit_timestamps());
    assert_eq!(db.lineage(), Some(made.lineage));
    drop(db);

    let stored = std::fs::read(receipt(dir.path())).unwrap();
    assert!(!stored.windows(32).any(|w| w == [7u8; 32]));
    let text = String::from_utf8(stored.clone()).unwrap();
    assert!(!text.contains(&hex(&[7u8; 32])));
    assert!(!text.contains("tenant-database-key"));

    // A wrong or absent key cannot verify; nothing is rewritten or rekeyed.
    for key in [Some(key(8)), None] {
        let error = seed::seed(dir.path(), OP, &config, key.as_ref()).unwrap_err();
        assert!(
            matches!(
                error.code,
                "seed_artifact_unverified" | "seed_key_unavailable"
            ),
            "{}",
            error.code
        );
        assert_eq!(std::fs::read(database(dir.path())).unwrap(), bytes);
        assert_eq!(std::fs::read(receipt(dir.path())).unwrap(), stored);
    }
    let error = seed::verify(dir.path(), OP, &config, Some(&key(8))).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");
    assert_eq!(
        seed::verify(dir.path(), OP, &config, Some(&key(7))).unwrap(),
        made
    );
}

#[test]
fn a_missing_receipt_preserves_the_database_and_fails_closed() {
    let dir = private_dir();
    seed::seed(dir.path(), OP, &config(3), None).unwrap();
    let bytes = std::fs::read(database(dir.path())).unwrap();
    std::fs::remove_file(receipt(dir.path())).unwrap();
    for _ in 0..2 {
        let error = seed::seed(dir.path(), OP, &config(3), None).unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(std::fs::read(database(dir.path())).unwrap(), bytes);
        assert!(!receipt(dir.path()).exists());
    }
    let error = seed::verify(dir.path(), OP, &config(3), None).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");
}

#[test]
fn a_stray_or_missing_database_is_never_adopted_or_recreated() {
    let dir = private_dir();
    std::fs::write(database(dir.path()), b"not a seed").unwrap();
    let error = seed::seed(dir.path(), OP, &config(3), None).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");
    assert_eq!(std::fs::read(database(dir.path())).unwrap(), b"not a seed");
    assert!(!receipt(dir.path()).exists());

    // A receipt whose database is gone is not re-seeded under it.
    let dir = private_dir();
    seed::seed(dir.path(), OP, &config(3), None).unwrap();
    let stored = std::fs::read(receipt(dir.path())).unwrap();
    std::fs::remove_file(database(dir.path())).unwrap();
    let error = seed::seed(dir.path(), OP, &config(3), None).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");
    assert!(!database(dir.path()).exists());
    assert_eq!(std::fs::read(receipt(dir.path())).unwrap(), stored);
}

#[test]
fn a_mismatched_or_partial_artifact_fails_closed() {
    let dir = private_dir();
    seed::seed(dir.path(), OP, &config(3), None).unwrap();
    let bytes = std::fs::read(database(dir.path())).unwrap();
    let stored = std::fs::read(receipt(dir.path())).unwrap();

    // Another configuration for the same operation is never re-seeded.
    let error = seed::seed(dir.path(), OP, &config(4), None).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");

    // Changed database bytes.
    let mut changed = bytes.clone();
    changed.push(0);
    std::fs::write(database(dir.path()), &changed).unwrap();
    let error = seed::seed(dir.path(), OP, &config(3), None).unwrap_err();
    assert_eq!(error.code, "seed_artifact_unverified");
    assert_eq!(std::fs::read(database(dir.path())).unwrap(), changed);
    std::fs::write(database(dir.path()), &bytes).unwrap();

    // A truncated, duplicated-key or rebound receipt.
    let text = String::from_utf8(stored.clone()).unwrap();
    let duplicated = text.replacen('{', &format!("{{\"operation_id\":\"{OP}\","), 1);
    let rebound = text.replace(OP, "fedcba9876543210fedcba9876543210");
    let extra = text.replacen('{', "{\"extra\":1,", 1);
    for receipt_bytes in [
        stored[..stored.len() / 2].to_vec(),
        duplicated.into_bytes(),
        rebound.into_bytes(),
        extra.into_bytes(),
    ] {
        std::fs::write(receipt(dir.path()), &receipt_bytes).unwrap();
        let error = seed::seed(dir.path(), OP, &config(3), None).unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(std::fs::read(receipt(dir.path())).unwrap(), receipt_bytes);
        assert_eq!(std::fs::read(database(dir.path())).unwrap(), bytes);
    }
    std::fs::write(receipt(dir.path()), &stored).unwrap();
    seed::verify(dir.path(), OP, &config(3), None).unwrap();
}

#[test]
fn seeds_of_different_operations_are_independent() {
    let dir = private_dir();
    let other = "fedcba9876543210fedcba9876543210";
    let a = seed::seed(dir.path(), OP, &config(3), None).unwrap();
    let b = seed::seed(dir.path(), other, &config(3), None).unwrap();
    assert_ne!(a.lineage, b.lineage);
    assert_ne!(a.database_digest, b.database_digest);
    assert_eq!(entries(dir.path()).len(), 4);
}

// ------------------------------------- profile seed source and composition

/// design-tenant-provisioning ITEM-010 offline composition: a create's
/// seed configuration comes from its retained writer profile (DD-001), and
/// `seed::seed_create` seeds it and journals the receipt's seed through
/// `Operations::record_seed`. The key is caller-supplied; no secret
/// reference is resolved here.
pub(super) mod create {
    use super::*;
    use crate::server::cloud_backup::fake::Memory;
    use serde_json::{Value, json};
    use std::sync::Arc;

    const ADMIN: &str = "admin-aaaaaaaa";
    const IDEMPOTENCY: &str = "onboard-contoso-2026-11-26";
    const ATTEMPT: &str = "worker-a";
    const SECRET: &str = "s6b27b8e07e00998d-g1@1a5d88ba727ee0dd2cce48dcdaced405";
    const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-a-writer";

    fn profile(seed_configuration: Option<Value>) -> Vec<u8> {
        let mut document = json!({"resources": [{
            "id": WRITER,
            "ownership": "owned",
            "body": {"location": "westus2", "properties": {
                "environmentId": "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env",
                "configuration": {"activeRevisionsMode": "Single"},
                "template": {
                    "containers": [{"name": "vlite", "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000", "resources": {"cpu": 0.5, "memory": "1Gi"}}],
                    "scale": {"minReplicas": 1, "maxReplicas": 1}
                }
            }}
        }]});
        if let Some(configuration) = seed_configuration {
            document["seed_configuration"] = configuration;
            launch(&mut document);
        }
        serde_json::to_vec(&document).unwrap()
    }

    pub(in crate::server::tenant_provisioning) fn launch(document: &mut Value) {
        let Some(reference) = document["seed_configuration"]["encryption"]["secretRef"]
            .as_str()
            .map(|r| r.split('@').next().unwrap().to_owned())
        else {
            return;
        };
        let container =
            &mut document["resources"][0]["body"]["properties"]["template"]["containers"][0];
        container["command"] = json!(["/usr/local/bin/vlite-server"]);
        container["args"] = json!([
            "/data/vectors.vlite",
            "--serve-mode",
            "writer",
            "--bind",
            "0.0.0.0:8080",
            "--allow-remote",
            "--gateway-trust-file",
            "/run/vlite/trust.json",
            "--durability",
            "full",
            "--authority-target-file",
            "/run/vlite/archive-target.json",
            "--archive-policy-file",
            "/run/vlite/archive-policy.json"
        ]);
        container["env"] = json!([{"name":"VLITE_ENCRYPTION_KEY_HEX", "secretRef":reference}]);
    }

    fn plain(dimensions: usize) -> Value {
        json!({"dimensions": dimensions, "encryption": {"mode": "none"}})
    }

    fn referenced(secret: &str) -> Value {
        json!({"dimensions": 3, "encryption": {"mode": "secret_reference", "secretRef": secret}})
    }

    /// An accepted create retaining `profile` and `manifest`.
    fn accepted(profile: &[u8], manifest: &[u8]) -> (Operations, String) {
        accepted_in(Arc::new(Memory::default()), profile, manifest, &[WRITER])
    }

    /// [`accepted`] in the operation store `memory`, with the accepted
    /// resource inventory `resources`.
    fn accepted_in(
        memory: Arc<Memory>,
        profile: &[u8],
        manifest: &[u8],
        resources: &[&str],
    ) -> (Operations, String) {
        let ops = Operations::new(memory, "provisioning");
        let payload = Payload::Create {
            name: "contoso".into(),
            max_vectors: Some(1000),
            writer_profile: sha256_hex(profile),
            initialization: sha256_hex(manifest),
            resources: resources.iter().map(|id| (*id).to_owned()).collect(),
            secret_versions: vec!["archive-sas@3".into(), SECRET.into()],
            archive_target: None,
        };
        let contents = [profile.to_vec(), manifest.to_vec()];
        let intent = ops
            .accept(ADMIN, IDEMPOTENCY, &payload, &contents, 1_700_000_000_000)
            .unwrap()
            .intent;
        (ops, intent.operation_id)
    }

    /// Accepted and claimed by `ATTEMPT`.
    fn claimed(profile: &[u8], manifest: &[u8]) -> (Operations, String) {
        let (ops, op) = accepted(profile, manifest);
        ops.claim(&op, ATTEMPT, None).unwrap();
        (ops, op)
    }

    fn from_profile(profile: &[u8], manifest: &[u8]) -> Result<SeedConfig, ApiError> {
        let ops = Operations::new(Arc::new(Memory::default()), "provisioning");
        let payload = Payload::Create {
            name: "contoso".into(),
            max_vectors: Some(1000),
            writer_profile: sha256_hex(profile),
            initialization: sha256_hex(manifest),
            resources: vec![WRITER.into()],
            secret_versions: vec!["archive-sas@3".into(), SECRET.into()],
            archive_target: None,
        };
        let accepted = ops.accept(
            ADMIN,
            IDEMPOTENCY,
            &payload,
            &[profile.to_vec(), manifest.to_vec()],
            1_700_000_000_000,
        )?;
        SeedConfig::from_loaded(&ops.load(&accepted.intent.operation_id)?)
    }

    fn files(dir: &Path, op: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        (
            dir.join(format!("{op}.vlite")),
            dir.join(format!("{op}.seed-receipt.json")),
        )
    }

    #[test]
    fn the_retained_profile_is_the_seed_configuration_source() {
        let config = from_profile(&profile(Some(plain(3))), EMPTY).unwrap();
        assert_eq!(config.digest(), self::config(3).digest());
        let config = from_profile(&profile(Some(referenced(SECRET))), EMPTY).unwrap();
        let expected =
            SeedConfig::new(3, Encryption::SecretReference(SECRET.into()), EMPTY).unwrap();
        assert_eq!(config.digest(), expected.digest());
    }

    #[test]
    fn a_seeded_launch_rejects_alternate_execution_and_key_sources_at_admission() {
        let valid: Value = serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        let container = "/resources/0/body/properties/template/containers/0";
        let template = "/resources/0/body/properties/template";
        let original = valid.pointer(container).unwrap();
        let cases = [
            (format!("{container}/command"), Value::Null),
            (format!("{container}/command"), json!(["/bin/sh", "-c"])),
            (format!("{container}/args"), Value::Null),
            (
                format!("{container}/args"),
                json!(["/data/vectors.vlite", "--create-if-missing", "3"]),
            ),
            (
                format!("{container}/args"),
                json!(["/data/vectors.vlite", "--encryption-key-file", "/run/key"]),
            ),
            (
                format!("{container}/image"),
                json!("example.azurecr.io/vlite:latest"),
            ),
            (format!("{container}/name"), json!("sidecar")),
            (
                format!("{template}/containers"),
                json!([original, original]),
            ),
            (format!("{container}/env"), json!([])),
            (
                format!("{container}/env"),
                json!([{"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":"other-key-g1"}]),
            ),
            (
                format!("{container}/env"),
                json!([
                    {"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":SECRET.split('@').next().unwrap()},
                    {"name":"VLITE_ENCRYPTION_KEY","secretRef":"other-key-g1"}
                ]),
            ),
            (
                format!("{container}/env"),
                json!([
                    {"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":SECRET.split('@').next().unwrap()},
                    {"name":"vlite_encryption_key_hex","secretRef":"other-key-g1"}
                ]),
            ),
            (
                format!("{container}/env"),
                json!([
                    {"name":"VLITE_ENCRYPTION_KEY_HEX","secretRef":SECRET.split('@').next().unwrap()},
                    {"name":"VLITE_AUTH_TOKEN","secretRef":SECRET.split('@').next().unwrap()}
                ]),
            ),
        ];
        let mut denied = Vec::new();
        for (path, replacement) in cases {
            let mut document = valid.clone();
            *document.pointer_mut(&path).unwrap() = replacement;
            denied.push(document);
        }
        for (field, value) in [
            ("initContainers", json!([])),
            ("InitContainers", json!([original])),
        ] {
            let mut document = valid.clone();
            document.pointer_mut(template).unwrap()[field] = value;
            denied.push(document);
        }
        let mut document = valid.clone();
        document.pointer_mut(container).unwrap()["volumeMounts"] =
            json!([{"volumeName":"shadow","mountPath":"/usr/local/bin"}]);
        denied.push(document);
        let mut document = valid.clone();
        document
            .pointer_mut(container)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("args");
        denied.push(document);
        let mut document = valid.clone();
        document
            .pointer_mut(container)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("command");
        denied.push(document);
        for document in denied {
            let memory = Arc::new(Memory::default());
            let bytes = serde_json::to_vec(&document).unwrap();
            let ops = Operations::new(memory.clone(), "provisioning");
            let payload = Payload::Create {
                name: "contoso".into(),
                max_vectors: None,
                writer_profile: sha256_hex(&bytes),
                initialization: sha256_hex(EMPTY),
                resources: vec![WRITER.into()],
                secret_versions: vec![SECRET.into()],
                archive_target: None,
            };
            let error = ops
                .accept(ADMIN, IDEMPOTENCY, &payload, &[bytes, EMPTY.to_vec()], 0)
                .unwrap_err();
            assert_eq!(error.code, "operation_request_invalid");
            assert!(
                memory
                    .raw(&format!(
                        "provisioning/operations/{}/intent.json",
                        Operations::operation_id(ADMIN, IDEMPOTENCY)
                    ))
                    .is_none()
            );
        }
    }

    /// `document` (a seeded profile) with a `/data` share mount and the
    /// exact candidate C installer of this create.
    pub(in crate::server::tenant_provisioning) fn with_installer(document: &mut Value) {
        installer_for(document, &Operations::operation_id(ADMIN, IDEMPOTENCY));
    }

    /// The first resource's writer launch with the exact generated seed
    /// installer of create `op` over a `data` Azure Files volume, its
    /// writer reading the generated startup token projection (W-AUTH).
    pub(in crate::server::tenant_provisioning) fn installer_for(document: &mut Value, op: &str) {
        let template = &mut document["resources"][0]["body"]["properties"]["template"];
        template["containers"][0]["volumeMounts"] = json!([
            {"volumeName": "data", "mountPath": "/data"},
            aca::seed_token_mount(), aca::seed_runtime_mount()
        ]);
        template["containers"][0]["args"] = aca::seed_launch_args(true);
        template["volumes"] = json!([
            {"name": "data", "storageType": "AzureFile", "storageName": "tenant-a-data"},
            aca::seed_install_volume(op).unwrap(),
            aca::seed_token_volume(op).unwrap(), aca::seed_runtime_volume(op)
        ]);
        template["initContainers"] =
            json!([aca::seed_install_init(op, &template["containers"][0]).unwrap()]);
    }

    fn admit(document: &Value) -> Result<(), ApiError> {
        let bytes = serde_json::to_vec(document).unwrap();
        let ops = Operations::new(Arc::new(Memory::default()), "provisioning");
        let payload = Payload::Create {
            name: "contoso".into(),
            max_vectors: None,
            writer_profile: sha256_hex(&bytes),
            initialization: sha256_hex(EMPTY),
            resources: vec![WRITER.into()],
            secret_versions: vec![SECRET.into()],
            archive_target: None,
        };
        ops.accept(ADMIN, IDEMPOTENCY, &payload, &[bytes, EMPTY.to_vec()], 0)
            .map(|_| ())
    }

    #[test]
    fn nfs_installer_requires_one_unambiguous_verified_storage_profile() {
        const STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env/storages/tenant-a-data";
        let mut valid: Value = serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        with_installer(&mut valid);
        valid["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageType"] =
            json!("NfsAzureFile");
        valid["resources"].as_array_mut().unwrap().push(json!({
            "id": STORAGE, "ownership": "verified",
            "body": {"properties": {"nfsAzureFile": {
                "server": "account.file.core.windows.net",
                "shareName": "/account/tenant-data",
                "accessMode": "ReadWrite"
            }}}
        }));
        let validate = |doc: &Value| {
            let bytes = serde_json::to_vec(doc).unwrap();
            let payload = Payload::Create {
                name: "contoso".into(),
                max_vectors: None,
                writer_profile: sha256_hex(&bytes),
                initialization: sha256_hex(EMPTY),
                resources: doc["resources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| r["id"].as_str().unwrap().to_owned())
                    .collect(),
                secret_versions: vec![SECRET.into()],
                archive_target: None,
            };
            aca::Profile::validate_submission(
                &payload,
                &Operations::operation_id(ADMIN, IDEMPOTENCY),
                &bytes,
                EMPTY,
            )
        };
        validate(&valid).unwrap();
        let t = "/resources/0/body/properties/template";
        let n = "/resources/1/body/properties/nfsAzureFile";
        let mutations: Vec<(String, Value)> = vec![
            (format!("{t}/volumes/0/storageType"), json!("nfsazurefile")),
            (format!("{t}/volumes/0/storageType"), json!("EmptyDir")),
            (format!("{t}/volumes/0/storageName"), json!("")),
            (format!("{t}/volumes/0/name"), json!("other")),
            (
                format!("{t}/volumes/0"),
                json!({"name":"data","storageType":"NfsAzureFile","storageName":"tenant-a-data","mountOptions":"vers=3"}),
            ),
            (
                format!("{t}/containers/0/volumeMounts/0/mountPath"),
                json!("/other"),
            ),
            (format!("{n}/accessMode"), json!("ReadOnly")),
            (format!("{n}/server"), json!("")),
            (format!("{n}/server"), json!("server/path")),
            (format!("{n}/shareName"), json!("../other")),
            (format!("{n}/shareName"), json!("/account/bad--share")),
            (format!("{n}/shareName"), json!("/other/tenant-data")),
            (format!("{n}/shareName"), json!("tenant-data")),
            (format!("{n}/server"), json!("account.example.org")),
            (format!("{n}/accessMode"), json!("readwrite")),
            ("/resources/1/ownership".into(), json!("owned")),
        ];
        for (path, replacement) in mutations {
            let mut bad = valid.clone();
            *bad.pointer_mut(&path).unwrap() = replacement;
            assert!(validate(&bad).is_err(), "accepted {path}");
        }
        for (path, key, value) in [
            (n.to_owned(), "Server", json!("other")),
            (n.to_owned(), "accountKey", json!("secret")),
            (
                "/resources/1/body/properties".into(),
                "azureFile",
                json!({"shareName":"other"}),
            ),
            (
                "/resources/1/body/properties".into(),
                "NfsAzureFile",
                json!({}),
            ),
            (t.to_owned(), "Volumes", json!([])),
            (
                "/resources/0/body/properties".into(),
                "nfsAzureFile",
                json!({}),
            ),
        ] {
            let mut bad = valid.clone();
            bad.pointer_mut(&path).unwrap()[key] = value;
            assert!(validate(&bad).is_err(), "accepted {path}/{key}");
        }
        let mut bad = valid.clone();
        bad["resources"].as_array_mut().unwrap().pop();
        assert!(validate(&bad).is_err(), "accepted unverified storage");
        let mut bad = valid.clone();
        let mut extra = bad["resources"][1].clone();
        extra["id"] = json!(STORAGE.replace("tenant-a-data", "tenant-b-data"));
        bad["resources"].as_array_mut().unwrap().push(extra);
        assert!(validate(&bad).is_err(), "accepted a second storage");
        let mut bad = valid.clone();
        bad["resources"][0]["body"]["properties"]["template"]["volumes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"other","storageType":"NfsAzureFile","storageName":"other"}));
        assert!(validate(&bad).is_err(), "accepted a second volume");
        let mut bad = valid.clone();
        bad["resources"][0]["body"]["properties"]["template"]
            .as_object_mut()
            .unwrap()
            .remove("initContainers");
        assert!(validate(&bad).is_err(), "accepted a key-only NFS launch");
    }

    #[test]
    fn only_the_exact_generated_seed_installer_is_admitted() {
        let mut valid: Value = serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        with_installer(&mut valid);
        admit(&valid).unwrap();
        let op = Operations::operation_id(ADMIN, IDEMPOTENCY);
        assert_eq!(
            aca::seed_install_operation(&valid["resources"][0]["body"]).as_deref(),
            Some(op.as_str())
        );

        let template = "/resources/0/body/properties/template";
        let init = format!("{template}/initContainers/0");
        let other = "fedcba9876543210fedcba9876543210";
        let main = valid
            .pointer(&format!("{template}/containers/0"))
            .unwrap()
            .clone();
        let mut cases: Vec<(String, Value)> = vec![
            (
                format!("{init}/image"),
                json!("example.azurecr.io/other@sha256:".to_owned() + &"1".repeat(64)),
            ),
            (format!("{init}/command"), json!(["/bin/sh", "-c"])),
            (format!("{init}/args/1"), json!("seed-writer")),
            (format!("{init}/args/3"), json!(other)),
            (format!("{init}/env/0/secretRef"), json!("other-key-g1")),
            (format!("{init}/name"), json!("installer")),
            (format!("{init}/resources/cpu"), json!(2.0)),
            (format!("{init}/volumeMounts/0/mountPath"), json!("/srv")),
            (
                format!("{init}/volumeMounts/1/mountPath"),
                json!("/run/vlite"),
            ),
            (
                format!("{template}/volumes/1/secrets/0/secretRef"),
                json!("other-bundle-g1"),
            ),
            (
                format!("{template}/volumes/1/storageType"),
                json!("EmptyDir"),
            ),
            // Another operation's complete generated pair.
            (
                format!("{template}/initContainers"),
                json!([aca::seed_install_init(other, &main).unwrap()]),
            ),
            (format!("{template}/initContainers"), json!([])),
        ];
        let mut both = valid
            .pointer(&format!("{template}/initContainers"))
            .unwrap()
            .clone();
        both.as_array_mut()
            .unwrap()
            .push(json!({"name": "foreign", "image": "busybox"}));
        cases.push((format!("{template}/initContainers"), both));
        cases.push((
            format!("{template}/volumes"),
            json!([
                {"name": "data", "storageType": "AzureFile", "storageName": "tenant-a-data"},
                aca::seed_install_volume(other).unwrap()
            ]),
        ));
        let mut denied: Vec<Value> = Vec::new();
        for (path, replacement) in cases {
            let mut document = valid.clone();
            *document
                .pointer_mut(&path)
                .unwrap_or_else(|| panic!("{path}")) = replacement;
            denied.push(document);
        }
        // The writer itself may never mount the bundle, and the installer
        // field has no second spelling.
        let mut document = valid.clone();
        document
            .pointer_mut(&format!("{template}/containers/0/volumeMounts"))
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(json!({"volumeName": "seed-install", "mountPath": "/run/vlite"}));
        denied.push(document);
        let mut document = valid.clone();
        let generated = document
            .pointer(&format!("{template}/initContainers"))
            .unwrap()
            .clone();
        document.pointer_mut(template).unwrap()["InitContainers"] = generated;
        denied.push(document);
        // A plain (unencrypted) create gets no installer.
        let mut document: Value = serde_json::from_slice(&profile(Some(plain(3)))).unwrap();
        with_installer(&mut document);
        denied.push(document);
        let plain = denied.len() - 1;
        for (i, document) in denied.iter().enumerate() {
            assert!(admit(document).is_err(), "case {i} was admitted");
            if i != plain {
                assert_ne!(
                    aca::seed_install_operation(&document["resources"][0]["body"]).as_deref(),
                    Some(op.as_str()),
                    "case {i} is still recognized as this create's installer"
                );
            }
        }
    }

    #[test]
    fn archive_before_ack_is_an_exact_installer_only_suffix() {
        let mut document: Value =
            serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        let args = "/resources/0/body/properties/template/containers/0/args";
        let append = |profile: &mut Value| {
            profile
                .pointer_mut(args)
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(json!("--archive-before-ack"));
        };
        append(&mut document);
        assert!(admit(&document).is_err());
        with_installer(&mut document);
        append(&mut document);
        admit(&document).unwrap();
        append(&mut document);
        assert!(admit(&document).is_err());
    }

    /// vlite-server starts only with exactly one token source, and key
    /// delivery can send no `VLITE_AUTH_TOKEN` secret: an admitted
    /// installer's main must name exactly the W-AUTH `--token-file`.
    #[test]
    fn an_admitted_installer_main_has_exactly_one_deliverable_token_source() {
        let mut valid: Value = serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        with_installer(&mut valid);
        admit(&valid).unwrap();
        let main = &valid["resources"][0]["body"]["properties"]["template"]["containers"][0];
        let args: Vec<&str> = main["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        let files: Vec<&str> = args
            .windows(2)
            .filter(|w| w[0] == "--token-file")
            .map(|w| w[1])
            .collect();
        let env = main["env"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| {
                e["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case("VLITE_AUTH_TOKEN"))
            })
            .count();
        assert_eq!(
            (files.as_slice(), env),
            ([aca::READER_TOKEN_FILE].as_slice(), 0),
            "the admitted installer main has no deliverable startup token source"
        );
        // The file is the generated operation-bound Secret projection,
        // mounted on the main alone, under a name distinct from the key's
        // and the bundle's.
        let op = Operations::operation_id(ADMIN, IDEMPOTENCY);
        let template = &valid["resources"][0]["body"]["properties"]["template"];
        let token = aca::seed_token_name(&op).unwrap();
        let key = aca::seed_key_reference(&op).unwrap();
        let key = key.split_once('@').unwrap().0;
        assert!(![key, aca::seed_bundle_name(&op).unwrap().as_str()].contains(&token.as_str()));
        assert_ne!(
            aca::seed_token_name("fedcba9876543210fedcba9876543210"),
            Some(token.clone())
        );
        assert_eq!(
            template["volumes"][2],
            json!({"name": "vlite-token", "storageType": "Secret",
                "secrets": [{"secretRef": token, "path": "backend.token"}]})
        );
        assert_eq!(
            main["volumeMounts"][1],
            json!({"volumeName": "vlite-token", "mountPath": "/run/vlite-token"})
        );
        assert!(
            !template["initContainers"][0]
                .to_string()
                .contains("vlite-token")
        );

        // Anything but that exact projection on the main alone is refused
        // and is not this create's installer: the undeliverable launch an
        // earlier binary admitted included.
        let other = "fedcba9876543210fedcba9876543210";
        let t = "/resources/0/body/properties/template";
        let mut cases: Vec<(String, Value)> = vec![
            (
                format!("{t}/volumes/3/secrets/0/path"),
                json!("overridden.json"),
            ),
            (
                format!("{t}/volumes/3/secrets/1/secretRef"),
                json!("foreign"),
            ),
            (format!("{t}/volumes/3"), aca::seed_runtime_volume(other)),
            (
                format!("{t}/containers/0/volumeMounts/2/mountPath"),
                json!("/other"),
            ),
            (
                format!("{t}/containers/0/args"),
                aca::seed_launch_args(false),
            ),
            (
                format!("{t}/volumes/2/secrets/0/secretRef"),
                json!("backend-token-g1"),
            ),
            (format!("{t}/volumes/2/secrets/0/path"), json!("token")),
            (format!("{t}/volumes/2/storageType"), json!("EmptyDir")),
            (format!("{t}/volumes/2/name"), json!("vlite-token2")),
            (
                format!("{t}/volumes/2"),
                aca::seed_token_volume(other).unwrap(),
            ),
            (
                format!("{t}/containers/0/volumeMounts/1/mountPath"),
                json!("/run/vlite"),
            ),
            (
                format!("{t}/containers/0/volumeMounts/1/volumeName"),
                json!("data"),
            ),
        ];
        let volumes = template["volumes"].as_array().unwrap();
        // The earlier shape: no token volume, mount or file.
        cases.push((format!("{t}/volumes"), json!(volumes[..2])));
        cases.push((
            format!("{t}/volumes"),
            json!([volumes, &volumes[2..]].concat()),
        ));
        cases.push((
            format!("{t}/volumes"),
            json!(
                [
                    volumes.as_slice(),
                    &[json!({"name": "alt-token", "storageType": "Secret",
                "secrets": [{"secretRef": token, "path": "backend.token"}]})]
                ]
                .concat()
            ),
        ));
        let mounts = main["volumeMounts"].as_array().unwrap();
        cases.push((format!("{t}/containers/0/volumeMounts"), json!(mounts[..1])));
        cases.push((
            format!("{t}/containers/0/volumeMounts"),
            json!(
                [
                    mounts.as_slice(),
                    &[json!({"volumeName": "vlite-token", "mountPath": "/run/vlite"})]
                ]
                .concat()
            ),
        ));
        let mut env = main["env"].clone();
        env.as_array_mut()
            .unwrap()
            .push(json!({"name": "VLITE_AUTH_TOKEN", "secretRef": token}));
        cases.push((format!("{t}/containers/0/env"), env));
        let mut init = template["initContainers"][0].clone();
        init["volumeMounts"]
            .as_array_mut()
            .unwrap()
            .push(aca::seed_token_mount());
        cases.push((format!("{t}/initContainers"), json!([init])));
        for (i, (path, replacement)) in cases.into_iter().enumerate() {
            let mut document = valid.clone();
            *document
                .pointer_mut(&path)
                .unwrap_or_else(|| panic!("{path}")) = replacement;
            assert!(admit(&document).is_err(), "case {i} ({path}) was admitted");
            // The argv and env are the launch's, not the installer's shape.
            if path.ends_with("/args") || path.ends_with("/env") {
                continue;
            }
            assert_ne!(
                aca::seed_install_operation(&document["resources"][0]["body"]).as_deref(),
                Some(op.as_str()),
                "case {i} ({path}) is still this create's installer"
            );
        }
        // The old undeliverable launch shape as a whole.
        let mut old = valid.clone();
        let template = old.pointer_mut(t).unwrap();
        template["containers"][0]["args"] = aca::seed_launch_args(false);
        template["containers"][0]["volumeMounts"] =
            json!([{"volumeName": "data", "mountPath": "/data"}]);
        template["volumes"].as_array_mut().unwrap().pop();
        template["initContainers"] =
            json!([aca::seed_install_init(&op, &template["containers"][0]).unwrap()]);
        assert!(admit(&old).is_err());
        // A key-only launch keeps its pinned argv: the token file alone
        // (with no projection to read) is refused.
        let mut key_only: Value =
            serde_json::from_slice(&profile(Some(referenced(SECRET)))).unwrap();
        admit(&key_only).unwrap();
        key_only["resources"][0]["body"]["properties"]["template"]["containers"][0]["args"] =
            aca::seed_launch_args(true);
        assert!(admit(&key_only).is_err());
    }

    #[test]
    fn a_restart_rebinds_the_exact_key_version_to_the_authoritative_create() {
        let bytes = profile(Some(referenced(SECRET)));
        let (ops, op) = accepted(&bytes, EMPTY);
        let loaded = ops.load(&op).unwrap();
        assert_eq!(
            aca::seed_key_reference(&loaded.intent.operation_id).unwrap(),
            SECRET
        );
        SeedConfig::from_loaded(&loaded).unwrap();

        // Even a well-formed retained profile cannot lend its reference to
        // another create. Refuse before consuming key material or local effects.
        let mut rebound = loaded;
        rebound.intent.operation_id = "fedcba9876543210fedcba9876543210".into();
        assert_eq!(
            SeedConfig::from_loaded(&rebound).unwrap_err().code,
            "seed_configuration_unsupported"
        );

        let mut drifted = ops.load(&op).unwrap();
        let mut document: Value = serde_json::from_slice(&bytes).unwrap();
        document["resources"][0]["body"]["properties"]["template"]["initContainers"] = json!([]);
        let bytes = serde_json::to_vec(&document).unwrap();
        let Payload::Create { writer_profile, .. } = &mut drifted.intent.payload else {
            unreachable!()
        };
        *writer_profile = sha256_hex(&bytes);
        drifted.contents.insert(writer_profile.clone(), bytes);
        assert_eq!(
            SeedConfig::from_loaded(&drifted).unwrap_err().code,
            "operation_request_invalid"
        );
    }

    #[test]
    fn a_missing_or_unsupported_profile_seed_configuration_is_refused() {
        let unsupported = [
            (profile(None), EMPTY.to_vec()),
            (profile(Some(plain(0))), EMPTY.to_vec()),
            (
                profile(Some(plain(crate::MAX_DIMENSIONS + 1))),
                EMPTY.to_vec(),
            ),
            // The reference must name a secret version the intent retains.
            (profile(Some(referenced("other-key@1"))), EMPTY.to_vec()),
            (profile(Some(referenced("has space"))), EMPTY.to_vec()),
            (profile(Some(plain(3))), br#"{"mode":"copy"}"#.to_vec()),
            (
                profile(Some(plain(3))),
                br#"{"mode":"empty","extra":1}"#.to_vec(),
            ),
        ];
        for (profile, manifest) in unsupported {
            let error = from_profile(&profile, &manifest).unwrap_err();
            assert_eq!(
                error.code, "seed_configuration_unsupported",
                "{}",
                error.message
            );
        }
        for configuration in [
            Value::Null,
            json!({"dimensions": 3}),
            json!({"dimensions": 3, "encryption": {"mode": "none"}, "extra": 1}),
            json!({"dimensions": 3, "encryption": {"mode": "none", "secretRef": SECRET}}),
            json!({"dimensions": 3, "encryption": {"mode": "secret_reference"}}),
            json!({"dimensions": 3, "encryption": {"mode": "key_bytes", "key": "00"}}),
        ] {
            let error = from_profile(&profile(Some(configuration.clone())), EMPTY).unwrap_err();
            assert_eq!(error.code, "operation_request_invalid", "{configuration}");
        }
    }

    #[test]
    fn a_create_is_seeded_from_its_profile_and_its_receipt_journaled() {
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        let made =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None).unwrap();
        assert_eq!(made.operation_id, op);
        assert_eq!(made.configuration_digest, config(3).digest());
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));

        // A rerun returns the same receipt and changes nothing.
        let (database, _) = files(dir.path(), &op);
        let bytes = std::fs::read(&database).unwrap();
        let journal = ops.journal(&op).unwrap();
        let again =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None).unwrap();
        assert_eq!(again, made);
        assert_eq!(std::fs::read(&database).unwrap(), bytes);
        assert_eq!(ops.journal(&op).unwrap(), journal);
    }

    #[test]
    fn an_encrypted_create_needs_the_supplied_key() {
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "seed_key_unavailable");
        assert!(entries(dir.path()).is_empty());
        let made = seed::seed_create(
            &ops,
            &op,
            &ops.fence_now(&op, ATTEMPT),
            dir.path(),
            Some(&key(7)),
        )
        .unwrap();
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
        let error = seed::seed_create(
            &ops,
            &op,
            &ops.fence_now(&op, ATTEMPT),
            dir.path(),
            Some(&key(8)),
        )
        .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
    }

    #[test]
    fn a_refused_create_leaves_no_artifact_or_seed() {
        let dir = private_dir();
        // Unclaimed, then claimed by another attempt.
        let (ops, op) = accepted(&profile(Some(plain(3))), EMPTY);
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "actuator_not_owner");
        ops.claim(&op, "worker-b", None).unwrap();
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "actuator_not_owner");
        assert!(entries(dir.path()).is_empty());
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), None);

        // An unsupported profile.
        let (ops, op) = claimed(&profile(None), EMPTY);
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "seed_configuration_unsupported");
        assert!(entries(dir.path()).is_empty());
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), None);
    }

    #[test]
    fn a_superseded_fence_cannot_seed_or_record_a_seed_even_for_the_same_attempt() {
        // F3.2: A/1 is taken over by B/2 and A reclaims at A/3. The old A/1
        // fence carries the current attempt name but a superseded
        // generation, so it must be refused as stale rather than admitted
        // by an attempt-only ownership check.
        let dir = private_dir();
        let (ops, op) = accepted(&profile(Some(plain(3))), EMPTY);
        let stale = ops.claim(&op, ATTEMPT, None).unwrap();
        let b = ops
            .claim(
                &op,
                "worker-b",
                Some(&ActuatorStopped::proven_for_test(ATTEMPT, stale.epoch)),
            )
            .unwrap();
        let current = ops
            .claim(
                &op,
                ATTEMPT,
                Some(&ActuatorStopped::proven_for_test(&b.attempt, b.epoch)),
            )
            .unwrap();
        assert_eq!(stale.attempt, current.attempt);
        assert!(stale.epoch < current.epoch);
        let before = ops.journal(&op).unwrap();

        let error = seed::seed_create(&ops, &op, &stale, dir.path(), None).unwrap_err();
        assert_eq!(error.code, "actuator_fence_stale");
        assert!(entries(dir.path()).is_empty());

        let elsewhere = private_dir();
        let seed = seed::seed(elsewhere.path(), &op, &config(3), None)
            .unwrap()
            .seed();
        let error = ops.record_seed(&op, &stale, &seed).unwrap_err();
        assert_eq!(error.code, "actuator_fence_stale");
        assert_eq!(ops.journal(&op).unwrap(), before);
        assert_eq!(recorded_seed(&before), None);

        // The current fence still seeds.
        let made = seed::seed_create(&ops, &op, &current, dir.path(), None).unwrap();
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
    }

    #[test]
    fn a_crash_after_the_durable_receipt_is_journaled_on_rerun() {
        // The worker seeded and wrote the receipt, then crashed before it
        // journaled the seed.
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        let receipt = seed::seed(dir.path(), &op, &config(3), None).unwrap();
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), None);
        let made =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None).unwrap();
        assert_eq!(made, receipt);
        assert_eq!(
            recorded_seed(&ops.journal(&op).unwrap()),
            Some(receipt.seed())
        );
    }

    #[test]
    fn a_crash_before_the_durable_receipt_is_preserved_and_refused() {
        // DD-003: a database without a durable receipt is never adopted,
        // re-seeded or journaled; operator recovery is not designed.
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        seed::seed(dir.path(), &op, &config(3), None).unwrap();
        let (database, receipt) = files(dir.path(), &op);
        std::fs::remove_file(&receipt).unwrap();
        let bytes = std::fs::read(&database).unwrap();
        for _ in 0..2 {
            let error =
                seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
                    .unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(std::fs::read(&database).unwrap(), bytes);
            assert!(!receipt.exists());
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), None);
        }
    }

    #[test]
    fn a_receiptless_seed_is_superseded_only_in_fresh_staging() {
        // Nothing durable references a receiptless database (no receipt,
        // no journal step, no handoff), so the create may seed again only
        // in fresh staging. The orphan is kept, and once the fresh seed is
        // journaled the orphan's directory stays refused.
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        seed::seed(dir.path(), &op, &config(3), None).unwrap();
        let (database, receipt) = files(dir.path(), &op);
        std::fs::remove_file(&receipt).unwrap();
        let orphan = std::fs::read(&database).unwrap();
        let fresh = private_dir();
        let made =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), fresh.path(), None).unwrap();
        assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
        assert_ne!(made.database_digest, sha256_hex(&orphan));
        let journal = ops.journal(&op).unwrap();
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(std::fs::read(&database).unwrap(), orphan);
        assert!(!receipt.exists());
        assert_eq!(ops.journal(&op).unwrap(), journal);
        // Another claimant cannot use fresh staging either.
        let other = private_dir();
        let error = seed::seed_create(
            &ops,
            &op,
            &ops.fence_now(&op, "other-attempt"),
            other.path(),
            None,
        )
        .unwrap_err();
        assert_eq!(error.code, "actuator_not_owner");
        assert!(entries(other.path()).is_empty());
    }

    #[test]
    fn a_journaled_seed_is_never_reseeded() {
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        let made =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None).unwrap();
        let journal = ops.journal(&op).unwrap();

        // Lost artifacts, or another staging directory, are refused
        // without creating a replacement database.
        let (database, receipt) = files(dir.path(), &op);
        std::fs::remove_file(&database).unwrap();
        std::fs::remove_file(&receipt).unwrap();
        let elsewhere = private_dir();
        for staging in [dir.path(), elsewhere.path()] {
            let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), staging, None)
                .unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert!(entries(staging).is_empty());
        }
        assert_eq!(ops.journal(&op).unwrap(), journal);
        assert_eq!(recorded_seed(&journal), Some(made.seed()));
    }

    #[test]
    fn a_seed_step_of_unknown_outcome_is_never_reseeded() {
        // The worker journaled a seed step and crashed before settling it.
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        let lost = sha256_hex(b"a seed whose artifacts are lost");
        ops.record(&op, ATTEMPT, &seed_action(&lost)).unwrap();
        let journal = ops.journal(&op).unwrap();
        let error = seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None)
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert!(entries(dir.path()).is_empty());
        assert_eq!(ops.journal(&op).unwrap(), journal);

        // Its own verified artifacts settle it.
        let dir = private_dir();
        let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
        let receipt = seed::seed(dir.path(), &op, &config(3), None).unwrap();
        ops.record(&op, ATTEMPT, &seed_action(&receipt.database_digest))
            .unwrap();
        let made =
            seed::seed_create(&ops, &op, &ops.fence_now(&op, ATTEMPT), dir.path(), None).unwrap();
        assert_eq!(made, receipt);
        assert_eq!(
            recorded_seed(&ops.journal(&op).unwrap()),
            Some(receipt.seed())
        );
    }

    /// ITEM-010: the seed key comes from an explicit source port asked for
    /// exactly the retained operation's secret version, never a raw caller
    /// key (`seed::seed_create_from`). These sources are offline test
    /// inputs only; they qualify no production key provider.
    mod key_source {
        use super::*;
        use crate::server::cloud_backup::fake::{Fault, Op};
        use seed::{ResolvedSeedKey, SeedKeySource};
        use std::cell::RefCell;

        /// Answers every request with `answer` and records what it was
        /// asked for.
        pub(super) struct Source {
            answer: fn() -> Result<Option<ResolvedSeedKey>, ApiError>,
            asked: RefCell<Vec<String>>,
        }

        impl SeedKeySource for Source {
            fn resolve(&self, secret_version: &str) -> Result<Option<ResolvedSeedKey>, ApiError> {
                self.asked.borrow_mut().push(secret_version.to_owned());
                (self.answer)()
            }
        }

        pub(super) fn source(answer: fn() -> Result<Option<ResolvedSeedKey>, ApiError>) -> Source {
            Source {
                answer,
                asked: RefCell::new(Vec::new()),
            }
        }

        pub(super) fn resolved(secret_version: &str, byte: u8) -> Option<ResolvedSeedKey> {
            Some(ResolvedSeedKey {
                secret_version: secret_version.to_owned(),
                key: key(byte),
            })
        }

        /// The retained configuration of `referenced(SECRET)`.
        fn retained() -> SeedConfig {
            SeedConfig::new(3, Encryption::SecretReference(SECRET.into()), EMPTY).unwrap()
        }

        pub(super) fn right() -> Source {
            source(|| Ok(resolved(SECRET, 7)))
        }

        pub(super) fn asked(source: &Source) -> Vec<String> {
            source.asked.borrow().clone()
        }

        /// `seed::seed_create_from` while `op`'s tenant is reserved and
        /// unrouted.
        fn seed_from(
            ops: &Operations,
            op: &str,
            attempt: &str,
            dir: &Path,
            source: &dyn SeedKeySource,
        ) -> Result<seed::SeedReceipt, ApiError> {
            let (_, objects) = super::publication::control_of(&ops.load(op).unwrap().intent, true);
            seed::seed_create_from(ops, &objects, op, &ops.fence_now(op, attempt), dir, source)
        }

        /// Refused with `code`, leaving `dir` empty and the journal
        /// unchanged.
        fn refused(ops: &Operations, op: &str, attempt: &str, source: &Source, code: &str) {
            let dir = private_dir();
            let journal = ops.journal(op).unwrap();
            let error = seed_from(ops, op, attempt, dir.path(), source).unwrap_err();
            assert_eq!(error.code, code, "{}", error.message);
            assert!(entries(dir.path()).is_empty());
            assert_eq!(ops.journal(op).unwrap(), journal);
        }

        #[test]
        fn another_operation_cannot_resolve_or_replay_the_bound_key() {
            let (ops, op) = accepted(&profile(Some(referenced(SECRET))), EMPTY);
            let original = ops.load(&op).unwrap();
            let error = ops
                .accept(
                    ADMIN,
                    "another-create",
                    &original.intent.payload,
                    &original.contents.values().cloned().collect::<Vec<_>>(),
                    1_700_000_000_000,
                )
                .unwrap_err();
            assert_eq!(error.code, "seed_configuration_unsupported");
            let rebound = Operations::operation_id(ADMIN, "another-create");
            assert!(ops.load(&rebound).is_err());
        }

        #[test]
        fn cancellation_during_seed_recording_is_not_reported_as_success() {
            let memory = Arc::new(Memory::default());
            let (ops, op) = accepted_in(memory.clone(), &profile(Some(plain(3))), EMPTY, &[WRITER]);
            ops.claim(&op, ATTEMPT, None).unwrap();
            let intent = ops.load(&op).unwrap().intent;
            let (control, objects) = super::publication::control_of(&intent, true);
            let cancel_memory = memory.clone();
            let cancel_control = control.clone();
            memory.hook(Op::Put, "journal.json", move || {
                let ops = Operations::new(cancel_memory, "provisioning");
                let objects = Objects::new(cancel_control, "control/state.json");
                request_cancel(&ops, &objects, &intent, 1_700_000_000_000).unwrap();
            });
            let dir = private_dir();
            let error = seed::seed_create_from(
                &ops,
                &objects,
                &op,
                &ops.fence_now(&op, ATTEMPT),
                dir.path(),
                &right(),
            )
            .unwrap_err();
            assert_eq!(error.code, "seed_create_indeterminate");
            let (database, receipt) = files(dir.path(), &op);
            let artifacts = (
                std::fs::read(&database).unwrap(),
                std::fs::read(&receipt).unwrap(),
            );
            assert!(recorded_seed(&ops.journal(&op).unwrap()).is_some());
            let error = seed::seed_create_from(
                &ops,
                &objects,
                &op,
                &ops.fence_now(&op, ATTEMPT),
                dir.path(),
                &right(),
            )
            .unwrap_err();
            assert_eq!(error.code, "operation_not_provisionable");
            assert_eq!(
                artifacts,
                (
                    std::fs::read(database).unwrap(),
                    std::fs::read(receipt).unwrap()
                )
            );
        }

        #[test]
        fn failed_post_seed_confirmation_preserves_artifacts_for_retry() {
            let memory = Arc::new(Memory::default());
            let (ops, op) = accepted_in(memory.clone(), &profile(Some(plain(3))), EMPTY, &[WRITER]);
            ops.claim(&op, ATTEMPT, None).unwrap();
            let intent = ops.load(&op).unwrap().intent;
            let (control, objects) = super::publication::control_of(&intent, true);
            memory.hook(Op::Put, "journal.json", move || {
                control.fault(Op::Get, "control/state.json", Fault::Before, 0, 1);
            });
            let dir = private_dir();
            let error = seed::seed_create_from(
                &ops,
                &objects,
                &op,
                &ops.fence_now(&op, ATTEMPT),
                dir.path(),
                &right(),
            )
            .unwrap_err();
            assert_eq!(error.code, "seed_create_indeterminate");
            let (database, receipt) = files(dir.path(), &op);
            let artifacts = (
                std::fs::read(&database).unwrap(),
                std::fs::read(&receipt).unwrap(),
            );
            let made = seed::seed_create_from(
                &ops,
                &objects,
                &op,
                &ops.fence_now(&op, ATTEMPT),
                dir.path(),
                &right(),
            )
            .unwrap();
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
            assert_eq!(
                artifacts,
                (
                    std::fs::read(database).unwrap(),
                    std::fs::read(receipt).unwrap()
                )
            );
        }

        #[test]
        fn a_changed_seed_journal_is_not_reported_as_success() {
            let memory = Arc::new(Memory::default());
            let (ops, op) = accepted_in(memory.clone(), &profile(Some(plain(3))), EMPTY, &[WRITER]);
            ops.claim(&op, ATTEMPT, None).unwrap();
            let intent = ops.load(&op).unwrap().intent;
            let (_, objects) = super::publication::control_of(&intent, true);
            let second_put = memory.clone();
            let journal_path = format!("provisioning/operations/{op}/journal.json");
            memory.hook(Op::Put, "journal.json", move || {
                let post_read = second_put.clone();
                second_put.hook(Op::Put, "journal.json", move || {
                    let mutate = post_read.clone();
                    post_read.hook(Op::Get, "journal.json", move || {
                        let mut journal: Journal =
                            serde_json::from_slice(&mutate.raw(&journal_path).unwrap()).unwrap();
                        journal.steps.clear();
                        mutate.set_raw(&journal_path, &serde_json::to_vec(&journal).unwrap());
                    });
                });
            });
            let dir = private_dir();
            let error = seed::seed_create_from(
                &ops,
                &objects,
                &op,
                &ops.fence_now(&op, ATTEMPT),
                dir.path(),
                &right(),
            )
            .unwrap_err();
            assert_eq!(error.code, "seed_create_indeterminate");
            let (database, receipt) = files(dir.path(), &op);
            assert!(database.is_file());
            assert!(receipt.is_file());
        }

        #[test]
        fn an_encrypted_create_is_seeded_with_exactly_its_retained_version() {
            let dir = private_dir();
            let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
            let source = right();
            let made = seed_from(&ops, &op, ATTEMPT, dir.path(), &source).unwrap();
            assert_eq!(asked(&source), [SECRET]);
            assert_eq!(made.configuration_digest, retained().digest());
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
            // The real seed_create wrote it with the resolved key only.
            assert_eq!(
                seed::verify(dir.path(), &op, &retained(), Some(&key(7))).unwrap(),
                made
            );
            let error = seed::verify(dir.path(), &op, &retained(), Some(&key(8))).unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");

            // A replay from the same source returns it, changing nothing.
            let before = (entries(dir.path()), ops.journal(&op).unwrap());
            let (database, receipt) = files(dir.path(), &op);
            let bytes = (
                std::fs::read(&database).unwrap(),
                std::fs::read(&receipt).unwrap(),
            );
            let again = seed_from(&ops, &op, ATTEMPT, dir.path(), &source).unwrap();
            assert_eq!(again, made);
            assert_eq!(asked(&source), [SECRET, SECRET]);
            assert_eq!((entries(dir.path()), ops.journal(&op).unwrap()), before);
            assert_eq!(
                (
                    std::fs::read(&database).unwrap(),
                    std::fs::read(&receipt).unwrap()
                ),
                bytes
            );
        }

        #[test]
        fn a_plaintext_create_never_asks_for_a_key() {
            let dir = private_dir();
            let (ops, op) = claimed(&profile(Some(plain(3))), EMPTY);
            let source = right();
            let made = seed_from(&ops, &op, ATTEMPT, dir.path(), &source).unwrap();
            assert!(asked(&source).is_empty());
            assert_eq!(made.configuration_digest, config(3).digest());
            assert_eq!(
                seed::verify(dir.path(), &op, &config(3), None).unwrap(),
                made
            );
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
        }

        #[test]
        fn an_absent_mismatched_or_failed_key_has_no_effect() {
            let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
            let absent = source(|| Ok(None));
            refused(&ops, &op, ATTEMPT, &absent, "seed_key_unavailable");
            // Another version of the secret, or another secret.
            let other_version = source(|| Ok(resolved("tenant-db-key@5", 7)));
            refused(&ops, &op, ATTEMPT, &other_version, "seed_key_unavailable");
            let other_secret = source(|| Ok(resolved("archive-sas@3", 7)));
            refused(&ops, &op, ATTEMPT, &other_secret, "seed_key_unavailable");
            // A provider error is never passed through as its own outcome.
            let failing = source(|| Err(conflict("provider_specific", "the provider failed")));
            refused(&ops, &op, ATTEMPT, &failing, "seed_key_unavailable");
            for source in [absent, other_version, other_secret, failing] {
                assert_eq!(asked(&source), [SECRET]);
            }
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), None);
            // The retry with the right source seeds.
            let dir = private_dir();
            seed_from(&ops, &op, ATTEMPT, dir.path(), &right()).unwrap();
        }

        #[test]
        fn the_claim_and_configuration_are_checked_before_the_source() {
            let sealed = profile(Some(referenced(SECRET)));
            // Unclaimed, then claimed by another attempt.
            let (ops, op) = accepted(&sealed, EMPTY);
            let source = right();
            refused(&ops, &op, ATTEMPT, &source, "actuator_not_owner");
            ops.claim(&op, "worker-b", None).unwrap();
            refused(&ops, &op, ATTEMPT, &source, "actuator_not_owner");
            // A closed journal.
            let memory = Arc::new(Memory::default());
            let (ops, op) = accepted_in(memory.clone(), &sealed, EMPTY, &[WRITER]);
            ops.claim(&op, ATTEMPT, None).unwrap();
            let name = format!("provisioning/operations/{op}/journal.json");
            let mut journal: Value = serde_json::from_slice(&memory.raw(&name).unwrap()).unwrap();
            journal["closed"] = Value::Bool(true);
            memory.set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            refused(&ops, &op, ATTEMPT, &source, "operation_terminal");
            // A profile without seed configuration remains unseedable.
            let (ops, op) = claimed(&profile(None), EMPTY);
            refused(
                &ops,
                &op,
                ATTEMPT,
                &source,
                "seed_configuration_unsupported",
            );
            assert!(asked(&source).is_empty());
        }

        #[test]
        fn another_key_from_the_source_never_replaces_the_seed() {
            let dir = private_dir();
            let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
            let made = seed_from(&ops, &op, ATTEMPT, dir.path(), &right()).unwrap();
            let (database, receipt) = files(dir.path(), &op);
            let bytes = (
                std::fs::read(&database).unwrap(),
                std::fs::read(&receipt).unwrap(),
            );
            let journal = ops.journal(&op).unwrap();
            // The retained version now resolving to other key bytes.
            let rotated = source(|| Ok(resolved(SECRET, 8)));
            let error = seed_from(&ops, &op, ATTEMPT, dir.path(), &rotated).unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(
                (
                    std::fs::read(&database).unwrap(),
                    std::fs::read(&receipt).unwrap()
                ),
                bytes
            );
            assert_eq!(ops.journal(&op).unwrap(), journal);
            assert_eq!(
                seed_from(&ops, &op, ATTEMPT, dir.path(), &right()).unwrap(),
                made
            );
        }

        #[test]
        fn the_unknown_step_and_receiptless_rules_still_hold() {
            // A seed step of unknown outcome stays refused with the right
            // key; nothing is seeded.
            let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
            let lost = sha256_hex(b"a seed whose artifacts are lost");
            ops.record(&op, ATTEMPT, &seed_action(&lost)).unwrap();
            refused(&ops, &op, ATTEMPT, &right(), "seed_artifact_unverified");

            // A receiptless database stays refused; fresh staging seeds.
            let dir = private_dir();
            let (ops, op) = claimed(&profile(Some(referenced(SECRET))), EMPTY);
            seed::seed(dir.path(), &op, &retained(), Some(&key(7))).unwrap();
            let (database, receipt) = files(dir.path(), &op);
            std::fs::remove_file(&receipt).unwrap();
            let orphan = std::fs::read(&database).unwrap();
            let error = seed_from(&ops, &op, ATTEMPT, dir.path(), &right()).unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(std::fs::read(&database).unwrap(), orphan);
            assert!(!receipt.exists());
            let fresh = private_dir();
            let made = seed_from(&ops, &op, ATTEMPT, fresh.path(), &right()).unwrap();
            assert_eq!(recorded_seed(&ops.journal(&op).unwrap()), Some(made.seed()));
        }
    }

    /// ITEM-010: a claimed create stages exactly its journaled seed for
    /// its writer through the immutable handoff (`seed::publish_create`).
    /// Staging is not installation or readiness, and the destination is
    /// only named, not proven bound (OD-002). The key is caller-supplied.
    mod publication {
        mod filerest;

        use super::*;
        use crate::server::cloud_backup::fake::{Fault, Op};
        use crate::server::control_state::Route;
        use crate::server::{credentials, tenants};
        use seed::{Destination, Handoff, HandoffManifest, SeedReceipt};

        const CONTROL: &str = "control/state.json";
        const NOW: u64 = 1_700_000_000_000;
        const OTHER: &str = "fedcba9876543210fedcba9876543210";
        const STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env/storages/tenant-a-data";
        const ENVIRONMENT: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env";
        const WRITER_B: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-b-writer";
        const STORAGE_B: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env/storages/tenant-b-data";

        /// A seedable writer profile whose writer app runs in `environment`
        /// and that verifies the environment storage definitions `storages`
        /// and container apps `apps` besides it.
        fn declared(environment: &str, storages: &[&str], apps: &[&str]) -> Vec<u8> {
            let app = |id: &str, ownership: &str| {
                json!({"id": id, "ownership": ownership, "body": {"location": "westus2", "properties": {
                    "environmentId": environment,
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {
                        "containers": [{"name": "vlite", "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000", "resources": {"cpu": 0.5, "memory": "1Gi"}}],
                        "scale": {"minReplicas": 1, "maxReplicas": 1}
                    }
                }}})
            };
            let mut resources = vec![app(WRITER, "owned")];
            resources.extend(apps.iter().map(|id| app(id, "verified")));
            resources.extend(storages.iter().map(|id| {
                json!({"id": id, "ownership": "verified", "body": {"properties": {
                    "azureFile": {"shareName": "tenant-data", "accessMode": "ReadWrite"}
                }}})
            }));
            serde_json::to_vec(&json!({"resources": resources, "seed_configuration": plain(3)}))
                .unwrap()
        }

        struct World {
            memory: Arc<Memory>,
            ops: Operations,
            control: Arc<Memory>,
            objects: Objects,
            intent: Intent,
            blobs: Arc<Memory>,
            handoff: Handoff,
            dir: tempfile::TempDir,
        }

        /// An accepted, seedable create of `profile` and the accepted
        /// inventory `resources` whose tenant is reserved (unless `reserve`
        /// is false) and unrouted; nothing is claimed or seeded.
        fn world_in(reserve: bool, profile: &[u8], resources: &[&str]) -> World {
            let memory = Arc::new(Memory::default());
            let (ops, op) = accepted_in(memory.clone(), profile, EMPTY, resources);
            let intent = ops.load(&op).unwrap().intent;
            let (control, objects) = control_of(&intent, reserve);
            let blobs = Arc::new(Memory::default());
            let handoff = Handoff::new(blobs.clone(), "tenants/seed-handoff").unwrap();
            World {
                memory,
                ops,
                control,
                objects,
                intent,
                blobs,
                handoff,
                dir: private_dir(),
            }
        }

        /// Control state holding another routed tenant and, unless
        /// `reserve` is false, `intent`'s reservation of its unrouted tenant.
        pub(super) fn control_of(intent: &Intent, reserve: bool) -> (Arc<Memory>, Objects) {
            let (issued, _) = credentials::tests::issued(&[("bbbbbbbbbbbb", Some(OTHER))], 0x77);
            let shared = tenants::Store::for_test(vec![tenants::Tenant::for_test(OTHER, None)]);
            let control = Arc::new(Memory::default());
            let objects = Objects::new(control.clone(), CONTROL);
            objects
                .create(
                    Snapshot::import(&issued, Some(&shared))
                        .unwrap()
                        .with_directory(vec![Route::shared_for_test(OTHER)]),
                    NOW,
                )
                .unwrap();
            if reserve {
                let tenant = tenants::Tenant::for_test(&intent.tenant_id, None);
                objects
                    .update(NOW, |current| {
                        current.with_tenant(&tenant)?.reserve(
                            &intent.tenant_id,
                            &intent.operation_id,
                            Kind::Create,
                            &intent.request_digest,
                        )
                    })
                    .unwrap();
            }
            (control, objects)
        }

        /// [`world_in`] with the declared writer and its one storage.
        fn world_with(reserve: bool) -> World {
            world_in(
                reserve,
                &declared(ENVIRONMENT, &[STORAGE], &[]),
                &[WRITER, STORAGE],
            )
        }

        fn world() -> World {
            world_with(true)
        }

        /// Claimed by `ATTEMPT` and seeded through `seed_create`.
        fn seeded() -> (World, SeedReceipt) {
            seeded_in(world())
        }

        fn seeded_in(w: World) -> (World, SeedReceipt) {
            w.ops.claim(w.op(), ATTEMPT, None).unwrap();
            let made =
                seed::seed_create(&w.ops, w.op(), &w.fence(ATTEMPT), w.dir.path(), None).unwrap();
            (w, made)
        }

        fn destination() -> Destination {
            Destination::new(WRITER, STORAGE).unwrap()
        }

        impl World {
            fn op(&self) -> &str {
                &self.intent.operation_id
            }

            /// `attempt`'s fence at the journal's current generation, read
            /// from the stored bytes so it neither consumes nor trips a
            /// store fault or hook injected for the composition under test.
            /// An absent journal is unclaimed: fence 0, as `journal` reads it.
            fn fence(&self, attempt: &str) -> Fence {
                let name = format!("provisioning/operations/{}/journal.json", self.op());
                let epoch = self.memory.raw(&name).map_or(0, |bytes| {
                    serde_json::from_slice::<Journal>(&bytes).unwrap().fence
                });
                Fence {
                    attempt: attempt.into(),
                    epoch,
                }
            }

            fn publish_from(&self, attempt: &str, dir: &Path) -> Result<HandoffManifest, ApiError> {
                self.publish_to(attempt, dir, &destination())
            }

            fn publish_to(
                &self,
                attempt: &str,
                dir: &Path,
                destination: &Destination,
            ) -> Result<HandoffManifest, ApiError> {
                seed::publish_create(
                    &self.ops,
                    &self.objects,
                    &self.handoff,
                    self.op(),
                    &self.fence(attempt),
                    dir,
                    None,
                    destination,
                )
            }

            fn publish(&self) -> Result<HandoffManifest, ApiError> {
                self.publish_from(ATTEMPT, self.dir.path())
            }

            /// Every staged object, by name.
            fn staged(&self) -> Vec<(String, Vec<u8>)> {
                self.blobs
                    .names()
                    .into_iter()
                    .map(|name| {
                        let bytes = self.blobs.raw(&name).unwrap();
                        (name, bytes)
                    })
                    .collect()
            }

            /// Refused with `code`, staging nothing and changing neither the
            /// journal nor the control state.
            fn refused(&self, attempt: &str, dir: &Path, code: &str) {
                self.refused_to(attempt, dir, &destination(), code);
            }

            fn refused_to(&self, attempt: &str, dir: &Path, destination: &Destination, code: &str) {
                let journal = self.ops.journal(self.op()).unwrap();
                let control = self.control.raw(CONTROL);
                let error = self.publish_to(attempt, dir, destination).unwrap_err();
                assert_eq!(error.code, code, "{}", error.message);
                assert!(self.blobs.names().is_empty());
                assert_eq!(self.ops.journal(self.op()).unwrap(), journal);
                assert_eq!(self.control.raw(CONTROL), control);
            }
        }

        #[test]
        fn a_seeded_create_stages_exactly_its_journaled_seed() {
            let (w, made) = seeded();
            let journal = w.ops.journal(w.op()).unwrap();
            let control = w.control.raw(CONTROL);
            let manifest = w.publish().unwrap();
            assert_eq!(manifest.receipt, made);
            assert_eq!(manifest.receipt.seed(), recorded_seed(&journal).unwrap());
            assert_eq!(manifest.configuration_digest, config(3).digest());
            let staged = w.staged();
            assert_eq!(staged.len(), 2);

            // The writer side downloads exactly the journaled seed.
            let staging = private_dir();
            let downloaded = w
                .handoff
                .download(w.op(), &config(3), None, &destination(), staging.path())
                .unwrap();
            assert_eq!(downloaded, made);

            // A replay returns the same manifest and writes nothing; the
            // publication journals nothing and changes no control state.
            assert_eq!(w.publish().unwrap(), manifest);
            assert_eq!(w.staged(), staged);
            assert_eq!(w.ops.journal(w.op()).unwrap(), journal);
            assert_eq!(w.control.raw(CONTROL), control);
        }

        #[test]
        fn publication_needs_the_exact_claimant_and_its_journaled_seed() {
            // Unclaimed, then claimed by another attempt.
            let w = world();
            seed::seed(w.dir.path(), w.op(), &config(3), None).unwrap();
            w.refused(ATTEMPT, w.dir.path(), "actuator_not_owner");
            w.ops.claim(w.op(), "worker-b", None).unwrap();
            w.refused(ATTEMPT, w.dir.path(), "actuator_not_owner");

            // Claimed and its own seed on disk, but no seed journaled, or
            // only a seed step of unknown outcome.
            let w = world();
            w.ops.claim(w.op(), ATTEMPT, None).unwrap();
            let receipt = seed::seed(w.dir.path(), w.op(), &config(3), None).unwrap();
            w.refused(ATTEMPT, w.dir.path(), "seed_unrecorded");
            w.ops
                .record(w.op(), ATTEMPT, &seed_action(&receipt.database_digest))
                .unwrap();
            w.refused(ATTEMPT, w.dir.path(), "seed_unrecorded");

            // A journaled seed, but another valid seed of the operation on
            // disk, or another operation's seed, or none at all.
            let (w, _) = seeded();
            let other = private_dir();
            seed::seed(other.path(), w.op(), &config(3), None).unwrap();
            w.refused(ATTEMPT, other.path(), "seed_artifact_unverified");
            let (foreign, _) = seeded();
            w.refused(ATTEMPT, foreign.dir.path(), "seed_artifact_unverified");
            let empty = private_dir();
            w.refused(ATTEMPT, empty.path(), "seed_artifact_unverified");
            assert!(foreign.blobs.names().is_empty());
            // A seeded create's claim is not usable by another attempt.
            w.refused("worker-b", w.dir.path(), "actuator_not_owner");
            assert!(w.publish().is_ok());
        }

        #[test]
        fn an_unreserved_cancelled_or_closed_create_stages_nothing() {
            // No reservation.
            let w = world_with(false);
            w.ops.claim(w.op(), ATTEMPT, None).unwrap();
            seed::seed_create(&w.ops, w.op(), &w.fence(ATTEMPT), w.dir.path(), None).unwrap();
            w.refused(ATTEMPT, w.dir.path(), "operation_not_provisionable");

            // Cancellation requested.
            let (w, _) = seeded();
            request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
            w.refused(ATTEMPT, w.dir.path(), "operation_not_provisionable");

            // A closed journal.
            let (w, _) = seeded();
            let name = format!("provisioning/operations/{}/journal.json", w.op());
            let mut journal: serde_json::Value =
                serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
            journal["closed"] = Value::Bool(true);
            w.memory
                .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            w.refused(ATTEMPT, w.dir.path(), "operation_terminal");

            // An operation that was never accepted.
            let (w, _) = seeded();
            let error = seed::publish_create(
                &w.ops,
                &w.objects,
                &w.handoff,
                "ffffffffffffffffffffffffffffffff",
                &Fence {
                    attempt: ATTEMPT.into(),
                    epoch: 1,
                },
                w.dir.path(),
                None,
                &destination(),
            )
            .unwrap_err();
            assert_ne!(error.status, StatusCode::OK);
            assert!(w.blobs.names().is_empty());
        }

        #[test]
        fn an_unknown_outcome_stays_indeterminate_and_keeps_what_was_staged() {
            // A failed journal read before any write stages nothing.
            let (w, made) = seeded();
            w.memory.fault(Op::Get, "journal.json", Fault::Before, 0, 1);
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "operation_store_unavailable");
            assert!(w.blobs.names().is_empty());

            // A lost database write: indeterminate, then completed exactly.
            w.blobs.fault(Op::Put, ".vlite", Fault::Before, 0, 1);
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "seed_handoff_indeterminate");
            assert!(w.blobs.names().is_empty());
            let manifest = w.publish().unwrap();
            assert_eq!(manifest.receipt, made);

            // A journal read failing after staging: no success is claimed
            // and the staged objects are kept.
            let (w, made) = seeded();
            let memory = w.memory.clone();
            w.blobs.hook(Op::Put, "manifest.json", move || {
                memory.fault(Op::Get, "journal.json", Fault::Before, 0, 1);
            });
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "seed_handoff_indeterminate");
            let staged = w.staged();
            assert_eq!(staged.len(), 2);
            assert_eq!(w.publish().unwrap().receipt, made);
            assert_eq!(w.staged(), staged);
        }

        #[test]
        fn a_cancellation_racing_the_upload_is_never_reported_as_staged() {
            let (w, _) = seeded();
            let (memory, control, intent) = (w.memory.clone(), w.control.clone(), w.intent.clone());
            w.blobs.hook(Op::Put, "manifest.json", move || {
                let ops = Operations::new(memory, "provisioning");
                let objects = Objects::new(control, CONTROL);
                request_cancel(&ops, &objects, &intent, NOW).unwrap();
            });
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "seed_handoff_indeterminate");
            // The immutable objects stay; nothing is deleted or rewritten,
            // and every later attempt is refused.
            let staged = w.staged();
            assert_eq!(staged.len(), 2);
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "operation_not_provisionable");
            assert_eq!(w.staged(), staged);
        }

        /// The destination must be exactly the writer and storage the
        /// retained profile and accepted inventory configure (ARM IDs
        /// compare case-insensitively); the configured spelling is staged.
        /// This checks configuration only, never platform binding (OD-002).
        #[test]
        fn only_the_configured_writer_and_storage_are_staged() {
            let (w, _) = seeded();
            let named = |writer: &str, storage: &str| Destination::new(writer, storage).unwrap();
            let dir = w.dir.path();
            let mismatch = "seed_destination_mismatch";
            w.refused_to(ATTEMPT, dir, &named(WRITER_B, STORAGE), mismatch);
            w.refused_to(ATTEMPT, dir, &named(WRITER, STORAGE_B), mismatch);
            w.refused_to(ATTEMPT, dir, &named(WRITER_B, STORAGE_B), mismatch);

            let respelled = named(
                &WRITER.replace("resourceGroups", "RESOURCEGROUPS"),
                &STORAGE.replace("/storages/", "/Storages/"),
            );
            assert_ne!(respelled, destination());
            let manifest = w.publish_to(ATTEMPT, dir, &respelled).unwrap();
            assert_eq!(manifest.destination, destination());
            assert_eq!(manifest.destination_digest, destination().digest());
            // Neither spelling poisons a retry.
            let staged = w.staged();
            assert_eq!(w.publish().unwrap(), manifest);
            assert_eq!(w.publish_to(ATTEMPT, dir, &respelled).unwrap(), manifest);
            assert_eq!(w.staged(), staged);
        }

        /// The writer side may name the destination in the spelling it was
        /// published with; the stored manifest keeps the configured exact
        /// spelling and its digest, and another destination or a tampered
        /// manifest is refused before anything local is written.
        #[test]
        fn a_respelled_destination_downloads_what_it_published() {
            let (w, made) = seeded();
            let named = |writer: &str, storage: &str| Destination::new(writer, storage).unwrap();
            let respelled = named(
                &WRITER.replace("resourceGroups", "RESOURCEGROUPS"),
                &STORAGE.replace("/storages/", "/Storages/"),
            );
            w.publish_to(ATTEMPT, w.dir.path(), &respelled).unwrap();
            let staged = w.staged();
            let download = |destination: &Destination| {
                let staging = private_dir();
                let got = w
                    .handoff
                    .download(w.op(), &config(3), None, destination, staging.path());
                let written = std::fs::read_dir(staging.path()).unwrap().count();
                (got, written)
            };
            for destination in [&respelled, &destination()] {
                let (got, _) = download(destination);
                assert_eq!(got.unwrap(), made);
            }
            for other in [
                named(WRITER_B, STORAGE),
                named(WRITER, STORAGE_B),
                named(WRITER_B, STORAGE_B),
            ] {
                let (got, written) = download(&other);
                assert_eq!(got.unwrap_err().code, "seed_handoff_conflict");
                assert_eq!(written, 0);
            }
            assert_eq!(w.staged(), staged);

            // The stored spelling and digest are checked exactly.
            let (name, original) = staged
                .iter()
                .find(|(name, _)| name.ends_with("manifest.json"))
                .cloned()
                .unwrap();
            let mut respelled_only: serde_json::Value = serde_json::from_slice(&original).unwrap();
            respelled_only["destination"]["writer"] =
                WRITER.replace("resourceGroups", "RESOURCEGROUPS").into();
            let mut digest_only: serde_json::Value = serde_json::from_slice(&original).unwrap();
            digest_only["destination_digest"] = respelled.digest().into();
            for tampered in [respelled_only, digest_only] {
                w.blobs
                    .set_raw(&name, &serde_json::to_vec(&tampered).unwrap());
                for destination in [&respelled, &destination()] {
                    let (got, written) = download(destination);
                    assert_eq!(got.unwrap_err().code, "seed_handoff_unverified");
                    assert_eq!(written, 0);
                }
            }
        }

        #[test]
        fn an_absent_ambiguous_or_inconsistent_configuration_stages_nothing() {
            let elsewhere = ENVIRONMENT.replace("tenant-env", "other-env");
            let respelled = STORAGE.replace("/storages/", "/STORAGES/");
            let unconfigured = "seed_destination_unconfigured";
            let inventory = "profile_resource_mismatch";
            let cases: [(Vec<u8>, &[&str], &str); 4] = [
                // No storage, two storages, or a second container app.
                (declared(ENVIRONMENT, &[], &[]), &[WRITER], unconfigured),
                (
                    declared(ENVIRONMENT, &[STORAGE, STORAGE_B], &[]),
                    &[WRITER, STORAGE, STORAGE_B],
                    unconfigured,
                ),
                (
                    declared(ENVIRONMENT, &[STORAGE], &[WRITER_B]),
                    &[WRITER, WRITER_B, STORAGE],
                    unconfigured,
                ),
                // The storage is not in the writer's environment.
                (
                    declared(&elsewhere, &[STORAGE], &[]),
                    &[WRITER, STORAGE],
                    unconfigured,
                ),
            ];
            for (profile, resources, code) in cases {
                let (w, _) = seeded_in(world_in(true, &profile, resources));
                w.refused(ATTEMPT, w.dir.path(), code);
            }
            for resources in [
                vec![WRITER],
                vec![WRITER, STORAGE, STORAGE_B],
                vec![WRITER, STORAGE, &respelled],
            ] {
                let ops = Operations::new(Arc::new(Memory::default()), "provisioning");
                let profile = declared(ENVIRONMENT, &[STORAGE], &[]);
                let payload = Payload::Create {
                    name: "contoso".into(),
                    max_vectors: Some(1000),
                    writer_profile: sha256_hex(&profile),
                    initialization: sha256_hex(EMPTY),
                    resources: resources.iter().map(|id| (*id).to_owned()).collect(),
                    secret_versions: vec!["archive-sas@3".into(), SECRET.into()],
                    archive_target: None,
                };
                let error = ops
                    .accept(
                        ADMIN,
                        IDEMPOTENCY,
                        &payload,
                        &[profile, EMPTY.to_vec()],
                        NOW,
                    )
                    .unwrap_err();
                assert_eq!(error.code, inventory);
            }
        }

        /// The verified bytes are staged: a valid seed of the same
        /// operation swapped in at the first handoff read after
        /// verification is never read, and a replay checks the disk again.
        #[test]
        fn a_seed_replaced_after_verification_is_never_staged() {
            let (w, made) = seeded();
            let (database, receipt) = files(w.dir.path(), w.op());
            let original = (
                std::fs::read(&database).unwrap(),
                std::fs::read(&receipt).unwrap(),
            );
            let other = private_dir();
            let replacement = seed::seed(other.path(), w.op(), &config(3), None).unwrap();
            assert_ne!(replacement.seed(), made.seed());
            let (from_database, from_receipt) = files(other.path(), w.op());
            let (to_database, to_receipt) = (database.clone(), receipt.clone());
            w.blobs.hook(Op::Get, "manifest.json", move || {
                std::fs::copy(&from_database, &to_database).unwrap();
                std::fs::copy(&from_receipt, &to_receipt).unwrap();
            });
            let manifest = w.publish().unwrap();
            assert_eq!(manifest.receipt, made);
            assert_ne!(std::fs::read(&database).unwrap(), original.0);
            let staged = w.staged();
            let object = staged
                .iter()
                .find(|(name, _)| name.contains("database-"))
                .unwrap();
            assert!(object.0.contains(&made.database_digest));
            assert_eq!(object.1, original.0);

            // The replacement on disk is refused before any write ...
            let error = w.publish().unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(w.staged(), staged);
            // ... and the journaled artifact replays exactly.
            std::fs::write(&database, &original.0).unwrap();
            std::fs::write(&receipt, &original.1).unwrap();
            assert_eq!(w.publish().unwrap(), manifest);
            assert_eq!(w.staged(), staged);
        }

        /// ITEM-010: a journaled seed whose local receipt metadata is lost.
        /// The settled journal step and the retained profile bind every
        /// receipt field, so only the current claimant of an uncancelled
        /// reservation may rebuild it, beside the unchanged database that
        /// re-verifies exactly. Database bytes are never written.
        mod lost_receipt {
            use super::*;

            /// The journal's seed step.
            fn seed_step(journal: &mut Value) -> &mut Value {
                journal["steps"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|step| step["action"]["resource"] == "seed")
                    .unwrap()
            }

            fn contents(dir: &Path) -> Vec<(String, Vec<u8>)> {
                entries(dir)
                    .into_iter()
                    .map(|name| {
                        let bytes = std::fs::read(dir.join(&name)).unwrap();
                        (name, bytes)
                    })
                    .collect()
            }

            fn journal_name(w: &World) -> String {
                format!("provisioning/operations/{}/journal.json", w.op())
            }

            fn edit_journal(w: &World, change: impl FnOnce(&mut Value)) {
                let name = journal_name(w);
                let mut journal: Value =
                    serde_json::from_slice(&w.memory.raw(&name).unwrap()).unwrap();
                change(&mut journal);
                w.memory
                    .set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            }

            impl World {
                fn recover(
                    &self,
                    attempt: &str,
                    dir: &Path,
                    key: Option<&EncryptionKey>,
                ) -> Result<SeedReceipt, ApiError> {
                    seed::recover_receipt(
                        &self.ops,
                        &self.objects,
                        self.op(),
                        &self.fence(attempt),
                        dir,
                        key,
                    )
                }

                /// Refused with `code`, changing no local file, the journal
                /// or the control state.
                fn unrecovered(
                    &self,
                    attempt: &str,
                    dir: &Path,
                    key: Option<&EncryptionKey>,
                    code: &str,
                ) {
                    let before = contents(dir);
                    let journal = self.memory.raw(&journal_name(self));
                    let control = self.control.raw(CONTROL);
                    for _ in 0..2 {
                        let error = self.recover(attempt, dir, key).unwrap_err();
                        assert_eq!(error.code, code, "{}", error.message);
                        assert_eq!(contents(dir), before);
                        assert_eq!(self.memory.raw(&journal_name(self)), journal);
                        assert_eq!(self.control.raw(CONTROL), control);
                    }
                }
            }

            /// Seeded and journaled, then its receipt lost: the original
            /// receipt bytes.
            fn lost() -> (World, SeedReceipt, Vec<u8>) {
                let (w, made) = seeded();
                let (_, receipt) = files(w.dir.path(), w.op());
                let body = std::fs::read(&receipt).unwrap();
                std::fs::remove_file(&receipt).unwrap();
                (w, made, body)
            }

            #[test]
            fn the_current_claimant_rebuilds_the_exact_journaled_receipt() {
                let (w, made, body) = lost();
                let (database, receipt) = files(w.dir.path(), w.op());
                let bytes = std::fs::read(&database).unwrap();
                let journal = w.memory.raw(&journal_name(&w));
                let control = w.control.raw(CONTROL);
                assert_eq!(w.recover(ATTEMPT, w.dir.path(), None).unwrap(), made);
                assert_eq!(std::fs::read(&receipt).unwrap(), body);
                assert_eq!(std::fs::read(&database).unwrap(), bytes);
                assert_eq!(
                    seed::verify(w.dir.path(), w.op(), &config(3), None).unwrap(),
                    made
                );
                // Recovery journals nothing and changes no control state.
                assert_eq!(w.memory.raw(&journal_name(&w)), journal);
                assert_eq!(w.control.raw(CONTROL), control);
                // A replay (or an intact receipt) writes nothing.
                let files = contents(w.dir.path());
                assert_eq!(w.recover(ATTEMPT, w.dir.path(), None).unwrap(), made);
                assert_eq!(contents(w.dir.path()), files);
                // The existing journaled paths accept the rebuilt receipt.
                assert_eq!(
                    seed::seed_create(&w.ops, w.op(), &w.fence(ATTEMPT), w.dir.path(), None)
                        .unwrap(),
                    made
                );
                assert_eq!(w.publish().unwrap().receipt, made);
                assert_eq!(w.memory.raw(&journal_name(&w)), journal);
            }

            #[test]
            fn only_the_current_claim_of_an_open_uncancelled_create_rebuilds() {
                // Another attempt, or a claim taken over by one.
                let (w, _, _) = lost();
                w.unrecovered("worker-b", w.dir.path(), None, "actuator_not_owner");

                // Cancellation requested.
                let (w, _, _) = lost();
                request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "operation_not_provisionable");

                // A closed journal.
                let (w, _, _) = lost();
                edit_journal(&w, |journal| journal["closed"] = Value::Bool(true));
                w.unrecovered(ATTEMPT, w.dir.path(), None, "operation_terminal");

                // No reservation.
                let w = world_with(false);
                w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                seed::seed_create(&w.ops, w.op(), &w.fence(ATTEMPT), w.dir.path(), None).unwrap();
                std::fs::remove_file(files(w.dir.path(), w.op()).1).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "operation_not_provisionable");
            }

            #[test]
            fn an_unjournaled_or_indeterminate_seed_is_never_receipted() {
                // The seed_create crash before its durable receipt: nothing
                // is journaled, so the local database is no evidence.
                let w = world();
                w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                let made = seed::seed(w.dir.path(), w.op(), &config(3), None).unwrap();
                std::fs::remove_file(files(w.dir.path(), w.op()).1).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_unrecorded");
                // A seed step of unknown outcome is not authority either.
                w.ops
                    .record(w.op(), ATTEMPT, &seed_action(&made.database_digest))
                    .unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_unrecorded");
                // Once a seed step of unknown outcome is journaled,
                // `seed_create` is refused too: it stays refused pending
                // journal reconciliation, which fresh staging or reseeding
                // does not provide (only the unjournaled crash above may be
                // reseeded, in fresh staging).
                let error =
                    seed::seed_create(&w.ops, w.op(), &w.fence(ATTEMPT), w.dir.path(), None)
                        .unwrap_err();
                assert_eq!(error.code, "seed_artifact_unverified");
            }

            #[test]
            fn a_conflicting_journal_is_never_authority() {
                // The settled seed rebound to another lineage.
                let (w, made, _) = lost();
                edit_journal(&w, |journal| {
                    let observed = &mut seed_step(journal)["outcome"]["observed"];
                    *observed = Value::String(seed_observed(&Seed {
                        lineage: made.lineage ^ 1,
                        digest: made.database_digest.clone(),
                    }));
                });
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");

                // A second seed step beside the settled one.
                let (w, _, _) = lost();
                edit_journal(&w, |journal| {
                    let mut duplicate = seed_step(journal).clone();
                    let steps = journal["steps"].as_array_mut().unwrap();
                    duplicate["sequence"] = json!(steps.len() as u64 + 1);
                    steps.push(duplicate);
                });
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");

                // The settled seed rebound to another digest.
                let (w, made, _) = lost();
                let other = sha256_hex(b"another seed");
                edit_journal(&w, |journal| {
                    let step = seed_step(journal);
                    step["action"]["request_digest"] = Value::String(other.clone());
                    step["outcome"]["observed"] = Value::String(seed_observed(&Seed {
                        lineage: made.lineage,
                        digest: other.clone(),
                    }));
                });
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");
            }

            #[test]
            fn only_the_unchanged_journaled_database_is_receipted() {
                // Changed bytes.
                let (w, _, _) = lost();
                let (database, _) = files(w.dir.path(), w.op());
                let mut bytes = std::fs::read(&database).unwrap();
                let at = bytes.len() / 2;
                bytes[at] ^= 1;
                std::fs::write(&database, &bytes).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");

                // Past the bound, never read whole.
                let (w, _, _) = lost();
                std::fs::OpenOptions::new()
                    .write(true)
                    .open(files(w.dir.path(), w.op()).0)
                    .unwrap()
                    .set_len(MAX_BYTES + 1)
                    .unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");

                // The database lost too: nothing is restored or created.
                let (w, _, _) = lost();
                std::fs::remove_file(files(w.dir.path(), w.op()).0).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");
                assert!(entries(w.dir.path()).is_empty());

                // Another valid, receiptless seed of the operation elsewhere.
                let (w, _, _) = lost();
                let other = private_dir();
                seed::seed(other.path(), w.op(), &config(3), None).unwrap();
                std::fs::remove_file(files(other.path(), w.op()).1).unwrap();
                w.unrecovered(ATTEMPT, other.path(), None, "seed_artifact_unverified");
            }

            #[test]
            fn an_existing_receipt_is_verified_never_replaced() {
                // Another seed's receipt beside the journaled database.
                let (w, _, _) = lost();
                let other = private_dir();
                seed::seed(other.path(), w.op(), &config(3), None).unwrap();
                let (_, receipt) = files(w.dir.path(), w.op());
                std::fs::copy(files(other.path(), w.op()).1, &receipt).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");

                // A torn receipt.
                let (w, _, body) = lost();
                let (_, receipt) = files(w.dir.path(), w.op());
                std::fs::write(&receipt, &body[..body.len() / 2]).unwrap();
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_artifact_unverified");
            }

            #[test]
            fn an_encrypted_seed_is_rebuilt_only_with_its_key() {
                let mut document: Value =
                    serde_json::from_slice(&declared(ENVIRONMENT, &[STORAGE], &[])).unwrap();
                document["seed_configuration"] = referenced(SECRET);
                launch(&mut document);
                let profile = serde_json::to_vec(&document).unwrap();
                let w = world_in(true, &profile, &[WRITER, STORAGE]);
                w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                let (right, wrong) = (key(7), key(8));
                let made = seed::seed_create(
                    &w.ops,
                    w.op(),
                    &w.fence(ATTEMPT),
                    w.dir.path(),
                    Some(&right),
                )
                .unwrap();
                let (_, receipt) = files(w.dir.path(), w.op());
                let body = std::fs::read(&receipt).unwrap();
                std::fs::remove_file(&receipt).unwrap();
                w.unrecovered(
                    ATTEMPT,
                    w.dir.path(),
                    Some(&wrong),
                    "seed_artifact_unverified",
                );
                w.unrecovered(ATTEMPT, w.dir.path(), None, "seed_key_unavailable");
                assert_eq!(
                    w.recover(ATTEMPT, w.dir.path(), Some(&right)).unwrap(),
                    made
                );
                assert_eq!(std::fs::read(&receipt).unwrap(), body);
            }

            #[test]
            fn an_unconfirmed_claim_after_the_write_is_never_success() {
                // A journal read failing at each point in turn: no success
                // is claimed; at most the receipt bound to the journal is
                // kept, and a retry confirms it.
                let mut after_write = false;
                for skip in 0.. {
                    let (w, made, body) = lost();
                    let (_, receipt) = files(w.dir.path(), w.op());
                    w.memory
                        .fault(Op::Get, "journal.json", Fault::Before, skip, 1);
                    let Err(error) = w.recover(ATTEMPT, w.dir.path(), None) else {
                        assert!(skip > 0 && after_write);
                        break;
                    };
                    assert_eq!(
                        error.code, "operation_store_unavailable",
                        "{}",
                        error.message
                    );
                    match std::fs::read(&receipt) {
                        Ok(kept) => {
                            assert_eq!(kept, body);
                            after_write = true;
                        }
                        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
                    }
                    assert_eq!(w.recover(ATTEMPT, w.dir.path(), None).unwrap(), made);
                    assert_eq!(std::fs::read(&receipt).unwrap(), body);
                }
            }

            /// ITEM-010: the retained exact-version key selection also
            /// feeds publication (`seed::publish_create_from`) and
            /// journal-backed receipt recovery (`seed::recover_receipt_from`).
            /// The test sources are offline inputs, never key trust
            /// qualification.
            mod keyed {
                use super::super::super::key_source::{Source, asked, resolved, right, source};
                use super::*;
                use seed::{ResolvedSeedKey, SeedKeySource};

                fn sealed() -> SeedConfig {
                    SeedConfig::new(3, Encryption::SecretReference(SECRET.into()), EMPTY).unwrap()
                }

                /// [`world_in`] whose profile references `SECRET`, claimed by
                /// `ATTEMPT` and not seeded.
                fn sealed_world(reserve: bool) -> World {
                    let mut document: Value =
                        serde_json::from_slice(&declared(ENVIRONMENT, &[STORAGE], &[])).unwrap();
                    document["seed_configuration"] = referenced(SECRET);
                    launch(&mut document);
                    let profile = serde_json::to_vec(&document).unwrap();
                    let w = world_in(reserve, &profile, &[WRITER, STORAGE]);
                    w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                    w
                }

                fn sealed_seeded() -> (World, SeedReceipt) {
                    let w = sealed_world(true);
                    let made = w.seed_with(ATTEMPT, &right()).unwrap();
                    (w, made)
                }

                /// Removes the local receipt, returning its bytes.
                fn lose_receipt(w: &World) -> Vec<u8> {
                    let (_, receipt) = files(w.dir.path(), w.op());
                    let body = std::fs::read(&receipt).unwrap();
                    std::fs::remove_file(&receipt).unwrap();
                    body
                }

                type State = (
                    Vec<(String, Vec<u8>)>,
                    Option<Vec<u8>>,
                    Option<Vec<u8>>,
                    Vec<(String, Vec<u8>)>,
                );

                impl World {
                    fn publish_with(
                        &self,
                        attempt: &str,
                        destination: &Destination,
                        source: &dyn SeedKeySource,
                    ) -> Result<HandoffManifest, ApiError> {
                        seed::publish_create_from(
                            &self.ops,
                            &self.objects,
                            &self.handoff,
                            self.op(),
                            &self.fence(attempt),
                            self.dir.path(),
                            source,
                            destination,
                        )
                    }

                    fn recover_with(
                        &self,
                        attempt: &str,
                        source: &dyn SeedKeySource,
                    ) -> Result<SeedReceipt, ApiError> {
                        seed::recover_receipt_from(
                            &self.ops,
                            &self.objects,
                            self.op(),
                            &self.fence(attempt),
                            self.dir.path(),
                            source,
                        )
                    }

                    fn seed_with(
                        &self,
                        attempt: &str,
                        source: &dyn SeedKeySource,
                    ) -> Result<SeedReceipt, ApiError> {
                        seed::seed_create_from(
                            &self.ops,
                            &self.objects,
                            self.op(),
                            &self.fence(attempt),
                            self.dir.path(),
                            source,
                        )
                    }

                    /// Local files, journal, control state and staged objects.
                    fn state(&self) -> State {
                        (
                            contents(self.dir.path()),
                            self.memory.raw(&journal_name(self)),
                            self.control.raw(CONTROL),
                            self.staged(),
                        )
                    }

                    /// `run` fails with `code` and changes no state.
                    fn refused_by(&self, code: &str, run: impl FnOnce(&World) -> ApiError) {
                        let before = self.state();
                        let error = run(self);
                        assert_eq!(error.code, code, "{}", error.message);
                        assert_eq!(self.state(), before);
                    }
                }

                fn bad_sources() -> [Source; 4] {
                    [
                        source(|| Ok(None)),
                        source(|| Ok(resolved("tenant-db-key@5", 7))),
                        source(|| Ok(resolved("archive-sas@3", 7))),
                        source(|| Err(conflict("provider_specific", "the provider failed"))),
                    ]
                }

                #[test]
                fn a_sealed_seed_is_published_with_exactly_its_retained_version() {
                    let (w, made) = sealed_seeded();
                    let journal = w.memory.raw(&journal_name(&w));
                    let source = right();
                    let manifest = w.publish_with(ATTEMPT, &destination(), &source).unwrap();
                    assert_eq!(asked(&source), [SECRET]);
                    assert_eq!(manifest.receipt, made);
                    assert_eq!(manifest.configuration_digest, sealed().digest());
                    // The writer side opens it with the resolved key only.
                    let staging = private_dir();
                    let downloaded = w
                        .handoff
                        .download(
                            w.op(),
                            &sealed(),
                            Some(&key(7)),
                            &destination(),
                            staging.path(),
                        )
                        .unwrap();
                    assert_eq!(downloaded, made);
                    // A replay through the source writes nothing.
                    let staged = w.staged();
                    assert_eq!(
                        w.publish_with(ATTEMPT, &destination(), &source).unwrap(),
                        manifest
                    );
                    assert_eq!(asked(&source), [SECRET, SECRET]);
                    assert_eq!(w.staged(), staged);
                    assert_eq!(w.memory.raw(&journal_name(&w)), journal);
                }

                #[test]
                fn a_lost_sealed_receipt_is_rebuilt_with_exactly_its_retained_version() {
                    let (w, made) = sealed_seeded();
                    let body = lose_receipt(&w);
                    let (database, receipt) = files(w.dir.path(), w.op());
                    let bytes = std::fs::read(&database).unwrap();
                    let journal = w.memory.raw(&journal_name(&w));
                    let control = w.control.raw(CONTROL);
                    let source = right();
                    assert_eq!(w.recover_with(ATTEMPT, &source).unwrap(), made);
                    assert_eq!(asked(&source), [SECRET]);
                    assert_eq!(std::fs::read(&receipt).unwrap(), body);
                    assert_eq!(std::fs::read(&database).unwrap(), bytes);
                    assert_eq!(w.memory.raw(&journal_name(&w)), journal);
                    assert_eq!(w.control.raw(CONTROL), control);
                    // A replay writes nothing; the rebuilt receipt publishes.
                    let files = contents(w.dir.path());
                    assert_eq!(w.recover_with(ATTEMPT, &source).unwrap(), made);
                    assert_eq!(contents(w.dir.path()), files);
                    let manifest = w.publish_with(ATTEMPT, &destination(), &source).unwrap();
                    assert_eq!(manifest.receipt, made);
                    assert_eq!(asked(&source), [SECRET, SECRET, SECRET]);
                }

                #[test]
                fn a_plaintext_seed_never_asks_for_a_key() {
                    let (w, made, body) = lost();
                    let source = right();
                    assert_eq!(w.recover_with(ATTEMPT, &source).unwrap(), made);
                    assert_eq!(std::fs::read(files(w.dir.path(), w.op()).1).unwrap(), body);
                    let manifest = w.publish_with(ATTEMPT, &destination(), &source).unwrap();
                    assert_eq!(manifest.receipt, made);
                    assert!(asked(&source).is_empty());
                }

                #[test]
                fn an_absent_mismatched_or_failed_key_has_no_effect() {
                    let (w, made) = sealed_seeded();
                    for bad in bad_sources() {
                        w.refused_by("seed_key_unavailable", |w| {
                            w.publish_with(ATTEMPT, &destination(), &bad).unwrap_err()
                        });
                        assert_eq!(asked(&bad), [SECRET]);
                    }
                    let body = lose_receipt(&w);
                    for bad in bad_sources() {
                        w.refused_by("seed_key_unavailable", |w| {
                            w.recover_with(ATTEMPT, &bad).unwrap_err()
                        });
                        assert_eq!(asked(&bad), [SECRET]);
                    }
                    // The retries with the right source succeed.
                    assert_eq!(w.recover_with(ATTEMPT, &right()).unwrap(), made);
                    assert_eq!(std::fs::read(files(w.dir.path(), w.op()).1).unwrap(), body);
                    let manifest = w.publish_with(ATTEMPT, &destination(), &right()).unwrap();
                    assert_eq!(manifest.receipt, made);
                }

                #[test]
                fn every_prerequisite_is_checked_before_the_source() {
                    let source = right();
                    let both = |w: &World, code: &str| {
                        w.refused_by(code, |w| {
                            w.publish_with(ATTEMPT, &destination(), &source)
                                .unwrap_err()
                        });
                        let (_, receipt) = files(w.dir.path(), w.op());
                        let body = std::fs::read(&receipt).unwrap();
                        std::fs::remove_file(&receipt).unwrap();
                        w.refused_by(code, |w| w.recover_with(ATTEMPT, &source).unwrap_err());
                        std::fs::write(&receipt, body).unwrap();
                    };
                    // Another attempt's claim.
                    let (w, _) = sealed_seeded();
                    w.refused_by("actuator_not_owner", |w| {
                        w.publish_with("worker-b", &destination(), &source)
                            .unwrap_err()
                    });
                    lose_receipt(&w);
                    w.refused_by("actuator_not_owner", |w| {
                        w.recover_with("worker-b", &source).unwrap_err()
                    });
                    // Cancellation requested, a closed journal, no reservation.
                    let (w, _) = sealed_seeded();
                    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                    both(&w, "operation_not_provisionable");
                    let (w, _) = sealed_seeded();
                    edit_journal(&w, |journal| journal["closed"] = Value::Bool(true));
                    both(&w, "operation_terminal");
                    let w = sealed_world(false);
                    seed::seed_create(
                        &w.ops,
                        w.op(),
                        &w.fence(ATTEMPT),
                        w.dir.path(),
                        Some(&key(7)),
                    )
                    .unwrap();
                    both(&w, "operation_not_provisionable");
                    // Another destination.
                    let (w, _) = sealed_seeded();
                    let other = Destination::new(WRITER_B, STORAGE).unwrap();
                    w.refused_by("seed_destination_mismatch", |w| {
                        w.publish_with(ATTEMPT, &other, &source).unwrap_err()
                    });
                    // An unjournaled seed, then a seed step of unknown outcome.
                    let w = sealed_world(true);
                    let made = seed::seed(w.dir.path(), w.op(), &sealed(), Some(&key(7))).unwrap();
                    both(&w, "seed_unrecorded");
                    w.ops
                        .record(w.op(), ATTEMPT, &seed_action(&made.database_digest))
                        .unwrap();
                    both(&w, "seed_unrecorded");
                    assert!(asked(&source).is_empty());
                }

                /// Resolves the right key while requesting the create's
                /// cancellation, as a slow source might be overtaken.
                struct Cancelling<'a>(&'a World);

                impl SeedKeySource for Cancelling<'_> {
                    fn resolve(
                        &self,
                        secret_version: &str,
                    ) -> Result<Option<ResolvedSeedKey>, ApiError> {
                        let w = self.0;
                        request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                        Ok(resolved(secret_version, 7))
                    }
                }

                #[test]
                fn the_claim_is_checked_again_after_the_source() {
                    let (w, _) = sealed_seeded();
                    let before = (contents(w.dir.path()), w.memory.raw(&journal_name(&w)));
                    let error = w
                        .publish_with(ATTEMPT, &destination(), &Cancelling(&w))
                        .unwrap_err();
                    assert_eq!(error.code, "operation_not_provisionable");
                    assert!(w.blobs.names().is_empty());
                    assert_eq!(
                        (contents(w.dir.path()), w.memory.raw(&journal_name(&w))),
                        before
                    );

                    let (w, _) = sealed_seeded();
                    lose_receipt(&w);
                    let before = (contents(w.dir.path()), w.memory.raw(&journal_name(&w)));
                    let error = w.recover_with(ATTEMPT, &Cancelling(&w)).unwrap_err();
                    assert_eq!(error.code, "operation_not_provisionable");
                    assert_eq!(
                        (contents(w.dir.path()), w.memory.raw(&journal_name(&w))),
                        before
                    );
                }

                #[test]
                fn another_key_from_the_source_preserves_every_artifact() {
                    let (w, made) = sealed_seeded();
                    let rotated = source(|| Ok(resolved(SECRET, 8)));
                    w.refused_by("seed_artifact_unverified", |w| {
                        w.publish_with(ATTEMPT, &destination(), &rotated)
                            .unwrap_err()
                    });
                    let body = lose_receipt(&w);
                    w.refused_by("seed_artifact_unverified", |w| {
                        w.recover_with(ATTEMPT, &rotated).unwrap_err()
                    });
                    assert_eq!(asked(&rotated), [SECRET, SECRET]);
                    let (_, receipt) = files(w.dir.path(), w.op());
                    assert!(!receipt.exists());
                    assert_eq!(w.recover_with(ATTEMPT, &right()).unwrap(), made);
                    assert_eq!(std::fs::read(&receipt).unwrap(), body);
                }

                #[test]
                fn a_cancelled_or_unreserved_create_is_never_keyed_or_seeded() {
                    let source = right();
                    let unseedable = |w: &World| {
                        w.refused_by("operation_not_provisionable", |w| {
                            w.seed_with(ATTEMPT, &source).unwrap_err()
                        });
                    };
                    let w = sealed_world(true);
                    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                    unseedable(&w);
                    unseedable(&sealed_world(false));
                    // A plaintext create is not seeded either.
                    let w = world();
                    w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                    unseedable(&w);
                    let w = world_with(false);
                    w.ops.claim(w.op(), ATTEMPT, None).unwrap();
                    unseedable(&w);
                    // Nor is a seed cancelled after it was made replayed.
                    let (w, _) = sealed_seeded();
                    request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                    unseedable(&w);
                    assert!(asked(&source).is_empty());
                }

                /// The only transition that routes a create's tenant is its
                /// activation, which receipts the reservation in the same
                /// generation; the existing activation test fixture drives
                /// it (its proof digest is opaque, not readiness evidence).
                #[test]
                fn an_activated_create_is_never_keyed_or_seeded() {
                    let source = right();
                    for w in [sealed_world(true), sealed_seeded().0] {
                        let route = Route {
                            reader: None,
                            ..Route::dedicated_for_test(&w.intent.tenant_id, 1)
                        };
                        activate(&w.ops, &w.objects, &w.intent, &route, &"ab".repeat(32), NOW)
                            .unwrap();
                        let (snapshot, _) = w.objects.read().unwrap();
                        assert!(snapshot.record_for(&w.intent.tenant_id).is_some());
                        w.refused_by("operation_not_provisionable", |w| {
                            w.seed_with(ATTEMPT, &source).unwrap_err()
                        });
                    }
                    assert!(asked(&source).is_empty());
                }

                #[test]
                fn a_create_cancelled_while_its_key_resolves_seeds_nothing() {
                    let w = sealed_world(true);
                    let before = (contents(w.dir.path()), w.memory.raw(&journal_name(&w)));
                    let error = w.seed_with(ATTEMPT, &Cancelling(&w)).unwrap_err();
                    assert_eq!(error.code, "operation_not_provisionable");
                    assert_eq!(
                        (contents(w.dir.path()), w.memory.raw(&journal_name(&w))),
                        before
                    );
                }

                /// Resolves the right key after editing the create's journal,
                /// as a slow source might be overtaken by a takeover or seal.
                struct Editing<'a>(&'a World, Change);

                type Change = fn(&mut Value);

                impl SeedKeySource for Editing<'_> {
                    fn resolve(
                        &self,
                        secret_version: &str,
                    ) -> Result<Option<ResolvedSeedKey>, ApiError> {
                        edit_journal(self.0, self.1);
                        Ok(resolved(secret_version, 7))
                    }
                }

                #[test]
                fn a_claim_changed_while_the_key_resolves_seeds_nothing() {
                    let cases: [(Change, &str); 2] = [
                        (|j| j["attempt"] = json!("worker-b"), "actuator_not_owner"),
                        (|j| j["closed"] = Value::Bool(true), "operation_terminal"),
                    ];
                    for (change, code) in cases {
                        let w = sealed_world(true);
                        let files = contents(w.dir.path());
                        let error = w.seed_with(ATTEMPT, &Editing(&w, change)).unwrap_err();
                        assert_eq!(error.code, code, "{}", error.message);
                        assert_eq!(contents(w.dir.path()), files);
                        assert_eq!(recorded_seed(&w.ops.journal(w.op()).unwrap()), None);
                    }
                }

                /// ITEM-010: the current claimant fetches the create's
                /// published handoff (`seed::download_create_from`). The
                /// staging directory is the caller's: no receiver identity,
                /// mount or isolation is proven.
                mod fetched {
                    use super::*;

                    impl World {
                        fn fetch_with(
                            &self,
                            attempt: &str,
                            destination: &Destination,
                            source: &dyn SeedKeySource,
                            staging: &Path,
                        ) -> Result<SeedReceipt, ApiError> {
                            seed::download_create_from(
                                &self.ops,
                                &self.objects,
                                &self.handoff,
                                self.op(),
                                &self.fence(attempt),
                                staging,
                                source,
                                destination,
                            )
                        }

                        /// Fetching into a fresh staging directory fails with
                        /// `code`, writing nothing locally or remotely.
                        fn unfetched(
                            &self,
                            attempt: &str,
                            destination: &Destination,
                            source: &dyn SeedKeySource,
                            code: &str,
                        ) {
                            let staging = private_dir();
                            let before = self.state();
                            let error = self
                                .fetch_with(attempt, destination, source, staging.path())
                                .unwrap_err();
                            assert_eq!(error.code, code, "{}", error.message);
                            assert!(entries(staging.path()).is_empty());
                            assert_eq!(self.state(), before);
                        }
                    }

                    /// Sealed, seeded and published through the right source.
                    fn published() -> (World, SeedReceipt) {
                        let (w, made) = sealed_seeded();
                        w.publish_with(ATTEMPT, &destination(), &right()).unwrap();
                        (w, made)
                    }

                    #[test]
                    fn a_sealed_handoff_round_trips_with_exactly_its_retained_version() {
                        let (w, made) = published();
                        let staging = private_dir();
                        let source = right();
                        let fetched = w
                            .fetch_with(ATTEMPT, &destination(), &source, staging.path())
                            .unwrap();
                        assert_eq!(fetched, made);
                        assert_eq!(asked(&source), [SECRET]);
                        assert_eq!(
                            seed::verify(staging.path(), w.op(), &sealed(), Some(&key(7))).unwrap(),
                            made
                        );
                        // A replay, also in a case-equivalent spelling of the
                        // configured destination, writes nothing.
                        let local = contents(staging.path());
                        let state = w.state();
                        let respelled = Destination::new(
                            &WRITER.replace("resourceGroups", "RESOURCEGROUPS"),
                            STORAGE,
                        )
                        .unwrap();
                        for named in [destination(), respelled] {
                            let again = w.fetch_with(ATTEMPT, &named, &source, staging.path());
                            assert_eq!(again.unwrap(), made);
                        }
                        assert_eq!(contents(staging.path()), local);
                        assert_eq!(w.state(), state);
                    }

                    #[test]
                    fn a_plaintext_handoff_never_asks_for_a_key() {
                        let (w, made) = seeded();
                        w.publish().unwrap();
                        let staging = private_dir();
                        let source = right();
                        let fetched = w
                            .fetch_with(ATTEMPT, &destination(), &source, staging.path())
                            .unwrap();
                        assert_eq!(fetched, made);
                        assert!(asked(&source).is_empty());
                    }

                    #[test]
                    fn an_absent_mismatched_or_failed_key_has_no_effect() {
                        let (w, made) = published();
                        for bad in bad_sources() {
                            w.unfetched(ATTEMPT, &destination(), &bad, "seed_key_unavailable");
                            assert_eq!(asked(&bad), [SECRET]);
                        }
                        let staging = private_dir();
                        let fetched = w
                            .fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap();
                        assert_eq!(fetched, made);
                    }

                    #[test]
                    fn every_prerequisite_is_checked_before_the_source() {
                        let source = right();
                        // Another attempt's claim.
                        let (w, _) = published();
                        w.unfetched("worker-b", &destination(), &source, "actuator_not_owner");
                        // Another destination than the configured one.
                        let other = Destination::new(WRITER_B, STORAGE).unwrap();
                        w.unfetched(ATTEMPT, &other, &source, "seed_destination_mismatch");
                        // Cancellation requested, then a closed journal.
                        request_cancel(&w.ops, &w.objects, &w.intent, NOW).unwrap();
                        let cancelled = "operation_not_provisionable";
                        w.unfetched(ATTEMPT, &destination(), &source, cancelled);
                        let (w, _) = published();
                        edit_journal(&w, |journal| journal["closed"] = Value::Bool(true));
                        w.unfetched(ATTEMPT, &destination(), &source, "operation_terminal");
                        // Published, but with no reservation, or with no seed
                        // journaled, or only a seed step of unknown outcome.
                        let publish = |w: &World| {
                            w.handoff
                                .publish(
                                    w.dir.path(),
                                    w.op(),
                                    &sealed(),
                                    Some(&key(7)),
                                    &destination(),
                                )
                                .unwrap()
                        };
                        let w = sealed_world(false);
                        seed::seed_create(
                            &w.ops,
                            w.op(),
                            &w.fence(ATTEMPT),
                            w.dir.path(),
                            Some(&key(7)),
                        )
                        .unwrap();
                        publish(&w);
                        w.unfetched(ATTEMPT, &destination(), &source, cancelled);
                        let w = sealed_world(true);
                        let made =
                            seed::seed(w.dir.path(), w.op(), &sealed(), Some(&key(7))).unwrap();
                        publish(&w);
                        w.unfetched(ATTEMPT, &destination(), &source, "seed_unrecorded");
                        w.ops
                            .record(w.op(), ATTEMPT, &seed_action(&made.database_digest))
                            .unwrap();
                        w.unfetched(ATTEMPT, &destination(), &source, "seed_unrecorded");
                        assert!(asked(&source).is_empty());
                    }

                    #[test]
                    fn only_the_journaled_seed_is_fetched() {
                        // Nothing published yet.
                        let (w, _) = sealed_seeded();
                        w.unfetched(
                            ATTEMPT,
                            &destination(),
                            &right(),
                            "seed_handoff_unpublished",
                        );
                        // Another valid seed of the operation published for
                        // the same configuration and destination.
                        let other = private_dir();
                        seed::seed(other.path(), w.op(), &sealed(), Some(&key(7))).unwrap();
                        w.handoff
                            .publish(
                                other.path(),
                                w.op(),
                                &sealed(),
                                Some(&key(7)),
                                &destination(),
                            )
                            .unwrap();
                        w.unfetched(ATTEMPT, &destination(), &right(), "seed_handoff_conflict");
                    }

                    /// The name of `w`'s published manifest object.
                    fn manifest_name(w: &World) -> String {
                        let names = w.blobs.names();
                        let mut manifests = names.iter().filter(|n| n.ends_with("manifest.json"));
                        let name = manifests.next().unwrap().clone();
                        assert!(manifests.next().is_none());
                        name
                    }

                    #[test]
                    fn a_manifest_of_another_configuration_or_destination_never_asks() {
                        // The journaled seed, published for another writer.
                        let (w, _) = sealed_seeded();
                        let elsewhere = Destination::new(WRITER_B, STORAGE).unwrap();
                        w.handoff
                            .publish(w.dir.path(), w.op(), &sealed(), Some(&key(7)), &elsewhere)
                            .unwrap();
                        let source = right();
                        w.unfetched(ATTEMPT, &destination(), &source, "seed_handoff_conflict");
                        assert!(asked(&source).is_empty());
                        // The journaled seed under another configuration.
                        let (w, _) = published();
                        let name = manifest_name(&w);
                        let mut manifest: Value =
                            serde_json::from_slice(&w.blobs.raw(&name).unwrap()).unwrap();
                        let other = Value::String("0".repeat(64));
                        manifest["configuration_digest"] = other.clone();
                        manifest["receipt"]["configuration_digest"] = other;
                        w.blobs
                            .set_raw(&name, &serde_json::to_vec(&manifest).unwrap());
                        w.unfetched(ATTEMPT, &destination(), &source, "seed_handoff_conflict");
                        assert!(asked(&source).is_empty());
                    }

                    /// Resolves the right key while the published manifest
                    /// is replaced with `replacement`, as a store that is not
                    /// qualified immutable might allow.
                    struct Swapping<'a>(&'a World, Vec<u8>);

                    impl SeedKeySource for Swapping<'_> {
                        fn resolve(
                            &self,
                            secret_version: &str,
                        ) -> Result<Option<ResolvedSeedKey>, ApiError> {
                            self.0.blobs.set_raw(&manifest_name(self.0), &self.1);
                            Ok(resolved(secret_version, 7))
                        }
                    }

                    #[test]
                    fn a_manifest_replaced_after_the_check_writes_nothing_locally() {
                        // Another valid seed of the operation is published
                        // first, its manifest kept, then the journaled one.
                        let (w, made) = sealed_seeded();
                        let other = private_dir();
                        seed::seed(other.path(), w.op(), &sealed(), Some(&key(7))).unwrap();
                        w.handoff
                            .publish(
                                other.path(),
                                w.op(),
                                &sealed(),
                                Some(&key(7)),
                                &destination(),
                            )
                            .unwrap();
                        let name = manifest_name(&w);
                        let replacement = w.blobs.raw(&name).unwrap();
                        w.blobs.remove(&name);
                        w.publish_with(ATTEMPT, &destination(), &right()).unwrap();
                        let journaled = w.blobs.raw(&name).unwrap();
                        // The check reads the journaled seed's manifest; the
                        // download would read the other one.
                        let staging = private_dir();
                        let swapping = Swapping(&w, replacement);
                        let error = w
                            .fetch_with(ATTEMPT, &destination(), &swapping, staging.path())
                            .unwrap_err();
                        assert_eq!(error.code, "seed_handoff_conflict", "{}", error.message);
                        assert!(entries(staging.path()).is_empty());
                        // Once the journaled manifest is back, a retry in the
                        // same staging succeeds.
                        w.blobs.set_raw(&name, &journaled);
                        let fetched = w
                            .fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap();
                        assert_eq!(fetched, made);
                    }

                    #[test]
                    fn the_claim_is_checked_again_after_the_source() {
                        let (w, _) = published();
                        let staging = private_dir();
                        let error = w
                            .fetch_with(ATTEMPT, &destination(), &Cancelling(&w), staging.path())
                            .unwrap_err();
                        assert_eq!(error.code, "operation_not_provisionable");
                        assert!(entries(staging.path()).is_empty());
                    }

                    #[test]
                    fn an_unconfirmed_claim_after_the_download_is_never_success() {
                        // A journal read failing at each point in turn: no
                        // success is claimed; at most the exact published
                        // artifact is kept, and a retry confirms it.
                        let mut after_write = false;
                        for skip in 0.. {
                            let (w, made) = published();
                            let staging = private_dir();
                            w.memory
                                .fault(Op::Get, "journal.json", Fault::Before, skip, 1);
                            let Err(error) =
                                w.fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            else {
                                assert!(skip > 0 && after_write);
                                break;
                            };
                            assert_eq!(
                                error.code, "operation_store_unavailable",
                                "{}",
                                error.message
                            );
                            if !entries(staging.path()).is_empty() {
                                after_write = true;
                                let kept =
                                    seed::verify(staging.path(), w.op(), &sealed(), Some(&key(7)));
                                assert_eq!(kept.unwrap(), made);
                            }
                            let fetched = w
                                .fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                                .unwrap();
                            assert_eq!(fetched, made);
                        }
                    }

                    #[test]
                    fn another_key_or_a_local_orphan_is_refused_and_preserved() {
                        let (w, made) = published();
                        // The retained version resolving to other key bytes.
                        let rotated = source(|| Ok(resolved(SECRET, 8)));
                        w.unfetched(ATTEMPT, &destination(), &rotated, "seed_handoff_unverified");
                        // A local receiptless seed that is not the published
                        // one is never adopted.
                        let staging = private_dir();
                        seed::seed(staging.path(), w.op(), &sealed(), Some(&key(7))).unwrap();
                        let (_, receipt) = files(staging.path(), w.op());
                        std::fs::remove_file(&receipt).unwrap();
                        let orphan = contents(staging.path());
                        let error = w
                            .fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap_err();
                        assert_eq!(error.code, "seed_artifact_unverified");
                        assert_eq!(contents(staging.path()), orphan);
                        // An interrupted fetch of the published bytes is
                        // completed from the published evidence alone.
                        let staging = private_dir();
                        w.fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap();
                        let (_, receipt) = files(staging.path(), w.op());
                        let body = std::fs::read(&receipt).unwrap();
                        std::fs::remove_file(&receipt).unwrap();
                        let fetched = w
                            .fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap();
                        assert_eq!(fetched, made);
                        assert_eq!(std::fs::read(&receipt).unwrap(), body);
                    }

                    /// ITEM-010 prerequisite: the current claimant installs
                    /// the fetched, journaled seed create-only at a local
                    /// target (`seed::install_create_from`). Temporary
                    /// directories stand in for staging and the target's
                    /// directory: nothing here proves a writer mount,
                    /// receiver identity, key authority or fencing.
                    #[cfg(any(target_os = "linux", windows))]
                    mod installed {
                        use super::*;
                        use seed::Placement;
                        use tempfile::TempDir;

                        const NAME: &str = "writer.vlite";

                        struct Install {
                            w: World,
                            made: SeedReceipt,
                            staging: TempDir,
                            target_dir: TempDir,
                        }

                        impl Install {
                            fn target(&self) -> std::path::PathBuf {
                                self.target_dir.path().join(NAME)
                            }

                            fn partial(&self) -> std::path::PathBuf {
                                self.target_dir
                                    .path()
                                    .join(format!(".{NAME}.{}.seed-install", self.w.op()))
                            }

                            /// The exact fetched database bytes.
                            fn bytes(&self) -> Vec<u8> {
                                std::fs::read(files(self.staging.path(), self.w.op()).0).unwrap()
                            }

                            fn run_at(
                                &self,
                                attempt: &str,
                                source: &dyn SeedKeySource,
                                target: &Path,
                            ) -> Result<(SeedReceipt, Placement), ApiError>
                            {
                                seed::install_create_from(
                                    &self.w.ops,
                                    &self.w.objects,
                                    self.w.op(),
                                    &self.w.fence(attempt),
                                    self.staging.path(),
                                    source,
                                    target,
                                )
                            }

                            fn run(
                                &self,
                                source: &dyn SeedKeySource,
                            ) -> Result<(SeedReceipt, Placement), ApiError>
                            {
                                self.run_at(ATTEMPT, source, &self.target())
                            }

                            /// Installing at `target` as `attempt` fails with
                            /// `code` and changes no local, journal, control
                            /// or staged state.
                            fn refused_at(
                                &self,
                                attempt: &str,
                                source: &dyn SeedKeySource,
                                target: &Path,
                                code: &str,
                            ) {
                                let before = (
                                    contents(self.target_dir.path()),
                                    contents(self.staging.path()),
                                    self.w.state(),
                                );
                                let error = self.run_at(attempt, source, target).unwrap_err();
                                assert_eq!(error.code, code, "{}", error.message);
                                let after = (
                                    contents(self.target_dir.path()),
                                    contents(self.staging.path()),
                                    self.w.state(),
                                );
                                assert_eq!(after, before);
                            }

                            fn refused(&self, source: &dyn SeedKeySource, code: &str) {
                                self.refused_at(ATTEMPT, source, &self.target(), code);
                            }
                        }

                        /// Sealed, seeded, published and fetched into staging.
                        fn fetched() -> Install {
                            let (w, made) = published();
                            let staging = private_dir();
                            w.fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                                .unwrap();
                            Install {
                                w,
                                made,
                                staging,
                                target_dir: private_dir(),
                            }
                        }

                        /// Another valid seed of the same operation.
                        fn another_seed() -> Vec<u8> {
                            let other = private_dir();
                            seed::seed(other.path(), OP_OF_OTHER, &sealed(), Some(&key(7)))
                                .unwrap();
                            std::fs::read(files(other.path(), OP_OF_OTHER).0).unwrap()
                        }

                        const OP_OF_OTHER: &str = "fedcba9876543210fedcba9876543210";

                        /// Writes `bytes` at `path` as a private file
                        /// where privacy is established (owner-only on
                        /// Unix); a plain write elsewhere.
                        fn write_private(path: &Path, bytes: &[u8]) {
                            std::fs::write(path, bytes).unwrap();
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let mode = std::fs::Permissions::from_mode(0o600);
                                std::fs::set_permissions(path, mode).unwrap();
                            }
                        }

                        /// Makes `path` group/other readable (Unix only).
                        #[cfg(unix)]
                        fn share(path: &Path) {
                            use std::os::unix::fs::PermissionsExt;
                            let mode = std::fs::Permissions::from_mode(0o644);
                            std::fs::set_permissions(path, mode).unwrap();
                        }

                        #[test]
                        fn the_journaled_seed_is_installed_exactly_and_replays() {
                            let i = fetched();
                            let state = i.w.state();
                            let source = right();
                            assert_eq!(
                                i.run(&source).unwrap(),
                                (i.made.clone(), Placement::Created)
                            );
                            assert_eq!(asked(&source), [SECRET]);
                            assert_eq!(entries(i.target_dir.path()), [NAME]);
                            let installed = std::fs::read(i.target()).unwrap();
                            assert_eq!(installed, i.bytes());
                            let db = Database::open_from_bytes(installed, Some(&key(7))).unwrap();
                            assert_eq!(db.lineage(), Some(i.made.lineage));
                            #[cfg(unix)]
                            {
                                use std::os::unix::fs::PermissionsExt;
                                let mode = std::fs::metadata(i.target()).unwrap().permissions();
                                assert_eq!(mode.mode() & 0o077, 0);
                            }
                            // A replay writes nothing; nothing remote changes.
                            // It is only a match, not proof of who created
                            // the file, and is refused where privacy is not
                            // established (Windows).
                            let local = contents(i.target_dir.path());
                            #[cfg(unix)]
                            assert_eq!(
                                i.run(&right()).unwrap(),
                                (i.made.clone(), Placement::Matched)
                            );
                            #[cfg(not(unix))]
                            i.refused(&right(), "seed_install_conflict");
                            assert_eq!(contents(i.target_dir.path()), local);
                            assert_eq!(i.w.state(), state);
                        }

                        #[test]
                        fn a_plaintext_seed_is_installed_without_a_key() {
                            let (w, made) = seeded();
                            w.publish().unwrap();
                            let staging = private_dir();
                            w.fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                                .unwrap();
                            let i = Install {
                                w,
                                made,
                                staging,
                                target_dir: private_dir(),
                            };
                            let source = right();
                            assert_eq!(
                                i.run(&source).unwrap(),
                                (i.made.clone(), Placement::Created)
                            );
                            assert!(asked(&source).is_empty());
                            assert_eq!(std::fs::read(i.target()).unwrap(), i.bytes());
                        }

                        #[test]
                        fn an_existing_target_is_never_replaced_or_adopted() {
                            let i = fetched();
                            let exact = i.bytes();
                            let unrelated: [Vec<u8>; 4] = [
                                another_seed(),
                                exact[..exact.len() - 1].to_vec(),
                                [exact.as_slice(), b"\0"].concat(),
                                b"unrelated database".to_vec(),
                            ];
                            for bytes in unrelated {
                                std::fs::write(i.target(), &bytes).unwrap();
                                i.refused(&right(), "seed_install_conflict");
                                assert_eq!(std::fs::read(i.target()).unwrap(), bytes);
                                assert_eq!(entries(i.target_dir.path()), [NAME]);
                            }
                            std::fs::remove_file(i.target()).unwrap();
                            // A directory (or any non-file) is not replaced.
                            std::fs::create_dir(i.target()).unwrap();
                            std::fs::write(i.target().join("kept"), b"x").unwrap();
                            let state = i.w.state();
                            let error = i.run(&right()).unwrap_err();
                            assert_eq!(error.code, "seed_install_conflict", "{}", error.message);
                            assert_eq!(entries(i.target_dir.path()), [NAME]);
                            assert_eq!(entries(&i.target()), ["kept"]);
                            assert_eq!(std::fs::read(i.target().join("kept")).unwrap(), b"x");
                            assert_eq!(i.w.state(), state);
                        }

                        /// Only a private exact target is matched, and only
                        /// where privacy is established; it is never
                        /// reported as created.
                        #[test]
                        fn a_crash_after_the_move_is_matched_only_if_private() {
                            let i = fetched();
                            write_private(&i.target(), &i.bytes());
                            #[cfg(unix)]
                            {
                                let before = contents(i.target_dir.path());
                                assert_eq!(
                                    i.run(&right()).unwrap(),
                                    (i.made.clone(), Placement::Matched)
                                );
                                assert_eq!(contents(i.target_dir.path()), before);
                                // The same bytes, readable by others: refused.
                                share(&i.target());
                            }
                            i.refused(&right(), "seed_install_conflict");
                            assert_eq!(entries(i.target_dir.path()), [NAME]);
                        }

                        /// An existing install file, even a private exact
                        /// one, is never moved or used: it is preserved and
                        /// refused, and nothing is placed.
                        #[test]
                        fn an_existing_install_file_is_never_moved() {
                            let i = fetched();
                            write_private(&i.partial(), &i.bytes());
                            i.refused(&right(), "seed_install_conflict");
                            assert_eq!(std::fs::read(i.partial()).unwrap(), i.bytes());
                            assert!(!i.target().exists());
                        }

                        /// The install file's name is replaced with an
                        /// unrelated file at the naming boundary (after the
                        /// new file is written and checked). Only the open
                        /// file this call created is placed: the unrelated
                        /// file is never moved or deleted.
                        #[test]
                        fn a_replaced_install_file_is_never_moved() {
                            let i = fetched();
                            let partial = i.partial();
                            let aside = i.target_dir.path().join("aside");
                            let seen = std::rc::Rc::new(std::cell::Cell::new(false));
                            let hook = (partial.clone(), aside.clone(), seen.clone());
                            seed::before_naming(move |at: &Path| {
                                let (partial, aside, seen) = hook;
                                assert_eq!(at, partial);
                                // Windows: the new file is at this name and
                                // is moved aside; Linux: it has no name.
                                if at.exists() {
                                    std::fs::rename(at, &aside).unwrap();
                                }
                                std::fs::write(at, b"unrelated").unwrap();
                                seen.set(true);
                            });
                            assert_eq!(
                                i.run(&right()).unwrap(),
                                (i.made.clone(), Placement::Created)
                            );
                            assert!(seen.get());
                            assert_eq!(std::fs::read(&partial).unwrap(), b"unrelated");
                            assert_eq!(std::fs::read(i.target()).unwrap(), i.bytes());
                            let mut expected = vec![
                                NAME.to_owned(),
                                partial.file_name().unwrap().to_str().unwrap().to_owned(),
                            ];
                            expected.sort();
                            assert_eq!(entries(i.target_dir.path()), expected);
                            assert!(!aside.exists());
                            // A retry finds the unrelated file at the
                            // install file's name, checked before the exact
                            // target, and refuses on every platform
                            // (Linux would otherwise accept the target as
                            // `Matched`); everything is kept as it is.
                            i.refused(&right(), "seed_install_conflict");
                            assert_eq!(std::fs::read(&partial).unwrap(), b"unrelated");
                            assert_eq!(std::fs::read(i.target()).unwrap(), i.bytes());
                        }

                        /// A hard link of the exact seed aliases another
                        /// file: refused at the target and as the install
                        /// file, on every platform, and both are kept.
                        #[test]
                        fn a_hard_linked_exact_file_is_refused() {
                            let i = fetched();
                            let elsewhere = private_dir();
                            let real = elsewhere.path().join("seed.vlite");
                            write_private(&real, &i.bytes());
                            for alias in [i.target(), i.partial()] {
                                std::fs::hard_link(&real, &alias).unwrap();
                                i.refused(&right(), "seed_install_conflict");
                                assert_eq!(std::fs::read(&alias).unwrap(), i.bytes());
                                std::fs::remove_file(&alias).unwrap();
                            }
                            assert_eq!(std::fs::read(&real).unwrap(), i.bytes());
                            assert!(entries(i.target_dir.path()).is_empty());
                            // Even as the file this call created (same
                            // identity), a second link fails confirmation.
                            assert!(seed::holds_as_created(&real, &i.bytes()));
                            let alias = elsewhere.path().join("alias.vlite");
                            std::fs::hard_link(&real, &alias).unwrap();
                            assert!(!seed::holds_as_created(&real, &i.bytes()));
                            std::fs::remove_file(&alias).unwrap();
                            assert!(seed::holds_as_created(&real, &i.bytes()));
                        }

                        /// Removing staging must never remove an install:
                        /// a target inside staging, at any depth, is invalid.
                        #[test]
                        fn a_target_inside_staging_is_refused() {
                            let i = fetched();
                            let nested = i.staging.path().join("nested");
                            let deeper = nested.join("deeper");
                            std::fs::create_dir_all(&deeper).unwrap();
                            let source = right();
                            let state = i.w.state();
                            for dir in [&nested, &deeper] {
                                let error =
                                    i.run_at(ATTEMPT, &source, &dir.join(NAME)).unwrap_err();
                                assert_eq!(
                                    error.code, "operation_request_invalid",
                                    "{}",
                                    error.message
                                );
                            }
                            assert_eq!(entries(&nested), ["deeper"]);
                            assert!(entries(&deeper).is_empty());
                            assert!(asked(&source).is_empty());
                            assert_eq!(i.w.state(), state);
                        }

                        #[test]
                        fn a_torn_or_foreign_install_file_is_preserved_and_refused() {
                            let i = fetched();
                            let exact = i.bytes();
                            for bytes in [
                                Vec::new(),
                                exact[..exact.len() / 2].to_vec(),
                                another_seed(),
                            ] {
                                std::fs::write(i.partial(), &bytes).unwrap();
                                i.refused(&right(), "seed_install_conflict");
                                assert_eq!(std::fs::read(i.partial()).unwrap(), bytes);
                                assert!(!i.target().exists());
                            }
                        }

                        #[test]
                        fn every_prerequisite_is_checked_before_the_source() {
                            let source = right();
                            let i = fetched();
                            let target = i.target();
                            i.refused_at("worker-b", &source, &target, "actuator_not_owner");
                            // Relative, parentless, into a missing directory,
                            // or back into staging: an invalid target.
                            let invalid = "operation_request_invalid";
                            for bad in [
                                Path::new(NAME).to_path_buf(),
                                i.target_dir.path().join("missing").join(NAME),
                                i.target_dir.path().join(".."),
                                i.staging.path().join(NAME),
                                files(i.staging.path(), i.w.op()).0,
                            ] {
                                i.refused_at(ATTEMPT, &source, &bad, invalid);
                            }
                            #[cfg(not(windows))]
                            i.refused_at(ATTEMPT, &source, Path::new("/"), invalid);
                            // Cancellation requested, then a closed journal.
                            request_cancel(&i.w.ops, &i.w.objects, &i.w.intent, NOW).unwrap();
                            i.refused(&source, "operation_not_provisionable");
                            let i = fetched();
                            edit_journal(&i.w, |journal| journal["closed"] = Value::Bool(true));
                            i.refused(&source, "operation_terminal");
                            assert!(asked(&source).is_empty());
                        }

                        #[test]
                        fn the_claim_is_checked_again_after_the_source() {
                            let i = fetched();
                            let error = i.run(&Cancelling(&i.w)).unwrap_err();
                            assert_eq!(error.code, "operation_not_provisionable");
                            assert!(entries(i.target_dir.path()).is_empty());
                        }

                        #[test]
                        fn only_the_verified_journaled_seed_is_installed() {
                            // Another key for the retained version.
                            let i = fetched();
                            let rotated = source(|| Ok(resolved(SECRET, 8)));
                            i.refused(&rotated, "seed_artifact_unverified");
                            // A staged seed without its receipt.
                            let (_, receipt) = files(i.staging.path(), i.w.op());
                            std::fs::remove_file(&receipt).unwrap();
                            i.refused(&right(), "seed_artifact_unverified");
                            // Another valid, receipted seed of the operation
                            // in staging: not the journaled one.
                            let i = fetched();
                            let other = private_dir();
                            seed::seed(other.path(), i.w.op(), &sealed(), Some(&key(7))).unwrap();
                            let (database, receipt) = files(i.staging.path(), i.w.op());
                            let (other_database, other_receipt) = files(other.path(), i.w.op());
                            std::fs::copy(other_database, database).unwrap();
                            std::fs::copy(other_receipt, receipt).unwrap();
                            i.refused(&right(), "seed_artifact_unverified");
                            assert!(entries(i.target_dir.path()).is_empty());
                        }

                        #[test]
                        fn an_unconfirmed_claim_after_the_install_is_never_success() {
                            // A journal read failing at each point in turn: no
                            // success is claimed; at most the exact seed is
                            // installed, and a retry confirms it.
                            let mut after_write = false;
                            for skip in 0.. {
                                let i = fetched();
                                i.w.memory
                                    .fault(Op::Get, "journal.json", Fault::Before, skip, 1);
                                let Err(error) = i.run(&right()) else {
                                    assert!(skip > 0 && after_write);
                                    break;
                                };
                                assert_eq!(
                                    error.code, "operation_store_unavailable",
                                    "{}",
                                    error.message
                                );
                                let installed = match entries(i.target_dir.path()).as_slice() {
                                    [] => false,
                                    [name] if name == NAME => {
                                        after_write = true;
                                        assert_eq!(std::fs::read(i.target()).unwrap(), i.bytes());
                                        true
                                    }
                                    other => panic!("unexpected install files {other:?}"),
                                };
                                // Where privacy is not established (Windows),
                                // the kept file is refused and preserved.
                                if installed && cfg!(not(unix)) {
                                    i.refused(&right(), "seed_install_conflict");
                                } else {
                                    assert_eq!(i.run(&right()).unwrap().0, i.made);
                                }
                            }
                        }

                        #[cfg(unix)]
                        #[test]
                        fn a_linked_target_or_install_file_is_never_followed() {
                            let i = fetched();
                            // A link to the exact seed elsewhere is not it.
                            let elsewhere = private_dir();
                            let real = elsewhere.path().join("seed.vlite");
                            std::fs::write(&real, i.bytes()).unwrap();
                            std::os::unix::fs::symlink(&real, i.target()).unwrap();
                            i.refused(&right(), "seed_install_conflict");
                            std::fs::remove_file(i.target()).unwrap();
                            // A hard link of the exact bytes aliases another file.
                            std::fs::hard_link(&real, i.target()).unwrap();
                            i.refused(&right(), "seed_install_conflict");
                            std::fs::remove_file(i.target()).unwrap();
                            std::os::unix::fs::symlink(&real, i.partial()).unwrap();
                            i.refused(&right(), "seed_install_conflict");
                            assert_eq!(std::fs::read(&real).unwrap(), i.bytes());
                            assert!(!i.target().exists());
                        }
                    }

                    /// Where no primitive names an open file without a
                    /// path (macOS, other Unix), installing is unavailable
                    /// and touches nothing.
                    #[cfg(not(any(target_os = "linux", windows)))]
                    #[test]
                    fn installing_is_unavailable_elsewhere() {
                        let (w, _) = published();
                        let staging = private_dir();
                        w.fetch_with(ATTEMPT, &destination(), &right(), staging.path())
                            .unwrap();
                        let target_dir = private_dir();
                        let error = seed::install_create_from(
                            &w.ops,
                            &w.objects,
                            w.op(),
                            &w.fence(ATTEMPT),
                            staging.path(),
                            &right(),
                            &target_dir.path().join("writer.vlite"),
                        )
                        .unwrap_err();
                        assert_eq!(error.code, "seed_install_unavailable", "{}", error.message);
                        assert!(entries(target_dir.path()).is_empty());
                    }
                }
            }
        }
    }
}

// ------------------------------------------------- immutable Blob handoff

/// design-tenant-provisioning ITEM-010 prerequisite: a verified, closed
/// seed and its receipt cross from the worker's staging directory to the
/// writer's side through immutable objects, never through a shared mount.
/// The fake store and real small seeded databases model the protocol; they
/// prove nothing about Azure grants, retention or the writer's mount.
mod handoff {
    use super::*;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};
    use seed::{Destination, Handoff, SeedReceipt};
    use std::sync::Arc;

    const PREFIX: &str = "tenants/seed-handoff";
    const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-a-writer";
    const STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env/storages/tenant-a-data";
    const OTHER_WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-b-writer";

    fn destination() -> Destination {
        Destination::new(WRITER, STORAGE).unwrap()
    }

    fn setup() -> (Arc<Memory>, Handoff) {
        let memory = Arc::new(Memory::default());
        let handoff = Handoff::new(memory.clone(), PREFIX).unwrap();
        (memory, handoff)
    }

    /// A real seeded operation in its own worker staging directory.
    fn seeded(
        config: &SeedConfig,
        key: Option<&EncryptionKey>,
    ) -> (tempfile::TempDir, SeedReceipt) {
        let dir = private_dir();
        let receipt = seed::seed(dir.path(), OP, config, key).unwrap();
        (dir, receipt)
    }

    fn manifest_name() -> String {
        format!("{PREFIX}/{OP}/manifest.json")
    }

    fn database_name(digest: &str) -> String {
        format!("{PREFIX}/{OP}/database-{digest}.vlite")
    }

    fn snapshot(memory: &Memory) -> Vec<(String, Vec<u8>)> {
        memory
            .names()
            .into_iter()
            .map(|name| {
                let bytes = memory.raw(&name).unwrap();
                (name, bytes)
            })
            .collect()
    }

    fn local(dir: &Path) -> Vec<(String, Vec<u8>)> {
        entries(dir)
            .into_iter()
            .map(|name| {
                let bytes = std::fs::read(dir.join(&name)).unwrap();
                (name, bytes)
            })
            .collect()
    }

    fn edit_manifest(memory: &Memory, change: impl FnOnce(&mut serde_json::Value)) {
        let mut value: serde_json::Value =
            serde_json::from_slice(&memory.raw(&manifest_name()).unwrap()).unwrap();
        change(&mut value);
        memory.set_raw(&manifest_name(), &serde_json::to_vec(&value).unwrap());
    }

    #[test]
    fn a_published_seed_downloads_verified_and_replays_exactly() {
        let (memory, handoff) = setup();
        let (worker, receipt) = seeded(&config(3), None);
        let source = std::fs::read(database(worker.path())).unwrap();
        let manifest = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(manifest.receipt, receipt);
        assert_eq!(manifest.database_size, source.len() as u64);
        assert_eq!(
            memory.names(),
            vec![database_name(&receipt.database_digest), manifest_name()]
        );
        assert_eq!(
            memory
                .raw(&database_name(&receipt.database_digest))
                .unwrap(),
            source
        );
        // Identity, configuration and content digests are distinct values.
        let stored: serde_json::Value =
            serde_json::from_slice(&memory.raw(&manifest_name()).unwrap()).unwrap();
        assert_eq!(stored["schema"], "vlite.tenant-seed-handoff/1");
        assert_eq!(stored["operation_id"], OP);
        assert_eq!(stored["configuration_digest"], config(3).digest());
        assert_eq!(stored["destination"]["writer"], WRITER);
        assert_eq!(stored["destination"]["storage"], STORAGE);
        assert_eq!(stored["destination_digest"], destination().digest());
        assert_eq!(stored["database_size"], source.len());
        assert_eq!(
            stored["receipt"]["database_digest"],
            receipt.database_digest
        );
        let digests = [
            destination().digest(),
            config(3).digest(),
            receipt.database_digest.clone(),
        ];
        assert!(digests.iter().all(|digest| is_hex(digest, 64)));
        assert_ne!(digests[0], digests[1]);
        assert_ne!(digests[0], digests[2]);

        // An exact replay changes nothing.
        let before = snapshot(&memory);
        let again = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(again, manifest);
        assert_eq!(snapshot(&memory), before);

        // The writer-side staging directory gets the same verified artifact.
        let staging = private_dir();
        let got = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap();
        assert_eq!(got, receipt);
        assert_eq!(std::fs::read(database(staging.path())).unwrap(), source);
        assert_eq!(
            seed::verify(staging.path(), OP, &config(3), None).unwrap(),
            receipt
        );
        let db = Database::open(database(staging.path())).unwrap();
        assert_eq!(db.lineage(), Some(receipt.lineage));
        drop(db);
        let files = local(staging.path());
        assert_eq!(
            handoff
                .download(OP, &config(3), None, &destination(), staging.path())
                .unwrap(),
            receipt
        );
        assert_eq!(local(staging.path()), files);
        assert_eq!(snapshot(&memory), before);
    }

    #[test]
    fn an_encrypted_seed_needs_the_same_key_on_both_sides() {
        let (memory, handoff) = setup();
        let (worker, receipt) = seeded(&encrypted(3), Some(&key(7)));
        let error = handoff
            .publish(worker.path(), OP, &encrypted(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_key_unavailable");
        assert!(memory.names().is_empty());
        handoff
            .publish(
                worker.path(),
                OP,
                &encrypted(3),
                Some(&key(7)),
                &destination(),
            )
            .unwrap();
        // The manifest holds neither key bytes nor the secret reference.
        let stored = String::from_utf8(memory.raw(&manifest_name()).unwrap()).unwrap();
        assert!(!stored.contains("tenant-database-key"));

        let staging = private_dir();
        let error = handoff
            .download(
                OP,
                &encrypted(3),
                Some(&key(8)),
                &destination(),
                staging.path(),
            )
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert!(entries(staging.path()).is_empty());
        let got = handoff
            .download(
                OP,
                &encrypted(3),
                Some(&key(7)),
                &destination(),
                staging.path(),
            )
            .unwrap();
        assert_eq!(got, receipt);
    }

    #[test]
    fn a_lost_database_acknowledgement_is_reconciled_by_exact_readback() {
        // Applied, then the answer was lost: the exact bytes are adopted.
        let (memory, handoff) = setup();
        let (worker, receipt) = seeded(&config(3), None);
        memory.fault(Op::Put, "database-", Fault::After, 0, 1);
        let manifest = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(manifest.receipt, receipt);
        assert_eq!(memory.names().len(), 2);

        // Not applied and unknown: no manifest, nothing deleted; a rerun
        // completes.
        let (memory, handoff) = setup();
        memory.fault(Op::Put, "database-", Fault::Before, 0, 1);
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_indeterminate");
        assert!(memory.names().is_empty());
        let again = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(again, manifest);

        // A definite refusal publishes nothing.
        let (memory, handoff) = setup();
        memory.fault(Op::Put, "database-", Fault::Refuse, 0, 1);
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unavailable");
        assert!(memory.names().is_empty());
    }

    #[test]
    fn a_lost_manifest_acknowledgement_is_reconciled_by_exact_readback() {
        let (memory, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        memory.fault(Op::Put, "manifest.json", Fault::After, 0, 1);
        let manifest = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(memory.names().len(), 2);

        // Unknown and not applied: the database stays, the manifest is
        // absent, so a download refuses; the rerun publishes the manifest.
        let (memory, handoff) = setup();
        memory.fault(Op::Put, "manifest.json", Fault::Before, 0, 1);
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_indeterminate");
        assert_eq!(memory.names().len(), 1);
        let staging = private_dir();
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unpublished");
        assert!(entries(staging.path()).is_empty());
        let again = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        assert_eq!(again, manifest);
        handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap();
    }

    #[test]
    fn a_conflicting_operation_configuration_or_destination_is_refused() {
        let (memory, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let before = snapshot(&memory);

        // Another destination for the same operation.
        let elsewhere = Destination::new(OTHER_WRITER, STORAGE).unwrap();
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &elsewhere)
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_conflict");
        // A re-seed of the same operation (another lineage and digest).
        let (reseeded, _) = seeded(&config(3), None);
        let error = handoff
            .publish(reseeded.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_conflict");
        assert_eq!(snapshot(&memory), before);

        let staging = private_dir();
        for (config, destination, code) in [
            (config(4), destination(), "seed_handoff_conflict"),
            (self::config(3), elsewhere, "seed_handoff_conflict"),
        ] {
            let error = handoff
                .download(OP, &config, None, &destination, staging.path())
                .unwrap_err();
            assert_eq!(error.code, code);
        }
        let error = handoff
            .download(
                "fedcba9876543210fedcba9876543210",
                &config(3),
                None,
                &destination(),
                staging.path(),
            )
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unpublished");
        // A manifest naming another operation is never adopted.
        edit_manifest(&memory, |value| {
            value["operation_id"] = "fedcba9876543210fedcba9876543210".into();
        });
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert!(entries(staging.path()).is_empty());
    }

    #[test]
    fn a_stray_database_object_is_never_overwritten() {
        let (memory, handoff) = setup();
        let (worker, receipt) = seeded(&config(3), None);
        let name = database_name(&receipt.database_digest);
        memory.set_raw(&name, b"not the seed");
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert_eq!(memory.names(), vec![name.clone()]);
        assert_eq!(memory.raw(&name).unwrap(), b"not the seed");
    }

    #[test]
    fn a_corrupt_truncated_or_oversized_object_is_refused_and_kept() {
        let (worker, receipt) = seeded(&config(3), None);
        let source = std::fs::read(database(worker.path())).unwrap();
        let name = database_name(&receipt.database_digest);
        let mut flipped = source.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        let mut extended = source.clone();
        extended.push(0);
        for (label, bytes) in [
            ("flipped", flipped),
            ("truncated", source[..source.len() - 1].to_vec()),
            ("extended", extended),
            ("missing", Vec::new()),
        ] {
            let (memory, handoff) = setup();
            handoff
                .publish(worker.path(), OP, &config(3), None, &destination())
                .unwrap();
            if label == "missing" {
                memory.remove(&name);
            } else {
                memory.set_raw(&name, &bytes);
            }
            let before = snapshot(&memory);
            let staging = private_dir();
            let error = handoff
                .download(OP, &config(3), None, &destination(), staging.path())
                .unwrap_err();
            assert_eq!(error.code, "seed_handoff_unverified", "{label}");
            assert!(entries(staging.path()).is_empty(), "{label}");
            // Replaying the publication neither repairs nor re-uploads.
            let error = handoff
                .publish(worker.path(), OP, &config(3), None, &destination())
                .unwrap_err();
            assert_eq!(error.code, "seed_handoff_unverified", "{label}");
            assert_eq!(snapshot(&memory), before, "{label}");
        }
    }

    #[test]
    fn a_tampered_manifest_is_refused_before_any_local_write() {
        let (worker, receipt) = seeded(&config(3), None);
        let other_lineage = receipt.lineage ^ 1;
        type Edit = Box<dyn Fn(&mut serde_json::Value)>;
        let edits: Vec<(&str, Edit)> = vec![
            ("unknown field", Box::new(|v| v["extra"] = 1.into())),
            (
                "receipt unknown field",
                Box::new(|v| v["receipt"]["extra"] = 1.into()),
            ),
            (
                "schema",
                Box::new(|v| v["schema"] = "vlite.tenant-seed-handoff/2".into()),
            ),
            // The receipt disagrees with the database bytes.
            (
                "lineage",
                Box::new(move |v| v["receipt"]["lineage"] = other_lineage.into()),
            ),
            (
                "size",
                Box::new(|v| {
                    let size = v["database_size"].as_u64().unwrap();
                    v["database_size"] = (size + 1).into();
                }),
            ),
            (
                "huge size",
                Box::new(|v| v["database_size"] = u64::MAX.into()),
            ),
            (
                "destination digest",
                Box::new(|v| v["destination_digest"] = "0".repeat(64).into()),
            ),
            (
                "receipt configuration",
                Box::new(|v| {
                    v["receipt"]["configuration_digest"] = "0".repeat(64).into();
                }),
            ),
            (
                "receipt operation",
                Box::new(|v| {
                    v["receipt"]["operation_id"] = "fedcba9876543210fedcba9876543210".into();
                }),
            ),
        ];
        for (label, edit) in edits {
            let (memory, handoff) = setup();
            handoff
                .publish(worker.path(), OP, &config(3), None, &destination())
                .unwrap();
            edit_manifest(&memory, |value| edit(value));
            let before = snapshot(&memory);
            let staging = private_dir();
            let error = handoff
                .download(OP, &config(3), None, &destination(), staging.path())
                .unwrap_err();
            assert_eq!(error.code, "seed_handoff_unverified", "{label}");
            assert!(entries(staging.path()).is_empty(), "{label}");
            let error = handoff
                .publish(worker.path(), OP, &config(3), None, &destination())
                .unwrap_err();
            assert!(
                ["seed_handoff_unverified", "seed_handoff_conflict"].contains(&error.code),
                "{label}: {}",
                error.code
            );
            assert_eq!(snapshot(&memory), before, "{label}");
        }

        // Duplicate fields are refused, not resolved by last-wins.
        let (memory, handoff) = setup();
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let text = String::from_utf8(memory.raw(&manifest_name()).unwrap()).unwrap();
        let duplicated = text.replacen('{', &format!("{{\"operation_id\":\"{OP}\","), 1);
        memory.set_raw(&manifest_name(), duplicated.as_bytes());
        let staging = private_dir();
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert!(entries(staging.path()).is_empty());
    }

    #[test]
    fn a_preexisting_local_artifact_is_preserved_and_refused() {
        let (memory, handoff) = setup();
        let (worker, made) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();

        // A partial download: a database without a receipt.
        let staging = private_dir();
        std::fs::write(database(staging.path()), b"partial").unwrap();
        // A different, valid seed of the same operation.
        let (mismatched, _) = seeded(&config(3), None);
        // A truncated receipt beside the right database.
        let torn = private_dir();
        std::fs::copy(database(worker.path()), database(torn.path())).unwrap();
        let body = std::fs::read(receipt(worker.path())).unwrap();
        std::fs::write(receipt(torn.path()), &body[..body.len() / 2]).unwrap();

        for dir in [staging.path(), mismatched.path(), torn.path()] {
            let before = local(dir);
            for _ in 0..2 {
                let error = handoff
                    .download(OP, &config(3), None, &destination(), dir)
                    .unwrap_err();
                assert_eq!(error.code, "seed_artifact_unverified");
                assert_eq!(local(dir), before);
            }
        }
        // The worker's own verified artifact matches; nothing is rewritten.
        let before = local(worker.path());
        assert_eq!(
            handoff
                .download(OP, &config(3), None, &destination(), worker.path())
                .unwrap(),
            made
        );
        assert_eq!(local(worker.path()), before);
        assert_eq!(memory.names().len(), 2);
    }

    /// A download interrupted after its database is complete but before
    /// its receipt is durable: the published manifest is the durable
    /// evidence, so only the exact published bytes get that receipt.
    #[test]
    fn a_complete_download_interrupted_before_its_receipt_is_receipted_exactly() {
        let (memory, handoff) = setup();
        let (worker, made) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let published = snapshot(&memory);
        let staging = private_dir();
        std::fs::copy(database(worker.path()), database(staging.path())).unwrap();
        let got = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap();
        assert_eq!(got, made);
        // The same bytes and the same create-only receipt as the source.
        assert_eq!(local(staging.path()), local(worker.path()));
        assert_eq!(
            seed::verify(staging.path(), OP, &config(3), None).unwrap(),
            made
        );
        let files = local(staging.path());
        assert_eq!(
            handoff
                .download(OP, &config(3), None, &destination(), staging.path())
                .unwrap(),
            made
        );
        assert_eq!(local(staging.path()), files);
        assert_eq!(snapshot(&memory), published);
    }

    #[test]
    fn a_receiptless_download_of_other_bytes_is_never_receipted() {
        let (memory, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let published = snapshot(&memory);
        let source = std::fs::read(database(worker.path())).unwrap();
        let staged = |bytes: &[u8]| {
            let dir = private_dir();
            std::fs::write(database(dir.path()), bytes).unwrap();
            dir
        };
        // A torn write, a prefix, the published bytes plus a tail, the
        // published bytes with one byte changed, and a different valid seed.
        let mut flipped = source.clone();
        flipped[source.len() / 2] ^= 1;
        let (other, _) = seeded(&config(3), None);
        std::fs::remove_file(receipt(other.path())).unwrap();
        let dirs = [
            staged(b""),
            staged(&source[..source.len() - 1]),
            staged(&[source.as_slice(), b"x"].concat()),
            staged(&flipped),
            other,
        ];
        for dir in &dirs {
            let before = local(dir.path());
            for _ in 0..2 {
                let error = handoff
                    .download(OP, &config(3), None, &destination(), dir.path())
                    .unwrap_err();
                assert_eq!(error.code, "seed_artifact_unverified");
                assert_eq!(local(dir.path()), before);
            }
        }
        assert_eq!(snapshot(&memory), published);
    }

    #[test]
    fn a_receiptless_download_needs_its_published_evidence() {
        let (memory, handoff) = setup();
        let (worker, made) = seeded(&config(3), None);
        let staging = private_dir();
        std::fs::copy(database(worker.path()), database(staging.path())).unwrap();
        let before = local(staging.path());
        // Nothing published: the local bytes are not evidence.
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unpublished");
        assert_eq!(local(staging.path()), before);
        // Published for another configuration or destination.
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let other = Destination::new(OTHER_WRITER, STORAGE).unwrap();
        for (config, destination) in [(config(4), destination()), (config(3), other)] {
            let error = handoff
                .download(OP, &config, None, &destination, staging.path())
                .unwrap_err();
            assert_eq!(error.code, "seed_handoff_conflict");
            assert_eq!(local(staging.path()), before);
        }
        // Published, but its database object is gone or changed.
        let name = database_name(&made.database_digest);
        let object = memory.raw(&name).unwrap();
        memory.remove(&name);
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert_eq!(local(staging.path()), before);
        let mut changed = object.clone();
        changed[0] ^= 1;
        memory.set_raw(&name, &changed);
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert_eq!(local(staging.path()), before);
        // An unreachable store decides nothing.
        memory.set_raw(&name, &object);
        memory.fault(Op::Get, "/database-", Fault::Refuse, 0, 1);
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unavailable");
        assert_eq!(local(staging.path()), before);
        // Once the exact evidence is readable again, the retry recovers.
        assert_eq!(
            handoff
                .download(OP, &config(3), None, &destination(), staging.path())
                .unwrap(),
            made
        );
        assert_eq!(local(staging.path()), local(worker.path()));
    }

    #[test]
    fn a_receiptless_encrypted_download_needs_the_same_key() {
        let (_memory, handoff) = setup();
        let (right, wrong, config, to) = (key(7), key(8), encrypted(3), destination());
        let (worker, made) = seeded(&encrypted(3), Some(&right));
        handoff
            .publish(worker.path(), OP, &config, Some(&right), &to)
            .unwrap();
        let staging = private_dir();
        std::fs::copy(database(worker.path()), database(staging.path())).unwrap();
        let before = local(staging.path());
        let error = handoff
            .download(OP, &config, Some(&wrong), &to, staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_handoff_unverified");
        assert_eq!(local(staging.path()), before);
        assert_eq!(
            handoff
                .download(OP, &config, Some(&right), &to, staging.path())
                .unwrap(),
            made
        );
        assert_eq!(local(staging.path()), local(worker.path()));
    }

    /// Pads a receipt with trailing JSON whitespace: it still parses and
    /// `verify` still accepts it, but it exceeds the handoff bound.
    fn pad_receipt(dir: &Path) {
        let path = receipt(dir);
        let mut body = std::fs::read(&path).unwrap();
        body.resize(MAX_BYTES as usize + 1, b' ');
        std::fs::write(&path, body).unwrap();
    }

    #[test]
    fn an_oversized_local_seed_is_never_read_whole_or_published() {
        let (memory, handoff) = setup();
        // A database past the bound (sparse, so cheap to make).
        let (worker, _) = seeded(&config(3), None);
        std::fs::OpenOptions::new()
            .write(true)
            .open(database(worker.path()))
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        let before = local(worker.path());
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_configuration_unsupported");
        assert_eq!(local(worker.path()), before);
        // An otherwise valid seed whose receipt exceeds the bound.
        let (padded, made) = seeded(&config(3), None);
        pad_receipt(padded.path());
        assert_eq!(
            seed::verify(padded.path(), OP, &config(3), None).unwrap(),
            made
        );
        let before = local(padded.path());
        let error = handoff
            .publish(padded.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert_eq!(local(padded.path()), before);
        assert!(memory.names().is_empty());
    }

    #[test]
    fn an_oversized_staging_artifact_is_refused_and_kept() {
        let (memory, handoff) = setup();
        let (worker, made) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let published = snapshot(&memory);
        // The published database extended past the bound.
        let large = private_dir();
        std::fs::copy(database(worker.path()), database(large.path())).unwrap();
        std::fs::copy(receipt(worker.path()), receipt(large.path())).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(database(large.path()))
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        // The published seed beside a receipt past the bound.
        let padded = private_dir();
        std::fs::copy(database(worker.path()), database(padded.path())).unwrap();
        std::fs::copy(receipt(worker.path()), receipt(padded.path())).unwrap();
        pad_receipt(padded.path());
        assert_eq!(
            seed::verify(padded.path(), OP, &config(3), None).unwrap(),
            made
        );

        for dir in [large.path(), padded.path()] {
            let before = local(dir);
            let error = handoff
                .download(OP, &config(3), None, &destination(), dir)
                .unwrap_err();
            assert_eq!(error.code, "seed_artifact_unverified");
            assert_eq!(local(dir), before);
        }
        assert_eq!(snapshot(&memory), published);
    }

    #[test]
    fn a_bounded_read_stops_at_the_bound_whatever_the_source() {
        let max = 64;
        // An endless source: only the bound ends the read.
        assert_eq!(seed::read_capped(std::io::repeat(7), max).unwrap(), None);
        let exact = vec![7; max as usize];
        assert_eq!(
            seed::read_capped(exact.as_slice(), max).unwrap(),
            Some(exact.clone())
        );
        let over = vec![7; max as usize + 1];
        assert_eq!(seed::read_capped(over.as_slice(), max).unwrap(), None);
        assert_eq!(seed::read_capped(&[][..], max).unwrap(), Some(Vec::new()));
    }

    #[test]
    fn an_unverified_local_seed_is_never_published() {
        // The receipt disagrees with the database bytes.
        let (memory, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        let (other, _) = seeded(&config(3), None);
        std::fs::remove_file(database(worker.path())).unwrap();
        std::fs::copy(database(other.path()), database(worker.path())).unwrap();
        let error = handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        // A missing receipt, and a configuration other than the seed's.
        std::fs::remove_file(receipt(other.path())).unwrap();
        let error = handoff
            .publish(other.path(), OP, &config(3), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        let (fresh, _) = seeded(&config(3), None);
        let error = handoff
            .publish(fresh.path(), OP, &config(4), None, &destination())
            .unwrap_err();
        assert_eq!(error.code, "seed_artifact_unverified");
        assert!(memory.names().is_empty());
    }

    #[test]
    fn namespace_and_destination_inputs_are_validated_before_any_access() {
        let memory = Arc::new(Memory::default());
        let long = "a".repeat(201);
        for prefix in [
            "", "/a", "a/", "a//b", "a/../b", "./a", "A", "a b", "a?b", &long,
        ] {
            assert!(Handoff::new(memory.clone(), prefix).is_err(), "{prefix:?}");
        }
        let app = |name: &str| {
            format!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{name}"
            )
        };
        let environment = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env";
        let singleton_storage = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env/storages/vlite-data";
        for (writer, storage) in [
            (STORAGE, STORAGE),
            (WRITER, WRITER),
            (environment, STORAGE),
            (WRITER, environment),
            (&app("vlite-app"), STORAGE),
            (WRITER, singleton_storage),
            (&format!("{WRITER}/"), STORAGE),
            ("", STORAGE),
        ] {
            let error = Destination::new(writer, storage).unwrap_err();
            assert_eq!(
                error.code, "operation_request_invalid",
                "{writer} {storage}"
            );
        }
        let (store, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        for id in ["../escape", "0123456789ABCDEF0123456789ABCDEF"] {
            let error = handoff
                .publish(worker.path(), id, &config(3), None, &destination())
                .unwrap_err();
            assert_eq!(error.code, "operation_request_invalid");
            let error = handoff
                .download(id, &config(3), None, &destination(), worker.path())
                .unwrap_err();
            assert_eq!(error.code, "operation_request_invalid");
        }
        // The staging directory must already exist and is never created.
        let missing = worker.path().join("absent");
        let error = handoff
            .download(OP, &config(3), None, &destination(), &missing)
            .unwrap_err();
        assert_eq!(error.code, "seed_staging_unavailable");
        assert!(!missing.exists());
        assert!(store.names().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_staging_directory_others_can_reach_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let (_, handoff) = setup();
        let (worker, _) = seeded(&config(3), None);
        handoff
            .publish(worker.path(), OP, &config(3), None, &destination())
            .unwrap();
        let staging = private_dir();
        std::fs::set_permissions(staging.path(), std::fs::Permissions::from_mode(0o750)).unwrap();
        let error = handoff
            .download(OP, &config(3), None, &destination(), staging.path())
            .unwrap_err();
        assert_eq!(error.code, "seed_staging_unavailable");
        assert!(entries(staging.path()).is_empty());
    }
}
