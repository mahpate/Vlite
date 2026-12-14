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
//! Authority is the control side's, never the installer's: the installer
//! cannot read the operation journal. Before anything is written or sent,
//! key delivery records the install as a fenced journal step ([`authorize`],
//! under the claim that seeded the create) whose request binds the writer
//! and the journaled seed; a bundle exists only for a recorded step and
//! names it ([`Authorization`]). The installer re-derives that binding from
//! the bundle and, before the database, places a create-only claim of the
//! writer's `/data` for exactly this operation, step and bundle
//! ([`claim_path`]): a mount already claimed by anything else is preserved
//! and refused with nothing written. Delivery settles the step only on the
//! writer's bound readback, and readiness requires it settled to exactly the
//! delivered bundle ([`settled`]).
//!
//! This proves no authority by itself: ACA approving the init container
//! (OD-006), the mount being the tenant's isolated share (OD-002), live
//! Secret-volume semantics and a stale ARM actuator (`update_fence_unproven`)
//! stay open; the claim on `/data` is not observed by the control side (no
//! writer endpoint reports it), and readiness still refuses
//! `serving_freshness_unproven`.
use super::*;
use base64::prelude::BASE64_STANDARD;

pub(in crate::server::tenant_provisioning) const BUNDLE_SCHEMA: &str =
    "vlite.tenant-seed-install-bundle/2";
const CLAIM_SCHEMA: &str = "vlite.tenant-seed-install-claim/1";
/// The journal action of an install authorization (one per operation).
const INSTALL: &str = "seed-install";

/// The fenced journal step that authorized an install: the attempt that
/// recorded it, its sequence, and its request digest binding the writer and
/// the journaled seed ([`request_digest`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server::tenant_provisioning) struct Authorization {
    attempt: String,
    step: u64,
    writer: String,
    request_digest: String,
}

/// The install request of `operation_id` for `writer` and `receipt`.
fn request_digest(operation_id: &str, writer: &str, receipt: &SeedReceipt) -> String {
    sha256_hex(
        format!(
            "vlite.seed-install/1\0{operation_id}\0{}\0{:016x}\0{}\0{}",
            writer.to_ascii_lowercase(),
            receipt.lineage,
            receipt.database_digest,
            receipt.configuration_digest,
        )
        .as_bytes(),
    )
}

fn install_action(operation_id: &str, writer: &str, receipt: &SeedReceipt) -> Action {
    Action {
        resource: INSTALL.to_owned(),
        operation: INSTALL.to_owned(),
        request_digest: request_digest(operation_id, writer, receipt),
        destructive: false,
    }
}

/// The step of `journal` recording exactly this install, if any.
fn authorization(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
) -> Option<(Authorization, StepOutcome)> {
    let action = install_action(operation_id, writer, receipt);
    journal.steps.iter().find(|s| s.action == action).map(|s| {
        (
            Authorization {
                attempt: s.attempt.clone(),
                step: s.sequence,
                writer: writer.to_ascii_lowercase(),
                request_digest: action.request_digest.clone(),
            },
            s.outcome.clone(),
        )
    })
}

fn unauthorized() -> ApiError {
    conflict(
        "seed_install_unauthorized",
        "no install of this operation's journaled seed into this writer is recorded under its claim; nothing is sent",
    )
}

/// Records the install of `operation_id`'s published `receipt` into
/// `writer` as a step of its journal under `fence`, before any intent,
/// bundle or ARM request exists. Refused unless `fence` still holds the
/// open operation and its journal records exactly this seed; a replay
/// returns the recorded step's [`Decision`] (never a second step), and a
/// different uncertain step refuses (`prior_action_unknown`).
pub(in crate::server::tenant_provisioning) fn authorize(
    ops: &Operations,
    fence: &Fence,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
) -> Result<Decision, ApiError> {
    ops.holds(operation_id, fence)?;
    if recorded_seed(&ops.journal(operation_id)?) != Some(receipt.seed()) {
        return Err(unauthorized());
    }
    ops.record_fenced(
        operation_id,
        fence,
        &install_action(operation_id, writer, receipt),
    )
}

/// The observation a settled install step records: the bundle delivered.
pub(in crate::server::tenant_provisioning) fn observed(bundle: &[u8]) -> String {
    format!("bundle sha256:{}", sha256_hex(bundle))
}

/// Whether `journal` settled the install of `receipt` into `writer` to
/// exactly `bundle` (as [`observed`]).
pub(in crate::server::tenant_provisioning) fn settled(
    journal: &Journal,
    operation_id: &str,
    writer: &str,
    receipt: &SeedReceipt,
    bundle: &[u8],
) -> bool {
    matches!(
        authorization(journal, operation_id, writer, receipt),
        Some((_, StepOutcome::Settled { observed: o })) if o == observed(bundle)
    )
}

/// The claim [`install`] places beside `target` before the database.
pub(in crate::server::tenant_provisioning) fn claim_path(target: &Path) -> Option<PathBuf> {
    let name = target.file_name()?.to_str()?;
    Some(target.with_file_name(format!("{name}.install-claim.json")))
}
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
    authorization: Authorization,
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
/// encrypted create only, naming the journal step that authorized its
/// install into the published writer ([`authorize`]); without one it is
/// refused `seed_install_unauthorized`. Refused when the seed exceeds
/// [`MAX_BUNDLE`].
pub(in crate::server::tenant_provisioning) fn bundle(
    ops: &Operations,
    handoff: &Handoff,
    operation_id: &str,
) -> Result<Vec<u8>, ApiError> {
    let manifest = published(ops, handoff, operation_id)?;
    let writer = &manifest.destination.writer;
    let (authorization, _) = authorization(
        &ops.journal(operation_id)?,
        operation_id,
        writer,
        &manifest.receipt,
    )
    .ok_or_else(unauthorized)?;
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
        authorization,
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
    let raw_bundle = read_bundle(bundle_path)?;
    let bundle: Bundle = serde_json::from_slice(&raw_bundle).map_err(|_| bundle_invalid())?;
    let config = SeedConfig {
        dimensions: bundle.dimensions,
        encryption: Encryption::SecretReference(bundle.secret_ref.clone()),
        initialization: bundle.initialization.clone(),
    };
    let bound = aca::seed_key_reference(operation_id).ok();
    let authorized = &bundle.authorization;
    if bundle.schema != BUNDLE_SCHEMA
        || !text(&authorized.attempt)
        || authorized.step == 0
        || !text(&authorized.writer)
        || authorized.writer != authorized.writer.to_ascii_lowercase()
        || authorized.request_digest
            != request_digest(operation_id, &authorized.writer, &bundle.receipt)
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
    // Claim `/data` for exactly this authorized bundle before the database.
    // A target without this claim was not placed by an install of this
    // bundle (the claim always precedes it): kept and refused, nothing
    // written. A different claim is kept and refused by the create-only
    // placement, the database untouched.
    let claim_path = claim_path(target).ok_or_else(install_failed)?;
    let claim = serde_json::to_vec(&json!({
        "schema": CLAIM_SCHEMA,
        "operation_id": operation_id,
        "attempt": authorized.attempt,
        "step": authorized.step,
        "writer": authorized.writer,
        "request_digest": authorized.request_digest,
        "bundle_digest": sha256_hex(&raw_bundle),
    }))
    .expect("serializing to memory cannot fail");
    let present = |path: &Path| std::fs::symlink_metadata(path).is_ok();
    if present(target) && !present(&claim_path) {
        return Err(install_conflict());
    }
    place_installed(dir, &claim_path, &claim)?;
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
    const WRITER: &str =
        "/subscriptions/s/resourcegroups/rg/providers/microsoft.app/containerapps/writer";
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
            authorization: Authorization {
                attempt: "admin-seed".into(),
                step: 2,
                writer: WRITER.into(),
                request_digest: request_digest(OP, WRITER, &receipt),
            },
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
            assert!(!claim_path(&target).unwrap().exists(), "nor claims");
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
            ("schema", json!("vlite.tenant-seed-install-bundle/1")),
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
        // An authorization that does not name this very install request.
        for (field, value) in [
            ("request_digest", json!("0".repeat(64))),
            ("writer", json!(WRITER.to_ascii_uppercase())),
            ("writer", json!(format!("{WRITER}2"))),
            ("step", json!(0)),
            ("attempt", json!("")),
            ("extra", json!(1)),
        ] {
            let mut bundle = valid.clone();
            bundle["authorization"][field] = value;
            refused.push((
                bundle.to_string().into(),
                OP,
                key_hex(7),
                "seed_install_bundle_invalid",
            ));
        }
        let mut bundle = valid.clone();
        bundle.as_object_mut().unwrap().remove("authorization");
        refused.push((
            bundle.to_string().into(),
            OP,
            key_hex(7),
            "seed_install_bundle_invalid",
        ));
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

        // The claim names exactly this authorized bundle.
        let claim: Value =
            serde_json::from_slice(&std::fs::read(claim_path(&target).unwrap()).unwrap()).unwrap();
        assert_eq!(claim["operation_id"], OP);
        assert_eq!(claim["step"], valid["authorization"]["step"]);
        assert_eq!(
            claim["request_digest"],
            valid["authorization"]["request_digest"]
        );
        assert_eq!(claim["bundle_digest"], json!(sha256_hex(bundle.as_bytes())));

        // Any other existing target, even exactly these bytes, without this
        // claim is kept and refused, and nothing is claimed.
        for occupant in [b"foreign".to_vec(), database.clone()] {
            let other = private_dir();
            let occupied = other.path().join("vectors.vlite");
            std::fs::write(&occupied, &occupant).unwrap();
            assert_eq!(
                install(&path, other.path(), &occupied, OP, &key_hex(7))
                    .unwrap_err()
                    .code,
                "seed_install_conflict"
            );
            assert_eq!(std::fs::read(&occupied).unwrap(), occupant);
            assert!(!claim_path(&occupied).unwrap().exists());
        }

        // A mount claimed by another authorized step (a stale or other
        // delivery) is kept and refused; the database is never written.
        let mut stale = valid.clone();
        stale["authorization"]["step"] = json!(3);
        let stale_path = source.path().join("stale.json");
        std::fs::write(&stale_path, stale.to_string()).unwrap();
        let claimed = private_dir();
        let claimed_target = claimed.path().join("vectors.vlite");
        install(
            &stale_path,
            claimed.path(),
            &claimed_target,
            OP,
            &key_hex(7),
        )
        .unwrap();
        let held = std::fs::read(claim_path(&claimed_target).unwrap()).unwrap();
        std::fs::remove_file(&claimed_target).unwrap();
        assert_eq!(
            install(&path, claimed.path(), &claimed_target, OP, &key_hex(7))
                .unwrap_err()
                .code,
            "seed_install_conflict"
        );
        assert!(!claimed_target.exists());
        assert_eq!(
            std::fs::read(claim_path(&claimed_target).unwrap()).unwrap(),
            held
        );

        // A crash after this claim, before the database: the replay of the
        // same bundle completes the install.
        let crashed = private_dir();
        let crashed_target = crashed.path().join("vectors.vlite");
        install(&path, crashed.path(), &crashed_target, OP, &key_hex(7)).unwrap();
        std::fs::remove_file(&crashed_target).unwrap();
        let resumed = install(&path, crashed.path(), &crashed_target, OP, &key_hex(7)).unwrap();
        assert_eq!(resumed.placement, Placement::Created);
        assert_eq!(std::fs::read(&crashed_target).unwrap(), database);
    }
}
