//! design-tenant-provisioning ITEM-010: the offline seed engine and its
//! create-only receipt (DD-001, DD-003).
//!
//! [`seed`] creates one operation's database as a single V5 file
//! (graph-enabled) with explicit dimensions, commit timestamps off and the
//! encryption choice the [`SeedConfig`] states, initialized only from the
//! strict empty manifest `{"mode":"empty"}`. After close and sync it hashes
//! the exact file bytes and writes a create-only receipt binding the
//! operation ID, configuration digest, lineage and database digest. A rerun
//! returns the receipt only if it and the bytes still verify; a missing,
//! partial, mismatched or unreadable artifact is preserved and refused
//! (`seed_artifact_unverified`), never overwritten, re-seeded or rekeyed.
//!
//! [`seed_create`] composes this with the operation journal offline: the
//! configuration comes from the create's retained writer profile and the
//! receipt's seed is journaled through `Operations::record_seed`.
//!
//! [`install_create_from`] places a staged, verified, journaled seed at a
//! caller-supplied target path create-only (offline prerequisite only, and
//! available only on Linux and Windows; it proves no mount, receiver
//! identity, key authority, fencing or writer authority, and nothing in
//! production calls it; its `O_TMPFILE` is unsupported on the owned ACA
//! NFS mount).
//!
//! [`install`] is candidate C: key delivery carries the published seed as
//! an operation-bound bundle secret to a product-generated init container
//! that verifies it and places it with the sealed placement before the
//! writer starts. Its launch proves no authority (OD-006 for the init,
//! OD-002 for the mount); readiness still refuses unproven freshness.
//!
//! [`seed_writer`] is the production caller of [`seed_create_from`] and
//! [`publish_create_from`]: the admin `seed-writer` verb stages the create's
//! seed under [`custody`] and publishes it to the seed handoff. Publication
//! is not installation; [`published`] reads it back for key delivery and
//! readiness provenance.
//!
//! Not decided here, so callers must supply them:
//! - the operation-owned staging directory: the caller passes an existing
//!   directory; proving it is the tenant's isolated host/mount is open
//!   (OD-002, isolated host/mount evidence);
//! - qualification of the retained writer profile and execution environment
//!   (OD-006); extracting its seed configuration does not qualify it;
//! - writer delivery: [`custody`] retains an encrypted create's original
//!   in private admin state; `custody::delivery` dispatches it as the
//!   writer's ACA secret once, and readiness requires that delivery's
//!   readback provenance. Neither installs the published seed.
use super::*;
use crate::{CreateOptions, Database, EncryptionKey, FormatVersion, MAX_DIMENSIONS};
use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};

pub(super) mod bootstrap;
#[cfg(test)]
mod bootstrap_tests;
pub(super) mod custody;
pub(super) mod filerest;
pub(super) mod install;
pub(in crate::server) mod no_readers_authorization;
#[cfg(target_os = "linux")]
mod sealed;
pub(super) mod storage;

pub(super) const RECEIPT_SCHEMA: &str = "vlite.tenant-seed-receipt/1";
/// Separates configuration digests from content digests.
const CONFIG_DOMAIN: &[u8] = b"vlite.tenant-seed-config.v1\n";
const MAX_SECRET_REF: usize = 256;

/// The key policy of a new database: a secret reference, never key bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", content = "secret_ref", rename_all = "snake_case")]
pub(super) enum Encryption {
    None,
    SecretReference(String),
}

/// The immutable initial database configuration of one create (DD-001).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SeedConfig {
    dimensions: usize,
    encryption: Encryption,
    /// SHA-256 of the exact retained initialization manifest.
    initialization: String,
}

/// The only initialization manifest accepted: `{"mode":"empty"}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[allow(dead_code)]
    mode: Mode,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Mode {
    Empty,
}

pub(super) fn unsupported(message: &'static str) -> ApiError {
    ApiError::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        "seed_configuration_unsupported",
        message,
    )
}

fn unverified() -> ApiError {
    conflict(
        "seed_artifact_unverified",
        "the operation's seed artifact is missing, partial or does not match its receipt; it is preserved and automatic recovery is refused",
    )
}

fn staging_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_staging_unavailable",
        "the seed staging directory could not be read",
    )
}

fn failed() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_failed",
        "the seed could not be written; any partial artifact is preserved and refused on retry",
    )
}

impl SeedConfig {
    /// Builds the pinned configuration from the verified retained create
    /// inputs; this performs no seeding or secret resolution.
    pub(super) fn from_loaded(loaded: &Loaded) -> Result<Self, ApiError> {
        aca::seed_config(loaded)
    }

    /// Refuses any unsupported choice before a side effect.
    pub(super) fn new(
        dimensions: usize,
        encryption: Encryption,
        manifest: &[u8],
    ) -> Result<Self, ApiError> {
        Self::validate_choices(dimensions, &encryption)?;
        if serde_json::from_slice::<Manifest>(manifest).is_err() {
            return Err(unsupported(
                "only the initialization manifest {\"mode\":\"empty\"} is supported",
            ));
        }
        Ok(Self {
            dimensions,
            encryption,
            initialization: sha256_hex(manifest),
        })
    }

    pub(super) fn validate_choices(
        dimensions: usize,
        encryption: &Encryption,
    ) -> Result<(), ApiError> {
        if !(1..=MAX_DIMENSIONS).contains(&dimensions) {
            return Err(unsupported("seed dimensions are unsupported"));
        }
        if let Encryption::SecretReference(reference) = encryption
            && (reference.is_empty()
                || reference.len() > MAX_SECRET_REF
                || reference
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control()))
        {
            return Err(unsupported("seed encryption secret reference is invalid"));
        }
        Ok(())
    }

    fn encrypted(&self) -> bool {
        self.encryption != Encryption::None
    }

    /// SHA-256 over every pinned choice, including the fixed ones, so a
    /// later default can never change what an existing receipt means.
    pub(super) fn digest(&self) -> String {
        #[derive(Serialize)]
        struct Canonical<'a> {
            storage: &'static str,
            format: &'static str,
            graph: bool,
            commit_timestamps: bool,
            dimensions: usize,
            encryption: &'a Encryption,
            initialization: &'a str,
        }
        let mut bytes = CONFIG_DOMAIN.to_vec();
        serde_json::to_writer(
            &mut bytes,
            &Canonical {
                storage: "single_file",
                format: "v5",
                graph: true,
                commit_timestamps: false,
                dimensions: self.dimensions,
                encryption: &self.encryption,
                initialization: &self.initialization,
            },
        )
        .expect("serializing to memory cannot fail");
        sha256_hex(&bytes)
    }
}

/// The create-only receipt of one seeded database (DD-003).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SeedReceipt {
    pub(super) schema: String,
    pub(super) operation_id: String,
    pub(super) configuration_digest: String,
    pub(super) lineage: u64,
    /// SHA-256 of the exact database bytes after close and sync.
    pub(super) database_digest: String,
}

impl SeedReceipt {
    /// What `Operations::record_seed` journals.
    pub(super) fn seed(&self) -> Seed {
        Seed {
            lineage: self.lineage,
            digest: self.database_digest.clone(),
        }
    }
}

/// The operation's database and receipt paths inside `dir`.
fn paths(dir: &Path, operation_id: &str) -> Result<(PathBuf, PathBuf), ApiError> {
    if !is_hex(operation_id, 32) {
        return Err(invalid("operation ID is invalid"));
    }
    Ok((
        dir.join(format!("{operation_id}.vlite")),
        dir.join(format!("{operation_id}.seed-receipt.json")),
    ))
}

/// The key must be present exactly when the configuration references one.
fn check_key<'a>(
    config: &SeedConfig,
    key: Option<&'a EncryptionKey>,
) -> Result<Option<&'a EncryptionKey>, ApiError> {
    match (config.encrypted(), key) {
        (true, None) => Err(conflict(
            "seed_key_unavailable",
            "the seed configuration references an encryption key that was not supplied",
        )),
        (false, Some(_)) => Err(unsupported(
            "an encryption key was supplied for an unencrypted seed configuration",
        )),
        _ => Ok(key),
    }
}

/// Whether `path` exists (as anything; a link is never followed).
fn present(path: &Path) -> Result<bool, ApiError> {
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(staging_unavailable()),
    }
}

/// The bytes of a regular file; anything else is unverified.
fn read_regular(path: &Path) -> Result<Vec<u8>, ApiError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {
            std::fs::read(path).map_err(|_| staging_unavailable())
        }
        Ok(_) => Err(unverified()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(unverified()),
        Err(_) => Err(staging_unavailable()),
    }
}

/// [`read_regular`] of at most `max` bytes: `None` if larger, refused by
/// size before any read and capped during it.
fn read_regular_within(path: &Path, max: u64) -> Result<Option<Vec<u8>>, ApiError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {
            if meta.len() > max {
                return Ok(None);
            }
            std::fs::File::open(path)
                .and_then(|file| read_capped(file, max))
                .map_err(|_| staging_unavailable())
        }
        Ok(_) => Err(unverified()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(unverified()),
        Err(_) => Err(staging_unavailable()),
    }
}

/// Reads at most `max` bytes from `reader`: `None` if it holds more. Only
/// `max + 1` bytes are ever read, so a source that grows (or never ends)
/// after any size check cannot exceed the bound.
pub(super) fn read_capped(reader: impl Read, max: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

/// Opens the exact bytes, checks every pinned property and returns the
/// lineage.
fn inspect(
    bytes: Vec<u8>,
    config: &SeedConfig,
    key: Option<&EncryptionKey>,
) -> Result<u64, ApiError> {
    let db = Database::open_from_bytes(bytes, key).map_err(|_| unverified())?;
    match db.lineage() {
        Some(lineage)
            if lineage != 0
                && db.format_version() == 5
                && db.dimensions() == config.dimensions
                && !db.has_commit_timestamps()
                && db.is_encrypted() == config.encrypted()
                && db.is_empty() =>
        {
            Ok(lineage)
        }
        _ => Err(unverified()),
    }
}

fn sync_directory(dir: &Path) -> Result<(), ApiError> {
    super::super::cloud_recovery::sync_directory(dir).map_err(|_| failed())
}

/// Seeds the operation's database in `dir`, or returns its existing
/// receipt if that and the bytes verify. See the module documentation.
pub(super) fn seed(
    dir: &Path,
    operation_id: &str,
    config: &SeedConfig,
    key: Option<&EncryptionKey>,
) -> Result<SeedReceipt, ApiError> {
    let (database, receipt_path) = paths(dir, operation_id)?;
    let key = check_key(config, key)?;
    if !std::fs::metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return Err(staging_unavailable());
    }
    if present(&database)? || present(&receipt_path)? {
        return verify(dir, operation_id, config, key);
    }
    let options = CreateOptions {
        format: Some(FormatVersion::V5),
        encryption: key.cloned(),
        commit_timestamps: false,
    };
    // `create_new`: an existing file (a racing attempt) is never replaced.
    let db = match Database::create_with_options(&database, config.dimensions, options) {
        Ok(db) => db,
        Err(_) if present(&database)? => return verify(dir, operation_id, config, key),
        Err(_) => return Err(failed()),
    };
    drop(db);
    let bytes = (|| {
        // Write access only so Windows can flush; nothing is written.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&database)?
            .sync_all()?;
        std::fs::read(&database)
    })()
    .map_err(|_| failed())?;
    let database_digest = sha256_hex(&bytes);
    let lineage = inspect(bytes, config, key)?;
    sync_directory(dir)?;

    let receipt = SeedReceipt {
        schema: RECEIPT_SCHEMA.to_owned(),
        operation_id: operation_id.to_owned(),
        configuration_digest: config.digest(),
        lineage,
        database_digest,
    };
    if !create_receipt(dir, &receipt_path, &receipt)? {
        return verify(dir, operation_id, config, key);
    }
    Ok(receipt)
}

/// Writes `receipt` create-only and durably. `Ok(false)`: one already
/// exists and is left untouched for the caller to verify.
fn create_receipt(dir: &Path, path: &Path, receipt: &SeedReceipt) -> Result<bool, ApiError> {
    let mut body = serde_json::to_vec(receipt).expect("serializing to memory cannot fail");
    body.push(b'\n');
    let mut file = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(_) => return Err(failed()),
    };
    // A torn write leaves a receipt that no longer parses: refused, kept.
    file.write_all(&body)
        .and_then(|()| file.sync_all())
        .map_err(|_| failed())?;
    drop(file);
    sync_directory(dir)?;
    Ok(true)
}

/// Verifies the operation's receipt and exact database bytes without
/// writing anything; every inconsistency is `seed_artifact_unverified`.
pub(super) fn verify(
    dir: &Path,
    operation_id: &str,
    config: &SeedConfig,
    key: Option<&EncryptionKey>,
) -> Result<SeedReceipt, ApiError> {
    verified(dir, operation_id, config, key, None).map(|(receipt, _)| receipt)
}

/// [`verify`], also returning the exact verified database bytes. With a
/// `bound` (the handoff's), each file larger than it is refused before it
/// is read whole, and its read is capped: an oversized receipt is
/// unverified, an oversized database is the bound's error.
fn verified(
    dir: &Path,
    operation_id: &str,
    config: &SeedConfig,
    key: Option<&EncryptionKey>,
    bound: Option<(u64, fn() -> ApiError)>,
) -> Result<(SeedReceipt, Vec<u8>), ApiError> {
    let (database, receipt_path) = paths(dir, operation_id)?;
    let key = check_key(config, key)?;
    let read = |path: &Path, too_large: fn() -> ApiError| match bound {
        None => read_regular(path),
        Some((max, _)) => read_regular_within(path, max)?.ok_or_else(too_large),
    };
    let receipt: SeedReceipt =
        serde_json::from_slice(&read(&receipt_path, unverified)?).map_err(|_| unverified())?;
    if receipt.schema != RECEIPT_SCHEMA
        || receipt.operation_id != operation_id
        || receipt.configuration_digest != config.digest()
        || receipt.lineage == 0
        || !is_hex(&receipt.database_digest, 64)
    {
        return Err(unverified());
    }
    let database_too_large = match bound {
        Some((_, too_large)) => too_large,
        None => unverified,
    };
    let bytes = read(&database, database_too_large)?;
    if sha256_hex(&bytes) != receipt.database_digest
        || inspect(bytes.clone(), config, key)? != receipt.lineage
    {
        return Err(unverified());
    }
    Ok((receipt, bytes))
}

/// Offline composition: seeds create `operation_id`, claimed under `fence`,
/// from its retained writer profile's seed configuration and journals the
/// receipt's seed through [`Operations::record_seed`]. Ownership and the
/// configuration are checked before any file is created: a fence
/// superseded by a later claim, even one by the same attempt name, is
/// refused `actuator_fence_stale` here and in every composition below. Once the journal
/// holds a seed step (settled or of unknown outcome), only its own verified
/// artifact is accepted: nothing is seeded again. A crash after the receipt
/// is durable is journaled on rerun; one before it leaves a database
/// without a receipt, which stays refused (DD-003). `dir` and `key` are
/// still caller-supplied; see the module documentation.
pub(super) fn seed_create(
    ops: &Operations,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    key: Option<&EncryptionKey>,
) -> Result<SeedReceipt, ApiError> {
    let config = SeedConfig::from_loaded(&ops.load(operation_id)?)?;
    let journal = ops.journal(operation_id)?;
    if journal.closed {
        return Err(ended());
    }
    owned(&journal, &fence.attempt, Some(fence.epoch))?;
    let journaled = journal
        .steps
        .iter()
        .find(|step| step.action.resource == SEED)
        .map(|step| step.action.request_digest.as_str());
    let receipt = match journaled {
        Some(digest) => {
            let receipt = verify(dir, operation_id, &config, key)?;
            if receipt.database_digest != digest
                || recorded_seed(&journal).is_some_and(|seed| seed != receipt.seed())
            {
                return Err(unverified());
            }
            receipt
        }
        None => seed(dir, operation_id, &config, key)?,
    };
    ops.record_seed(operation_id, fence, &receipt.seed())?;
    Ok(receipt)
}

/// A key resolved by a [`SeedKeySource`] and the exact secret version it
/// claims to be. `EncryptionKey` redacts itself and wipes on drop.
#[derive(Debug)]
pub(super) struct ResolvedSeedKey {
    pub(super) secret_version: String,
    pub(super) key: EncryptionKey,
}

/// The explicit source of a seed's encryption key: asked for exactly one
/// retained secret version, it returns that version's key, `Ok(None)` if
/// it has none, or an error. No implementation here qualifies a production
/// key provider or proves the key is the referenced version's.
pub(super) trait SeedKeySource {
    fn resolve(&self, secret_version: &str) -> Result<Option<ResolvedSeedKey>, ApiError>;
}

fn key_unavailable(status: StatusCode, message: &'static str) -> ApiError {
    ApiError::new(status, "seed_key_unavailable", message)
}

/// [`seed_create`] with its key taken from `source` instead of a raw
/// caller key. The secret version is the one the retained create's seed
/// configuration references (and its intent retains exactly once). The
/// retained configuration, `fence`'s claim of the open operation and its
/// uncancelled, unreceipted reservation of an unrouted tenant are checked
/// before `source` is asked (`operation_not_provisionable` otherwise, even
/// to replay an existing seed); an unencrypted configuration never asks
/// it. An absent key, a key for any other version, or a source error is
/// `seed_key_unavailable` before any file or journal effect (the source's
/// own error is not passed through). The claim and reservation are checked
/// again after it answers, so a cancellation it was overtaken by seeds
/// nothing. The resolved key then goes to the unchanged [`seed_create`],
/// which re-checks the claim and keeps every replay, receipt and
/// unknown-outcome rule: a key that does not open an existing artifact is
/// `seed_artifact_unverified` and the artifact is preserved. After a
/// successful seed, admission is checked again. If it cannot be confirmed,
/// `seed_create_indeterminate` is returned and artifacts are preserved.
/// These checks and the seed's effects are not atomic; later steps must
/// still gate activation. `dir` is still caller-supplied.
pub(super) fn seed_create_from(
    ops: &Operations,
    objects: &Objects,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    source: &dyn SeedKeySource,
) -> Result<SeedReceipt, ApiError> {
    let loaded = ops.load(operation_id)?;
    let config = SeedConfig::from_loaded(&loaded)?;
    let admitted = || {
        let journal = ops.journal(operation_id)?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))?;
        let (snapshot, _) = objects.read()?;
        if !matches!(
            holds(&snapshot, &loaded.intent),
            Some(Slot::Reserved {
                cancellation_requested: false,
                receipt: None,
                ..
            })
        ) || snapshot.record_for(&loaded.intent.tenant_id).is_some()
        {
            return Err(conflict(
                "operation_not_provisionable",
                "the operation does not hold an uncancelled reservation of an unrouted tenant",
            ));
        }
        Ok(journal)
    };
    admitted()?;
    let resolved = resolve_key(&config, source)?;
    admitted()?;
    let receipt = seed_create(ops, operation_id, fence, dir, resolved.as_ref())?;
    match admitted() {
        Ok(journal) if recorded_seed(&journal) == Some(receipt.seed()) => Ok(receipt),
        _ => Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "seed_create_indeterminate",
            "seed creation completed but its admission or journal could not be confirmed; preserve artifacts and reconcile",
        )),
    }
}

/// The key `source` resolves for `config`'s retained secret version, or
/// none (without asking) when `config` is unencrypted. An absent key, a key
/// for any other version, or a source error is `seed_key_unavailable`; the
/// source's own error is not passed through.
fn resolve_key(
    config: &SeedConfig,
    source: &dyn SeedKeySource,
) -> Result<Option<EncryptionKey>, ApiError> {
    let Encryption::SecretReference(version) = &config.encryption else {
        return Ok(None);
    };
    match source.resolve(version) {
        Ok(Some(resolved)) if resolved.secret_version == *version => Ok(Some(resolved.key)),
        Ok(Some(_)) => Err(key_unavailable(
            StatusCode::CONFLICT,
            "the seed key source returned a key for another secret version",
        )),
        Ok(None) => Err(key_unavailable(
            StatusCode::CONFLICT,
            "the seed key source has no key for the retained secret version",
        )),
        Err(_) => Err(key_unavailable(
            StatusCode::SERVICE_UNAVAILABLE,
            "the seed key source could not resolve the retained secret version",
        )),
    }
}

/// Where a journal-gated helper takes the seed's key from: the caller, or
/// a [`SeedKeySource`] asked only once every prerequisite holds.
enum KeyFrom<'a> {
    Supplied(Option<&'a EncryptionKey>),
    Source(&'a dyn SeedKeySource),
}

/// Journal-gated staging: publishes create `operation_id`'s seed in `dir`
/// through `handoff` for `destination`, only while `fence` holds the
/// open operation's claim, it holds an uncancelled reservation of an
/// unrouted tenant, and the local artifact is exactly the journaled seed.
/// The configuration and destination come from the accepted record: the
/// caller's `destination` must name the writer and storage it configures
/// (see [`configured`]), and the manifest keeps the record's exact spelling.
/// The bytes verified against the journal are the bytes staged. Everything
/// is checked (the artifact with the handoff's bound) before any object is
/// written,
/// and checked again afterwards: if the claim, reservation or journal can
/// no longer be confirmed, the immutable objects already staged are kept
/// and the outcome is [`handoff_indeterminate`], never success. Staging
/// journals nothing and is not installation or writer readiness; `dir`,
/// `key` and `destination` are still caller-supplied.
#[allow(clippy::too_many_arguments)]
pub(super) fn publish_create(
    ops: &Operations,
    objects: &Objects,
    handoff: &Handoff,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    key: Option<&EncryptionKey>,
    destination: &Destination,
) -> Result<HandoffManifest, ApiError> {
    publish(
        ops,
        objects,
        handoff,
        operation_id,
        fence,
        dir,
        KeyFrom::Supplied(key),
        destination,
    )
}

/// [`publish_create`] with its key taken from `source` (see
/// [`seed_create_from`]). `source` is asked only after the claim,
/// reservation, journaled seed, configuration and destination are checked,
/// never for an unencrypted configuration, and they are all checked again
/// after it answers, before the artifact is read or anything is staged. A
/// source refusal is `seed_key_unavailable` and stages nothing; another
/// key does not open the artifact (`seed_artifact_unverified`).
#[allow(clippy::too_many_arguments)]
pub(super) fn publish_create_from(
    ops: &Operations,
    objects: &Objects,
    handoff: &Handoff,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    source: &dyn SeedKeySource,
    destination: &Destination,
) -> Result<HandoffManifest, ApiError> {
    publish(
        ops,
        objects,
        handoff,
        operation_id,
        fence,
        dir,
        KeyFrom::Source(source),
        destination,
    )
}

/// The production seed caller: seeds create `operation_id` in `dir` with
/// its key from `source` ([`seed_create_from`]) and publishes it through
/// `handoff` ([`publish_create_from`]) to the one writer and storage the
/// accepted profile configures. An unconfigured destination is refused
/// before `source` is asked or any file is created. Every admission, replay
/// and unknown-outcome rule is the composed functions' own. Publishing is
/// not installation into the writer's mount (OD-002) or writer readiness.
pub(super) fn seed_writer(
    ops: &Operations,
    objects: &Objects,
    handoff: &Handoff,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    source: &dyn SeedKeySource,
) -> Result<HandoffManifest, ApiError> {
    let loaded = ops.load(operation_id)?;
    let profile = aca::Profile::resolve(&loaded)?;
    let destination = configured_destination(&profile)?;
    storage::verify(ops, &profile, &loaded.intent)?;
    seed_create_from(ops, objects, operation_id, fence, dir, source)?;
    publish_create_from(
        ops,
        objects,
        handoff,
        operation_id,
        fence,
        dir,
        source,
        &destination,
    )
}

/// The handoff manifest published for create `operation_id`, once it is
/// well formed, binds the accepted configuration and configured
/// destination, holds exactly the journaled seed, and its database object
/// is exactly the receipt's bytes. No journaled seed, or no manifest, is
/// [`handoff_unpublished`]; nothing is written.
pub(super) fn published(
    ops: &Operations,
    handoff: &Handoff,
    operation_id: &str,
) -> Result<HandoffManifest, ApiError> {
    published_database(ops, handoff, operation_id).map(|(manifest, _)| manifest)
}

fn published_database(
    ops: &Operations,
    handoff: &Handoff,
    operation_id: &str,
) -> Result<(HandoffManifest, Vec<u8>), ApiError> {
    let loaded = ops.load(operation_id)?;
    let config = SeedConfig::from_loaded(&loaded)?;
    let destination = configured_destination(&aca::Profile::resolve(&loaded)?)?;
    let seed = recorded_seed(&ops.journal(operation_id)?).ok_or_else(handoff_unpublished)?;
    let manifest = handoff.bound(operation_id, &config, &destination, Some(&seed))?;
    let database = handoff.database(&manifest)?;
    if database.len() as u64 != manifest.database_size
        || sha256_hex(&database) != manifest.receipt.database_digest
    {
        return Err(handoff_unverified());
    }
    Ok((manifest, database))
}

#[allow(clippy::too_many_arguments)]
fn publish(
    ops: &Operations,
    objects: &Objects,
    handoff: &Handoff,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    key: KeyFrom<'_>,
    destination: &Destination,
) -> Result<HandoffManifest, ApiError> {
    let loaded = ops.load(operation_id)?;
    let profile = aca::Profile::resolve(&loaded)?;
    let admitted = || {
        storage::verify(ops, &profile, &loaded.intent)?;
        let journal = ops.journal(operation_id)?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))?;
        Ok(candidate_seed(ops, objects, &loaded.intent)?.0)
    };
    let recorded = admitted()?;
    let config = SeedConfig::from_loaded(&loaded)?;
    let destination = configured(&profile, destination)?;
    let resolved;
    let key = match key {
        KeyFrom::Supplied(key) => key,
        KeyFrom::Source(source) => {
            resolved = resolve_key(&config, source)?;
            if admitted()? != recorded {
                return Err(unverified());
            }
            resolved.as_ref()
        }
    };
    let (receipt, bytes) = verified(
        dir,
        operation_id,
        &config,
        key,
        Some((MAX_BYTES, unverified)),
    )?;
    if receipt.seed() != recorded {
        return Err(unverified());
    }
    // The exact verified bytes are staged; `dir` is not read again.
    storage::verify(ops, &profile, &loaded.intent)?;
    let manifest = handoff.stage(operation_id, &config, receipt.clone(), bytes, &destination)?;
    match admitted() {
        Ok(seed) if seed == recorded && manifest.receipt == receipt => Ok(manifest),
        _ => Err(handoff_indeterminate()),
    }
}

/// Rebuilds the lost local receipt of create `operation_id`'s journaled
/// seed in `dir`, only while `fence` holds the open operation's claim
/// and an uncancelled reservation of an unrouted tenant, the journal holds
/// exactly one seed step and it is settled, and the operation's regular
/// database file (within the handoff's bound) still has exactly the
/// journaled digest and, opened with `key`, the journaled lineage and the
/// retained profile's configuration. Every receipt field comes from the
/// journal and the retained profile, so the rebuilt receipt is the one
/// [`seed`] wrote. Database bytes are never written, restored or created;
/// a receipt already present is verified, never replaced. Neither of these
/// is ever receipted here: an unjournaled seed (a `seed_create` crash
/// before its receipt), whose local database is no evidence and which the
/// existing safe retry reseeds only in fresh staging (DD-003); nor a seed
/// step of unknown outcome, which stays refused pending journal
/// reconciliation (fresh staging or reseeding does not reconcile it). The
/// claim is checked again afterwards: if it can no longer be confirmed,
/// the receipt (bound to the journal) is kept and the error returned,
/// never success. This journals nothing; `dir` and `key` are still
/// caller-supplied.
pub(super) fn recover_receipt(
    ops: &Operations,
    objects: &Objects,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    key: Option<&EncryptionKey>,
) -> Result<SeedReceipt, ApiError> {
    recover(
        ops,
        objects,
        operation_id,
        fence,
        dir,
        KeyFrom::Supplied(key),
    )
}

/// [`recover_receipt`] with its key taken from `source` (see
/// [`seed_create_from`]). `source` is asked only after the claim,
/// reservation, single settled seed step and configuration are checked,
/// never for an unencrypted configuration, and they are all checked again
/// after it answers, before the database is read or a receipt written. A
/// source refusal is `seed_key_unavailable` and writes nothing; another
/// key does not open the database (`seed_artifact_unverified`). Unjournaled
/// and unknown-outcome seeds stay refused exactly as in [`recover_receipt`].
pub(super) fn recover_receipt_from(
    ops: &Operations,
    objects: &Objects,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    source: &dyn SeedKeySource,
) -> Result<SeedReceipt, ApiError> {
    recover(
        ops,
        objects,
        operation_id,
        fence,
        dir,
        KeyFrom::Source(source),
    )
}

fn recover(
    ops: &Operations,
    objects: &Objects,
    operation_id: &str,
    fence: &Fence,
    dir: &Path,
    key: KeyFrom<'_>,
) -> Result<SeedReceipt, ApiError> {
    let loaded = ops.load(operation_id)?;
    let admitted = || {
        let journal = ops.journal(operation_id)?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))?;
        let seed = candidate_seed(ops, objects, &loaded.intent)?.0;
        let mut steps = journal
            .steps
            .iter()
            .filter(|step| step.action.resource == SEED);
        match (steps.next(), steps.next()) {
            (Some(step), None)
                if step.action == seed_action(&seed.digest)
                    && step.outcome
                        == (StepOutcome::Settled {
                            observed: seed_observed(&seed),
                        }) =>
            {
                Ok(seed)
            }
            _ => Err(unverified()),
        }
    };
    let recorded = admitted()?;
    let config = SeedConfig::from_loaded(&loaded)?;
    let resolved;
    let key = match key {
        KeyFrom::Supplied(key) => key,
        KeyFrom::Source(source) => {
            resolved = resolve_key(&config, source)?;
            if admitted()? != recorded {
                return Err(unverified());
            }
            resolved.as_ref()
        }
    };
    let key = check_key(&config, key)?;
    let (database, receipt_path) = paths(dir, operation_id)?;
    if !present(&receipt_path)? {
        let bytes = match std::fs::symlink_metadata(&database) {
            Ok(meta) if meta.file_type().is_file() && meta.len() <= MAX_BYTES => {
                // Write access only so Windows can flush; nothing is written.
                let read = || {
                    let file = std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&database)?;
                    let bytes = read_capped(&file, MAX_BYTES)?;
                    file.sync_all()?;
                    Ok::<_, std::io::Error>(bytes)
                };
                read()
                    .map_err(|_| staging_unavailable())?
                    .ok_or_else(unverified)?
            }
            Ok(_) => return Err(unverified()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(unverified());
            }
            Err(_) => return Err(staging_unavailable()),
        };
        if sha256_hex(&bytes) != recorded.digest
            || inspect(bytes, &config, key)? != recorded.lineage
        {
            return Err(unverified());
        }
        sync_directory(dir)?;
        let receipt = SeedReceipt {
            schema: RECEIPT_SCHEMA.to_owned(),
            operation_id: operation_id.to_owned(),
            configuration_digest: config.digest(),
            lineage: recorded.lineage,
            database_digest: recorded.digest.clone(),
        };
        // An existing receipt (a racing attempt) is verified below.
        create_receipt(dir, &receipt_path, &receipt)?;
    }
    let (receipt, _) = verified(
        dir,
        operation_id,
        &config,
        key,
        Some((MAX_BYTES, unverified)),
    )?;
    if receipt.seed() != recorded {
        return Err(unverified());
    }
    match admitted()? {
        seed if seed == recorded => Ok(receipt),
        _ => Err(unverified()),
    }
}

/// Downloads create `operation_id`'s published handoff into `staging`
/// through [`Handoff::download`]'s own body, with the configuration
/// and destination from the accepted record and the key from `source`
/// (see [`seed_create_from`]). Only while `fence` holds the open
/// operation's claim and an uncancelled reservation of an unrouted tenant
/// whose journal records a settled seed, and only when the published
/// manifest binds that configuration, names that destination and holds
/// exactly that journaled seed (otherwise `seed_handoff_conflict`; none
/// is `seed_handoff_unpublished`). The caller's `destination` must name
/// the configured one (see [`configured`]). `source` is asked only after
/// all of that, never for an unencrypted configuration; a source refusal
/// is `seed_key_unavailable`. The claim is checked again after it answers,
/// and the complete manifest binding again on the very manifest read the
/// download consumes, both before any local file is created: a manifest
/// replaced meanwhile writes nothing locally. After the download the claim
/// is checked once more: if it can no longer be confirmed, the verified
/// local artifact is kept and the error returned, never success.
/// Download's replay, bounded reads, exact verification and receiptless
/// completion from published evidence are unchanged; it never adopts a
/// local seed it did not fetch. The store is not qualified immutable.
/// `staging` is the caller's: the claimant proves no receiver identity,
/// mount, ACL or isolation (OD-002), and this installs nothing and
/// journals nothing.
#[allow(clippy::too_many_arguments)]
pub(super) fn download_create_from(
    ops: &Operations,
    objects: &Objects,
    handoff: &Handoff,
    operation_id: &str,
    fence: &Fence,
    staging: &Path,
    source: &dyn SeedKeySource,
    destination: &Destination,
) -> Result<SeedReceipt, ApiError> {
    let loaded = ops.load(operation_id)?;
    let admitted = || {
        let journal = ops.journal(operation_id)?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))?;
        Ok(candidate_seed(ops, objects, &loaded.intent)?.0)
    };
    let recorded = admitted()?;
    let config = SeedConfig::from_loaded(&loaded)?;
    let destination = configured(&aca::Profile::resolve(&loaded)?, destination)?;
    // The complete binding is checked before the source is asked, and
    // again on the manifest read the download consumes, before any local
    // file is created: the store is not qualified immutable.
    handoff.bound(operation_id, &config, &destination, Some(&recorded))?;
    let key = resolve_key(&config, source)?;
    if admitted()? != recorded {
        return Err(unverified());
    }
    let receipt = handoff.fetch(
        operation_id,
        &config,
        key.as_ref(),
        &destination,
        staging,
        Some(&recorded),
    )?;
    if receipt.seed() != recorded {
        return Err(unverified());
    }
    match admitted()? {
        seed if seed == recorded => Ok(receipt),
        _ => Err(unverified()),
    }
}

/// The destination the accepted create configures, in its retained exact
/// spelling, once `requested` names it (ARM IDs compare ASCII
/// case-insensitively). The retained profile must match the accepted
/// inventory and declare exactly one non-singleton writer app and one
/// environment storage, the storage in the writer's declared environment.
/// For a generated installer, the writer's data mount must also resolve
/// unambiguously to that storage. This checks configuration only, not the
/// platform's actual binding or the writer's isolated mount (OD-002).
fn configured(profile: &aca::Profile, requested: &Destination) -> Result<Destination, ApiError> {
    let destination = configured_destination(profile)?;
    if !requested.writer.eq_ignore_ascii_case(&destination.writer)
        || !requested.storage.eq_ignore_ascii_case(&destination.storage)
    {
        return Err(conflict(
            "seed_destination_mismatch",
            "the seed destination is not the writer and storage the accepted create configures",
        ));
    }
    Ok(destination)
}

pub(super) fn configured_destination(profile: &aca::Profile) -> Result<Destination, ApiError> {
    use super::resource_id::{Type, parse, singleton};
    let bodies = profile.bodies();
    let unconfigured = || {
        conflict(
            "seed_destination_unconfigured",
            "the accepted create does not configure exactly one writer app and its environment storage",
        )
    };
    let only = |wanted: Type| {
        let mut found = bodies
            .keys()
            .filter(|id| parse(id).is_some_and(|(kind, name)| kind == wanted && !singleton(name)));
        match (found.next(), found.next()) {
            (Some(id), None) => Ok(id.as_str()),
            _ => Err(unconfigured()),
        }
    };
    let (writer, storage) = (only(Type::ContainerApp)?, only(Type::Storage)?);
    let environment = bodies[writer]
        .pointer("/properties/environmentId")
        .and_then(Value::as_str);
    let storage_environment = storage
        .to_ascii_lowercase()
        .rfind("/storages/")
        .map(|at| &storage[..at]);
    match (environment, storage_environment) {
        (Some(declared), Some(holder)) if declared.eq_ignore_ascii_case(holder) => {}
        _ => return Err(unconfigured()),
    }
    if aca::seed_install_operation(&bodies[writer]).is_some()
        && !installer_storage_binding(&bodies[writer], &bodies[storage], storage)
    {
        return Err(unconfigured());
    }
    Destination::new(writer, storage)
}

pub(super) fn check_installer_storage(
    profile: &aca::Profile,
    writer: &str,
    read: impl FnOnce(&str) -> Result<Option<Value>, String>,
) -> Result<(), ApiError> {
    // Profile validation permits NFS only on a generated installer with one
    // Verified storage child. The destination check also binds its /data mount.
    let bodies = profile.bodies();
    let nfs_path = "/properties/nfsAzureFile";
    if !bodies.values().any(|body| body.pointer(nfs_path).is_some()) {
        return Ok(());
    }

    let mismatch = || {
        conflict(
            "seed_destination_mismatch",
            "the installer storage observation does not match the accepted create",
        )
    };
    let destination = configured_destination(profile)?;
    if !writer.eq_ignore_ascii_case(&destination.writer) {
        return Err(mismatch());
    }
    let approved = bodies[&destination.storage]
        .pointer(nfs_path)
        .ok_or_else(mismatch)?;
    let (_, name) = resource_id::parse(&destination.storage).ok_or_else(mismatch)?;
    let live = read(&destination.storage)
        .map_err(|_| mismatch())?
        .ok_or_else(mismatch)?;
    let get = |path: &[&str]| aca::at(&live, path).map_err(|_| mismatch());
    for (field, expected) in [
        ("id", destination.storage.as_str()),
        ("name", name),
        ("type", "Microsoft.App/managedEnvironments/storages"),
    ] {
        if !get(&[field])?
            .and_then(Value::as_str)
            .is_some_and(|value| value.eq_ignore_ascii_case(expected))
        {
            return Err(mismatch());
        }
    }
    if get(&["properties", "nfsAzureFile"])? != Some(approved)
        || get(&["properties", "azureFile"])?.is_some()
    {
        return Err(mismatch());
    }
    for path in [
        &["properties", "provisioningState"][..],
        &["provisioningState"][..],
    ] {
        if get(path)?.is_some_and(|state| state.as_str() != Some("Succeeded")) {
            return Err(mismatch());
        }
    }
    match get(&["tags"])? {
        None | Some(Value::Null) => {}
        Some(Value::Object(tags))
            if !tags
                .keys()
                .any(|key| key.eq_ignore_ascii_case(aca::OWNER_TAG)) => {}
        _ => return Err(mismatch()),
    }
    Ok(())
}

fn installer_storage_binding(app: &Value, storage: &Value, storage_id: &str) -> bool {
    // ARM can interpret another-case spellings of a field; never choose one
    // spelling while leaving another to the platform.
    fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
        let mut fields = value
            .as_object()?
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case(key));
        match (fields.next(), fields.next()) {
            (Some((name, value)), None) if name == key => Some(value),
            _ => None,
        }
    }
    fn has_field(value: &Value, key: &str) -> bool {
        value
            .as_object()
            .is_some_and(|map| map.keys().any(|name| name.eq_ignore_ascii_case(key)))
    }
    fn binding(app: &Value, storage: &Value, storage_id: &str) -> Option<()> {
        let properties = field(app, "properties")?;
        field(properties, "environmentId")?.as_str()?;
        let template = field(properties, "template")?;
        let [main] = field(template, "containers")?.as_array()?.as_slice() else {
            return None;
        };
        let mounts = field(main, "volumeMounts")?.as_array()?;
        let mut data = None;
        for mount in mounts {
            let path = field(mount, "mountPath")?.as_str()?;
            if path == "/data" {
                if data.replace(mount).is_some() {
                    return None;
                }
            } else if path.starts_with("/data/") {
                return None;
            }
        }
        let data = data?;
        if has_field(data, "subPath") || has_field(data, "subPathExpr") {
            return None;
        }
        let mounted = field(data, "volumeName")?
            .as_str()
            .filter(|n| !n.is_empty())?;
        let volumes = field(template, "volumes")?.as_array()?;
        let mut selected = None;
        for volume in volumes {
            let name = field(volume, "name")?.as_str().filter(|n| !n.is_empty())?;
            if name.eq_ignore_ascii_case(mounted)
                && (name != mounted || selected.replace(volume).is_some())
            {
                return None;
            }
        }
        let selected = selected?;
        let (_, storage_name) = resource_id::parse(storage_id)?;
        if !field(selected, "storageName")?
            .as_str()?
            .eq_ignore_ascii_case(storage_name)
        {
            return None;
        }
        let properties = field(storage, "properties")?;
        let (expected, other) = match field(selected, "storageType")?.as_str()? {
            "AzureFile" => ("azureFile", "nfsAzureFile"),
            "NfsAzureFile" => ("nfsAzureFile", "azureFile"),
            _ => return None,
        };
        field(properties, expected)?.as_object()?;
        if has_field(properties, other) {
            return None;
        }
        Some(())
    }
    binding(app, storage, storage_id).is_some()
}

#[cfg(test)]
mod installer_destination_tests {
    use super::*;
    use serde_json::json;

    const OP: &str = "0123456789abcdef0123456789abcdef";
    const ENV: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env";
    const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/tenant-writer";
    const STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/tenant-env/storages/Tenant-Data";

    fn document() -> Value {
        let main = json!({
            "name": "vlite", "image": "example.azurecr.io/vlite@sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "resources": {"cpu": 0.5, "memory": "1Gi"},
            "volumeMounts": [{"volumeName": "data", "mountPath": "/data"}, aca::seed_token_mount(), aca::seed_runtime_mount()]
        });
        json!({
            "seed_configuration": {"dimensions": 3, "encryption": {
                "mode": "secret_reference", "secretRef": aca::seed_key_reference(OP).unwrap()
            }},
            "resources": [
                {"id": WRITER, "ownership": "owned", "body": {"properties": {
                    "environmentId": ENV,
                    "configuration": {"activeRevisionsMode": "Single"},
                    "template": {"containers": [main], "scale": {"minReplicas": 1, "maxReplicas": 1},
                        "volumes": [
                            {"name": "data", "storageType": "AzureFile", "storageName": "tenant-data"},
                            aca::seed_install_volume(OP).unwrap(),
                            aca::seed_token_volume(OP).unwrap(), aca::seed_runtime_volume(OP)
                        ],
                        "initContainers": [aca::seed_install_init(OP, &main).unwrap()]
                    }
                }}},
                {"id": STORAGE, "ownership": "verified", "body": {"properties": {
                    "azureFile": {"shareName": "share", "accessMode": "ReadWrite"}
                }}}
            ]
        })
    }

    fn check(document: &Value) -> Result<Destination, ApiError> {
        let profile = aca::Profile::parse(&serde_json::to_vec(document).unwrap()).unwrap();
        configured_destination(&profile)
    }

    fn regenerate(document: &mut Value) {
        let template = &mut document["resources"][0]["body"]["properties"]["template"];
        template["initContainers"] =
            json!([aca::seed_install_init(OP, &template["containers"][0]).unwrap()]);
    }

    fn nfs_document() -> Value {
        let mut doc = document();
        doc["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageType"] =
            json!("NfsAzureFile");
        doc["resources"][1]["body"]["properties"] = json!({"nfsAzureFile": {
            "server":"account.file.core.windows.net","shareName":"/account/tenant-data","accessMode":"ReadWrite"
        }});
        doc
    }

    fn live_nfs() -> Value {
        json!({
            "id": STORAGE.to_ascii_lowercase(),
            "name": "tenant-data",
            "type": "microsoft.app/managedenvironments/storages",
            "properties": {"nfsAzureFile": {
                "server": "account.file.core.windows.net",
                "shareName": "/account/tenant-data",
                "accessMode": "ReadWrite"
            }}
        })
    }

    fn profile(doc: &Value) -> aca::Profile {
        aca::Profile::parse(&serde_json::to_vec(doc).unwrap()).unwrap()
    }

    #[test]
    fn installer_reads_the_retained_child_and_accepts_the_arm_get_shape() {
        let profile = profile(&nfs_document());
        let mut called = false;
        check_installer_storage(&profile, &WRITER.to_ascii_uppercase(), |id| {
            assert_eq!(id, STORAGE);
            called = true;
            Ok(Some(live_nfs()))
        })
        .unwrap();
        assert!(called);

        let mut live = live_nfs();
        live["properties"]["provisioningState"] = json!("Succeeded");
        live["tags"] = json!({"unrelated": "tag"});
        check_installer_storage(&profile, WRITER, |_| Ok(Some(live))).unwrap();
    }

    #[test]
    fn installer_refuses_missing_unknown_or_mismatched_storage_observations() {
        let profile = profile(&nfs_document());
        let observations = [
            ("missing", Ok(None)),
            ("unknown", Err("private transport detail".to_owned())),
            ("not an object", Ok(Some(json!([])))),
            (
                "only a configuration body",
                Ok(Some(nfs_document()["resources"][1]["body"].clone())),
            ),
        ];
        for (case, observation) in observations {
            let err = check_installer_storage(&profile, WRITER, |_| observation).unwrap_err();
            assert_eq!(err.code, "seed_destination_mismatch", "{case}");
            assert!(!err.message.contains("private transport detail"));
        }

        for (parent, field, value) in [
            ("", "id", json!(WRITER)),
            ("", "type", json!("Microsoft.App/managedEnvironments")),
            ("", "name", json!("other")),
            ("", "Id", json!(STORAGE)),
            ("", "Properties", json!({})),
            ("", "Tags", json!({})),
            ("", "provisioningState", json!("Failed")),
            ("/properties", "provisioningState", json!("Updating")),
            ("/properties", "ProvisioningState", json!("Succeeded")),
            ("/properties", "NfsAzureFile", json!({})),
            ("/properties", "AzureFile", Value::Null),
            ("/properties/nfsAzureFile", "server", json!("other")),
            (
                "/properties/nfsAzureFile",
                "shareName",
                json!("/account/other"),
            ),
            ("/properties/nfsAzureFile", "accessMode", json!("ReadOnly")),
            ("/properties/nfsAzureFile", "Server", json!("other")),
            ("", "tags", json!({"VLITE-TENANT": "owner"})),
            ("", "tags", json!("unknown")),
        ] {
            let mut live = live_nfs();
            live.pointer_mut(parent).unwrap()[field] = value;
            let err = check_installer_storage(&profile, WRITER, |_| Ok(Some(live))).unwrap_err();
            assert_eq!(err.code, "seed_destination_mismatch", "{parent}/{field}");
        }
    }

    #[test]
    fn installer_reads_nothing_for_skipped_or_unbound_profiles() {
        let no_read = |_: &str| panic!("unexpected storage read");
        check_installer_storage(&profile(&document()), WRITER, no_read).unwrap();

        let mut key_only = document();
        let template = &mut key_only["resources"][0]["body"]["properties"]["template"];
        template.as_object_mut().unwrap().remove("initContainers");
        template["volumes"] = json!([]);
        template["containers"][0]["volumeMounts"] = json!([]);
        key_only["resources"].as_array_mut().unwrap().truncate(1);
        check_installer_storage(&profile(&key_only), WRITER, no_read).unwrap();
        key_only
            .as_object_mut()
            .unwrap()
            .remove("seed_configuration");
        check_installer_storage(&profile(&key_only), WRITER, no_read).unwrap();

        let mut nfs = nfs_document();
        let err = check_installer_storage(&profile(&nfs), STORAGE, no_read).unwrap_err();
        assert_eq!(err.code, "seed_destination_mismatch");
        nfs["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageName"] =
            json!("other");
        let err = check_installer_storage(&profile(&nfs), WRITER, no_read).unwrap_err();
        assert_eq!(err.code, "seed_destination_unconfigured");
    }

    #[test]
    fn installer_binds_azure_file_to_the_storage_arm_child() {
        let document = document();
        assert_eq!(
            check(&document).unwrap(),
            Destination::new(WRITER, STORAGE).unwrap()
        );
        let mut extra = document.clone();
        let template = &mut extra["resources"][0]["body"]["properties"]["template"];
        template["volumes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":"cache", "storageType":"EmptyDir"}));
        template["containers"][0]["volumeMounts"]
            .as_array_mut()
            .unwrap()
            .push(json!({"volumeName":"cache", "mountPath":"/cache"}));
        regenerate(&mut extra);
        assert!(check(&extra).is_ok());
        let mut no_installer = document;
        let template = &mut no_installer["resources"][0]["body"]["properties"]["template"];
        template.as_object_mut().unwrap().remove("initContainers");
        template["containers"][0]["volumeMounts"]
            .as_array_mut()
            .unwrap()
            .truncate(1);
        template["volumes"] = json!([{"name":"data","storageType":"EmptyDir"}]);
        assert!(check(&no_installer).is_ok());
    }

    #[test]
    fn installer_binds_nfs_to_the_same_environment_storage_child() {
        let mut doc = nfs_document();
        assert!(check(&doc).is_ok());
        doc["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageName"] =
            json!("other");
        assert_eq!(
            check(&doc).unwrap_err().code,
            "seed_destination_unconfigured"
        );
    }

    #[test]
    fn installer_refuses_unbound_or_ambiguous_data_storage() {
        type Mutation = (&'static str, fn(&mut Value));
        let cases: &[Mutation] = &[
            ("wrong storage", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageName"] =
                    json!("other")
            }),
            ("missing storage name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("storageName");
            }),
            ("empty storage name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageName"] =
                    json!("")
            }),
            ("ephemeral", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["storageType"] =
                    json!("EmptyDir")
            }),
            ("missing type", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("storageType");
            }),
            ("missing volume", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"]
                    .as_array_mut()
                    .unwrap()
                    .remove(0);
            }),
            ("missing volume name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("name");
            }),
            ("empty volume name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["name"] =
                    json!("")
            }),
            ("case mismatch volume name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["name"] =
                    json!("DATA")
            }),
            ("duplicate name", |d| {
                let vols = d["resources"][0]["body"]["properties"]["template"]["volumes"]
                    .as_array_mut()
                    .unwrap();
                vols.push(vols[0].clone());
            }),
            ("case alias name", |d| {
                let vols = d["resources"][0]["body"]["properties"]["template"]["volumes"]
                    .as_array_mut()
                    .unwrap();
                let mut v = vols[0].clone();
                v["name"] = json!("DATA");
                vols.push(v);
            }),
            ("aliased volume field", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["StorageName"] =
                    json!("other")
            }),
            ("aliased volume type", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["StorageType"] =
                    json!("EmptyDir")
            }),
            ("aliased volume name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["volumes"][0]["Name"] =
                    json!("other")
            }),
            ("missing mount name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"][0].as_object_mut().unwrap().remove("volumeName");
            }),
            ("empty mount name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["volumeName"] = json!("")
            }),
            ("aliased mount name", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["VolumeName"] = json!("other")
            }),
            ("aliased mount path", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["MountPath"] = json!("/elsewhere")
            }),
            ("subpath", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["subPath"] = json!("nested")
            }),
            ("aliased subpath", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["SubPath"] = json!("nested")
            }),
            ("subpath expression", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    [0]["subPathExpr"] = json!("nested")
            }),
            ("nested mount", |d| {
                d["resources"][0]["body"]["properties"]["template"]["containers"][0]["volumeMounts"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"volumeName":"data", "mountPath":"/data/vectors.vlite"}))
            }),
            ("aliased environment", |d| {
                d["resources"][0]["body"]["properties"]["EnvironmentId"] = json!(ENV)
            }),
            ("missing azureFile", |d| {
                d["resources"][1]["body"]["properties"]
                    .as_object_mut()
                    .unwrap()
                    .remove("azureFile");
            }),
            ("invalid azureFile", |d| {
                d["resources"][1]["body"]["properties"]["azureFile"] = json!(null)
            }),
            ("aliased azureFile", |d| {
                d["resources"][1]["body"]["properties"]["AzureFile"] = json!({})
            }),
        ];
        for (name, mutate) in cases {
            let mut document = document();
            mutate(&mut document);
            regenerate(&mut document);
            assert!(
                aca::seed_install_operation(&document["resources"][0]["body"]).is_some(),
                "{name}"
            );
            let error = check(&document).unwrap_err();
            assert_eq!(error.code, "seed_destination_unconfigured", "{name}");
        }
    }
}

// ------------------------------------------------- immutable Blob handoff

pub(super) const HANDOFF_SCHEMA: &str = "vlite.tenant-seed-handoff/1";
/// Separates destination identity digests from configuration and content
/// digests.
const DESTINATION_DOMAIN: &[u8] = b"vlite.tenant-seed-destination.v1\n";
const MAX_PREFIX: usize = 200;

/// The writer and its storage a trusted caller names for one handoff. Both
/// are explicit strict ARM IDs; nothing is inferred from a path, and naming
/// them proves neither that the storage is the writer's isolated mount nor
/// that the platform binds them (OD-002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Destination {
    /// The dedicated writer container app.
    writer: String,
    /// The managed-environment storage definition the writer is to mount.
    storage: String,
}

impl Destination {
    pub(super) fn new(writer: &str, storage: &str) -> Result<Self, ApiError> {
        use super::resource_id::{Type, parse, singleton};
        match (parse(writer), parse(storage)) {
            (Some((Type::ContainerApp, app)), Some((Type::Storage, share)))
                if !singleton(app) && !singleton(share) =>
            {
                Ok(Self {
                    writer: writer.to_owned(),
                    storage: storage.to_owned(),
                })
            }
            _ => Err(invalid(
                "the seed destination must name a tenant writer container app and an environment storage definition",
            )),
        }
    }

    /// Domain-separated SHA-256 of the exact identity.
    pub(super) fn digest(&self) -> String {
        let mut bytes = DESTINATION_DOMAIN.to_vec();
        serde_json::to_writer(&mut bytes, self).expect("serializing to memory cannot fail");
        sha256_hex(&bytes)
    }

    /// Whether `other` names the same writer and storage: ARM IDs compare
    /// ASCII case-insensitively. Not identity of the exact binding, whose
    /// spelling and digest a manifest keeps.
    fn names(&self, other: &Self) -> bool {
        self.writer.eq_ignore_ascii_case(&other.writer)
            && self.storage.eq_ignore_ascii_case(&other.storage)
    }
}

/// The create-only manifest of one operation's handoff, written only after
/// its database object exists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HandoffManifest {
    pub(super) schema: String,
    pub(super) operation_id: String,
    pub(super) configuration_digest: String,
    pub(super) destination: Destination,
    pub(super) destination_digest: String,
    pub(super) database_size: u64,
    pub(super) receipt: SeedReceipt,
}

impl HandoffManifest {
    /// Whether the manifest is internally consistent for `operation_id`.
    fn well_formed(&self, operation_id: &str) -> bool {
        self.schema == HANDOFF_SCHEMA
            && self.operation_id == operation_id
            && self.destination_digest == self.destination.digest()
            && Destination::new(&self.destination.writer, &self.destination.storage)
                .is_ok_and(|destination| destination == self.destination)
            && (1..=MAX_BYTES).contains(&self.database_size)
            && self.receipt.schema == RECEIPT_SCHEMA
            && self.receipt.operation_id == operation_id
            && self.receipt.configuration_digest == self.configuration_digest
            && self.receipt.lineage != 0
            && is_hex(&self.receipt.database_digest, 64)
    }
}

fn handoff_unverified() -> ApiError {
    conflict(
        "seed_handoff_unverified",
        "the operation's seed handoff object is missing, partial or inconsistent; it is preserved and automatic repair is refused",
    )
}

fn handoff_conflict() -> ApiError {
    conflict(
        "seed_handoff_conflict",
        "a seed handoff with another configuration, destination or seed is already published for this operation",
    )
}

fn handoff_unpublished() -> ApiError {
    conflict(
        "seed_handoff_unpublished",
        "no seed handoff manifest is published for this operation",
    )
}

fn handoff_indeterminate() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_handoff_indeterminate",
        "a seed handoff write has an unknown outcome and the object is not visible yet; retry",
    )
}

fn handoff_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_handoff_unavailable",
        "the seed handoff store could not be reached",
    )
}

/// The `{prefix}/{operation_id}/` namespace of seed handoffs in one store.
/// Its objects are only ever created, never replaced or deleted here; their
/// retention and the store's grants are outside this code.
pub(super) struct Handoff {
    store: Arc<dyn ObjectStore>,
    prefix: String,
}

impl Handoff {
    pub(super) fn for_operations(ops: &Operations) -> Result<Self, ApiError> {
        Self::new(ops.store.clone(), &format!("{}-seed-handoff", ops.prefix))
    }

    /// `prefix`: 1-200 lowercase letters, digits, `.`, `_`, `-` in `/`
    /// separated segments, none empty, `.` or `..`.
    pub(super) fn new(store: Arc<dyn ObjectStore>, prefix: &str) -> Result<Self, ApiError> {
        let ok = (1..=MAX_PREFIX).contains(&prefix.len())
            && prefix.split('/').all(|segment| {
                !segment.is_empty()
                    && segment != "."
                    && segment != ".."
                    && segment.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b)
                    })
            });
        if !ok {
            return Err(invalid("the seed handoff prefix is invalid"));
        }
        Ok(Self {
            store,
            prefix: prefix.to_owned(),
        })
    }

    fn manifest_name(&self, operation_id: &str) -> String {
        format!("{}/{operation_id}/manifest.json", self.prefix)
    }

    fn database_name(&self, operation_id: &str, digest: &str) -> String {
        format!("{}/{operation_id}/database-{digest}.vlite", self.prefix)
    }

    /// The stored manifest, strictly parsed, or None when absent.
    fn manifest(&self, operation_id: &str) -> Result<Option<HandoffManifest>, ApiError> {
        match self.store.get(&self.manifest_name(operation_id), MAX_BYTES) {
            Ok(blob) => serde_json::from_slice(&blob.bytes)
                .map(Some)
                .map_err(|_| handoff_unverified()),
            Err(StoreError::NotFound) => Ok(None),
            Err(StoreError::TooLarge) => Err(handoff_unverified()),
            Err(_) => Err(handoff_unavailable()),
        }
    }

    /// The exact database object, read no further than `size` bytes.
    fn database(&self, manifest: &HandoffManifest) -> Result<Vec<u8>, ApiError> {
        let name = self.database_name(&manifest.operation_id, &manifest.receipt.database_digest);
        match self.store.get(&name, manifest.database_size) {
            Ok(blob) => Ok(blob.bytes),
            Err(StoreError::NotFound | StoreError::TooLarge) => Err(handoff_unverified()),
            Err(_) => Err(handoff_unavailable()),
        }
    }

    /// Create-only write. An existing object, or one whose write outcome is
    /// unknown, is read back and accepted only if `same` accepts it.
    fn create(
        &self,
        name: &str,
        bytes: &[u8],
        max: u64,
        same: impl FnOnce(&[u8]) -> Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        match self.store.put(name, bytes, Cond::Create) {
            Ok(_) => Ok(()),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => match self.store.get(name, max) {
                Ok(blob) => same(&blob.bytes),
                Err(StoreError::NotFound) => Err(handoff_indeterminate()),
                Err(StoreError::TooLarge) => Err(handoff_unverified()),
                Err(_) => Err(handoff_unavailable()),
            },
            Err(_) => Err(handoff_unavailable()),
        }
    }

    /// Publishes the verified, closed seed of `operation_id` in `dir` for
    /// `destination`: the exact database bytes first, then the create-only
    /// manifest. A replay returns the manifest only if it and the database
    /// object still match exactly; anything else is refused and left as is.
    pub(super) fn publish(
        &self,
        dir: &Path,
        operation_id: &str,
        config: &SeedConfig,
        key: Option<&EncryptionKey>,
        destination: &Destination,
    ) -> Result<HandoffManifest, ApiError> {
        let too_large: fn() -> ApiError =
            || unsupported("the seed database is too large to hand off");
        let (receipt, bytes) =
            verified(dir, operation_id, config, key, Some((MAX_BYTES, too_large)))?;
        self.stage(operation_id, config, receipt, bytes, destination)
    }

    /// Publishes `bytes`, already verified to be `receipt`'s database, for
    /// `destination`, with [`Handoff::publish`]'s replay and conflict rules.
    fn stage(
        &self,
        operation_id: &str,
        config: &SeedConfig,
        receipt: SeedReceipt,
        bytes: Vec<u8>,
        destination: &Destination,
    ) -> Result<HandoffManifest, ApiError> {
        let expected = HandoffManifest {
            schema: HANDOFF_SCHEMA.to_owned(),
            operation_id: operation_id.to_owned(),
            configuration_digest: config.digest(),
            destination: destination.clone(),
            destination_digest: destination.digest(),
            database_size: bytes.len() as u64,
            receipt,
        };
        let same_bytes = |stored: &[u8]| {
            if stored == bytes.as_slice() {
                Ok(())
            } else {
                Err(handoff_unverified())
            }
        };
        if let Some(stored) = self.manifest(operation_id)? {
            if !stored.well_formed(operation_id) {
                return Err(handoff_unverified());
            }
            if stored != expected {
                return Err(handoff_conflict());
            }
            same_bytes(&self.database(&stored)?)?;
            return Ok(stored);
        }
        let name = self.database_name(operation_id, &expected.receipt.database_digest);
        self.create(&name, &bytes, expected.database_size, same_bytes)?;
        let body = serde_json::to_vec(&expected).expect("serializing to memory cannot fail");
        self.create(
            &self.manifest_name(operation_id),
            &body,
            MAX_BYTES,
            |stored| match serde_json::from_slice::<HandoffManifest>(stored) {
                Ok(stored) if stored == expected => Ok(()),
                Ok(stored) if stored.well_formed(operation_id) => Err(handoff_conflict()),
                _ => Err(handoff_unverified()),
            },
        )?;
        Ok(expected)
    }

    /// Downloads the published seed of `operation_id` into `staging`, an
    /// existing private directory the caller owns, under the same names
    /// [`seed`] uses, and returns its receipt once [`verify`] accepts it.
    /// Remote bytes are bounded by the manifest and fully verified before
    /// any local file is created. Existing local files are never replaced or
    /// removed: only an exactly matching verified artifact is accepted. A
    /// database without a receipt (a download interrupted before its
    /// receipt was durable) gets the manifest's receipt only once the
    /// published object verifies and the local file is exactly its bytes;
    /// a partial or different file stays refused. This
    /// does not install anything into a writer's mount.
    pub(super) fn download(
        &self,
        operation_id: &str,
        config: &SeedConfig,
        key: Option<&EncryptionKey>,
        destination: &Destination,
        staging: &Path,
    ) -> Result<SeedReceipt, ApiError> {
        self.fetch(operation_id, config, key, destination, staging, None)
    }

    /// The stored manifest of `operation_id` once it is well formed, binds
    /// `config`, names `destination` and, if `expected` is given, holds
    /// exactly that seed: absent is [`handoff_unpublished`], any other
    /// binding [`handoff_conflict`]. The manifest's exact destination and
    /// digest are kept; the caller may name it in any ARM ID spelling.
    fn bound(
        &self,
        operation_id: &str,
        config: &SeedConfig,
        destination: &Destination,
        expected: Option<&Seed>,
    ) -> Result<HandoffManifest, ApiError> {
        let manifest = self
            .manifest(operation_id)?
            .ok_or_else(handoff_unpublished)?;
        if !manifest.well_formed(operation_id) {
            return Err(handoff_unverified());
        }
        if manifest.configuration_digest != config.digest()
            || !manifest.destination.names(destination)
            || expected.is_some_and(|seed| manifest.receipt.seed() != *seed)
        {
            return Err(handoff_conflict());
        }
        Ok(manifest)
    }

    /// [`Handoff::download`], refusing before any local effect a manifest
    /// whose seed is not `expected` (when given), on the very manifest read
    /// the download then uses.
    fn fetch(
        &self,
        operation_id: &str,
        config: &SeedConfig,
        key: Option<&EncryptionKey>,
        destination: &Destination,
        staging: &Path,
        expected: Option<&Seed>,
    ) -> Result<SeedReceipt, ApiError> {
        let (database, receipt_path) = paths(staging, operation_id)?;
        let key = check_key(config, key)?;
        private_staging(staging)?;
        let manifest = self.bound(operation_id, config, destination, expected)?;
        // Local artifacts are read within the handoff bound; anything past
        // it cannot be the published seed.
        let bound: Option<(u64, fn() -> ApiError)> = Some((MAX_BYTES, unverified));
        let local = || match verified(staging, operation_id, config, key, bound)? {
            (local, _) if local == manifest.receipt => Ok(local),
            _ => Err(unverified()),
        };
        if present(&receipt_path)? {
            return local();
        }
        let receiptless = present(&database)?;
        let bytes = self.database(&manifest)?;
        if bytes.len() as u64 != manifest.database_size
            || sha256_hex(&bytes) != manifest.receipt.database_digest
            || inspect(bytes.clone(), config, key).ok() != Some(manifest.receipt.lineage)
        {
            return Err(handoff_unverified());
        }
        if receiptless {
            // A download interrupted before its receipt was durable. The
            // published manifest and object are the evidence: only a
            // regular local file of exactly their bytes, made durable
            // first, gets the manifest's receipt. Anything else is kept and
            // refused; a link is never followed.
            match std::fs::symlink_metadata(&database) {
                Ok(meta) if meta.file_type().is_file() && meta.len() == manifest.database_size => {}
                Ok(_) => return Err(unverified()),
                Err(_) => return Err(staging_unavailable()),
            }
            // Write access only so Windows can flush; nothing is written.
            let local = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&database)
                .and_then(|file| {
                    let local = read_capped(&file, manifest.database_size)?;
                    file.sync_all()?;
                    Ok(local)
                })
                .map_err(|_| staging_unavailable())?;
            if local.as_deref() != Some(bytes.as_slice()) {
                return Err(unverified());
            }
            sync_directory(staging)?;
        } else {
            let written =
                super::super::cloud_backup::create_private_file(&database).and_then(|mut file| {
                    file.write_all(&bytes)?;
                    file.sync_all()
                });
            match written {
                Ok(()) => sync_directory(staging)?,
                // A racing download: only its verified artifact is accepted.
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                // A partial file is preserved and refused on retry.
                Err(_) => return Err(failed()),
            }
        }
        create_receipt(staging, &receipt_path, &manifest.receipt)?;
        local()
    }
}

/// An existing real directory (never a link), owner-only on Unix. Windows
/// ACLs are not inspected: the caller must supply a private directory.
fn private_staging(dir: &Path) -> Result<(), ApiError> {
    match std::fs::symlink_metadata(dir) {
        #[cfg(unix)]
        Ok(meta) if meta.is_dir() => {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 == 0 {
                Ok(())
            } else {
                Err(staging_unavailable())
            }
        }
        #[cfg(not(unix))]
        Ok(meta) if meta.is_dir() => Ok(()),
        _ => Err(staging_unavailable()),
    }
}

// ------------------------------------------------ create-only local install

/// The install file's suffix: `.{target name}.{operation_id}.seed-install`
/// beside the target.
const INSTALL_SUFFIX: &str = "seed-install";

fn install_target_invalid() -> ApiError {
    invalid(
        "the seed install target must be an absolute file path in an existing real directory outside the staging directory",
    )
}

fn install_conflict() -> ApiError {
    conflict(
        "seed_install_conflict",
        "the install target or the operation's install file exists and is not shown to be exactly the verified seed as a private single-link file; it is preserved and installation is refused",
    )
}

fn install_failed() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_install_failed",
        "the seed could not be installed and confirmed durably; any partial install file is preserved and refused on retry",
    )
}

fn install_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "seed_install_unavailable",
        "seed installation is unavailable on this platform: no primitive here names an open file without a path; nothing was changed",
    )
}

/// The target's directory and the operation's install file beside it.
/// `target` must be absolute, name a file, and sit in an existing real
/// directory (never a link) that is neither `staging` nor inside it
/// (compared canonically): an install left where it was staged installs
/// nothing, and removing staging would remove it.
fn install_paths(
    target: &Path,
    operation_id: &str,
    staging: &Path,
) -> Result<(PathBuf, PathBuf), ApiError> {
    paths(staging, operation_id)?;
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(install_target_invalid());
    };
    if !target.is_absolute() || target.ends_with("..") {
        return Err(install_target_invalid());
    }
    if !std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        return Err(install_target_invalid());
    }
    match (std::fs::canonicalize(dir), std::fs::canonicalize(staging)) {
        (Ok(dir), Ok(staging)) if !dir.starts_with(&staging) => {}
        (Ok(_), Ok(_)) => return Err(install_target_invalid()),
        _ => return Err(install_failed()),
    }
    let mut partial = std::ffi::OsString::from(".");
    partial.push(name);
    partial.push(format!(".{operation_id}.{INSTALL_SUFFIX}"));
    Ok((dir.to_path_buf(), dir.join(partial)))
}

/// Opens `path` itself, never a link's target, without blocking on a FIFO;
/// write access only so Windows can flush (nothing is written).
fn open_unfollowed(path: &Path, write: bool) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened, not followed.
        options.custom_flags(0x0020_0000);
    }
    options.open(path)
}

/// What an open handle shows of its own file: its identity (device and
/// inode on Unix; volume serial and 64-bit file index on Windows), its hard
/// link count, and whether it is private. `private` is `Some` only where it
/// is actually established: on Unix, owned by the effective user with no
/// group, other, set-ID or sticky mode bits. On Windows ACLs and owners are
/// not inspected, so it is `None`: never assumed either way.
struct Facts {
    id: (u64, u64),
    links: u64,
    private: Option<bool>,
}

#[cfg(unix)]
fn facts(file: &std::fs::File) -> std::io::Result<Facts> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let euid = unsafe { libc::geteuid() };
    Ok(Facts {
        id: (meta.dev(), meta.ino()),
        links: meta.nlink(),
        private: Some(meta.uid() == euid && meta.mode() & 0o7077 == 0),
    })
}

#[cfg(windows)]
fn facts(file: &std::fs::File) -> std::io::Result<Facts> {
    use std::os::windows::io::AsRawHandle;
    /// `BY_HANDLE_FILE_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct Information {
        attributes: u32,
        times: [u32; 6],
        volume_serial: u32,
        size_high: u32,
        size_low: u32,
        links: u32,
        index_high: u32,
        index_low: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(
            file: std::os::windows::io::RawHandle,
            information: *mut Information,
        ) -> i32;
    }
    let mut information = Information::default();
    // SAFETY: `file` keeps the handle open for the call, and `information`
    // is a writable `BY_HANDLE_FILE_INFORMATION`.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut information) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    let index = (u64::from(information.index_high) << 32) | u64::from(information.index_low);
    Ok(Facts {
        id: (u64::from(information.volume_serial), index),
        links: u64::from(information.links),
        private: None,
    })
}

#[cfg(not(any(unix, windows)))]
fn facts(_: &std::fs::File) -> std::io::Result<Facts> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// What [`inspect_install`] found at a path.
enum Found {
    Absent,
    /// Present but not shown to be the expected file; never read past the
    /// expected length or changed.
    Refused,
    /// Exactly the expected bytes, made durable.
    Exact,
}

/// Whether `path` holds exactly `bytes` as a regular file with exactly one
/// link (verified from the open handle on Unix and Windows; unverifiable
/// elsewhere, which fails) and, with `created`, is that very file (same
/// identity). Without `created` the file must instead be shown private
/// (see [`Facts`]); that is never established on Windows, so a file this
/// call did not create is always [`Found::Refused`] there. Where privacy is
/// established it is required in both cases. A link, directory, special
/// file, other size or content is [`Found::Refused`]. The handle's own
/// metadata is checked, so the bytes compared are the checked file's.
fn inspect_install(
    path: &Path,
    bytes: &[u8],
    created: Option<(u64, u64)>,
) -> Result<Found, ApiError> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_file() => {}
        Ok(_) => return Ok(Found::Refused),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Found::Absent),
        Err(_) => return Err(install_failed()),
    }
    let file = open_unfollowed(path, true).map_err(|_| install_failed())?;
    let meta = file.metadata().map_err(|_| install_failed())?;
    if !meta.file_type().is_file() || meta.len() != bytes.len() as u64 {
        return Ok(Found::Refused);
    }
    let facts = facts(&file).map_err(|_| install_failed())?;
    let shown = match created {
        Some(id) => id == facts.id && facts.private != Some(false),
        None => facts.private == Some(true),
    };
    if facts.links != 1 || !shown {
        return Ok(Found::Refused);
    }
    let local = read_capped(&file, bytes.len() as u64).map_err(|_| install_failed())?;
    if local.as_deref() != Some(bytes) {
        return Ok(Found::Refused);
    }
    file.sync_all().map_err(|_| install_failed())?;
    Ok(Found::Exact)
}

/// Test hook: whether `path` passes [`inspect_install`] as the file this call
/// created, taking its identity from a separate handle first.
#[cfg(all(test, any(target_os = "linux", windows)))]
pub(super) fn holds_as_created(path: &Path, bytes: &[u8]) -> bool {
    let id = facts(&open_unfollowed(path, false).unwrap()).unwrap().id;
    matches!(inspect_install(path, bytes, Some(id)), Ok(Found::Exact))
}

fn sync_install_directory(dir: &Path) -> Result<(), ApiError> {
    super::super::cloud_recovery::sync_directory(dir).map_err(|_| install_failed())
}

/// How [`install_create_from`] found its target in place. Neither variant
/// is a claim about the destination, mount or writer (see there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Placement {
    /// This call created a new file, wrote and synced the bytes, linked or
    /// renamed that open file itself (never a path) onto the target, and
    /// the target was then confirmed to be that same file (identity, one
    /// link, exact bytes).
    Created,
    /// The target already existed and passed every check of a file this
    /// call did not create (exact bytes, regular, one link, private where
    /// established). That is not provenance: any process running as the
    /// same user with the verified bytes (a copy of the staged seed, say)
    /// can produce such a file, so this proves no install, this one or any
    /// other, created it. It is reachable only where privacy is established
    /// (Unix); on Windows such files are refused.
    Matched,
}

/// A new file, not reachable through any path another process could
/// replace, and its identity: on Linux an unnamed `O_TMPFILE` (mode 0600)
/// in `dir`; on Windows `partial`, created exclusively and opened with
/// delete access (so it can be renamed by handle) while denying others
/// write access. `Unsupported` elsewhere.
#[cfg(target_os = "linux")]
fn create_unplaced(dir: &Path, _partial: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_TMPFILE)
        .open(dir)
        .map_err(|error| match error.raw_os_error() {
            // A kernel without `O_TMPFILE` (EISDIR) or a file system
            // without it (EOPNOTSUPP): unavailable, not a failure. The
            // owned ACA Azure Files NFS (nfs4) mount answers EOPNOTSUPP
            // (qualified by the coordinator), so installing there is
            // `install_unavailable`.
            Some(libc::EISDIR | libc::EOPNOTSUPP) => std::io::ErrorKind::Unsupported.into(),
            _ => error,
        })
}

#[cfg(windows)]
fn create_unplaced(_dir: &Path, partial: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const DELETE: u32 = 0x0001_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_DELETE: u32 = 0x4;
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .access_mode(GENERIC_READ | GENERIC_WRITE | DELETE)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(partial)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn create_unplaced(_dir: &Path, _partial: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Gives the open `file` itself the name `target`, failing if anything
/// exists there; no path to the file is resolved, so whatever was put at
/// another name is never moved. Linux: `linkat` of `/proc/self/fd/N` with
/// `AT_SYMLINK_FOLLOW` (the open file, given its first link; fails without
/// a mounted procfs). Windows: `SetFileInformationByHandle(FileRenameInfo)`
/// without `ReplaceIfExists`, on the handle.
#[cfg(target_os = "linux")]
fn name_opened(file: &std::fs::File, target: &Path) -> std::io::Result<()> {
    use std::os::unix::{ffi::OsStrExt, io::AsRawFd};
    let from = std::ffi::CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
    let to = std::ffi::CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both are valid NUL-terminated paths and `file` stays open.
    let linked = unsafe {
        libc::linkat(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::AT_SYMLINK_FOLLOW,
        )
    };
    if linked == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn name_opened(file: &std::fs::File, target: &Path) -> std::io::Result<()> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    /// `FILE_RENAME_INFO`.
    #[repr(C)]
    struct RenameInformation {
        replace_if_exists: u32,
        root_directory: std::os::windows::io::RawHandle,
        file_name_length: u32,
        file_name: [u16; 1],
    }
    const FILE_RENAME_INFO_CLASS: i32 = 3;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(
            file: std::os::windows::io::RawHandle,
            class: i32,
            information: *const std::ffi::c_void,
            size: u32,
        ) -> i32;
    }
    // A full path (verbatim from the canonical directory), as std's own
    // handle-based rename passes.
    let (Some(dir), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(std::io::ErrorKind::InvalidInput.into());
    };
    let full = std::fs::canonicalize(dir)?.join(name);
    let wide: Vec<u16> = full.as_os_str().encode_wide().collect();
    let offset = std::mem::offset_of!(RenameInformation, file_name);
    let size = (offset + (wide.len() + 1) * 2).max(std::mem::size_of::<RenameInformation>());
    let mut buffer = vec![0u64; size.div_ceil(8)];
    let information = buffer.as_mut_ptr().cast::<RenameInformation>();
    // SAFETY: `buffer` is zeroed, 8-byte aligned and at least `size` bytes,
    // which covers the header and `wide` plus a NUL terminator.
    unsafe {
        (*information).replace_if_exists = 0;
        (*information).root_directory = std::ptr::null_mut();
        (*information).file_name_length = u32::try_from(wide.len() * 2)
            .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            std::ptr::addr_of_mut!((*information).file_name).cast::<u16>(),
            wide.len(),
        );
    }
    let size = u32::try_from(size).map_err(|_| std::io::ErrorKind::InvalidInput)?;
    // SAFETY: the handle is open with delete access for the call, and
    // `information` points at `size` initialized bytes.
    let renamed = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FILE_RENAME_INFO_CLASS,
            information.cast(),
            size,
        )
    };
    if renamed != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn name_opened(_: &std::fs::File, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
thread_local! {
    /// Test hook run once, with the install file's path, after the new file
    /// is written and checked and just before it is named `target`.
    static BEFORE_NAMING: std::cell::RefCell<Option<NamingHook>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
type NamingHook = Box<dyn FnOnce(&Path)>;

/// Test hook: runs `hook` (once, on this thread) at the naming boundary.
#[cfg(all(test, any(target_os = "linux", windows)))]
pub(super) fn before_naming(hook: impl FnOnce(&Path) + 'static) {
    BEFORE_NAMING.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
}

/// Places exactly `bytes` at `target`, create-only. Only a new file this
/// call creates and holds open is ever placed, by giving that open file
/// the target name (see [`name_opened`]) only while nothing exists there;
/// no file is ever moved, renamed or removed by path, so a file put at the
/// install file's name by anyone is never moved. The new file is
/// - on Linux an unnamed `O_TMPFILE` in the target's directory (mode 0600):
///   a crash before it is named leaves nothing;
/// - on Windows the operation's install file beside the target, created
///   exclusively with the directory's inherited ACL (neither set nor
///   checked) and others denied write access while it is open: a crash
///   or failure before it is renamed leaves it, preserved and refused on
///   every retry;
/// - elsewhere (macOS, other Unix) not created: no portable primitive here
///   names an open file without a path, so installing is unavailable
///   ([`install_unavailable`]) and nothing is touched.
///
/// Then the target must read back as that same file (identity, one link,
/// exact bytes) and is made durable with the directory. Replays and races:
/// - anything at the install file's name (never used, even if exact),
///   checked first, so it refuses even beside an exact target:
///   [`install_conflict`], kept;
/// - otherwise `target` already a private single-link file of exactly `bytes`:
///   made durable again and accepted as [`Placement::Matched`]; nothing is
///   written. Privacy is never established on Windows, so there a replay
///   after a completed install is refused and preserved;
/// - `target` anything else: [`install_conflict`], never replaced;
/// - a failed write or naming: [`install_failed`], keeping what exists.
///
/// No check here is atomic with the next step: a file changed between the
/// read-back and the return is not detected, and another process may open
/// or change `target` the moment it exists. The directory's own
/// permissions are not checked, and nothing proves the directory is
/// isolated. On Windows, directory entries are not synced (no directory
/// sync there), and on a file system whose 64-bit file index is not unique
/// (such as ReFS) the identity check is weaker.
fn place(dir: &Path, partial: &Path, target: &Path, bytes: &[u8]) -> Result<Placement, ApiError> {
    // The install file's name first: an entry there is unexplained on
    // every platform (a completed install never leaves one), so even an
    // exact target beside it is not accepted.
    match std::fs::symlink_metadata(partial) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) => return Err(install_conflict()),
        Err(_) => return Err(install_failed()),
    }
    match inspect_install(target, bytes, None)? {
        Found::Exact => return sync_install_directory(dir).map(|()| Placement::Matched),
        Found::Refused => return Err(install_conflict()),
        Found::Absent => {}
    }
    let mut file = match create_unplaced(dir, partial) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
            return Err(install_unavailable());
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(install_conflict());
        }
        Err(_) => return Err(install_failed()),
    };
    let id = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| facts(&file))
        .map_err(|_| install_failed())?
        .id;
    #[cfg(test)]
    if let Some(hook) = BEFORE_NAMING.with(|slot| slot.borrow_mut().take()) {
        hook(partial);
    }
    // Whether or not the naming wins a race, only a target read back as
    // this same file holding exactly `bytes` is success.
    let _ = name_opened(&file, target);
    drop(file);
    match inspect_install(target, bytes, Some(id))? {
        Found::Exact => sync_install_directory(dir).map(|()| Placement::Created),
        Found::Refused => Err(install_conflict()),
        Found::Absent => Err(install_failed()),
    }
}

/// Installs create `operation_id`'s journaled seed from `staging` (where
/// [`download_create_from`] fetched it, or any directory holding its
/// receipt and database) at `target`, create-only, with the key from
/// `source` (see [`seed_create_from`]). Only while `fence` holds the open
/// operation's claim and an uncancelled reservation of an unrouted tenant
/// whose journal records a settled seed; the target path is checked before
/// `source` is asked (never for an unencrypted configuration), and the
/// claim again after it answers. The staged receipt and database are then
/// verified within the handoff bound against the retained configuration
/// and that journaled seed, and exactly those verified bytes are placed
/// (see [`place`] for the replay, crash and race rules): an existing
/// target is accepted only as [`Placement::Matched`] and only if it is
/// exactly the journaled seed in a private single-link file (never on
/// Windows, where privacy is not established), never replaced or adopted
/// otherwise, and arbitrary files are left as they are on every failure.
/// The claim is checked once more after the install: if it can no longer
/// be confirmed, the installed file is kept and the error returned, never
/// success.
///
/// None of these checks is atomic with the file effects: a cancellation or
/// claim change during the install is detected only afterwards. Exact
/// bytes prove the file's content only: `target` is the caller's, and
/// nothing here proves it is the configured destination's storage, the
/// writer's isolated mount (OD-002), that the key source is authorized,
/// that the actuator is fenced, or any writer identity, readiness or
/// authority. This journals nothing, is not called in production, and a
/// file installed for an operation that is later cancelled stays in place
/// for manual review: nothing here removes it.
#[allow(clippy::too_many_arguments)]
pub(super) fn install_create_from(
    ops: &Operations,
    objects: &Objects,
    operation_id: &str,
    fence: &Fence,
    staging: &Path,
    source: &dyn SeedKeySource,
    target: &Path,
) -> Result<(SeedReceipt, Placement), ApiError> {
    let loaded = ops.load(operation_id)?;
    let admitted = || {
        let journal = ops.journal(operation_id)?;
        if journal.closed {
            return Err(ended());
        }
        owned(&journal, &fence.attempt, Some(fence.epoch))?;
        Ok(candidate_seed(ops, objects, &loaded.intent)?.0)
    };
    let recorded = admitted()?;
    let config = SeedConfig::from_loaded(&loaded)?;
    private_staging(staging)?;
    let (dir, partial) = install_paths(target, operation_id, staging)?;
    let key = resolve_key(&config, source)?;
    if admitted()? != recorded {
        return Err(unverified());
    }
    let (receipt, bytes) = verified(
        staging,
        operation_id,
        &config,
        key.as_ref(),
        Some((MAX_BYTES, unverified)),
    )?;
    if receipt.seed() != recorded {
        return Err(unverified());
    }
    let placement = place(&dir, &partial, target, &bytes)?;
    match admitted()? {
        seed if seed == recorded => Ok((receipt, placement)),
        _ => Err(unverified()),
    }
}
