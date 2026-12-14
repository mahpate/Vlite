//! Candidate C: the product-generated seed installer of an encrypted create.
//!
//! [`bundle`] packs the create's published, journaled seed (its receipt,
//! pinned configuration and exact encrypted database bytes) as one
//! operation-bound ACA secret value. Writer key delivery sends it with the
//! key on the writer's one create, and the generated init container
//! ([`super::super::aca::seed_install_init`], same digest-pinned image)
//! runs `vlite-server tenant-deployment seed-install --operation <id>`
//! before the writer starts. [`install`] admits the bundle only when it is
//! this operation's, its database is exactly the receipt's bytes and opens
//! with the delivered key as the pinned configuration with the receipt's
//! lineage, and then places it create-only at the writer's database path
//! through the sealed placement ([`super::sealed`], Linux only).
//!
//! This proves no authority by itself: ACA approving the init container
//! (OD-006), the mount being the tenant's isolated share (OD-002), live
//! Secret-volume semantics, and the served lineage at readiness all stay
//! open, and readiness still refuses `serving_freshness_unproven`.
use super::*;
use base64::prelude::BASE64_STANDARD;

pub(in crate::server::tenant_provisioning) const BUNDLE_SCHEMA: &str =
    "vlite.tenant-seed-install-bundle/1";
/// The largest bundle (JSON text) a seed install secret may carry.
pub(in crate::server::tenant_provisioning) const MAX_BUNDLE: usize = 64 * 1024;
/// The fixed paths of the generated installer: the bundle's Secret volume
/// file and the writer's database on its own `/data` mount.
pub(in crate::server::tenant_provisioning) const BUNDLE_PATH: &str = "/run/vlite-seed/bundle.json";
pub(in crate::server::tenant_provisioning) const DATA_DIR: &str = "/data";
pub(in crate::server::tenant_provisioning) const DATABASE_PATH: &str = "/data/vectors.vlite";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    schema: String,
    receipt: SeedReceipt,
    dimensions: usize,
    secret_ref: String,
    initialization: String,
    database_base64: String,
}

fn bundle_invalid() -> ApiError {
    conflict(
        "seed_install_bundle_invalid",
        "the seed install bundle is not exactly this operation's verified seed for the delivered key; nothing was installed",
    )
}

/// The install bundle of create `operation_id`: its [`published`] seed,
/// read back from the handoff and checked against the receipt, for an
/// encrypted create only. Refused when the seed exceeds [`MAX_BUNDLE`].
pub(in crate::server::tenant_provisioning) fn bundle(
    ops: &Operations,
    handoff: &Handoff,
    operation_id: &str,
) -> Result<Vec<u8>, ApiError> {
    let manifest = published(ops, handoff, operation_id)?;
    let config = SeedConfig::from_loaded(&ops.load(operation_id)?)?;
    let Encryption::SecretReference(secret_ref) = &config.encryption else {
        return Err(unsupported(
            "a seed install bundle is generated only for an encrypted create",
        ));
    };
    let database = handoff.database(&manifest)?;
    if sha256_hex(&database) != manifest.receipt.database_digest
        || manifest.receipt.configuration_digest != config.digest()
    {
        return Err(handoff_unverified());
    }
    let bytes = serde_json::to_vec(&Bundle {
        schema: BUNDLE_SCHEMA.to_owned(),
        receipt: manifest.receipt,
        dimensions: config.dimensions,
        secret_ref: secret_ref.clone(),
        initialization: config.initialization.clone(),
        database_base64: BASE64_STANDARD.encode(&database),
    })
    .expect("serializing to memory cannot fail");
    if bytes.len() > MAX_BUNDLE {
        return Err(unsupported(
            "the seed database is too large for an install bundle",
        ));
    }
    Ok(bytes)
}

/// What [`install`] placed.
#[derive(Debug)]
pub(in crate::server::tenant_provisioning) struct Installed {
    pub(in crate::server::tenant_provisioning) placement: Placement,
    pub(in crate::server::tenant_provisioning) receipt: SeedReceipt,
}

/// The 32 key bytes of exactly 64 lowercase hex characters.
fn key_bytes(hex: &str) -> Option<[u8; 32]> {
    if !is_hex(hex, 64) || hex.bytes().any(|b| b.is_ascii_uppercase()) {
        return None;
    }
    let mut key = [0u8; 32];
    for (i, pair) in hex.as_bytes().chunks(2).enumerate() {
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        key[i] = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(key)
}

/// Reads the bundle file at `path`: a link is followed (an ACA Secret
/// volume projects its files through links), but the opened file must be
/// a regular file of at most [`MAX_BUNDLE`] bytes.
fn read_bundle(path: &Path) -> Result<Vec<u8>, ApiError> {
    let file = std::fs::File::open(path).map_err(|_| bundle_invalid())?;
    match file.metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_BUNDLE as u64 => {}
        _ => return Err(bundle_invalid()),
    }
    read_capped(file, MAX_BUNDLE as u64)
        .ok()
        .flatten()
        .ok_or_else(bundle_invalid)
}

/// Verifies the bundle at `bundle_path` for `operation_id` and the
/// delivered `key_hex`, then places its database create-only at `target`
/// in `dir`. A replay whose target already holds exactly these bytes is
/// [`Placement::Matched`]; any other existing or partial target is kept and
/// refused (`seed_install_conflict`). Refused before any write unless the
/// bundle verifies completely.
pub(in crate::server::tenant_provisioning) fn install(
    bundle_path: &Path,
    dir: &Path,
    target: &Path,
    operation_id: &str,
    key_hex: &str,
) -> Result<Installed, ApiError> {
    if !is_hex(operation_id, 32) {
        return Err(invalid("operation ID is invalid"));
    }
    let mut raw = key_bytes(key_hex).ok_or_else(|| {
        conflict(
            "seed_key_unavailable",
            "the installer needs the delivered key as 64 lowercase hex characters",
        )
    })?;
    let key = EncryptionKey::from_bytes(raw);
    crate::crypto::wipe(&mut raw);
    let text = read_bundle(bundle_path)?;
    let bundle: Bundle = serde_json::from_slice(&text).map_err(|_| bundle_invalid())?;
    let config = SeedConfig {
        dimensions: bundle.dimensions,
        encryption: Encryption::SecretReference(bundle.secret_ref.clone()),
        initialization: bundle.initialization.clone(),
    };
    let bound = aca::seed_key_reference(operation_id).ok();
    if bundle.schema != BUNDLE_SCHEMA
        || bundle.receipt.schema != RECEIPT_SCHEMA
        || bundle.receipt.operation_id != operation_id
        || bound.as_deref() != Some(bundle.secret_ref.as_str())
        || SeedConfig::validate_choices(config.dimensions, &config.encryption).is_err()
        || !is_hex(&config.initialization, 64)
        || config.digest() != bundle.receipt.configuration_digest
    {
        return Err(bundle_invalid());
    }
    let database = BASE64_STANDARD
        .decode(&bundle.database_base64)
        .map_err(|_| bundle_invalid())?;
    if sha256_hex(&database) != bundle.receipt.database_digest
        || inspect(database.clone(), &config, Some(&key)).ok() != Some(bundle.receipt.lineage)
    {
        return Err(bundle_invalid());
    }
    let placement = place_installed(dir, target, &database)?;
    Ok(Installed {
        placement,
        receipt: bundle.receipt,
    })
}

#[cfg(target_os = "linux")]
fn place_installed(dir: &Path, target: &Path, bytes: &[u8]) -> Result<Placement, ApiError> {
    super::sealed::place_sealed(dir, target, bytes)
}

#[cfg(not(target_os = "linux"))]
fn place_installed(_: &Path, _: &Path, _: &[u8]) -> Result<Placement, ApiError> {
    Err(install_unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::tenant_provisioning::seed_tests::private_dir;

    const OP: &str = "0123456789abcdef0123456789abcdef";
    const EMPTY: &[u8] = br#"{"mode":"empty"}"#;

    fn key_hex(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    fn config() -> SeedConfig {
        let reference = aca::seed_key_reference(OP).unwrap();
        SeedConfig::new(3, Encryption::SecretReference(reference), EMPTY).unwrap()
    }

    /// An encrypted seed of `OP` made under key byte 7, as its bundle JSON.
    fn fixture() -> Value {
        let dir = private_dir();
        let config = config();
        let receipt = seed(
            dir.path(),
            OP,
            &config,
            Some(&EncryptionKey::from_bytes([7; 32])),
        )
        .unwrap();
        let database = std::fs::read(dir.path().join(format!("{OP}.vlite"))).unwrap();
        serde_json::to_value(Bundle {
            schema: BUNDLE_SCHEMA.into(),
            receipt,
            dimensions: config.dimensions,
            secret_ref: aca::seed_key_reference(OP).unwrap(),
            initialization: config.initialization.clone(),
            database_base64: BASE64_STANDARD.encode(database),
        })
        .unwrap()
    }

    fn run(bundle: &[u8], operation: &str, key: &str) -> Result<Installed, ApiError> {
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        let result = install(&path, data.path(), &target, operation, key);
        if result.is_err() {
            assert!(!target.exists(), "a refused install writes nothing");
        }
        result
    }

    #[test]
    fn an_empty_encrypted_seed_fits_one_install_secret() {
        let bytes = serde_json::to_vec(&fixture()).unwrap();
        assert!(bytes.len() < MAX_BUNDLE / 4, "{} bytes", bytes.len());
    }

    #[test]
    fn only_this_operations_exact_seed_for_the_delivered_key_is_admitted() {
        let valid = fixture();
        let mut refused: Vec<(Vec<u8>, &str, String, &str)> = vec![
            // Another operation, key or key encoding.
            (
                valid.to_string().into(),
                "fedcba9876543210fedcba9876543210",
                key_hex(7),
                "seed_install_bundle_invalid",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(8),
                "seed_install_bundle_invalid",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(0xab).to_uppercase(),
                "seed_key_unavailable",
            ),
            (
                valid.to_string().into(),
                OP,
                key_hex(7)[..62].into(),
                "seed_key_unavailable",
            ),
            (
                valid.to_string().into(),
                "not-an-operation",
                key_hex(7),
                "operation_request_invalid",
            ),
            // Not JSON, too large.
            (b"{".to_vec(), OP, key_hex(7), "seed_install_bundle_invalid"),
            (
                vec![b' '; MAX_BUNDLE + 1],
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ),
        ];
        let edits: Vec<(&str, Value)> = vec![
            ("schema", json!("vlite.tenant-seed-install-bundle/2")),
            ("dimensions", json!(4)),
            ("secret_ref", json!("other-key-g1@1")),
            ("initialization", json!("0".repeat(64))),
            ("database_base64", json!("not base64")),
            ("extra", json!(1)),
        ];
        for (field, value) in edits {
            let mut bundle = valid.clone();
            bundle[field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        for (field, value) in [
            ("operation_id", json!("fedcba9876543210fedcba9876543210")),
            ("database_digest", json!("0".repeat(64))),
            (
                "lineage",
                json!(valid["receipt"]["lineage"].as_u64().unwrap() ^ 1),
            ),
            ("configuration_digest", json!("0".repeat(64))),
        ] {
            let mut bundle = valid.clone();
            bundle["receipt"][field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        // Bytes that are not the receipt's database.
        let mut database = BASE64_STANDARD
            .decode(valid["database_base64"].as_str().unwrap())
            .unwrap();
        let last = database.len() - 1;
        database[last] ^= 1;
        let mut bundle = valid.clone();
        bundle["database_base64"] = json!(BASE64_STANDARD.encode(&database));
        refused.push((
            bundle.to_string().into(),
            OP,
            key_hex(7),
            "seed_install_bundle_invalid",
        ));
        for (i, (bundle, operation, key, code)) in refused.into_iter().enumerate() {
            let error = run(&bundle, operation, &key).unwrap_err();
            assert_eq!(error.code, code, "case {i}: {}", error.message);
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_verified_bundle_is_never_placed_off_linux() {
        let bundle = fixture().to_string();
        assert_eq!(
            run(bundle.as_bytes(), OP, &key_hex(7)).unwrap_err().code,
            "seed_install_unavailable"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_verified_bundle_is_placed_once_replayed_and_never_overwrites() {
        let valid = fixture();
        let bundle = valid.to_string();
        let source = private_dir();
        let path = source.path().join("bundle.json");
        std::fs::write(&path, &bundle).unwrap();
        let data = private_dir();
        let target = data.path().join("vectors.vlite");
        let first = install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        assert_eq!(first.placement, Placement::Created);
        let database = BASE64_STANDARD
            .decode(valid["database_base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), database);
        assert_eq!(first.receipt.operation_id, OP);
        let again = install(&path, data.path(), &target, OP, &key_hex(7)).unwrap();
        assert_eq!(again.placement, Placement::Matched);

        // Any other existing target is kept and refused.
        let other = private_dir();
        let occupied = other.path().join("vectors.vlite");
        std::fs::write(&occupied, b"foreign").unwrap();
        assert_eq!(
            install(&path, other.path(), &occupied, OP, &key_hex(7))
                .unwrap_err()
                .code,
            "seed_install_conflict"
        );
        assert_eq!(std::fs::read(&occupied).unwrap(), b"foreign");
    }
}
