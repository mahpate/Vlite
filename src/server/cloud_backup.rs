//! Azure Blob cloud backup sets (feature-backup-ha ITEM-005/006/007).
//!
//! Layout under the configured prefix `{p}`:
//!
//! - coordination container: `{p}owner.json` (the installation that owns the
//!   prefix), `{p}catalog.json` (the in-flight retention decision) and per set
//!   `{p}sets/{id}/record.json` plus an empty `{p}sets/{id}/tombstone` marker;
//! - data container: `{p}sets/{id}/objects/{sha256}` (content-addressed,
//!   created once) and `{p}sets/{id}/manifest.json`, written after every object.
//!
//! A set is restorable only when its record is `published`. Publication is an
//! ETag compare-and-swap from the exact `staging` revision this publisher
//! created, after the objects and the manifest were written and verified.
//! Records are never deleted (tombstones are retained), so a stale publisher
//! can neither recreate nor publish a collected set. Pins live in the record
//! and can only be added to a published set; deletion first moves an unpinned
//! published record to `delete_pending` by the same CAS, so a pin and a
//! deletion cannot both win. Blob leases are not used: the CAS already gives
//! the exclusion and a lease would only add liveness. A retention victim is
//! condemned only while its record revision equals the one its decision saw,
//! so a stale janitor never acts on outdated pins or verification.
//!
//! Reader pins (design-tenant-provisioning ITEM-008) are separate objects
//! `{p}reader-pins/{id}/{pin}.json` in the coordination container, so a reader
//! that pins needs no write to records, authority or other control objects.
//! A reader creates its pin and then requires the record to still be
//! `published`; deletion lists reader pins only after its `delete_pending`
//! CAS and waits while any exist, so a missed pin is always withdrawn.
//!
//! A DD-009 managed target is never collected (S6 slice B): a collection
//! pass first classifies the target from its own records, and refuses one
//! whose authority record names a writer profile, or that holds any object
//! under `{p}writer-attempts/`, before it reads the catalog or changes
//! anything. Every destructive step takes the resulting [`Janitor`].
use super::writer_authority::image::{LocalWrites, note_local_write};
use super::*;
use crate::{EncryptionKey, maintenance};
use serde::{Serialize, de::DeserializeOwned};
use std::io::{BufWriter, Read, Write};
use std::path::{Path as FilePath, PathBuf};

pub(super) mod archive;
pub(super) mod azure;
/// DD-009 decision 22: restore payload writes that fail with a real
/// `StorageFull`, in test and fault-barrier builds only.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(super) mod inject;
/// DD-009 S6 slice B2: a disposable writer's archive work, accounted to its
/// startup attempt through slice C's port.
pub(super) mod work;

pub(super) const RECORD_SCHEMA: &str = "vlite.cloud-backup-record/1";
pub(super) const MANIFEST_SCHEMA: &str = "vlite.cloud-backup-manifest/1";
const OWNER_SCHEMA: &str = "vlite.cloud-backup-owner/1";
const CATALOG_SCHEMA: &str = "vlite.cloud-backup-catalog/1";
/// Largest coordination object (record, owner, catalog, manifest) accepted.
const META_MAX: u64 = 1024 * 1024;
pub(super) const MAX_PINS: usize = 16;
/// Active (non-tombstoned) sets a listing accepts under one prefix.
pub(super) const MAX_SETS: usize = 10_000;
pub(super) const ROLE_DATABASE: &str = "database";
pub(super) const ROLE_BUNDLE: &str = "recovery_bundle";
/// Supported database size for a cloud backup set (the qualified profile
/// envelope): larger sources are refused at backup and at restore.
pub(super) const MAX_DATABASE_BYTES: u64 = 1 << 30;
/// Free space kept beyond the restore's own peak use.
pub(super) const RESTORE_SPACE_MARGIN: u64 = 64 << 20;
/// DD-009: the namespace of the writer-attempt objects under a target
/// prefix (S2's `claim.json`, S3's `first-head.json`). Only a managed
/// (DD-009 disposable) writer creates anything here, so one object proves
/// managed writer history.
pub(super) const WRITER_ATTEMPTS: &str = "writer-attempts/";

/// Refuses a database outside the supported size envelope.
pub(super) fn check_database_size(bytes: u64) -> Result<(), ApiError> {
    if bytes > MAX_DATABASE_BYTES {
        return Err(conflict(
            "cloud_database_too_large",
            format!(
                "the database is {bytes} bytes; cloud backup and restore support at most {MAX_DATABASE_BYTES} bytes (1 GiB)"
            ),
        ));
    }
    Ok(())
}

/// Space a fetch and restore of `database` and `bundle` bytes needs at its
/// peak: the downloaded copy plus one restored or drilled copy (they are
/// never all present at once), the bundle and a margin.
pub(super) fn restore_space_needed(database: u64, bundle: u64) -> u64 {
    database
        .saturating_mul(2)
        .saturating_add(bundle)
        .saturating_add(RESTORE_SPACE_MARGIN)
}

#[cfg(test)]
thread_local! {
    /// Test override of the free space `Sets::fetch` measures on this thread:
    /// `Some(free)` replaces the measurement (`Some(None)`: unmeasurable).
    pub(super) static FREE_BYTES: std::cell::Cell<Option<Option<u64>>> =
        const { std::cell::Cell::new(None) };
}

/// Free bytes where a restore stages its copies, if measurable.
pub(super) fn free_bytes(dir: &std::path::Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(free) = FREE_BYTES.with(std::cell::Cell::get) {
        return free;
    }
    super::compaction::free_bytes(dir)
}

/// Checks free space where a restore stages its copies. Free space is not
/// measurable on every platform (`None`); the check is then skipped.
pub(super) fn check_restore_space(free: Option<u64>, needed: u64) -> Result<(), ApiError> {
    match free {
        Some(free) if free < needed => Err(ApiError::new(
            StatusCode::INSUFFICIENT_STORAGE,
            "restore_insufficient_space",
            format!("the restore needs {needed} free bytes for its copies and {free} are free"),
        )),
        _ => Ok(()),
    }
}

// ------------------------------------------------------------------ store

/// Outcome classes of one object-store request. `Unknown` means the request
/// may or may not have been applied (timeout, throttling, server error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StoreError {
    Conflict,
    NotFound,
    Unknown(String),
    Failed(String),
    /// The object is larger than the caller's bound (for a set object: its
    /// manifest entry), so it is never read past that bound.
    TooLarge,
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Conflict => ApiError::new(
                StatusCode::CONFLICT,
                "cloud_conflict",
                "a conditional cloud write lost to a concurrent writer; retry",
            ),
            StoreError::NotFound => ApiError::new(
                StatusCode::NOT_FOUND,
                "cloud_object_not_found",
                "the cloud object does not exist",
            ),
            StoreError::Unknown(detail) => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "cloud_store_unavailable",
                format!("the cloud store did not confirm the request ({detail}); retry"),
            ),
            StoreError::Failed(detail) => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "cloud_store_failed",
                format!("the cloud store refused the request ({detail})"),
            ),
            StoreError::TooLarge => ApiError::new(
                StatusCode::BAD_GATEWAY,
                "cloud_store_failed",
                "the cloud object is larger than expected",
            ),
        }
    }
}

pub(super) enum Cond<'a> {
    /// Create only if absent (`If-None-Match: *`).
    Create,
    /// Replace only the exact revision (`If-Match: <etag>`).
    Match(&'a str),
}

pub(super) struct Blob {
    pub bytes: Vec<u8>,
    pub etag: String,
}

pub(super) struct ObjectPage {
    pub names: Vec<String>,
    /// Opaque continuation marker. Pass it only to the same prefix listing.
    pub next_marker: Option<String>,
}

const OBJECT_PAGE_MAX: usize = 5000;

/// One strong Azure/Azurite version, never a wildcard or list.
fn validate_delete_etag(etag: &str) -> Result<(), StoreError> {
    let opaque = etag
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(etag);
    if opaque.is_empty()
        || etag.starts_with("W/")
        || !opaque
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b',' | b'*' | b'\\'))
    {
        return Err(StoreError::Failed(
            "conditional deletion requires one valid strong ETag".into(),
        ));
    }
    Ok(())
}

/// Blocking object store. Implementations never follow redirects, never log
/// credentials and keep ETags verbatim.
pub(super) trait ObjectStore: Send + Sync {
    /// Whole object, refused as `Failed` when larger than `max`.
    fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError>;
    /// Streams the object into `out`; refused when larger than `max`.
    fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError>;
    fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError>;
    fn put_file(&self, name: &str, path: &FilePath, cond: Cond<'_>) -> Result<String, StoreError>;
    /// Deleting a missing object succeeds.
    fn delete(&self, name: &str) -> Result<(), StoreError>;
    /// Missing is success. Never emulate this with a read and an unconditional delete.
    fn delete_if_match(&self, _name: &str, _etag: &str) -> Result<(), StoreError> {
        Err(StoreError::Failed(
            "conditional deletion is not supported by this store".into(),
        ))
    }
    fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError>;

    /// One ascending page under `prefix`; markers are opaque and exclusive.
    /// Implementations with native paging should override this bounded
    /// fallback, which preserves compatibility for in-memory wrappers.
    fn list_page(
        &self,
        prefix: &str,
        marker: Option<&str>,
        count: usize,
    ) -> Result<ObjectPage, StoreError> {
        if !(1..=OBJECT_PAGE_MAX).contains(&count) {
            return Err(StoreError::Failed("invalid listing page size".into()));
        }
        let mut names = self.list(prefix)?;
        names.sort_unstable();
        if names.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(StoreError::Failed("the listing repeated an object".into()));
        }
        let start = marker.map_or(0, |marker| {
            names.partition_point(|name| name.as_str() <= marker)
        });
        let end = start.saturating_add(count).min(names.len());
        let next_marker = (end < names.len()).then(|| names[end - 1].clone());
        Ok(ObjectPage {
            names: names[start..end].to_vec(),
            next_marker,
        })
    }
}

// ----------------------------------------------------------------- target

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum AuthMode {
    /// Microsoft Entra token from the platform managed identity endpoint.
    #[default]
    ManagedIdentity,
    /// Account shared key, accepted only for a loopback emulator endpoint.
    EmulatorSharedKey,
}

/// Where the sets live. Holds no secret: managed identity needs none and the
/// emulator key is supplied per process from a file, never persisted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    pub account: String,
    /// Data container: objects and manifests (WORM-capable; uploader needs no
    /// delete).
    pub container: String,
    /// Coordination container for records, pins and the catalog. Without it
    /// both roles share `container`, which cannot separate the permissions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordination_container: Option<String>,
    pub prefix: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    #[serde(default)]
    pub auth: AuthMode,
    /// User-assigned managed identity client ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

fn container_name(name: &str, field: &str) -> Result<(), String> {
    let ok = (3..=63).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{field} must be a 3-63 character Azure container name (lowercase letters, digits, single hyphens)"
        ))
    }
}

pub(super) fn is_loopback(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

impl Target {
    pub(super) fn shares_container(&self, other: &Self) -> bool {
        self.account == other.account
            && std::iter::once(&self.container)
                .chain(&self.coordination_container)
                .any(|name| {
                    name == &other.container || Some(name) == other.coordination_container.as_ref()
                })
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !(3..=24).contains(&self.account.len())
            || !self
                .account
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return Err("account must be 3-24 lowercase letters or digits".into());
        }
        container_name(&self.container, "container")?;
        if let Some(coordination) = &self.coordination_container {
            container_name(coordination, "coordination_container")?;
            if *coordination == self.container {
                return Err("coordination_container must differ from container".into());
            }
        }
        let p = &self.prefix;
        if p.is_empty()
            || p.len() > 200
            || !p.ends_with('/')
            || p.starts_with('/')
            || p.contains("//")
            || !p.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'.' | b'_' | b'/' | b'-')
            })
            || p.trim_end_matches('/')
                .split('/')
                .any(|segment| segment == "." || segment == "..")
        {
            return Err(
                "prefix must be 1-200 characters of lowercase letters, digits, '.', '_', '-' and '/', end with '/', and contain no empty, '.' or '..' segment"
                    .into(),
            );
        }
        self.endpoint_url()?;
        if let Some(id) = &self.client_id {
            if self.auth != AuthMode::ManagedIdentity {
                return Err("client_id applies only to managed_identity".into());
            }
            if id.len() != 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
                return Err("client_id must be a managed identity client ID (GUID)".into());
            }
        }
        Ok(())
    }

    /// Blob service base URL without a trailing slash.
    pub(super) fn endpoint_url(&self) -> Result<String, String> {
        let text = match &self.endpoint {
            Some(endpoint) => endpoint.trim_end_matches('/').to_owned(),
            None => format!("https://{}.blob.core.windows.net", self.account),
        };
        if text.len() > 512 {
            return Err("endpoint is too long".into());
        }
        let url = reqwest::Url::parse(&text).map_err(|_| "endpoint must be an absolute URL")?;
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err("endpoint must not carry a query, fragment or credentials".into());
        }
        let loopback = is_loopback(&url);
        match url.scheme() {
            "https" => {}
            "http" if loopback => {}
            _ => return Err("endpoint must use https (http only for a loopback emulator)".into()),
        }
        if self.auth == AuthMode::EmulatorSharedKey && !loopback {
            return Err("emulator_shared_key is accepted only with a loopback endpoint".into());
        }
        // A bearer token is sent with every request: never to another host.
        let public = format!("https://{}.blob.core.windows.net", self.account);
        if self.auth == AuthMode::ManagedIdentity && text != public {
            return Err(format!(
                "managed_identity sends tokens only to the account's public-cloud endpoint {public}; omit endpoint"
            ));
        }
        Ok(text)
    }
}

// ------------------------------------------------------------ identifiers

pub(super) fn random_hex() -> Result<String, ApiError> {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).map_err(internal)?;
    Ok(hex(&bytes))
}

/// `YYYYMMDDTHHMMSSZ-<16 hex>`: sorts by creation time, unique per publisher.
pub(super) fn new_set_id(now_ms: u64) -> Result<String, ApiError> {
    let secs = now_ms / 1000;
    let (year, month, day) = compaction::civil((secs / 86_400) as i64);
    let t = secs % 86_400;
    Ok(format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z-{}",
        t / 3600,
        t / 60 % 60,
        t % 60,
        random_hex()?
    ))
}

pub(super) fn lower_hex(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

pub(super) fn valid_set_id(id: &str) -> bool {
    let b = id.as_bytes();
    b.len() == 33
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'T'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'Z'
        && b[16] == b'-'
        && lower_hex(&b[17..])
}

pub(super) fn valid_pin_id(id: &str) -> bool {
    id.len() == 20 && id.starts_with("pin-") && lower_hex(&id.as_bytes()[4..])
}

pub(super) fn is_sha256(text: &str) -> bool {
    text.len() == 64 && lower_hex(text.as_bytes())
}

pub(super) fn lineage_hex(lineage: u64) -> String {
    format!("{lineage:016x}")
}

pub(super) fn sha_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Writer that hashes and counts what passes through.
pub(super) struct Hashing<W> {
    inner: W,
    hasher: Sha256,
    bytes: u64,
}

impl<W: Write> Hashing<W> {
    pub(super) fn new(inner: W) -> Self {
        Self {
            inner,
            hasher: Sha256::new(),
            bytes: 0,
        }
    }

    pub(super) fn finish(self) -> (W, String, u64) {
        (self.inner, hex(&self.hasher.finalize()), self.bytes)
    }
}

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hasher.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The lowercase hex SHA-256 and length of the file at `path`.
pub(super) fn hash_file(path: &FilePath) -> std::io::Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut writer = Hashing::new(std::io::sink());
    std::io::copy(&mut file, &mut writer)?;
    let (_, sha, bytes) = writer.finish();
    Ok((sha, bytes))
}

/// The number of random alphanumeric characters after a `private_dir`
/// prefix; cleanup recognizes generated names by it.
pub(super) const PRIVATE_DIR_RANDOM: usize = 12;

/// A new temporary directory under `parent`, owner-only (0700) from
/// creation on Unix. On Windows it inherits the parent's ACL, so downloads
/// and restores must stage under a private parent.
pub(super) fn private_dir(parent: &FilePath, prefix: &str) -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(prefix).rand_bytes(PRIVATE_DIR_RANDOM);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir_in(parent)
}

/// A new owner-only (0700 on Unix) subdirectory; it must not exist yet.
pub(super) fn create_private_subdir(path: &FilePath) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(not(unix))]
    std::fs::create_dir(path)
}

/// Creates a new file, owner-only (0600 on Unix) from creation; refuses an
/// existing path.
pub(super) fn create_private_file(path: &FilePath) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

// ---------------------------------------------------------------- records

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SetState {
    Staging,
    Published,
    DeletePending,
    Tombstoned,
}

/// Who owns a pin. An operator hold is released by any installation admin;
/// an operation pin protects a running restore or drill and is released by
/// that operation. Removing someone else's operation pin needs an explicit,
/// audited force (for an owner that crashed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PinKind {
    #[default]
    Operator,
    Operation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pin {
    pub id: String,
    pub reason: String,
    pub created_unix_ms: u64,
    #[serde(default)]
    pub kind: PinKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ReaderPin {
    pub set_id: String,
    pub pin: Pin,
    pub etag: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DrillResult {
    pub ok: bool,
    pub unix_ms: u64,
    pub detail: String,
}

/// Coordination record: the only mutable per-set object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub schema: String,
    pub set_id: String,
    pub installation_id: String,
    pub state: SetState,
    pub created_unix_ms: u64,
    pub updated_unix_ms: u64,
    /// Random per write; a publisher only publishes its own staging revision.
    pub revision: String,
    pub manifest_sha256: String,
    pub pins: Vec<Pin>,
    pub last_drill: Option<DrillResult>,
    /// Time of the latest passing drill. Never cleared: a set that was ever
    /// verified keeps the last-verified retention protection even when a later
    /// recheck fails, so a stale janitor decision cannot remove every
    /// verified set (see `Sets::collect`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_unix_ms: Option<u64>,
    pub delete_reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DatabaseSummary {
    pub format_version: u32,
    pub dimensions: usize,
    pub live_records: usize,
    pub commits: u64,
    pub collections: usize,
    pub open_imports: usize,
    pub bytes: u64,
    pub crc32: u32,
    /// Only the encrypted HA profile binds the exact header and key descriptor.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present_header"
    )]
    pub header_sha256: Option<String>,
}

fn present_header<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ObjectEntry {
    pub role: String,
    pub sha256: String,
    pub bytes: u64,
}

/// The backup policy a set was captured under: its revision (the time it
/// was saved), a SHA-256 of the whole policy document (target and
/// schedule; it holds no secret) and the retention terms then in force.
/// Pins and drills change after publication and live in the record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PolicyCapture {
    pub revision_unix_ms: Option<u64>,
    pub sha256: String,
    pub retention_enabled: bool,
    pub keep_sets: usize,
    pub keep_days: u64,
}

impl PolicyCapture {
    /// The bounds `Policy::validate` admits a policy with: a capture outside
    /// them was never admitted. The message is fixed text.
    pub(super) fn check(&self) -> Result<(), &'static str> {
        use super::backup_policy::{MAX_KEEP_DAYS, MAX_KEEP_SETS, MIN_KEEP_DAYS, MIN_KEEP_SETS};
        if is_sha256(&self.sha256)
            && (MIN_KEEP_SETS..=MAX_KEEP_SETS).contains(&self.keep_sets)
            && (MIN_KEEP_DAYS..=MAX_KEEP_DAYS).contains(&self.keep_days)
        {
            Ok(())
        } else {
            Err("the policy capture is invalid")
        }
    }
}

/// Immutable set description, written after every object it names.
///
/// Objects are named by their SHA-256 and created only if absent; the
/// record binds the manifest's SHA-256, so the chain record -> manifest ->
/// objects names exact bytes. Blob version IDs and per-object ETags are not
/// recorded: this profile does not require account blob versioning or
/// immutability policies (a later, separately qualified scope).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub schema: String,
    pub set_id: String,
    pub installation_id: String,
    pub created_unix_ms: u64,
    pub vlite_version: String,
    pub source_lineage: Option<String>,
    /// True only inside an explicitly encrypted HA envelope.
    pub encrypted: bool,
    pub rekey_only: bool,
    pub database: DatabaseSummary,
    pub objects: Vec<ObjectEntry>,
    pub policy: PolicyCapture,
}

const HA_MANIFEST_SCHEMA: &str = "vlite.cloud-backup-ha-manifest/1";
pub(super) const HA_ENCRYPTED_MANIFEST_SCHEMA: &str = "vlite.cloud-backup-ha-encrypted-manifest/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HaIdentity {
    pub writer_id: String,
    pub epoch: u64,
    pub scope_id: String,
    pub lineage: String,
}

impl HaIdentity {
    pub(super) fn check_scope(
        &self,
        installation_id: &str,
        authority: &super::authority::Record,
    ) -> Result<(), ApiError> {
        if installation_id != authority.installation_id
            || self.scope_id != authority.scope_id
            || self.lineage != authority.lineage
        {
            return Err(super::authority::AuthorityError::Invalid.into());
        }
        Ok(())
    }
}

/// Separate envelope: legacy manifests and their wire bytes never acquire HA fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HaManifest {
    pub schema: String,
    pub authority: HaIdentity,
    pub manifest: Manifest,
}

impl HaManifest {
    fn check(&self) -> Result<(), ApiError> {
        let identity = &self.authority;
        if identity.writer_id.len() != 32
            || !lower_hex(identity.writer_id.as_bytes())
            || identity.epoch == 0
            || !(1..=128).contains(&identity.scope_id.len())
            || !identity
                .scope_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            || identity.lineage.len() != 16
            || !lower_hex(identity.lineage.as_bytes())
            || self.manifest.source_lineage.as_ref() != Some(&identity.lineage)
            || !valid_set_id(&self.manifest.set_id)
        {
            return Err(corrupt("the HA manifest identity or schema is invalid"));
        }
        self.entries(&self.manifest.set_id, &self.manifest.installation_id)?;
        Ok(())
    }

    fn entries(
        &self,
        id: &str,
        installation: &str,
    ) -> Result<(&ObjectEntry, &ObjectEntry), ApiError> {
        let encrypted = match self.schema.as_str() {
            HA_MANIFEST_SCHEMA => false,
            HA_ENCRYPTED_MANIFEST_SCHEMA => true,
            _ => return Err(corrupt("unsupported HA manifest schema")),
        };
        self.manifest.check_profile(id, installation, encrypted)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn check_authority(&self, record: &super::authority::Record) -> Result<(), ApiError> {
        self.check()?;
        self.authority
            .check_scope(&self.manifest.installation_id, record)?;
        if self.authority.epoch != record.epoch
            || record.writer_id.as_ref() != Some(&self.authority.writer_id)
        {
            return Err(super::authority::AuthorityError::Invalid.into());
        }
        Ok(())
    }
}

/// Preserve authority observations until the caller explicitly maps to an API error.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug)]
pub(super) enum HaPublicationError {
    Authority(Box<super::authority::AuthorityError>),
    Api(ApiError),
}

impl From<super::authority::AuthorityError> for HaPublicationError {
    fn from(error: super::authority::AuthorityError) -> Self {
        Self::Authority(Box::new(error))
    }
}

impl From<ApiError> for HaPublicationError {
    fn from(error: ApiError) -> Self {
        Self::Api(error)
    }
}

impl From<HaPublicationError> for ApiError {
    fn from(error: HaPublicationError) -> Self {
        match error {
            HaPublicationError::Authority(error) => ha_authority_error(*error),
            HaPublicationError::Api(error) => error,
        }
    }
}

/// `HeadMoved` from an HA write means the authority still names this writer and
/// epoch (anything else is `Fenced`) but not the head the write was prepared
/// against, so the caller must re-read the head and rebase instead of retrying.
fn ha_authority_error(error: super::authority::AuthorityError) -> ApiError {
    match error {
        super::authority::AuthorityError::HeadMoved(_) => conflict(
            "writer_rebase_required",
            "the writer authority head moved; re-read the head and rebase before writing again",
        ),
        error => error.into(),
    }
}

impl Manifest {
    pub(super) fn new(
        set_id: &str,
        installation_id: &str,
        now: u64,
        verification: &maintenance::Verification,
        detail: &maintenance::InspectionDetail,
        uploads: &[Upload],
        policy: PolicyCapture,
    ) -> Self {
        let i = &verification.inspection;
        Self {
            schema: MANIFEST_SCHEMA.into(),
            set_id: set_id.into(),
            installation_id: installation_id.into(),
            created_unix_ms: now,
            vlite_version: env!("CARGO_PKG_VERSION").into(),
            source_lineage: detail.lineage.map(lineage_hex),
            encrypted: false,
            rekey_only: true,
            database: DatabaseSummary {
                format_version: i.format_version,
                dimensions: i.dimensions,
                live_records: i.live_records,
                commits: i.commits,
                collections: detail.collections,
                open_imports: detail.open_imports,
                bytes: verification.bytes,
                crc32: verification.crc32,
                header_sha256: None,
            },
            objects: uploads
                .iter()
                .map(|u| ObjectEntry {
                    role: u.role.into(),
                    sha256: u.sha256.clone(),
                    bytes: u.bytes,
                })
                .collect(),
            policy,
        }
    }

    /// Profile check of a downloaded manifest: `(database, bundle)` entries.
    fn check(
        &self,
        set_id: &str,
        installation_id: &str,
    ) -> Result<(&ObjectEntry, &ObjectEntry), ApiError> {
        self.check_profile(set_id, installation_id, false)
    }

    fn check_profile(
        &self,
        set_id: &str,
        installation_id: &str,
        encrypted: bool,
    ) -> Result<(&ObjectEntry, &ObjectEntry), ApiError> {
        if self.schema != MANIFEST_SCHEMA {
            return Err(corrupt("unsupported manifest schema"));
        }
        if self.set_id != set_id || self.installation_id != installation_id {
            return Err(corrupt("manifest does not describe this set"));
        }
        if self.encrypted != encrypted
            || !self.rekey_only
            || match self.database.header_sha256.as_deref() {
                Some(sha) => !encrypted || !is_sha256(sha),
                None => encrypted,
            }
        {
            return Err(corrupt(
                "manifest profile is not restorable by this version",
            ));
        }
        if self.policy.check().is_err() {
            return Err(corrupt("manifest policy capture is invalid"));
        }
        if self.objects.len() != 2 || self.objects.iter().any(|o| !is_sha256(&o.sha256)) {
            return Err(corrupt("manifest object list is invalid"));
        }
        let role = |name: &str| {
            self.objects
                .iter()
                .find(|o| o.role == name)
                .ok_or_else(|| corrupt("manifest object roles are invalid"))
        };
        Ok((role(ROLE_DATABASE)?, role(ROLE_BUNDLE)?))
    }

    fn require_key(&self, key: Option<&EncryptionKey>) -> Result<(), ApiError> {
        match (self.encrypted, key.is_some()) {
            (true, false) => Err(corrupt("the encrypted archive requires a database key")),
            (false, true) => Err(corrupt(
                "the unencrypted archive does not accept a database key",
            )),
            _ => Ok(()),
        }
    }

    fn check_snapshot(
        &self,
        verification: &maintenance::Verification,
        detail: &maintenance::InspectionDetail,
    ) -> Result<(), ApiError> {
        let summary = &self.database;
        let i = &verification.inspection;
        if verification.bytes != summary.bytes
            || verification.crc32 != summary.crc32
            || i.format_version != summary.format_version
            || i.dimensions != summary.dimensions
            || i.live_records != summary.live_records
            || i.commits != summary.commits
            || i.incomplete_tail_bytes != 0
        {
            return Err(corrupt("the database copy differs from its manifest"));
        }
        if detail.lineage.map(lineage_hex) != self.source_lineage
            || detail.collections != summary.collections
            || detail.open_imports != summary.open_imports
        {
            return Err(corrupt("the database structure differs from its manifest"));
        }
        Ok(())
    }

    fn check_encrypted_header(
        &self,
        database: &FilePath,
        key: &EncryptionKey,
    ) -> Result<(), ApiError> {
        let sha = encrypted_header_sha256(database, key)?;
        if self.database.header_sha256.as_ref() != Some(&sha) {
            return Err(corrupt(
                "the database header differs from the encrypted HA baseline",
            ));
        }
        Ok(())
    }
}

/// Authenticate the snapshot header without opening the database for writing.
pub(super) fn encrypted_header_sha256(
    path: &FilePath,
    key: &EncryptionKey,
) -> Result<String, ApiError> {
    let mut file = maintenance::source(path)?;
    let header = crate::format::read_log_header(&mut file, Some(key)).map_err(|e| {
        corrupt(format!(
            "the encrypted database header failed verification: {e}"
        ))
    })?;
    Ok(sha_hex(&header.raw))
}

fn verify_snapshot(
    path: &FilePath,
    key: Option<&EncryptionKey>,
) -> Result<(maintenance::Verification, maintenance::InspectionDetail), ApiError> {
    maintenance::verify_summary(path, key)
        .map_err(|e| corrupt(format!("the database copy failed verification: {e}")))
}

pub(super) enum Source {
    File(PathBuf),
    Bytes(Vec<u8>),
}

/// One object to upload, hashed before the upload starts.
pub(super) struct Upload {
    pub role: &'static str,
    pub source: Source,
    pub sha256: String,
    pub bytes: u64,
}

impl Upload {
    pub(super) fn check_database(
        &self,
        manifest: &Manifest,
        key: Option<&EncryptionKey>,
    ) -> Result<(), ApiError> {
        fn check(
            file: &mut (impl Read + std::io::Seek),
            manifest: &Manifest,
            upload: &Upload,
            key: Option<&EncryptionKey>,
        ) -> Result<(), ApiError> {
            let header = crate::format::read_log_header(file, key).map_err(|e| {
                corrupt(format!(
                    "the snapshot header does not match the archive profile: {e}"
                ))
            })?;
            check_database_size(header.length)?;
            let detail = if let Some(expected) = &manifest.database.header_sha256 {
                if sha_hex(&header.raw) != *expected {
                    return Err(corrupt(
                        "the snapshot header differs from the encrypted HA manifest",
                    ));
                }
                let summary = crate::format::summarize_known(file, header.cipher.as_ref())
                    .map_err(|e| {
                        corrupt(format!("the encrypted snapshot failed verification: {e}"))
                    })?;
                Some(maintenance::complete_detail(&summary)?)
            } else {
                None
            };
            // Bind the checked source to the digest that upload() will read back.
            file.rewind().map_err(internal)?;
            let mut hash = Sha256::new();
            let mut crc32 = 0;
            let mut buf = vec![0; 1 << 16];
            loop {
                let n = file.read(&mut buf).map_err(internal)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
                if detail.is_some() {
                    crc32 = crate::format::crc32_update(crc32, &buf[..n]);
                }
            }
            if hex(&hash.finalize()) != upload.sha256 || header.length != upload.bytes {
                return Err(corrupt("the checked database is not the prepared upload"));
            }
            if let Some(detail) = detail {
                manifest.check_snapshot(
                    &maintenance::Verification {
                        inspection: detail.inspection.clone(),
                        bytes: header.length,
                        crc32,
                    },
                    &detail,
                )?;
            }
            Ok(())
        }
        match &self.source {
            Source::File(path) => check(&mut maintenance::source(path)?, manifest, self, key),
            Source::Bytes(bytes) => check(&mut std::io::Cursor::new(bytes), manifest, self, key),
        }
    }

    pub(super) fn file(role: &'static str, path: PathBuf) -> std::io::Result<Self> {
        let (sha256, bytes) = hash_file(&path)?;
        Ok(Self {
            role,
            source: Source::File(path),
            sha256,
            bytes,
        })
    }

    pub(super) fn bytes(role: &'static str, data: Vec<u8>) -> Self {
        Self {
            role,
            sha256: sha_hex(&data),
            bytes: data.len() as u64,
            source: Source::Bytes(data),
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Owner {
    schema: String,
    installation_id: String,
    created_unix_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    schema: String,
    revision: u64,
    updated_unix_ms: u64,
    decision: Option<Decision>,
}

/// A retention decision is recorded before any deletion so an interrupted
/// janitor is resumed and a concurrent catalog change stops collection.
///
/// The catalog is not a lease: a janitor whose decision was resumed and
/// cleared by another one may still be running. Each victim is therefore
/// fenced by the record revision the decision was computed from; the set
/// transition condemns it only while that revision (and so its pins, drill
/// and verification) is unchanged. Together with the monotonic
/// `Record::verified_unix_ms` protection this keeps the newest verified set
/// under any interleaving. `survivors` is an audit trail, not a fence.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    id: String,
    created_unix_ms: u64,
    delete: Vec<Victim>,
    survivors: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Victim {
    set_id: String,
    /// The record revision the decision saw.
    revision: String,
}

/// Publication handle persisted while the final CAS result is unknown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pending {
    pub set_id: String,
    pub manifest_sha256: String,
    pub staging_revision: String,
}

pub(super) enum Publication {
    Published(Record),
    /// The record could not be read back; resolve later with the handle.
    Pending(Pending),
}

enum Observed {
    Published(Record),
    Staging(Record, String),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Write,
    Done,
    Skip,
}

#[derive(Serialize)]
pub(super) struct Listed {
    pub set_id: String,
    pub record: Option<Record>,
    pub error: Option<String>,
    pub data_objects: usize,
}

pub(super) struct Listing {
    /// Active sets, newest first.
    pub sets: Vec<Listed>,
    /// Marker-tombstoned set IDs with their remaining data object counts.
    pub tombstoned: Vec<(String, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Retention {
    pub enabled: bool,
    pub keep_sets: usize,
    pub keep_days: u64,
    pub orphan_grace_hours: u64,
}

#[derive(Debug, Serialize)]
pub(super) struct Failure {
    pub set_id: String,
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct Collection {
    pub decision: Option<String>,
    pub deleted: Vec<String>,
    pub orphans_deleted: Vec<String>,
    pub resumed: Vec<String>,
    pub skipped: Vec<String>,
    pub swept: Vec<String>,
    pub unreadable: Vec<String>,
    pub failures: Vec<Failure>,
}

impl Collection {
    fn fail(&mut self, set_id: &str, error: ApiError) {
        self.failures.push(Failure {
            set_id: set_id.into(),
            code: error.code,
            message: error.message,
        });
    }
}

pub(super) struct Fetched {
    pub record: Record,
    pub manifest: Manifest,
    pub ha: Option<HaIdentity>,
    pub database: PathBuf,
    pub bundle: recovery_bundle::Bundle,
    pub verification: maintenance::Verification,
}

enum Condemn<'a> {
    /// Decision ID and the revision the decision saw.
    Retention(&'a str, &'a str),
    Orphan(u64),
}

/// DD-009 S6 slice B (coordinator decision 24(h)): a positive legacy
/// classification of the target a collection pass changes. Only
/// [`Sets::janitor`] makes one, from the target's own records, and every
/// destructive step of the pass (the retention decision, condemnation,
/// deletion, sweep and tombstone mark) takes it, so none runs on a target
/// that was not classified first, whatever profile the calling server has.
pub(super) struct Janitor {
    /// The authority record that classified the target (`None`: a prefix
    /// without one). Its head and base are never collected.
    authority: Option<super::authority::Observed>,
}

fn conflict(code: &'static str, message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, message)
}

fn prefix_owned() -> ApiError {
    conflict(
        "cloud_prefix_owned",
        "the cloud prefix belongs to another installation; configure a new prefix",
    )
}

/// DD-009 S6 slice B: a managed target's archive is quarantine-only.
pub(super) fn collection_disabled(message: &str) -> ApiError {
    conflict("cloud_backup_collection_disabled", message)
}

fn corrupt(message: impl Into<String>) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "cloud_set_corrupt", message)
}

fn not_found(code: &'static str, message: &str) -> ApiError {
    ApiError::new(StatusCode::NOT_FOUND, code, message)
}

fn check_reason(reason: &str) -> Result<(), ApiError> {
    if reason.trim().is_empty() || reason.len() > 200 || reason.chars().any(char::is_control) {
        return Err(unprocessable(
            "pin reason must be 1-200 characters without control characters",
        ));
    }
    Ok(())
}

/// Record pins and reader pin objects share the per-set bound.
fn pins_full() -> ApiError {
    conflict(
        "cloud_pins_full",
        format!("the backup set already has {MAX_PINS} pins; remove one first"),
    )
}

fn unresolved(message: &str) -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "cloud_store_unavailable",
        message,
    )
}

fn publication_lost() -> ApiError {
    conflict(
        "cloud_publication_lost",
        "the staging record changed before publication (collected or replaced); the set was not published",
    )
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, ApiError> {
    serde_json::to_vec_pretty(value).map_err(internal)
}

fn invalid(key: &str, problem: impl std::fmt::Display) -> ApiError {
    ApiError::new(
        StatusCode::BAD_GATEWAY,
        "cloud_object_invalid",
        format!("{key} is not a valid object: {problem}"),
    )
}

/// Position of a parse error. serde's message names unknown fields and quotes
/// mistyped values, i.e. text read from the blob, so it is never shown.
fn position(e: &serde_json::Error) -> String {
    format!("(line {}, column {})", e.line(), e.column())
}

fn decode<T: DeserializeOwned>(key: &str, bytes: &[u8]) -> Result<T, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| invalid(key, position(&e)))
}

/// Parses a fetched manifest with value-free errors. A manifest without a
/// policy capture predates the v1 schema: it is unsupported, never given the
/// current policy.
fn parse_manifest(bytes: &[u8]) -> Result<Manifest, ApiError> {
    serde_json::from_slice(bytes).map_err(|e| {
        let legacy = serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes)
            .is_ok_and(|m| !m.contains_key("policy"));
        if legacy {
            corrupt("unsupported manifest schema")
        } else {
            corrupt(format!("the manifest is invalid {}", position(&e)))
        }
    })
}

pub(super) fn parse_ha_manifest(bytes: &[u8]) -> Result<HaManifest, ApiError> {
    let manifest: HaManifest = serde_json::from_slice(bytes)
        .map_err(|e| corrupt(format!("the HA manifest is invalid {}", position(&e))))?;
    manifest.check()?;
    Ok(manifest)
}

fn decode_record(key: &str, bytes: &[u8], set_id: &str) -> Result<Record, ApiError> {
    let record: Record = decode(key, bytes)?;
    if record.schema != RECORD_SCHEMA || record.set_id != set_id {
        return Err(invalid(key, "unsupported schema or another set"));
    }
    Ok(record)
}

/// Creates `key` with `bytes`, or accepts an identical existing object (the
/// earlier attempt's result was unknown). A different object is a conflict.
fn create_verified(store: &dyn ObjectStore, key: &str, bytes: &[u8]) -> Result<String, ApiError> {
    for attempt in 0..2 {
        match store.put(key, bytes, Cond::Create) {
            Ok(etag) => return Ok(etag),
            Err(StoreError::Conflict | StoreError::Unknown(_)) => match store.get(key, META_MAX) {
                Ok(blob) if blob.bytes == bytes => return Ok(blob.etag),
                Ok(_) => {
                    return Err(conflict(
                        "cloud_object_conflict",
                        format!("{key} already exists with different content"),
                    ));
                }
                Err(StoreError::NotFound) if attempt == 0 => {}
                Err(e) => return Err(e.into()),
            },
            Err(e) => return Err(e.into()),
        }
    }
    Err(unresolved(
        "the cloud object creation could not be confirmed",
    ))
}

// ------------------------------------------------------------------- sets

/// Asked right before a publication write; an error stops the publication.
/// The caller checks its own authority (for example a shutdown fence)
/// without holding any lock across the remote call that follows.
pub(super) type Authorize<'a> = &'a dyn Fn() -> Result<(), ApiError>;

/// The set protocol over a data store and a coordination store (the same
/// container when `shared`).
#[derive(Clone)]
pub(super) struct Sets {
    meta: Arc<dyn ObjectStore>,
    data: Arc<dyn ObjectStore>,
    shared: bool,
    prefix: String,
    /// DD-009 S6 slice B2: the attempt whose HA uploads this `Sets`
    /// registers ([`Sets::with_attempt_work`]); `None` registers nothing.
    work: Option<Arc<dyn work::AttemptWork>>,
}

impl Sets {
    pub(super) fn new(
        meta: Arc<dyn ObjectStore>,
        data: Arc<dyn ObjectStore>,
        shared: bool,
        prefix: String,
    ) -> Self {
        Self {
            meta,
            data,
            shared,
            prefix,
            work: None,
        }
    }

    fn owner_key(prefix: &str) -> String {
        format!("{prefix}owner.json")
    }

    /// The coordination store and the target prefix, for the control-state
    /// object (feature-aca-ha ITEM-008) kept beside the set protocol.
    pub(super) fn coordination(&self) -> (Arc<dyn ObjectStore>, String) {
        (self.meta.clone(), self.prefix.clone())
    }

    pub(super) fn read_authority(&self) -> Result<Option<super::authority::Observed>, ApiError> {
        use super::authority::{AuthorityError, AuthorityStore};
        let (store, prefix) = self.coordination();
        match AuthorityStore::new(store, prefix).read() {
            Ok(observed) => Ok(Some(observed)),
            Err(AuthorityError::Missing) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn catalog_key(&self) -> String {
        format!("{}catalog.json", self.prefix)
    }

    fn set_dir(&self, id: &str) -> String {
        format!("{}sets/{id}/", self.prefix)
    }

    fn record_key(&self, id: &str) -> String {
        format!("{}record.json", self.set_dir(id))
    }

    fn tombstone_key(&self, id: &str) -> String {
        format!("{}tombstone", self.set_dir(id))
    }

    fn manifest_key(&self, id: &str) -> String {
        format!("{}manifest.json", self.set_dir(id))
    }

    fn object_key(&self, id: &str, sha256: &str) -> String {
        format!("{}objects/{sha256}", self.set_dir(id))
    }

    fn reader_pin_root(&self) -> String {
        format!("{}reader-pins/", self.prefix)
    }

    fn reader_pin_key(&self, id: &str, pin_id: &str) -> String {
        format!("{}{id}/{pin_id}.json", self.reader_pin_root())
    }

    /// The installation that owns the prefix, if any.
    pub(super) fn owner(&self) -> Result<Option<String>, ApiError> {
        Ok(Self::read_owner(&*self.meta, &self.prefix)?.map(|(id, _)| id))
    }

    /// Read the marker and its version from the authority's coordination store.
    pub(super) fn read_owner(
        store: &dyn ObjectStore,
        prefix: &str,
    ) -> Result<Option<(String, String)>, ApiError> {
        let key = Self::owner_key(prefix);
        match store.get(&key, META_MAX) {
            Ok(blob) => {
                let owner: Owner = decode(&key, &blob.bytes)?;
                if owner.schema != OWNER_SCHEMA {
                    return Err(invalid(&key, "unsupported schema"));
                }
                Ok(Some((owner.installation_id, blob.etag)))
            }
            Err(StoreError::NotFound) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Claims the prefix for `installation` or confirms the claim. Another
    /// installation's prefix (for example the source of a restore) is refused.
    pub(super) fn ensure_owner(&self, installation: &str, now: u64) -> Result<(), ApiError> {
        for _ in 0..3 {
            match self.owner()? {
                Some(owner) if owner == installation => return Ok(()),
                Some(_) => return Err(prefix_owned()),
                None => {
                    let bytes = encode(&Owner {
                        schema: OWNER_SCHEMA.into(),
                        installation_id: installation.into(),
                        created_unix_ms: now,
                    })?;
                    match self
                        .meta
                        .put(&Self::owner_key(&self.prefix), &bytes, Cond::Create)
                    {
                        Ok(_) => return Ok(()),
                        Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
            }
        }
        Err(unresolved("the prefix owner marker could not be confirmed"))
    }

    /// Writes a set: staging record, objects, manifest, then the publication
    /// CAS. Any failure before the CAS leaves an unrestorable staging set that
    /// collection removes after the orphan grace period. `authorize` is asked
    /// before the first write and again right before every commit attempt, so
    /// a caller that lost its authority while blocked never publishes.
    pub(super) fn publish(
        &self,
        manifest: &Manifest,
        uploads: &[Upload],
        now: u64,
        authorize: Authorize<'_>,
    ) -> Result<Publication, ApiError> {
        let id = &manifest.set_id;
        if !valid_set_id(id)
            || manifest.objects.len() != uploads.len()
            || manifest.policy.check().is_err()
        {
            return Err(internal("invalid cloud backup manifest"));
        }
        authorize()?;
        let manifest_bytes = encode(manifest)?;
        let staging = Record {
            schema: RECORD_SCHEMA.into(),
            set_id: id.clone(),
            installation_id: manifest.installation_id.clone(),
            state: SetState::Staging,
            created_unix_ms: now,
            updated_unix_ms: now,
            revision: random_hex()?,
            manifest_sha256: sha_hex(&manifest_bytes),
            pins: Vec::new(),
            last_drill: None,
            verified_unix_ms: None,
            delete_reason: None,
        };
        let etag = create_verified(&*self.meta, &self.record_key(id), &encode(&staging)?)?;
        for upload in uploads {
            self.upload(id, upload)?;
        }
        create_verified(&*self.data, &self.manifest_key(id), &manifest_bytes)?;
        let pending = Pending {
            set_id: id.clone(),
            manifest_sha256: staging.manifest_sha256.clone(),
            staging_revision: staging.revision.clone(),
        };
        self.finish(&pending, Some((staging, etag)), now, authorize)
    }

    /// Prepares an immutable HA baseline and a Published record. Only the CAS
    /// against the original authority observation commits it to HA history.
    /// A `Sets` with an attempt's port registers the baseline's uploads
    /// before its first write and settles them after it ends, whatever its
    /// outcome (DD-009 S6 slice B2).
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn publish_ha(
        &self,
        authority: &super::authority::AuthorityStore,
        claim: &super::authority::Claim,
        manifest: &HaManifest,
        uploads: &[Upload],
        now: u64,
        authorize: Authorize<'_>,
    ) -> Result<super::authority::Observed, HaPublicationError> {
        self.publish_ha_with_key(authority, claim, manifest, uploads, now, authorize, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn publish_ha_with_key(
        &self,
        authority: &super::authority::AuthorityStore,
        claim: &super::authority::Claim,
        manifest: &HaManifest,
        uploads: &[Upload],
        now: u64,
        authorize: Authorize<'_>,
        key: Option<&EncryptionKey>,
    ) -> Result<super::authority::Observed, HaPublicationError> {
        let mut step = work::Step::new(self.work.clone());
        let published = self.publish_ha_step(
            authority, claim, manifest, uploads, now, authorize, key, &mut step,
        );
        step.settle(match &published {
            Ok(_) => work::Ended::Advanced,
            Err(HaPublicationError::Authority(error))
                if matches!(**error, super::authority::AuthorityError::Unresolved) =>
            {
                work::Ended::Unresolved
            }
            Err(_) => work::Ended::Failed,
        });
        published
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_ha_step(
        &self,
        authority: &super::authority::AuthorityStore,
        claim: &super::authority::Claim,
        manifest: &HaManifest,
        uploads: &[Upload],
        now: u64,
        authorize: Authorize<'_>,
        key: Option<&EncryptionKey>,
        step: &mut work::Step,
    ) -> Result<super::authority::Observed, HaPublicationError> {
        use super::authority::{AuthorityError, HeadRef};

        let observed = authority.verify_writer(claim)?;
        manifest.check_authority(&observed.record)?;
        let inner = &manifest.manifest;
        inner.require_key(key)?;
        if uploads.len() != inner.objects.len()
            || inner.objects.iter().any(|entry| {
                !uploads.iter().any(|upload| {
                    upload.role == entry.role
                        && upload.sha256 == entry.sha256
                        && upload.bytes == entry.bytes
                })
            })
        {
            return Err(internal("the HA manifest does not describe the uploads").into());
        }
        let (database, _) = manifest.entries(&inner.set_id, &inner.installation_id)?;
        uploads
            .iter()
            .find(|u| u.role == ROLE_DATABASE)
            .ok_or_else(|| corrupt("missing HA database upload"))?
            .check_database(inner, key)?;
        let manifest_bytes = encode(manifest)?;
        if manifest_bytes.len() as u64 > META_MAX {
            return Err(corrupt("the HA manifest exceeds the metadata size limit").into());
        }
        let manifest_sha256 = sha_hex(&manifest_bytes);
        let id = &inner.set_id;
        let staging = Record {
            schema: RECORD_SCHEMA.into(),
            set_id: id.clone(),
            installation_id: inner.installation_id.clone(),
            state: SetState::Staging,
            created_unix_ms: now,
            updated_unix_ms: now,
            revision: random_hex()?,
            manifest_sha256: manifest_sha256.clone(),
            pins: Vec::new(),
            last_drill: None,
            verified_unix_ms: None,
            delete_reason: None,
        };
        // DD-009 S6 slice B2: every data-store object this step can create,
        // registered before its first write.
        step.register(|| work::UploadBatch {
            set_id: id.clone(),
            kind: work::UploadKind::Baseline,
            objects: uploads
                .iter()
                .map(|upload| work::UploadEntry {
                    name: self.object_key(id, &upload.sha256),
                    role: upload.role,
                    sha256: upload.sha256.clone(),
                    bytes: upload.bytes,
                })
                .chain(std::iter::once(work::UploadEntry {
                    name: self.manifest_key(id),
                    role: work::ROLE_MANIFEST,
                    sha256: manifest_sha256.clone(),
                    bytes: manifest_bytes.len() as u64,
                }))
                .collect(),
        })?;
        authorize()?;
        let etag = create_verified(&*self.meta, &self.record_key(id), &encode(&staging)?)?;
        for upload in uploads {
            authorize()?;
            self.upload(id, upload)?;
            step.confirm(self.object_key(id, &upload.sha256));
        }
        // DD-009 D-S8-1: the payload is uploaded and nothing is published.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        super::writer_fence::barrier_site::reach(
            super::writer_authority::barrier::Barrier::AfterUploadBeforeResponse,
        );
        authorize()?;
        let key = self.manifest_key(id);
        create_verified(&*self.data, &key, &manifest_bytes)?;
        if self.data.get(&key, META_MAX).map_err(ApiError::from)?.bytes != manifest_bytes {
            return Err(corrupt("the HA manifest readback does not match the capture").into());
        }
        step.confirm(key);
        let pending = Pending {
            set_id: id.clone(),
            manifest_sha256: manifest_sha256.clone(),
            staging_revision: staging.revision.clone(),
        };
        let published = match self.finish(&pending, Some((staging, etag)), now, authorize)? {
            Publication::Published(record) => record,
            // The same answer as an unresolved head CAS, but this
            // publication never tried its CAS: only that CAS answers
            // `Authority(Unresolved)`, which leaves a DD-009 writer's
            // archived position unknown (S3 (e)).
            Publication::Pending(_) => {
                return Err(ApiError::from(AuthorityError::Unresolved).into());
            }
        };
        let key = self.record_key(id);
        let readback = self.meta.get(&key, META_MAX).map_err(ApiError::from)?;
        if readback.bytes != encode(&published)? {
            return Err(publication_lost().into());
        }
        authorize()?;
        // DD-009 D-S8-1: immediately before the conditional head write, which
        // uses the observation captured before the uploads.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        super::writer_fence::barrier_site::reach(
            super::writer_authority::barrier::Barrier::BeforeHeadCas,
        );
        // Never retry with a newer observation, even for this same writer.
        let head = HeadRef {
            epoch: claim.epoch,
            set_id: id.clone(),
            manifest_sha256,
            index_sha256: None,
            sequence: inner.database.commits,
            chain_sha256: database.sha256.clone(),
        };
        step.head_cas(&head);
        authority
            .advance_head(claim, &observed, head)
            .map_err(Into::into)
    }

    /// Resolves only the current head, never a newest-Published listing or a
    /// frozen recovery base. Validate the exact immutable index, when present.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn resolve_ha_baseline(
        &self,
        authority: &super::authority::AuthorityStore,
    ) -> Result<Option<(super::authority::Observed, Record, HaManifest)>, HaPublicationError> {
        let observed = authority.read()?;
        let Some(head) = &observed.record.head else {
            return Ok(None);
        };
        let key = self.record_key(&head.set_id);
        let blob = self.meta.get(&key, META_MAX).map_err(|error| match error {
            StoreError::TooLarge => corrupt("the authority head's Published record is too large"),
            error => ApiError::from(error),
        })?;
        let record = decode_record(&key, &blob.bytes, &head.set_id)?;
        if record.state != SetState::Published
            || record.installation_id != observed.record.installation_id
            || record.manifest_sha256 != head.manifest_sha256
        {
            return Err(corrupt("the authority head does not name this Published set").into());
        }
        let manifest = self.open_archive_ha_at(head)?.manifest;
        manifest.check_authority(&observed.record)?;
        Ok(Some((observed, record, manifest)))
    }

    /// Completes a publication whose final CAS result was unknown, asking
    /// `authorize` right before every commit attempt.
    pub(super) fn resolve_pending(
        &self,
        pending: &Pending,
        now: u64,
        authorize: Authorize<'_>,
    ) -> Result<Publication, ApiError> {
        self.finish(pending, None, now, authorize)
    }

    fn matches_upload(&self, key: &str, upload: &Upload) -> Result<bool, StoreError> {
        let mut check = Hashing::new(std::io::sink());
        match self.data.download(key, &mut check, upload.bytes) {
            Ok(_) => {
                let (_, sha, bytes) = check.finish();
                Ok(sha == upload.sha256 && bytes == upload.bytes)
            }
            Err(StoreError::TooLarge) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Check a previously published capture without attempting to re-upload it.
    pub(super) fn confirm_upload(
        &self,
        manifest: &Manifest,
        upload: &Upload,
    ) -> Result<(), ApiError> {
        if !manifest
            .objects
            .iter()
            .any(|o| o.role == upload.role && o.sha256 == upload.sha256 && o.bytes == upload.bytes)
        {
            return Err(corrupt("the manifest does not name the expected object"));
        }
        let key = self.object_key(&manifest.set_id, &upload.sha256);
        match self.matches_upload(&key, upload) {
            Ok(true) => Ok(()),
            Ok(false) | Err(StoreError::NotFound) => Err(corrupt(
                "the archived object is missing or differs from its manifest",
            )),
            Err(error) => Err(error.into()),
        }
    }

    /// Creates one immutable object and proves the committed bytes: every
    /// path, including a plain success, ends with a bounded streamed
    /// read-back of the exact length and SHA-256 the manifest will name.
    fn upload(&self, id: &str, upload: &Upload) -> Result<(), ApiError> {
        let key = self.object_key(id, &upload.sha256);
        for attempt in 0..2 {
            let result = match &upload.source {
                Source::File(path) => self.data.put_file(&key, path, Cond::Create),
                Source::Bytes(bytes) => self.data.put(&key, bytes, Cond::Create),
            };
            let created = match result {
                Ok(_) => true,
                Err(StoreError::Conflict | StoreError::Unknown(_)) => false,
                Err(e) => return Err(e.into()),
            };
            match self.matches_upload(&key, upload) {
                Ok(true) => return Ok(()),
                Ok(false) => {
                    return Err(if created {
                        conflict(
                            "cloud_object_mismatch",
                            format!(
                                "{key} was committed with content that differs from the manifest (the source changed or the store altered it); the set is not published"
                            ),
                        )
                    } else {
                        conflict(
                            "cloud_object_conflict",
                            format!("{key} already exists with different content"),
                        )
                    });
                }
                Err(StoreError::NotFound) if attempt == 0 && !created => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(unresolved("the object upload could not be confirmed"))
    }

    fn observe(&self, pending: &Pending) -> Result<Observed, ApiError> {
        let key = self.record_key(&pending.set_id);
        let blob = match self.meta.get(&key, META_MAX) {
            Ok(blob) => blob,
            Err(StoreError::Unknown(_)) => return Ok(Observed::Unknown),
            Err(StoreError::NotFound) => return Err(publication_lost()),
            Err(e) => return Err(e.into()),
        };
        let record = decode_record(&key, &blob.bytes, &pending.set_id)?;
        if record.manifest_sha256 != pending.manifest_sha256 {
            return Err(publication_lost());
        }
        match record.state {
            SetState::Published => Ok(Observed::Published(record)),
            SetState::Staging if record.revision == pending.staging_revision => {
                Ok(Observed::Staging(record, blob.etag))
            }
            _ => Err(publication_lost()),
        }
    }

    fn finish(
        &self,
        pending: &Pending,
        mut current: Option<(Record, String)>,
        now: u64,
        authorize: Authorize<'_>,
    ) -> Result<Publication, ApiError> {
        let key = self.record_key(&pending.set_id);
        for _ in 0..3 {
            let (record, etag) = match current.take() {
                Some(current) => current,
                None => match self.observe(pending)? {
                    Observed::Published(record) => return Ok(Publication::Published(record)),
                    Observed::Staging(record, etag) => (record, etag),
                    Observed::Unknown => return Ok(Publication::Pending(pending.clone())),
                },
            };
            let mut next = record;
            next.state = SetState::Published;
            next.updated_unix_ms = now;
            next.revision = random_hex()?;
            let bytes = encode(&next)?;
            authorize()?;
            match self.meta.put(&key, &bytes, Cond::Match(&etag)) {
                Ok(_) => return Ok(Publication::Published(next)),
                Err(StoreError::Conflict | StoreError::Unknown(_) | StoreError::NotFound) => {}
                Err(e) => return Err(e.into()),
            }
        }
        match self.observe(pending)? {
            Observed::Published(record) => Ok(Publication::Published(record)),
            _ => Ok(Publication::Pending(pending.clone())),
        }
    }

    /// Active sets newest first, plus marker-tombstoned sets. Objects without
    /// a readable record are listed with an error and never collected.
    pub(super) fn list(&self) -> Result<Listing, ApiError> {
        #[derive(Default)]
        struct Seen {
            record: bool,
            tombstone: bool,
            data: usize,
        }
        let root = format!("{}sets/", self.prefix);
        let meta_names = self.meta.list(&root)?;
        let data_names = if self.shared {
            meta_names.clone()
        } else {
            self.data.list(&root)?
        };
        let mut seen: BTreeMap<String, Seen> = BTreeMap::new();
        let split = |name: &str| -> Option<(String, String)> {
            let (id, tail) = name.strip_prefix(&root)?.split_once('/')?;
            valid_set_id(id).then(|| (id.to_owned(), tail.to_owned()))
        };
        for name in &meta_names {
            if let Some((id, tail)) = split(name) {
                let entry = seen.entry(id).or_default();
                match tail.as_str() {
                    "record.json" => entry.record = true,
                    "tombstone" => entry.tombstone = true,
                    _ => {}
                }
            }
        }
        for name in &data_names {
            if let Some((id, tail)) = split(name) {
                if self.shared && (tail == "record.json" || tail == "tombstone") {
                    continue;
                }
                seen.entry(id).or_default().data += 1;
            }
        }
        if seen.values().filter(|s| !s.tombstone).count() > MAX_SETS {
            return Err(conflict(
                "cloud_too_many_sets",
                format!("more than {MAX_SETS} active sets under the prefix; enable retention"),
            ));
        }
        let mut listing = Listing {
            sets: Vec::new(),
            tombstoned: Vec::new(),
        };
        for (id, s) in seen.into_iter().rev() {
            if s.tombstone {
                listing.tombstoned.push((id, s.data));
                continue;
            }
            let mut listed = Listed {
                set_id: id.clone(),
                record: None,
                error: None,
                data_objects: s.data,
            };
            if !s.record {
                listed.error = Some("data objects without a coordination record".into());
            } else {
                let key = self.record_key(&id);
                match self.meta.get(&key, META_MAX) {
                    Ok(blob) => match decode_record(&key, &blob.bytes, &id) {
                        Ok(record) => listed.record = Some(record),
                        Err(e) => listed.error = Some(e.message),
                    },
                    Err(StoreError::NotFound) => {
                        listed.error = Some("the coordination record disappeared".into());
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            listing.sets.push(listed);
        }
        // IDs from the same second sort by their random suffix, so "newest"
        // (retention, listing) is the record's creation time, then the ID.
        listing.sets.sort_by_cached_key(|l| {
            std::cmp::Reverse((
                l.record.as_ref().map_or(0, |r| r.created_unix_ms),
                l.set_id.clone(),
            ))
        });
        Ok(listing)
    }

    /// Reads, changes and conditionally replaces one record. `f` sees whether
    /// no write was attempted yet, and changes the record only for `Write`.
    pub(super) fn update(
        &self,
        id: &str,
        now: u64,
        mut f: impl FnMut(&mut Record, bool) -> Result<Step, ApiError>,
    ) -> Result<(Record, Step), ApiError> {
        if !valid_set_id(id) {
            return Err(not_found(
                "cloud_set_not_found",
                "the backup set does not exist",
            ));
        }
        let key = self.record_key(id);
        let mut first = true;
        for _ in 0..4 {
            let blob = match self.meta.get(&key, META_MAX) {
                Ok(blob) => blob,
                Err(StoreError::Unknown(_)) => continue,
                Err(StoreError::NotFound) => {
                    return Err(not_found(
                        "cloud_set_not_found",
                        "the backup set does not exist",
                    ));
                }
                Err(e) => return Err(e.into()),
            };
            let mut record = decode_record(&key, &blob.bytes, id)?;
            match f(&mut record, first)? {
                Step::Write => {}
                step => return Ok((record, step)),
            }
            record.updated_unix_ms = now;
            record.revision = random_hex()?;
            match self
                .meta
                .put(&key, &encode(&record)?, Cond::Match(&blob.etag))
            {
                Ok(_) => return Ok((record, Step::Write)),
                Err(StoreError::Conflict | StoreError::Unknown(_) | StoreError::NotFound) => {
                    first = false;
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(conflict(
            "cloud_conflict",
            "the backup set record kept changing; retry",
        ))
    }

    /// Pins a published set. Pins never expire; they block deletion until
    /// removed and are required to download a set.
    pub(super) fn pin(
        &self,
        id: &str,
        reason: &str,
        kind: PinKind,
        now: u64,
    ) -> Result<Pin, ApiError> {
        check_reason(reason)?;
        let readers = self.reader_pin_names(id)?.len();
        let pin = Pin {
            id: format!("pin-{}", random_hex()?),
            reason: reason.into(),
            created_unix_ms: now,
            kind,
        };
        let (record, _) = self.update(id, now, |record, _| {
            if record.pins.iter().any(|p| p.id == pin.id) {
                return Ok(Step::Done);
            }
            if record.state != SetState::Published {
                return Err(conflict(
                    "cloud_set_unavailable",
                    "only a published backup set can be pinned",
                ));
            }
            if record.pins.len() + readers >= MAX_PINS {
                return Err(pins_full());
            }
            record.pins.push(pin.clone());
            Ok(Step::Write)
        })?;
        // Reader pin objects are counted again after the write (see
        // `pin_reader`); an over-cap pin is reverted, a failed revert logged.
        let recheck = self.reader_pin_names(id);
        let over = match &recheck {
            Ok(names) => record.pins.len() + names.len() > MAX_PINS,
            Err(_) => true,
        };
        if over {
            if let Err(e) = self.release(id, &pin.id, now) {
                super::logs::stderr(
                    "error",
                    "cloud_backup",
                    serde_json::json!({"event": "cloud_pin_revert_failed",
                        "set": id, "pin": pin.id, "code": e.code})
                    .to_string(),
                );
            }
            return Err(recheck.err().unwrap_or_else(pins_full));
        }
        Ok(pin)
    }

    /// Removes a pin for an admin. An operation pin is refused unless
    /// `force`. Returns the kind of the removed pin (`None` when a retry after
    /// an unknown result finds it already gone).
    pub(super) fn unpin(
        &self,
        id: &str,
        pin_id: &str,
        force: bool,
        now: u64,
    ) -> Result<Option<PinKind>, ApiError> {
        let mut removed = None;
        self.update(id, now, |record, first| {
            match record.pins.iter().position(|p| p.id == pin_id) {
                Some(index) => {
                    let kind = record.pins[index].kind;
                    if kind == PinKind::Operation && !force {
                        return Err(conflict(
                            "cloud_pin_owned",
                            "the pin protects a restore or drill and is released by it; \
                             force the removal only if that operation is no longer running",
                        ));
                    }
                    record.pins.remove(index);
                    removed = Some(kind);
                    Ok(Step::Write)
                }
                None if first => Err(not_found("cloud_pin_not_found", "the pin does not exist")),
                None => Ok(Step::Done),
            }
        })?;
        Ok(removed)
    }

    /// Releases the caller's own pin; idempotent.
    pub(super) fn release(&self, id: &str, pin_id: &str, now: u64) -> Result<(), ApiError> {
        self.update(id, now, |record, _| {
            match record.pins.iter().position(|p| p.id == pin_id) {
                Some(index) => {
                    record.pins.remove(index);
                    Ok(Step::Write)
                }
                None => Ok(Step::Done),
            }
        })
        .map(|_| ())
    }

    /// Pins a published set with its own object under `reader-pins/` instead
    /// of a record write, so the pinning identity needs no write to set
    /// records, authority or other coordination state (design-tenant-
    /// provisioning ITEM-008). The pin exists first and the set must still be
    /// published afterwards: a deletion that listed pins before this object
    /// existed had already left `published`, so the pin is withdrawn.
    pub(super) fn pin_reader(&self, id: &str, reason: &str, now: u64) -> Result<Pin, ApiError> {
        self.pin_reader_versioned(id, reason, now).map(|p| p.pin)
    }

    pub(super) fn pin_reader_versioned(
        &self,
        id: &str,
        reason: &str,
        now: u64,
    ) -> Result<ReaderPin, ApiError> {
        check_reason(reason)?;
        let record = self.published_record(id)?;
        if record.pins.len() + self.reader_pin_names(id)?.len() >= MAX_PINS {
            return Err(pins_full());
        }
        let pin = Pin {
            id: format!("pin-{}", random_hex()?),
            reason: reason.into(),
            created_unix_ms: now,
            kind: PinKind::Operation,
        };
        let key = self.reader_pin_key(id, &pin.id);
        // Retained cleanup debt is logged; the caller keeps the original
        // failure. Recovery or a later release can still find the object.
        let withdraw = |cause: ApiError, etag: Option<&str>| {
            let cleanup = || {
                if let Some(etag) = etag {
                    return self
                        .meta
                        .delete_if_match(&key, etag)
                        .map_err(ApiError::from);
                }
                // An ambiguous PUT supplied no version. Never delete a collision.
                if let Some(held) = self.reader_pin_evidence(id, &pin.id)? {
                    if held.pin != pin {
                        return Err(corrupt("the unconfirmed reader pin differs"));
                    }
                    self.release_reader_version(&held)?;
                }
                Ok(())
            };
            if let Err(e) = cleanup() {
                super::logs::stderr(
                    "error",
                    "cloud_backup",
                    serde_json::json!({"event": "cloud_reader_pin_withdraw_failed",
                        "set": id, "pin": pin.id, "cause": cause.code, "code": e.code})
                    .to_string(),
                );
            }
            Err(cause)
        };
        let etag = match self.meta.put(&key, &encode(&pin)?, Cond::Create) {
            Ok(etag) => etag,
            Err(error @ StoreError::Unknown(_)) => return withdraw(error.into(), None),
            Err(error) => return Err(error.into()),
        };
        // Count after the object exists: of two overlapping pins (reader or
        // record, see `pin`) at least one sees the other and withdraws.
        let total = match self.published_record(id) {
            Ok(record) => match self.reader_pin_names(id) {
                Ok(names) => record.pins.len() + names.len(),
                Err(error) => return withdraw(error, Some(&etag)),
            },
            Err(error) => return withdraw(error, Some(&etag)),
        };
        if total > MAX_PINS {
            return withdraw(pins_full(), Some(&etag));
        }
        Ok(ReaderPin {
            set_id: id.to_owned(),
            pin,
            etag,
        })
    }

    fn published_record(&self, id: &str) -> Result<Record, ApiError> {
        if !valid_set_id(id) {
            return Err(not_found(
                "cloud_set_not_found",
                "the backup set does not exist",
            ));
        }
        let key = self.record_key(id);
        let record = match self.meta.get(&key, META_MAX) {
            Ok(blob) => decode_record(&key, &blob.bytes, id)?,
            Err(StoreError::NotFound) => {
                return Err(not_found(
                    "cloud_set_not_found",
                    "the backup set does not exist",
                ));
            }
            Err(e) => return Err(e.into()),
        };
        if record.state != SetState::Published {
            return Err(conflict(
                "cloud_set_unavailable",
                "only a published backup set can be pinned",
            ));
        }
        Ok(record)
    }

    /// Releases a pin taken by [`Sets::pin_reader`]; idempotent.
    pub(super) fn release_reader(&self, id: &str, pin_id: &str) -> Result<(), ApiError> {
        if !valid_set_id(id) || !valid_pin_id(pin_id) {
            return Err(not_found("cloud_pin_not_found", "the pin does not exist"));
        }
        match self.meta.delete(&self.reader_pin_key(id, pin_id)) {
            Ok(()) | Err(StoreError::NotFound) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// A newly created pin can be writable before its delete grant takes
    /// effect. Exercise both operations before replacing either follower slot.
    /// A refused release leaves one discoverable pin for this replica's retry.
    pub(super) fn check_reader_release(
        &self,
        id: &str,
        reason: &str,
        now: u64,
    ) -> Result<(), ApiError> {
        let trial = self.pin_reader_versioned(id, reason, now)?;
        if self.reader_pin_evidence(id, &trial.pin.id)?.as_ref() != Some(&trial) {
            return Err(corrupt("the new reader pin was not confirmed"));
        }
        self.release_reader_version(&trial)?;
        if self.reader_pin_evidence(id, &trial.pin.id)?.is_some() {
            return Err(unresolved("the reader pin release was not confirmed"));
        }
        Ok(())
    }

    /// Unlike `pinned_record`, a record-embedded pin cannot stand in for
    /// the operation pin of a strict isolated follower.
    pub(super) fn confirm_reader_pin(
        &self,
        baseline: &Record,
        held: &ReaderPin,
    ) -> Result<(), ApiError> {
        let current = self.published_record(&baseline.set_id)?;
        if current.installation_id != baseline.installation_id
            || current.manifest_sha256 != baseline.manifest_sha256
            || self
                .reader_pin_evidence(&baseline.set_id, &held.pin.id)?
                .as_ref()
                != Some(held)
        {
            return Err(conflict(
                "reader_apply_reseed_required",
                "the followed baseline or isolated reader pin is no longer retained",
            ));
        }
        Ok(())
    }

    pub(super) fn release_reader_version(&self, held: &ReaderPin) -> Result<(), ApiError> {
        if !valid_set_id(&held.set_id)
            || !valid_pin_id(&held.pin.id)
            || held.pin.kind != PinKind::Operation
        {
            return Err(corrupt("invalid reader pin evidence"));
        }
        let key = self.reader_pin_key(&held.set_id, &held.pin.id);
        self.meta
            .delete_if_match(&key, &held.etag)
            .map_err(ApiError::from)
    }

    /// Object names of a set's reader pins. Every object counts, readable or
    /// not, so an undecodable pin still blocks deletion.
    fn reader_pin_names(&self, id: &str) -> Result<Vec<String>, ApiError> {
        Ok(self
            .meta
            .list(&format!("{}{id}/", self.reader_pin_root()))?)
    }

    /// Sets that have at least one reader pin object.
    fn reader_pinned_sets(&self) -> Result<std::collections::BTreeSet<String>, ApiError> {
        let root = self.reader_pin_root();
        Ok(self
            .meta
            .list(&root)?
            .iter()
            .filter_map(|name| name.strip_prefix(&root)?.split_once('/'))
            .map(|(id, _)| id.to_owned())
            .collect())
    }

    /// All readable reader pins as `(set ID, pin)`; unreadable or concurrently
    /// released objects are skipped (they still block deletion).
    pub(super) fn reader_pins(&self) -> Result<Vec<(String, Pin)>, ApiError> {
        Ok(self
            .listed_reader_pins()?
            .into_iter()
            .map(|held| (held.set_id, held.pin))
            .collect())
    }

    /// Preserve the version observed with the owner, including on restart.
    /// Re-reading just before release could adopt a replacement at this path.
    pub(super) fn listed_reader_pins(&self) -> Result<Vec<ReaderPin>, ApiError> {
        let root = self.reader_pin_root();
        let mut pins = Vec::new();
        for name in self.meta.list(&root)? {
            let Some((id, _)) = name.strip_prefix(&root).and_then(|t| t.split_once('/')) else {
                continue;
            };
            let blob = match self.meta.get(&name, META_MAX) {
                Ok(blob) => blob,
                Err(StoreError::NotFound) => continue,
                Err(e) => return Err(e.into()),
            };
            if blob.bytes.trim_ascii_start().starts_with(b"{")
                && let Ok(pin) = decode::<Pin>(&name, &blob.bytes)
                && name == self.reader_pin_key(id, &pin.id)
            {
                pins.push(ReaderPin {
                    set_id: id.to_owned(),
                    pin,
                    etag: blob.etag,
                });
            }
        }
        Ok(pins)
    }

    fn reader_pin_evidence(&self, id: &str, pin_id: &str) -> Result<Option<ReaderPin>, ApiError> {
        if !valid_set_id(id) || !valid_pin_id(pin_id) {
            return Err(corrupt("unexpected reader pin path"));
        }
        let name = self.reader_pin_key(id, pin_id);
        let blob = match self.meta.get(&name, META_MAX) {
            Err(StoreError::NotFound) => return Ok(None),
            other => other?,
        };
        // Serde also accepts a positional sequence for a struct.
        if !blob.bytes.trim_ascii_start().starts_with(b"{") {
            return Err(corrupt("invalid reader pin object"));
        }
        let pin: Pin = decode(&name, &blob.bytes)?;
        if pin.id != pin_id
            || pin.kind != PinKind::Operation
            || validate_delete_etag(&blob.etag).is_err()
        {
            return Err(corrupt("invalid reader pin evidence"));
        }
        Ok(Some(ReaderPin {
            set_id: id.into(),
            pin,
            etag: blob.etag,
        }))
    }

    /// Unlike the maintenance listing, evidence must refuse unreadable,
    /// disappearing or ambiguous objects. Retain versions across a probe.
    pub(super) fn reader_pin_snapshot(&self, id: &str) -> Result<Vec<ReaderPin>, ApiError> {
        if !valid_set_id(id) {
            return Err(corrupt("invalid reader pin set"));
        }
        let mut names = self.reader_pin_names(id)?;
        names.sort_unstable();
        if names.len() > MAX_PINS || names.windows(2).any(|w| w[0] == w[1]) {
            return Err(corrupt("ambiguous reader pin inventory"));
        }
        let prefix = format!("{}{id}/", self.reader_pin_root());
        names
            .into_iter()
            .map(|name| {
                let expected = name
                    .strip_prefix(&prefix)
                    .and_then(|tail| tail.strip_suffix(".json"))
                    .ok_or_else(|| corrupt("unexpected reader pin path"))?;
                self.reader_pin_evidence(id, expected)?
                    .ok_or_else(|| corrupt("reader pin disappeared during observation"))
            })
            .collect()
    }

    /// Whether `pin_id` is a reader pin object of the set.
    fn reader_pinned(&self, id: &str, pin_id: &str) -> Result<bool, ApiError> {
        if !valid_pin_id(pin_id) {
            return Ok(false);
        }
        let key = self.reader_pin_key(id, pin_id);
        match self.meta.get(&key, META_MAX) {
            Ok(blob) => Ok(decode::<Pin>(&key, &blob.bytes)?.id == pin_id),
            Err(StoreError::NotFound) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    pub(super) fn record_drill(
        &self,
        id: &str,
        pin_id: &str,
        result: &DrillResult,
        now: u64,
    ) -> Result<Record, ApiError> {
        self.update(id, now, |record, _| {
            record.pins.retain(|p| p.id != pin_id);
            if record.state == SetState::Published {
                record.last_drill = Some(result.clone());
                if result.ok {
                    record.verified_unix_ms = Some(result.unix_ms);
                }
            }
            Ok(Step::Write)
        })
        .map(|(record, _)| record)
    }

    /// Downloads a pinned published set into the empty directory `dir` and
    /// verifies it against its manifest: hashes, sizes, full database
    /// validation, CRC, counts, lineage and the recovery bundle.
    pub(super) fn fetch(
        &self,
        id: &str,
        pin_id: &str,
        dir: &FilePath,
    ) -> Result<Fetched, ApiError> {
        self.fetch_with(id, pin_id, dir, MAX_DATABASE_BYTES)
    }

    /// [`Sets::fetch`] for a caller that accepts a database of at most
    /// `capacity_bytes`; a larger one is refused before any payload is
    /// requested.
    pub(super) fn fetch_with(
        &self,
        id: &str,
        pin_id: &str,
        dir: &FilePath,
        capacity_bytes: u64,
    ) -> Result<Fetched, ApiError> {
        self.fetch_with_key(id, pin_id, dir, capacity_bytes, None)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn fetch_with_key(
        &self,
        id: &str,
        pin_id: &str,
        dir: &FilePath,
        capacity_bytes: u64,
        key: Option<&EncryptionKey>,
    ) -> Result<Fetched, ApiError> {
        self.fetch_in_with_key(id, pin_id, dir, capacity_bytes, work::Space::Legacy, key)
    }

    fn fetch_in_with_key(
        &self,
        id: &str,
        pin_id: &str,
        dir: &FilePath,
        capacity_bytes: u64,
        space: work::Space<'_>,
        db_key: Option<&EncryptionKey>,
    ) -> Result<Fetched, ApiError> {
        let record = self.pinned_record(id, pin_id)?;
        self.fetch_published_with_key(record, dir, capacity_bytes, space, db_key)
    }

    pub(super) fn pinned_record(&self, id: &str, pin_id: &str) -> Result<Record, ApiError> {
        let key = self.record_key(id);
        let blob = match self.meta.get(&key, META_MAX) {
            Err(StoreError::NotFound) => {
                return Err(not_found(
                    "cloud_set_not_found",
                    "the backup set does not exist",
                ));
            }
            other => other?,
        };
        let record = decode_record(&key, &blob.bytes, id)?;
        if record.state != SetState::Published {
            return Err(conflict(
                "cloud_set_unpublished",
                "the backup set is not published and cannot be restored",
            ));
        }
        if !record.pins.iter().any(|p| p.id == pin_id) && !self.reader_pinned(id, pin_id)? {
            return Err(conflict(
                "cloud_set_unavailable",
                "the backup set is not pinned for this download",
            ));
        }
        Ok(record)
    }

    fn fetch_published_with_key(
        &self,
        record: Record,
        dir: &FilePath,
        capacity_bytes: u64,
        space: work::Space<'_>,
        db_key: Option<&EncryptionKey>,
    ) -> Result<Fetched, ApiError> {
        let id = record.set_id.as_str();
        let missing = |e: StoreError| match e {
            StoreError::NotFound => corrupt("a published set object is missing"),
            StoreError::TooLarge => {
                corrupt("a published set object is larger than its manifest entry")
            }
            e => e.into(),
        };
        let manifest_blob = self
            .data
            .get(&self.manifest_key(id), META_MAX)
            .map_err(missing)?;
        if sha_hex(&manifest_blob.bytes) != record.manifest_sha256 {
            return Err(corrupt("the manifest does not match the published record"));
        }
        let (manifest, ha, encrypted) = match parse_ha_manifest(&manifest_blob.bytes) {
            Ok(envelope) => {
                let encrypted = envelope.schema == HA_ENCRYPTED_MANIFEST_SCHEMA;
                (envelope.manifest, Some(envelope.authority), encrypted)
            }
            Err(_) => (parse_manifest(&manifest_blob.bytes)?, None, false),
        };
        let (db, bundle_entry) = manifest.check_profile(id, &record.installation_id, encrypted)?;
        manifest.require_key(db_key)?;
        if bundle_entry.bytes > recovery_bundle::MAX_BYTES {
            return Err(corrupt("the recovery bundle is too large"));
        }
        // Size envelope and peak space before any payload is requested.
        check_database_size(db.bytes)?;
        if db.bytes > capacity_bytes {
            return Err(conflict(
                "reader_capacity_exceeded",
                "the backup set's database is larger than this reader's capacity ceiling",
            ));
        }
        space.before_download(&record, db, bundle_entry, dir)?;

        let database = dir.join("database.vlite");
        let file = create_private_file(&database)
            .inspect_err(note_local_write)
            .map_err(internal)?;
        let mut writer = Hashing::new(BufWriter::new(file));
        let key = self.object_key(id, &db.sha256);
        // Review F5: each local write of the download reports its failure,
        // still typed, to a watching restore.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        let downloaded = self.data.download(
            &key,
            &mut LocalWrites(&mut inject::DownloadWriter::new(&mut writer, dir)),
            db.bytes,
        );
        #[cfg(not(any(test, feature = "ha-fault-barriers")))]
        let downloaded = self
            .data
            .download(&key, &mut LocalWrites(&mut writer), db.bytes);
        downloaded.map_err(missing)?;
        let (buffered, sha, bytes) = writer.finish();
        let file = buffered
            .into_inner()
            .inspect_err(|error| note_local_write(error.error()))
            .map_err(internal)?;
        file.sync_all()
            .inspect_err(note_local_write)
            .map_err(internal)?;
        drop(file);
        if bytes != db.bytes || sha != db.sha256 {
            return Err(corrupt("the database object does not match its hash"));
        }

        let bundle_blob = self
            .data
            .get(
                &self.object_key(id, &bundle_entry.sha256),
                bundle_entry.bytes,
            )
            .map_err(missing)?;
        if bundle_blob.bytes.len() as u64 != bundle_entry.bytes
            || sha_hex(&bundle_blob.bytes) != bundle_entry.sha256
        {
            return Err(corrupt("the recovery bundle does not match its hash"));
        }
        let bundle = recovery_bundle::parse(&bundle_blob.bytes).map_err(corrupt)?;

        if let Some(key) = db_key {
            manifest.check_encrypted_header(&database, key)?;
        }
        let (verification, detail) = verify_snapshot(&database, db_key)?;
        manifest.check_snapshot(&verification, &detail)?;
        if bundle.installation_id != manifest.installation_id
            || bundle.source_lineage != manifest.source_lineage
            || bundle.database_sha256 != db.sha256
            || bundle.policy != manifest.policy
        {
            return Err(corrupt("the recovery bundle belongs to another capture"));
        }
        Ok(Fetched {
            record,
            manifest,
            ha,
            database,
            bundle,
            verification,
        })
    }

    fn catalog(&self, now: u64) -> Result<(Catalog, String), ApiError> {
        let key = self.catalog_key();
        for _ in 0..3 {
            match self.meta.get(&key, META_MAX) {
                Ok(blob) => {
                    let catalog: Catalog = decode(&key, &blob.bytes)?;
                    if catalog.schema != CATALOG_SCHEMA {
                        return Err(invalid(&key, "unsupported schema"));
                    }
                    return Ok((catalog, blob.etag));
                }
                Err(StoreError::NotFound) => {
                    let catalog = Catalog {
                        schema: CATALOG_SCHEMA.into(),
                        revision: 0,
                        updated_unix_ms: now,
                        decision: None,
                    };
                    match self.meta.put(&key, &encode(&catalog)?, Cond::Create) {
                        Ok(etag) => return Ok((catalog, etag)),
                        Err(StoreError::Conflict | StoreError::Unknown(_)) => {}
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(StoreError::Unknown(_)) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(unresolved("the retention catalog could not be read"))
    }

    /// Replaces the catalog revision `etag`. A concurrent change stops the
    /// collection; an unknown result is resolved by reading the decision back.
    fn write_catalog(
        &self,
        _: &Janitor,
        catalog: &Catalog,
        etag: &str,
        now: u64,
    ) -> Result<(Catalog, String), ApiError> {
        let key = self.catalog_key();
        match self.meta.put(&key, &encode(catalog)?, Cond::Match(etag)) {
            Ok(etag) => Ok((catalog.clone(), etag)),
            Err(StoreError::Conflict | StoreError::NotFound) => Err(conflict(
                "cloud_collection_conflict",
                "another collection changed the retention catalog; retry",
            )),
            Err(StoreError::Unknown(_)) => {
                let (current, etag) = self.catalog(now)?;
                let mine = current.decision.as_ref().map(|d| &d.id)
                    == catalog.decision.as_ref().map(|d| &d.id)
                    && current.revision == catalog.revision;
                if mine {
                    Ok((current, etag))
                } else {
                    Err(unresolved(
                        "the retention catalog update could not be confirmed",
                    ))
                }
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Moves a set to `delete_pending` (if `why` still applies) and finishes
    /// the deletion. Returns false when the set no longer qualifies.
    fn delete_set(
        &self,
        janitor: &Janitor,
        id: &str,
        why: &Condemn,
        now: u64,
    ) -> Result<bool, ApiError> {
        if matches!(why, Condemn::Retention(..)) && !self.reader_pin_names(id)?.is_empty() {
            return Ok(false);
        }
        let (record, step) = self.update(id, now, |record, _| {
            let condemn = match (record.state, why) {
                (SetState::Published, Condemn::Retention(_, seen)) => {
                    record.pins.is_empty() && record.revision == *seen
                }
                (SetState::Staging, Condemn::Orphan(grace_ms)) => {
                    record.updated_unix_ms.saturating_add(*grace_ms) <= now
                }
                (SetState::DeletePending | SetState::Tombstoned, _) => return Ok(Step::Done),
                _ => false,
            };
            if !condemn {
                return Ok(Step::Skip);
            }
            record.state = SetState::DeletePending;
            record.delete_reason = Some(match why {
                Condemn::Retention(decision, _) => format!("retention decision {decision}"),
                Condemn::Orphan(_) => "unpublished staging set past the orphan grace period".into(),
            });
            Ok(Step::Write)
        })?;
        match (step, record.state) {
            (Step::Skip, _) => Ok(false),
            (_, SetState::Tombstoned) => Ok(true),
            _ => {
                self.finish_delete(janitor, id, now)?;
                Ok(true)
            }
        }
    }

    fn data_names(&self, id: &str) -> Result<Vec<String>, ApiError> {
        let dir = self.set_dir(id);
        let mut names = self.data.list(&dir)?;
        if self.shared {
            let (record, tombstone) = (self.record_key(id), self.tombstone_key(id));
            names.retain(|name| *name != record && *name != tombstone);
        }
        Ok(names)
    }

    /// Deletes a set's data objects, manifest first. Returns the count.
    fn sweep(&self, _: &Janitor, id: &str) -> Result<usize, ApiError> {
        let manifest = self.manifest_key(id);
        let mut names = self.data_names(id)?;
        names.sort_by_key(|name| *name != manifest);
        for name in &names {
            self.data.delete(name)?;
        }
        Ok(names.len())
    }

    fn mark(&self, _: &Janitor, id: &str) -> Result<(), ApiError> {
        match self.meta.put(&self.tombstone_key(id), b"", Cond::Create) {
            Ok(_) | Err(StoreError::Conflict) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Sweeps a `delete_pending` set and tombstones it. Reader pin objects are
    /// listed only after the set left `published`, so a reader pin this list
    /// misses was created later and withdrawn by [`Sets::pin_reader`].
    fn finish_delete(&self, janitor: &Janitor, id: &str, now: u64) -> Result<(), ApiError> {
        if !self.reader_pin_names(id)?.is_empty() {
            return Err(conflict(
                "cloud_set_pinned",
                "a reader still pins the backup set; deletion resumes once it is released",
            ));
        }
        self.sweep(janitor, id)?;
        self.update(id, now, |record, _| match record.state {
            SetState::DeletePending => {
                record.state = SetState::Tombstoned;
                record.pins.clear();
                Ok(Step::Write)
            }
            SetState::Tombstoned => Ok(Step::Done),
            _ => Err(conflict(
                "cloud_conflict",
                "the backup set left delete_pending unexpectedly",
            )),
        })?;
        self.mark(janitor, id)
    }

    /// DD-009 S6 slice B: classifies the target from its own records before
    /// a collection pass reads its catalog (which can create it) or changes
    /// anything, whatever profile the calling server has. A record naming a
    /// writer profile refuses: a managed target's archive is
    /// quarantine-only. So does managed writer history beside a missing or
    /// unmarked record, found by one bounded listing of `writer-attempts/`:
    /// known managed history never downgrades on a later missing or
    /// re-created record. A record or listing that cannot be read refuses
    /// with its own error.
    fn janitor(&self) -> Result<Janitor, ApiError> {
        let authority = self.read_authority()?;
        if authority
            .as_ref()
            .is_some_and(|observed| observed.record.writer_profile.is_some())
        {
            return Err(collection_disabled(
                "the target's writer authority names a DD-009 disposable writer profile: its archive is quarantine-only and is never collected",
            ));
        }
        let history = format!("{}{WRITER_ATTEMPTS}", self.prefix);
        if !self.meta.list_page(&history, None, 1)?.names.is_empty() {
            return Err(collection_disabled(&format!(
                "the target holds managed writer history under {WRITER_ATTEMPTS}: its archive is quarantine-only and is never collected, even after its authority record is lost or re-created without a profile"
            )));
        }
        Ok(Janitor { authority })
    }

    /// Janitor pass: resumes an interrupted retention decision, removes
    /// expired own staging sets, finishes pending deletions, sweeps objects a
    /// stale writer added after a tombstone and, when enabled, applies
    /// retention. Per-set failures are reported and do not stop the pass.
    /// A target that is not classified legacy first ([`Sets::janitor`]) is
    /// refused before its catalog is read, and nothing is changed.
    pub(super) fn collect(
        &self,
        installation: &str,
        retention: &Retention,
        now: u64,
    ) -> Result<Collection, ApiError> {
        let mut out = Collection::default();
        // Only the prefix owner collects: a restored copy pointed at the old
        // prefix must never apply its retention to the original's sets.
        if self.owner()?.is_some_and(|owner| owner != installation) {
            return Err(prefix_owned());
        }
        let janitor = self.janitor()?;
        let (mut catalog, mut etag) = self.catalog(now)?;
        let protected: Vec<String> = janitor
            .authority
            .iter()
            .flat_map(|observed| observed.record.head.iter().chain(&observed.record.base))
            .map(|head| head.set_id.clone())
            .collect();
        if let Some(decision) = catalog.decision.clone() {
            for victim in &decision.delete {
                if protected.contains(&victim.set_id) {
                    out.skipped.push(victim.set_id.clone());
                    continue;
                }
                let (id, why) = (
                    &victim.set_id,
                    Condemn::Retention(&decision.id, &victim.revision),
                );
                match self.delete_set(&janitor, id, &why, now) {
                    Ok(true) => out.resumed.push(id.clone()),
                    Ok(false) => out.skipped.push(id.clone()),
                    Err(e) => out.fail(id, e),
                }
            }
            catalog.decision = None;
            catalog.revision += 1;
            catalog.updated_unix_ms = now;
            (catalog, etag) = self.write_catalog(&janitor, &catalog, &etag, now)?;
        }

        let listing = self.list()?;
        let grace_ms = retention.orphan_grace_hours.saturating_mul(3_600_000);
        for listed in &listing.sets {
            let id = &listed.set_id;
            if protected.contains(id) {
                continue;
            }
            let Some(record) = &listed.record else {
                out.unreadable.push(id.clone());
                continue;
            };
            let result = match record.state {
                SetState::Staging
                    if record.installation_id == installation
                        && record.updated_unix_ms.saturating_add(grace_ms) <= now =>
                {
                    self.delete_set(&janitor, id, &Condemn::Orphan(grace_ms), now)
                        .map(|done| {
                            if done {
                                out.orphans_deleted.push(id.clone());
                            }
                        })
                }
                SetState::DeletePending => self
                    .finish_delete(&janitor, id, now)
                    .map(|()| out.deleted.push(id.clone())),
                SetState::Tombstoned => self.sweep(&janitor, id).and_then(|swept| {
                    if swept > 0 {
                        out.swept.push(id.clone());
                    }
                    self.mark(&janitor, id)
                }),
                _ => Ok(()),
            };
            if let Err(e) = result {
                out.fail(id, e);
            }
        }
        for (id, data) in &listing.tombstoned {
            if *data > 0 && !protected.contains(id) {
                match self.sweep(&janitor, id) {
                    Ok(_) => out.swept.push(id.clone()),
                    Err(e) => out.fail(id, e),
                }
            }
        }

        if !retention.enabled {
            return Ok(out);
        }
        let reader_pinned = match self.reader_pinned_sets() {
            Ok(sets) => sets,
            Err(error) => {
                out.fail("", error);
                return Ok(out);
            }
        };
        let published: Vec<(&String, &Record)> = listing
            .sets
            .iter()
            .filter_map(|l| l.record.as_ref().map(|r| (&l.set_id, r)))
            .filter(|(_, r)| r.state == SetState::Published && r.installation_id == installation)
            .collect();
        // The newest ever-verified set is the hard guarantee (it holds across
        // stale decisions); the newest set whose latest drill passed is also
        // kept so a failed recheck never leaves only a failing set protected.
        let newest_verified = published
            .iter()
            .find(|(_, r)| r.verified_unix_ms.is_some())
            .map(|(id, _)| *id);
        let newest_passing = published
            .iter()
            .find(|(_, r)| r.last_drill.as_ref().is_some_and(|d| d.ok))
            .map(|(id, _)| *id);
        let keep_ms = retention.keep_days.saturating_mul(86_400_000);
        let (mut delete, mut survivors) = (Vec::new(), Vec::new());
        for (index, (id, record)) in published.iter().enumerate() {
            let protected = protected.contains(id)
                || index < retention.keep_sets
                || now.saturating_sub(record.created_unix_ms) < keep_ms
                || !record.pins.is_empty()
                || reader_pinned.contains(*id)
                || Some(*id) == newest_verified
                || Some(*id) == newest_passing;
            if protected {
                survivors.push((*id).clone());
            } else {
                delete.push(Victim {
                    set_id: (*id).clone(),
                    revision: record.revision.clone(),
                });
            }
        }
        if delete.is_empty() {
            return Ok(out);
        }
        let decision = Decision {
            id: random_hex()?,
            created_unix_ms: now,
            delete,
            survivors,
        };
        catalog.decision = Some(decision.clone());
        catalog.revision += 1;
        catalog.updated_unix_ms = now;
        (catalog, etag) = self.write_catalog(&janitor, &catalog, &etag, now)?;
        out.decision = Some(decision.id.clone());
        for victim in &decision.delete {
            let (id, why) = (
                &victim.set_id,
                Condemn::Retention(&decision.id, &victim.revision),
            );
            match self.delete_set(&janitor, id, &why, now) {
                Ok(true) => out.deleted.push(id.clone()),
                Ok(false) => out.skipped.push(id.clone()),
                Err(e) => out.fail(id, e),
            }
        }
        catalog.decision = None;
        catalog.revision += 1;
        catalog.updated_unix_ms = now;
        if let Err(e) = self.write_catalog(&janitor, &catalog, &etag, now) {
            // The next pass resumes the recorded decision.
            out.fail("", e);
        }
        Ok(out)
    }
}

// ------------------------------------------------------------------- fake

/// Deterministic in-memory store with fault injection for protocol tests.
#[cfg(test)]
pub(super) mod fake {
    use super::*;

    /// Authorizes every publication write.
    pub fn open() -> Result<(), ApiError> {
        Ok(())
    }

    /// A policy capture for manifests built directly in tests.
    pub fn policy_capture() -> PolicyCapture {
        PolicyCapture {
            revision_unix_ms: Some(1),
            sha256: sha_hex(b"test policy"),
            retention_enabled: false,
            keep_sets: 3,
            keep_days: 30,
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Op {
        Get,
        Put,
        Delete,
        List,
    }

    /// `Before`: unknown result, not applied. `After`: applied, then an
    /// unknown result. `Refuse`: a definite failure, not applied.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Fault {
        Before,
        After,
        Refuse,
    }

    struct Rule {
        op: Op,
        needle: String,
        fault: Fault,
        skip: usize,
        times: usize,
    }

    type Hook = (Op, String, Box<dyn FnOnce() + Send>);
    type NthHook = (usize, Box<dyn FnOnce() + Send>);

    #[derive(Default)]
    pub struct Memory {
        objects: Mutex<BTreeMap<String, (Vec<u8>, u64)>>,
        counter: AtomicU64,
        rules: Mutex<Vec<Rule>>,
        hook: Mutex<Option<Hook>>,
        nth: Mutex<Option<NthHook>>,
    }

    impl Memory {
        /// Fails the matching operations after skipping `skip` of them.
        pub fn fault(&self, op: Op, needle: &str, fault: Fault, skip: usize, times: usize) {
            self.rules.lock().unwrap().push(Rule {
                op,
                needle: needle.into(),
                fault,
                skip,
                times,
            });
        }

        /// Runs `f` once, just before the next matching operation.
        pub fn hook(&self, op: Op, needle: &str, f: impl FnOnce() + Send + 'static) {
            *self.hook.lock().unwrap() = Some((op, needle.into(), Box::new(f)));
        }

        /// Runs `f` once, just before the operation that has `n` operations
        /// of any kind ahead of it. Operations `f` itself issues are not
        /// counted, so a loop over `n` visits every step between two calls.
        pub fn hook_nth(&self, n: usize, f: impl FnOnce() + Send + 'static) {
            *self.nth.lock().unwrap() = Some((n, Box::new(f)));
        }

        /// Drops a pending `hook_nth` closure; true when it had not run.
        pub fn disarm_nth(&self) -> bool {
            self.nth.lock().unwrap().take().is_some()
        }

        pub fn names(&self) -> Vec<String> {
            self.objects.lock().unwrap().keys().cloned().collect()
        }

        pub fn raw(&self, name: &str) -> Option<Vec<u8>> {
            self.objects
                .lock()
                .unwrap()
                .get(name)
                .map(|(b, _)| b.clone())
        }

        pub fn remove(&self, name: &str) {
            self.objects.lock().unwrap().remove(name);
        }

        pub fn set_raw(&self, name: &str, bytes: &[u8]) {
            let tag = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
            self.objects
                .lock()
                .unwrap()
                .insert(name.into(), (bytes.to_vec(), tag));
        }

        fn check(&self, op: Op, name: &str) -> Option<Fault> {
            let nth = {
                let mut slot = self.nth.lock().unwrap();
                match slot.as_mut() {
                    Some((0, _)) => slot.take().map(|(_, f)| f),
                    Some((n, _)) => {
                        *n -= 1;
                        None
                    }
                    None => None,
                }
            };
            if let Some(f) = nth {
                f();
            }
            let hook = {
                let mut slot = self.hook.lock().unwrap();
                if slot
                    .as_ref()
                    .is_some_and(|(o, n, _)| *o == op && name.contains(n.as_str()))
                {
                    slot.take()
                } else {
                    None
                }
            };
            if let Some((_, _, f)) = hook {
                f();
            }
            let mut rules = self.rules.lock().unwrap();
            for rule in rules.iter_mut() {
                if rule.op == op && rule.times > 0 && name.contains(rule.needle.as_str()) {
                    if rule.skip > 0 {
                        rule.skip -= 1;
                        continue;
                    }
                    rule.times -= 1;
                    return Some(rule.fault);
                }
            }
            None
        }

        fn read_fault(fault: Option<Fault>) -> Result<(), StoreError> {
            match fault {
                None => Ok(()),
                Some(Fault::Refuse) => Err(StoreError::Failed("injected refusal".into())),
                Some(_) => Err(StoreError::Unknown("injected".into())),
            }
        }

        fn etag(tag: u64) -> String {
            format!("\"{tag}\"")
        }
    }

    impl ObjectStore for Memory {
        fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
            Self::read_fault(self.check(Op::Get, name))?;
            let objects = self.objects.lock().unwrap();
            let (bytes, tag) = objects.get(name).ok_or(StoreError::NotFound)?;
            if bytes.len() as u64 > max {
                return Err(StoreError::TooLarge);
            }
            Ok(Blob {
                bytes: bytes.clone(),
                etag: Self::etag(*tag),
            })
        }

        fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
            let blob = self.get(name, max)?;
            out.write_all(&blob.bytes)
                .map_err(|e| StoreError::Failed(e.to_string()))?;
            Ok(blob.bytes.len() as u64)
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            let fault = self.check(Op::Put, name);
            match fault {
                Some(Fault::Before) => return Err(StoreError::Unknown("injected".into())),
                Some(Fault::Refuse) => return Err(StoreError::Failed("injected refusal".into())),
                _ => {}
            }
            let mut objects = self.objects.lock().unwrap();
            match (cond, objects.get(name)) {
                (Cond::Create, Some(_)) => return Err(StoreError::Conflict),
                (Cond::Match(_), None) => return Err(StoreError::Conflict),
                (Cond::Match(etag), Some((_, tag))) if Self::etag(*tag) != etag => {
                    return Err(StoreError::Conflict);
                }
                _ => {}
            }
            let tag = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
            objects.insert(name.into(), (bytes.to_vec(), tag));
            if fault == Some(Fault::After) {
                return Err(StoreError::Unknown("injected".into()));
            }
            Ok(Self::etag(tag))
        }

        fn put_file(
            &self,
            name: &str,
            path: &FilePath,
            cond: Cond<'_>,
        ) -> Result<String, StoreError> {
            let bytes = std::fs::read(path).map_err(|e| StoreError::Failed(e.to_string()))?;
            self.put(name, &bytes, cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            Self::read_fault(self.check(Op::Delete, name))?;
            self.objects.lock().unwrap().remove(name);
            Ok(())
        }

        fn delete_if_match(&self, name: &str, etag: &str) -> Result<(), StoreError> {
            validate_delete_etag(etag)?;
            let fault = self.check(Op::Delete, name);
            if fault != Some(Fault::After) {
                Self::read_fault(fault)?;
            }
            let mut objects = self.objects.lock().unwrap();
            if let Some((_, tag)) = objects.get(name) {
                if Self::etag(*tag) != etag {
                    return Err(StoreError::Conflict);
                }
                objects.remove(name);
            }
            Self::read_fault(fault)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            Self::read_fault(self.check(Op::List, prefix))?;
            Ok(self
                .objects
                .lock()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect())
        }
    }

    /// Test-only tenant grant model, not proof of Azure enforcement.
    pub struct Scoped {
        inner: Arc<Memory>,
        writable: Option<String>,
        readable: String,
        denied: Mutex<Vec<String>>,
    }

    impl Scoped {
        pub fn new(inner: Arc<Memory>, writable: Option<String>, readable: &str) -> Self {
            assert!(!readable.is_empty() && readable != "/" && readable.ends_with('/'));
            Self {
                inner,
                writable,
                readable: readable.into(),
                denied: Mutex::new(Vec::new()),
            }
        }

        pub fn take_denials(&self) -> Vec<String> {
            std::mem::take(&mut *self.denied.lock().unwrap())
        }

        fn check(&self, op: &'static str, name: &str, write: bool) -> Result<(), StoreError> {
            let allowed = name.starts_with(&self.readable)
                && (!write
                    || self
                        .writable
                        .as_ref()
                        .is_some_and(|prefix| name.starts_with(prefix)));
            if allowed {
                Ok(())
            } else {
                let reason = format!("{op} denied: {name}");
                self.denied.lock().unwrap().push(reason.clone());
                Err(StoreError::Failed(reason))
            }
        }
    }

    impl ObjectStore for Scoped {
        fn get(&self, name: &str, max: u64) -> Result<Blob, StoreError> {
            self.check("get", name, false)?;
            self.inner.get(name, max)
        }

        fn download(&self, name: &str, out: &mut dyn Write, max: u64) -> Result<u64, StoreError> {
            self.check("download", name, false)?;
            self.inner.download(name, out, max)
        }

        fn put(&self, name: &str, bytes: &[u8], cond: Cond<'_>) -> Result<String, StoreError> {
            self.check("put", name, true)?;
            self.inner.put(name, bytes, cond)
        }

        fn put_file(
            &self,
            name: &str,
            path: &FilePath,
            cond: Cond<'_>,
        ) -> Result<String, StoreError> {
            self.check("put_file", name, true)?;
            self.inner.put_file(name, path, cond)
        }

        fn delete(&self, name: &str) -> Result<(), StoreError> {
            self.check("delete", name, true)?;
            self.inner.delete(name)
        }

        fn delete_if_match(&self, name: &str, etag: &str) -> Result<(), StoreError> {
            self.check("delete", name, true)?;
            self.inner.delete_if_match(name, etag)
        }

        fn list(&self, prefix: &str) -> Result<Vec<String>, StoreError> {
            self.check("list", prefix, false)?;
            self.inner.list(prefix)
        }
    }

    /// `sets` as a reader sees it: coordination writes only under the
    /// reader-pin path and no data writes.
    pub fn reader_view(meta: &Arc<Memory>, data: &Arc<Memory>, prefix: &str) -> Sets {
        let meta = Scoped::new(meta.clone(), Some(format!("{prefix}reader-pins/")), prefix);
        let data = Scoped::new(data.clone(), None, prefix);
        Sets::new(Arc::new(meta), Arc::new(data), false, prefix.into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::authority::{AuthorityError, AuthorityStore, Claim, Phase};
    use super::fake::{Fault, Memory, Op, open};
    use super::*;

    /// DD-009 S6 slice B: quarantine-only collection (decision 24(h)).
    mod quarantine;

    const INSTALL: &str = "0123456789abcdef";
    const HOUR: u64 = 3_600_000;
    const BASE: u64 = 1_700_000_000_000;

    #[test]
    fn ha_off_manifest_wire_unchanged() {
        // Captured from the legacy pretty-JSON serializer before adding HA.
        let golden = r#"{
  "schema": "vlite.cloud-backup-manifest/1",
  "set_id": "20231114T221320Z-0123456789abcdef",
  "installation_id": "0123456789abcdef",
  "created_unix_ms": 1700000000000,
  "vlite_version": "0.7.8",
  "source_lineage": "fedcba9876543210",
  "encrypted": false,
  "rekey_only": true,
  "database": {
    "format_version": 1,
    "dimensions": 3,
    "live_records": 5,
    "commits": 5,
    "collections": 0,
    "open_imports": 0,
    "bytes": 1024,
    "crc32": 42
  },
  "objects": [
    {
      "role": "database",
      "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "bytes": 1024
    },
    {
      "role": "recovery_bundle",
      "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "bytes": 256
    }
  ],
  "policy": {
    "revision_unix_ms": 1,
    "sha256": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    "retention_enabled": false,
    "keep_sets": 3,
    "keep_days": 30
  }
}"#;
        let manifest = parse_manifest(golden.as_bytes()).unwrap();
        manifest
            .check(&manifest.set_id, &manifest.installation_id)
            .unwrap();
        assert_eq!(encode(&manifest).unwrap(), golden.as_bytes());
    }

    /// ITEM-010: the encrypted HA snapshot checks (`verify_snapshot` of the
    /// staged copy and `Upload::check_database` before upload) run beside the
    /// open database and must not hold a second full set of payloads.
    #[test]
    fn encrypted_verify_snapshot_does_not_retain_payloads() {
        use crate::maintenance::heavy;
        let dir = tempfile::tempdir().unwrap();
        let key = heavy::key();
        let path = heavy::create(dir.path(), Some(&key), false);
        let expected = (
            maintenance::verify_with_key(&path, &key).unwrap(),
            maintenance::inspect_detail_with_key(&path, &key).unwrap(),
        );
        let (checked, peak) = heavy::peak(|| verify_snapshot(&path, Some(&key)));
        assert_eq!(checked.unwrap(), expected);
        heavy::assert_bounded(peak, "verify_snapshot");
        let err = verify_snapshot(&path, Some(&crate::EncryptionKey::from_bytes([8; 32])))
            .err()
            .unwrap();
        assert!(err.message.contains("failed verification"), "{err:?}");
    }

    #[test]
    fn encrypted_check_database_does_not_retain_payloads() {
        use crate::maintenance::heavy;
        let dir = tempfile::tempdir().unwrap();
        let key = heavy::key();
        let path = heavy::create(dir.path(), Some(&key), false);
        let verification = maintenance::verify_with_key(&path, &key).unwrap();
        let detail = maintenance::inspect_detail_with_key(&path, &key).unwrap();
        let database = Upload::file(ROLE_DATABASE, path.clone()).unwrap();
        let uploads = vec![database, Upload::bytes(ROLE_BUNDLE, b"{}".to_vec())];
        let id = new_set_id(BASE).unwrap();
        let mut manifest = Manifest::new(
            &id,
            INSTALL,
            BASE,
            &verification,
            &detail,
            &uploads,
            fake::policy_capture(),
        );
        manifest.encrypted = true;
        manifest.database.header_sha256 = Some(encrypted_header_sha256(&path, &key).unwrap());
        let (checked, peak) = heavy::peak(|| uploads[0].check_database(&manifest, Some(&key)));
        checked.unwrap();
        heavy::assert_bounded(peak, "check_database");

        // The same check still refuses a manifest that differs from the copy.
        manifest.database.live_records += 1;
        let err = uploads[0]
            .check_database(&manifest, Some(&key))
            .err()
            .unwrap();
        assert!(err.message.contains("differs from its manifest"), "{err:?}");
    }

    struct Env {
        meta: Arc<Memory>,
        data: Arc<Memory>,
        sets: Sets,
        db: tempfile::TempDir,
    }

    fn setup() -> Env {
        let meta = Arc::new(Memory::default());
        let data = Arc::new(Memory::default());
        let sets = Sets::new(meta.clone(), data.clone(), false, "vlite/prod/".into());
        let db = tempfile::tempdir().unwrap();
        let path = db.path().join("source.vlite");
        let mut database = Database::create(&path, 3).unwrap();
        for id in 1..=5u64 {
            database
                .put(id, &[id as f32, 0.5, -1.0], format!("p{id}").as_bytes())
                .unwrap();
        }
        drop(database);
        Env {
            meta,
            data,
            sets,
            db,
        }
    }

    fn bundle_bytes(lineage: Option<u64>, database_sha256: &str) -> Vec<u8> {
        let config: recovery_bundle::Config = serde_json::from_value(json!({
            "tenants": [], "accounts": [], "credentials": [],
            "webhook_subscriptions": 0, "secret_references": [],
            "excluded": recovery_bundle::EXCLUDED,
        }))
        .unwrap();
        let policy = fake::policy_capture();
        let bundle =
            recovery_bundle::bundle(config, INSTALL, lineage, database_sha256, policy, None, 1);
        serde_json::to_vec(&bundle).unwrap()
    }

    fn prepare(env: &Env, now: u64) -> (Manifest, Vec<Upload>) {
        prepare_as(env, now, &new_set_id(now).unwrap())
    }

    fn prepare_as(env: &Env, now: u64, id: &str) -> (Manifest, Vec<Upload>) {
        let path = env.db.path().join("source.vlite");
        let verification = maintenance::verify(&path).unwrap();
        let detail = maintenance::inspect_detail(&path).unwrap();
        let database = Upload::file(ROLE_DATABASE, path).unwrap();
        let bundle = bundle_bytes(detail.lineage, &database.sha256);
        let uploads = vec![database, Upload::bytes(ROLE_BUNDLE, bundle)];
        let manifest = Manifest::new(
            id,
            INSTALL,
            now,
            &verification,
            &detail,
            &uploads,
            fake::policy_capture(),
        );
        (manifest, uploads)
    }

    fn setup_ha(env: &Env) -> (Arc<AuthorityStore>, Claim) {
        let lineage = maintenance::inspect_detail(env.db.path().join("source.vlite"))
            .unwrap()
            .lineage
            .map(lineage_hex)
            .unwrap();
        let authority = Arc::new(AuthorityStore::new(
            env.meta.clone(),
            env.sets.prefix.clone(),
        ));
        let prepared = authority.create(INSTALL, "scope", &lineage).unwrap();
        let (claim, _) = authority.claim(&prepared, BASE).unwrap();
        (authority, claim)
    }

    fn prepare_ha(
        env: &Env,
        authority: &AuthorityStore,
        claim: &Claim,
        now: u64,
    ) -> (HaManifest, Vec<Upload>) {
        let record = authority.read().unwrap().record;
        let (manifest, uploads) = prepare(env, now);
        (
            HaManifest {
                schema: HA_MANIFEST_SCHEMA.into(),
                authority: HaIdentity {
                    writer_id: claim.writer_id.clone(),
                    epoch: claim.epoch,
                    scope_id: record.scope_id,
                    lineage: record.lineage,
                },
                manifest,
            },
            uploads,
        )
    }

    #[test]
    fn ha_fetch_verifies_envelope_and_returns_identity() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        env.sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
            .unwrap();
        let id = &manifest.manifest.set_id;
        let pin = env.sets.pin(id, "fetch", PinKind::Operation, BASE).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let fetched = env.sets.fetch(id, &pin.id, dir.path()).unwrap();
        assert_eq!(fetched.ha, Some(manifest.authority.clone()));
        assert_eq!(fetched.manifest, manifest.manifest);
        let mut bad = manifest.clone();
        bad.authority.lineage = "f".repeat(16);
        let bytes = encode(&bad).unwrap();
        env.data.set_raw(&env.sets.manifest_key(id), &bytes);
        let mut record = record(&env, id);
        record.manifest_sha256 = sha_hex(&bytes);
        env.meta
            .set_raw(&env.sets.record_key(id), &encode(&record).unwrap());
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            env.sets.fetch(id, &pin.id, dir.path()).err().unwrap().code,
            "cloud_set_corrupt"
        );
    }

    #[test]
    fn retention_protects_authority_head_and_base_and_fails_closed() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (base, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let current = env
            .sets
            .publish_ha(&authority, &claim, &base, &uploads, BASE, &open)
            .unwrap();
        let prepared = authority
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        let (claim, _) = authority.claim(&prepared, BASE + 1).unwrap();
        let (head, uploads) = prepare_ha(&env, &authority, &claim, BASE + 1);
        env.sets
            .publish_ha(&authority, &claim, &head, &uploads, BASE + 1, &open)
            .unwrap();
        let victim = publish(&env, BASE + 2);
        publish(&env, BASE + 3);
        let mut policy = retention(true);
        policy.keep_sets = 1;
        policy.keep_days = 0;
        let catalog = Catalog {
            schema: CATALOG_SCHEMA.into(),
            revision: 1,
            updated_unix_ms: BASE,
            decision: Some(Decision {
                id: "interrupted".into(),
                created_unix_ms: BASE,
                delete: [&base.manifest.set_id, &victim]
                    .into_iter()
                    .map(|id| Victim {
                        set_id: id.clone(),
                        revision: record(&env, id).revision,
                    })
                    .collect(),
                survivors: vec![head.manifest.set_id.clone()],
            }),
        };
        let bytes = encode(&catalog).unwrap();
        env.meta.set_raw(&env.sets.catalog_key(), &bytes);
        let (staging, uploads) = prepare(&env, BASE + 4);
        env.data
            .fault(Op::Put, "manifest.json", Fault::Refuse, 0, 1);
        assert!(
            env.sets
                .publish(&staging, &uploads, BASE + 4, &open)
                .is_err()
        );
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, 0, 1);
        // DD-009 S6 slice B: an unreadable authority leaves the target
        // unclassified, so the whole pass refuses before the catalog and
        // touches nothing. It used to collect the orphan and skip retention.
        let error = env
            .sets
            .collect(INSTALL, &policy, BASE + 10 * HOUR)
            .unwrap_err();
        assert_eq!(error.code, "writer_authority_unavailable");
        assert_eq!(record(&env, &staging.set_id).state, SetState::Staging);
        assert_eq!(env.meta.raw(&env.sets.catalog_key()).unwrap(), bytes);
        assert_eq!(record(&env, &victim).state, SetState::Published);
        let out = env
            .sets
            .collect(INSTALL, &policy, BASE + 10 * HOUR)
            .unwrap();
        assert!(out.failures.is_empty());
        assert!(out.resumed.contains(&victim));
        assert!(out.skipped.contains(&base.manifest.set_id));
        assert_eq!(out.orphans_deleted, vec![staging.set_id]);
        for id in [&base.manifest.set_id, &head.manifest.set_id] {
            assert_eq!(record(&env, id).state, SetState::Published);
        }
        let mut pending = record(&env, &base.manifest.set_id);
        pending.state = SetState::DeletePending;
        env.meta.set_raw(
            &env.sets.record_key(&pending.set_id),
            &encode(&pending).unwrap(),
        );
        let out = env
            .sets
            .collect(INSTALL, &policy, BASE + 11 * HOUR)
            .unwrap();
        assert!(out.deleted.is_empty());
        assert_eq!(record(&env, &pending.set_id).state, SetState::DeletePending);
        assert!(data_objects(&env, &pending.set_id) > 0);
    }

    #[test]
    fn ha_manifest_is_distinct_and_profile_checked() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, _) = prepare_ha(&env, &authority, &claim, BASE);
        let bytes = encode(&manifest).unwrap();
        assert_eq!(parse_ha_manifest(&bytes).unwrap(), manifest);
        assert!(parse_manifest(&bytes).is_err());
        assert!(parse_ha_manifest(&encode(&manifest.manifest).unwrap()).is_err());
        let value = serde_json::to_value(&manifest).unwrap();
        for (path, bad) in [
            ("/schema", json!(MANIFEST_SCHEMA)),
            ("/authority/writer_id", json!("A".repeat(32))),
            ("/authority/epoch", json!(0)),
            ("/authority/scope_id", json!("../scope")),
            ("/authority/lineage", json!("f".repeat(16))),
            ("/manifest/schema", json!(HA_MANIFEST_SCHEMA)),
            ("/manifest/set_id", json!("../set")),
            ("/manifest/encrypted", json!(true)),
            ("/manifest/rekey_only", json!(false)),
            ("/manifest/policy/keep_sets", json!(0)),
            ("/manifest/objects/0/sha256", json!("bad")),
        ] {
            let mut changed = value.clone();
            *changed.pointer_mut(path).unwrap() = bad;
            assert!(
                parse_ha_manifest(&serde_json::to_vec(&changed).unwrap()).is_err(),
                "{path}"
            );
        }
        for path in ["", "/authority", "/manifest"] {
            let mut changed = value.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unknown".into(), json!(true));
            assert!(parse_ha_manifest(&serde_json::to_vec(&changed).unwrap()).is_err());
        }
    }

    #[test]
    fn first_baseline_moves_recovering_to_serving() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        assert_eq!(authority.read().unwrap().record.phase, Phase::Recovering);
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
        for now in [BASE, BASE + 1000] {
            let (manifest, uploads) = prepare_ha(&env, &authority, &claim, now);
            let published = env
                .sets
                .publish_ha(&authority, &claim, &manifest, &uploads, now, &open)
                .unwrap();
            assert_eq!(published.record.phase, Phase::Serving);
            assert_eq!(published.record.epoch, claim.epoch);
            assert_eq!(published.record.writer_id.as_ref(), Some(&claim.writer_id));
            let head = published.record.head.as_ref().unwrap();
            assert_eq!(head.set_id, manifest.manifest.set_id);
            assert_eq!(head.manifest_sha256, sha_hex(&encode(&manifest).unwrap()));
            assert_eq!(head.sequence, manifest.manifest.database.commits);
            assert_eq!(head.chain_sha256, uploads[0].sha256);
            assert!(head.index_sha256.is_none());
            let (resolved, record, fetched) =
                env.sets.resolve_ha_baseline(&authority).unwrap().unwrap();
            assert_eq!(resolved, published);
            assert_eq!(record.state, SetState::Published);
            assert_eq!(fetched, manifest);
        }
    }

    #[test]
    fn head_cannot_escape_through_new_baseline() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (first, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        env.sets
            .publish_ha(&authority, &claim, &first, &uploads, BASE, &open)
            .unwrap();
        let (orphan, uploads) = prepare_ha(&env, &authority, &claim, BASE + 1000);
        let rival = authority.clone();
        let key = format!("{}authority.json", env.sets.prefix);
        env.meta.hook(Op::Put, &key, move || {
            let current = rival.read().unwrap();
            let prepared = rival
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
            rival.claim(&prepared, BASE + 1).unwrap();
        });
        let error = env
            .sets
            .publish_ha(&authority, &claim, &orphan, &uploads, BASE + 1000, &open)
            .unwrap_err();
        assert!(matches!(
            error,
            HaPublicationError::Authority(error)
                if matches!(*error, AuthorityError::Fenced { observed_epoch: 2 })
        ));
        assert_eq!(
            record(&env, &orphan.manifest.set_id).state,
            SetState::Published
        );
        let successor = authority.read().unwrap();
        assert_eq!(successor.record.epoch, 2);
        assert_eq!(successor.record.phase, Phase::Recovering);
        assert_eq!(
            successor.record.base.as_ref().unwrap().set_id,
            first.manifest.set_id
        );
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
        let (stale, uploads) = prepare_ha(&env, &authority, &claim, BASE + 2000);
        let before = (env.meta.names(), env.data.names());
        assert!(matches!(
            env.sets
                .publish_ha(&authority, &claim, &stale, &uploads, BASE + 2000, &open),
            Err(HaPublicationError::Authority(error))
                if matches!(*error, AuthorityError::Fenced { observed_epoch: 2 })
        ));
        assert_eq!((env.meta.names(), env.data.names()), before);
        assert_eq!(authority.read().unwrap(), successor);
    }

    #[test]
    fn orphan_published_set_not_selected() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (first, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let committed = env
            .sets
            .publish_ha(&authority, &claim, &first, &uploads, BASE, &open)
            .unwrap();
        let (orphan, uploads) = prepare_ha(&env, &authority, &claim, BASE + 1000);
        env.meta
            .fault(Op::Put, "authority.json", Fault::Before, 0, 1);
        let error = env
            .sets
            .publish_ha(&authority, &claim, &orphan, &uploads, BASE + 1000, &open)
            .unwrap_err();
        assert!(matches!(
            error,
            HaPublicationError::Authority(error)
                if matches!(*error, AuthorityError::HeadMoved(ref observed) if *observed == committed)
        ));
        assert_eq!(
            record(&env, &orphan.manifest.set_id).state,
            SetState::Published
        );
        assert_eq!(
            env.sets.list().unwrap().sets[0].set_id,
            orphan.manifest.set_id
        );
        let (resolved, _, manifest) = env.sets.resolve_ha_baseline(&authority).unwrap().unwrap();
        assert_eq!(resolved, committed);
        assert_eq!(manifest, first);
    }

    /// S1 (DD-009 property P), exhaustive over one interleaving family: a
    /// successor transfers and claims just before each coordination-store
    /// operation of an old writer's publication in turn. The old writer
    /// never commits after it, the frozen base is the head the old writer
    /// last committed, and no orphaned set is ever resolved.
    #[test]
    fn transfer_at_every_publication_step_freezes_last_committed_head() {
        let mut steps = 0;
        for n in 0.. {
            let env = setup();
            let (authority, claim) = setup_ha(&env);
            let (first, uploads) = prepare_ha(&env, &authority, &claim, BASE);
            let committed = env
                .sets
                .publish_ha(&authority, &claim, &first, &uploads, BASE, &open)
                .unwrap();
            let (second, uploads) = prepare_ha(&env, &authority, &claim, BASE + 1000);
            let slot = Arc::new(std::sync::Mutex::new(None));
            let (rival, successor) = (authority.clone(), slot.clone());
            env.meta.hook_nth(n, move || {
                let current = rival.read().unwrap();
                let prepared = rival
                    .prepare_transfer(&current, 1, &current.record.revision)
                    .unwrap();
                *successor.lock().unwrap() = Some(rival.claim(&prepared, BASE + 1).unwrap().0);
            });
            let result =
                env.sets
                    .publish_ha(&authority, &claim, &second, &uploads, BASE + 1000, &open);
            if env.meta.disarm_nth() {
                // Every step was visited: the publication committed alone,
                // and a transfer from here freezes its new head.
                assert!(slot.lock().unwrap().is_none());
                let published = result.unwrap();
                let current = authority.read().unwrap();
                assert_eq!(current, published);
                let prepared = authority
                    .prepare_transfer(&current, 1, &current.record.revision)
                    .unwrap();
                assert_eq!(prepared.record.base, published.record.head);
                assert_ne!(prepared.record.base, committed.record.head);
                assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
                break;
            }
            steps += 1;
            assert!(
                matches!(
                    &result,
                    Err(HaPublicationError::Authority(error))
                        if matches!(**error, AuthorityError::Fenced { observed_epoch: 2 })
                ),
                "step {n}: {result:?}"
            );
            let successor = slot.lock().unwrap().take().unwrap();
            let current = authority.read().unwrap();
            assert_eq!(current.record.epoch, 2, "step {n}");
            assert_eq!(current.record.phase, Phase::Recovering, "step {n}");
            assert_eq!(
                current.record.writer_id,
                Some(successor.writer_id),
                "step {n}"
            );
            assert!(current.record.head.is_none(), "step {n}");
            assert_eq!(current.record.base, committed.record.head, "step {n}");
            assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
            assert!(matches!(
                authority.verify_writer(&claim),
                Err(AuthorityError::Fenced { observed_epoch: 2 })
            ));
        }
        assert!(steps >= 4, "only {steps} steps were interleaved");
    }

    /// S1: an old writer delayed after its writer check uploads and
    /// publishes a whole set after a transfer and the successor's claim. The
    /// set is Published and listed newest, yet nothing resolves it: the
    /// successor's base is exactly the head committed before the transfer,
    /// and the successor's own baseline becomes the only head.
    #[test]
    fn delayed_old_publication_after_transfer_is_never_selected() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (first, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let committed = env
            .sets
            .publish_ha(&authority, &claim, &first, &uploads, BASE, &open)
            .unwrap();
        let frozen = committed.record.head.clone().unwrap();
        let (delayed, uploads) = prepare_ha(&env, &authority, &claim, BASE + 5000);
        let slot = Arc::new(std::sync::Mutex::new(None));
        let (rival, successor) = (authority.clone(), slot.clone());
        env.meta.hook(Op::Put, &delayed.manifest.set_id, move || {
            let current = rival.read().unwrap();
            let prepared = rival
                .prepare_transfer(&current, 1, &current.record.revision)
                .unwrap();
            *successor.lock().unwrap() = Some(rival.claim(&prepared, BASE + 1).unwrap().0);
        });
        let error = env
            .sets
            .publish_ha(&authority, &claim, &delayed, &uploads, BASE + 5000, &open)
            .unwrap_err();
        assert!(matches!(
            error,
            HaPublicationError::Authority(error)
                if matches!(*error, AuthorityError::Fenced { observed_epoch: 2 })
        ));
        let successor = slot.lock().unwrap().take().unwrap();
        assert_eq!(
            record(&env, &delayed.manifest.set_id).state,
            SetState::Published
        );
        assert_eq!(
            env.sets.list().unwrap().sets[0].set_id,
            delayed.manifest.set_id
        );
        let current = authority.read().unwrap();
        assert_eq!(current.record.base.as_ref(), Some(&frozen));
        assert!(current.record.head.is_none());
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
        let (own, uploads) = prepare_ha(&env, &authority, &successor, BASE + 2000);
        let served = env
            .sets
            .publish_ha(&authority, &successor, &own, &uploads, BASE + 2000, &open)
            .unwrap();
        assert_eq!(served.record.epoch, 2);
        assert_eq!(served.record.base.as_ref(), Some(&frozen));
        let (resolved, _, manifest) = env.sets.resolve_ha_baseline(&authority).unwrap().unwrap();
        assert_eq!(resolved, served);
        assert_eq!(manifest, own);
        assert_eq!(
            env.sets.list().unwrap().sets[0].set_id,
            delayed.manifest.set_id
        );
    }

    #[test]
    fn baseline_unknown_commit_requires_exact_reference() {
        for fault in [Fault::Before, Fault::After] {
            let env = setup();
            let (authority, claim) = setup_ha(&env);
            let original = authority.read().unwrap();
            let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
            env.meta.fault(Op::Put, "authority.json", fault, 0, 1);
            let result = env
                .sets
                .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open);
            if fault == Fault::After {
                let committed = result.unwrap();
                assert_eq!(authority.read().unwrap(), committed);
                assert_eq!(
                    committed.record.head.unwrap().manifest_sha256,
                    sha_hex(&encode(&manifest).unwrap())
                );
            } else {
                assert!(matches!(
                    result,
                    Err(HaPublicationError::Authority(error))
                        if matches!(*error, AuthorityError::HeadMoved(ref observed) if *observed == original)
                ));
                assert_eq!(authority.read().unwrap(), original);
                assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
            }
        }
    }

    #[test]
    fn baseline_unknown_matching_head_with_other_revision_not_accepted() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let original = authority.read().unwrap();
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let mut competing = original.record.clone();
        competing.phase = Phase::Serving;
        competing.revision = random_hex().unwrap().repeat(2);
        competing.head = Some(super::super::authority::HeadRef {
            epoch: claim.epoch,
            set_id: manifest.manifest.set_id.clone(),
            manifest_sha256: sha_hex(&encode(&manifest).unwrap()),
            index_sha256: None,
            sequence: manifest.manifest.database.commits,
            chain_sha256: uploads[0].sha256.clone(),
        });
        let meta = env.meta.clone();
        let key = format!("{}authority.json", env.sets.prefix);
        let hook_key = key.clone();
        env.meta.hook(Op::Put, &key, move || {
            meta.set_raw(&hook_key, &serde_json::to_vec(&competing).unwrap());
        });
        env.meta.fault(Op::Put, &key, Fault::Before, 0, 1);
        let result = env
            .sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open);
        let readback = authority.read().unwrap();
        assert!(matches!(
            result,
            Err(HaPublicationError::Authority(error))
                if matches!(*error, AuthorityError::HeadMoved(ref observed) if *observed == readback)
        ));
    }

    #[test]
    fn baseline_unknown_unreadable_authority_stays_unresolved() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        env.meta
            .fault(Op::Put, "authority.json", Fault::After, 0, 1);
        env.meta
            .fault(Op::Get, "authority.json", Fault::Before, 1, 1);
        let result = env
            .sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open);
        assert!(matches!(
            result,
            Err(HaPublicationError::Authority(error))
                if matches!(*error, AuthorityError::Unresolved)
        ));
    }

    #[test]
    fn baseline_head_moved_same_writer_requires_rebase() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let original = authority.read().unwrap();
        let (orphan, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let (winner, winner_uploads) = prepare_ha(&env, &authority, &claim, BASE + 1000);
        let winner_id = winner.manifest.set_id.clone();
        let sets = env.sets.clone();
        let rival = authority.clone();
        let rival_claim = claim.clone();
        let key = format!("{}authority.json", env.sets.prefix);
        env.meta.hook(Op::Put, &key, move || {
            sets.publish_ha(
                &rival,
                &rival_claim,
                &winner,
                &winner_uploads,
                BASE + 1000,
                &open,
            )
            .unwrap();
        });
        let result = env
            .sets
            .publish_ha(&authority, &claim, &orphan, &uploads, BASE, &open);
        let committed = authority.read().unwrap();
        assert_ne!(committed.etag, original.etag);
        assert_eq!(committed.record.writer_id, original.record.writer_id);
        assert_eq!(committed.record.epoch, original.record.epoch);
        assert_eq!(committed.record.head.as_ref().unwrap().set_id, winner_id);
        assert!(matches!(
            result,
            Err(HaPublicationError::Authority(ref error))
                if matches!(**error, AuthorityError::HeadMoved(ref observed) if *observed == committed)
        ));
        let api = ApiError::from(result.unwrap_err());
        assert_eq!(api.status, StatusCode::CONFLICT);
        assert_eq!(api.code, "writer_rebase_required");
        let (resolved, _, _) = env.sets.resolve_ha_baseline(&authority).unwrap().unwrap();
        assert_eq!(resolved, committed);
    }

    /// ITEM-007 barrier effect on a serving writer: a hold landing while a
    /// publication is in flight retires the version it read, so that one
    /// publication loses exactly like a rival commit (typed rebase, orphan
    /// set never selected, head unchanged); the writer is not stopped and
    /// its next publication, which re-reads the authority, commits.
    #[test]
    fn a_hold_during_publication_requires_one_rebase_then_publishes() {
        use crate::server::tenant_provisioning::guard::{
            Guards,
            tests::{OPERATION, TENANT},
        };
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let original = authority.read().unwrap();
        let (orphan, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let holder = Guards::new(env.meta.clone(), &env.sets.prefix);
        let key = format!("{}authority.json", env.sets.prefix);
        env.meta.hook(Op::Put, &key, move || {
            holder.hold(TENANT, OPERATION).unwrap();
        });
        let result = env
            .sets
            .publish_ha(&authority, &claim, &orphan, &uploads, BASE, &open);
        let current = authority.read().unwrap();
        assert_eq!(current.record, original.record);
        assert_ne!(current.etag, original.etag);
        let api = ApiError::from(result.unwrap_err());
        assert_eq!(api.status, StatusCode::CONFLICT);
        assert_eq!(api.code, "writer_rebase_required");
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
        let (next, uploads) = prepare_ha(&env, &authority, &claim, BASE + 1000);
        let committed = env
            .sets
            .publish_ha(&authority, &claim, &next, &uploads, BASE + 1000, &open)
            .unwrap();
        let (resolved, _, manifest) = env.sets.resolve_ha_baseline(&authority).unwrap().unwrap();
        assert_eq!(resolved, committed);
        assert_eq!(manifest, next);
    }

    #[test]
    fn ha_baseline_checks_authority_metadata_before_writes() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        for n in 0..5 {
            let mut wrong = manifest.clone();
            match n {
                0 => wrong.manifest.installation_id = "another-installation".into(),
                1 => wrong.authority.scope_id = "another-scope".into(),
                2 => {
                    wrong.authority.lineage = "f".repeat(16);
                    wrong.manifest.source_lineage = Some(wrong.authority.lineage.clone());
                }
                3 => wrong.authority.writer_id = "f".repeat(32),
                _ => wrong.authority.epoch += 1,
            }
            assert!(
                env.sets
                    .publish_ha(&authority, &claim, &wrong, &uploads, BASE, &open)
                    .is_err()
            );
            assert!(
                env.meta
                    .raw(&env.sets.record_key(&wrong.manifest.set_id))
                    .is_none()
            );
        }
        assert!(env.data.names().is_empty());
    }

    #[test]
    fn ha_baseline_resolution_rejects_oversized_published_record() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let published = env
            .sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
            .unwrap();
        let head = published.record.head.as_ref().unwrap();
        let key = env.sets.record_key(&head.set_id);
        env.meta.set_raw(&key, &vec![b'x'; META_MAX as usize + 1]);

        let error = ApiError::from(env.sets.resolve_ha_baseline(&authority).unwrap_err());
        assert_eq!(error.code, "cloud_set_corrupt");
    }

    #[test]
    fn ha_baseline_resolution_preserves_published_record_store_errors() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let published = env
            .sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
            .unwrap();
        let head = published.record.head.as_ref().unwrap();
        let key = env.sets.record_key(&head.set_id);
        for (fault, code) in [
            (Fault::Refuse, "cloud_store_failed"),
            (Fault::Before, "cloud_store_unavailable"),
        ] {
            env.meta.fault(Op::Get, &key, fault, 0, 1);
            let error = ApiError::from(env.sets.resolve_ha_baseline(&authority).unwrap_err());
            assert_eq!(error.code, code, "{fault:?}");
        }
    }

    #[test]
    fn ha_baseline_resolution_checks_exact_hash_and_identity() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let published = env
            .sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
            .unwrap();
        let key = env.sets.manifest_key(&manifest.manifest.set_id);
        let bytes = env.data.raw(&key).unwrap();
        let mut changed = bytes.clone();
        changed.push(b'\n');
        env.data.set_raw(&key, &changed);
        assert!(env.sets.resolve_ha_baseline(&authority).is_err());
        env.data.set_raw(&key, &bytes);
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_some());

        for n in 0..5 {
            let mut wrong = manifest.clone();
            match n {
                0 => wrong.manifest.installation_id = "another-installation".into(),
                1 => wrong.authority.scope_id = "another-scope".into(),
                2 => {
                    wrong.authority.lineage = "f".repeat(16);
                    wrong.manifest.source_lineage = Some(wrong.authority.lineage.clone());
                }
                3 => wrong.authority.writer_id = "f".repeat(32),
                _ => wrong.authority.epoch += 1,
            }
            let bytes = encode(&wrong).unwrap();
            let digest = sha_hex(&bytes);
            env.data.set_raw(&key, &bytes);
            let mut record = record(&env, &manifest.manifest.set_id);
            record.manifest_sha256 = digest.clone();
            env.meta.set_raw(
                &env.sets.record_key(&record.set_id),
                &encode(&record).unwrap(),
            );
            let mut current = published.record.clone();
            current.head.as_mut().unwrap().manifest_sha256 = digest;
            env.meta.set_raw(
                &format!("{}authority.json", env.sets.prefix),
                &serde_json::to_vec(&current).unwrap(),
            );
            assert!(env.sets.resolve_ha_baseline(&authority).is_err(), "{n}");
        }
    }

    #[test]
    fn ha_baseline_shutdown_fence_prevents_head_commit() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let original = authority.read().unwrap();
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        let authorize = || {
            if env
                .meta
                .raw(&env.sets.record_key(&manifest.manifest.set_id))
                .is_some_and(|bytes| {
                    serde_json::from_slice::<Record>(&bytes).unwrap().state == SetState::Published
                })
            {
                Err(conflict("writer_fenced", "shutdown"))
            } else {
                Ok(())
            }
        };
        assert!(
            env.sets
                .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &authorize)
                .is_err()
        );
        assert_eq!(
            record(&env, &manifest.manifest.set_id).state,
            SetState::Published
        );
        assert_eq!(authority.read().unwrap(), original);
        assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
    }

    #[test]
    fn ha_baseline_reads_back_manifest_and_published_record_before_head() {
        for manifest_readback in [true, false] {
            let env = setup();
            let (authority, claim) = setup_ha(&env);
            let original = authority.read().unwrap();
            let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
            let (store, key) = if manifest_readback {
                (
                    env.data.clone(),
                    env.sets.manifest_key(&manifest.manifest.set_id),
                )
            } else {
                (
                    env.meta.clone(),
                    env.sets.record_key(&manifest.manifest.set_id),
                )
            };
            let corrupt_store = store.clone();
            let corrupt_key = key.clone();
            store.hook(Op::Get, &key, move || {
                corrupt_store.set_raw(&corrupt_key, b"{}");
            });
            assert!(
                env.sets
                    .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
                    .is_err()
            );
            assert_eq!(authority.read().unwrap(), original);
            assert!(env.sets.resolve_ha_baseline(&authority).unwrap().is_none());
        }
    }

    fn publish(env: &Env, now: u64) -> String {
        let (manifest, uploads) = prepare(env, now);
        match env.sets.publish(&manifest, &uploads, now, &open).unwrap() {
            Publication::Published(record) => {
                assert_eq!(record.state, SetState::Published);
                record.set_id
            }
            Publication::Pending(_) => panic!("unexpected pending publication"),
        }
    }

    fn record(env: &Env, id: &str) -> Record {
        let key = env.sets.record_key(id);
        serde_json::from_slice(&env.meta.raw(&key).unwrap()).unwrap()
    }

    fn data_objects(env: &Env, id: &str) -> usize {
        let dir = env.sets.set_dir(id);
        env.data
            .names()
            .iter()
            .filter(|n| n.starts_with(&dir))
            .count()
    }

    fn retention(enabled: bool) -> Retention {
        Retention {
            enabled,
            keep_sets: 2,
            keep_days: 0,
            orphan_grace_hours: 1,
        }
    }

    #[test]
    fn private_staging_helpers_create_new_owner_only_entries() {
        let parent = tempfile::tempdir().unwrap();
        let dir = private_dir(parent.path(), "fetch-").unwrap();
        let sub = dir.path().join("sub");
        create_private_subdir(&sub).unwrap();
        let file = sub.join("payload");
        create_private_file(&file).unwrap();
        assert!(create_private_file(&file).is_err(), "never reuses a file");
        assert!(create_private_subdir(&sub).is_err(), "never reuses a dir");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &FilePath| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(dir.path()), 0o700);
            assert_eq!(mode(&sub), 0o700);
            assert_eq!(mode(&file), 0o600);
        }
    }

    #[test]
    fn set_ids_sort_by_time_and_validate() {
        let a = new_set_id(BASE).unwrap();
        let b = new_set_id(BASE + 1000).unwrap();
        assert!(a.starts_with("20231114T221320Z-"), "{a}");
        assert!(valid_set_id(&a) && valid_set_id(&b) && a < b);
        assert!(!valid_set_id("20231114T221320Z-ABCDEF0123456789"));
        assert!(!valid_set_id("../x"));
        assert!(valid_pin_id("pin-0123456789abcdef"));
        assert!(!valid_pin_id("pin-0123"));
    }

    #[test]
    fn target_validation_refuses_unsafe_shapes() {
        let good = Target {
            account: "vlitebackup".into(),
            container: "vlite-data".into(),
            coordination_container: Some("vlite-coord".into()),
            prefix: "prod/eastus/".into(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: Some("01234567-89ab-cdef-0123-456789abcdef".into()),
        };
        assert!(good.validate().is_ok());
        assert_eq!(
            good.endpoint_url().unwrap(),
            "https://vlitebackup.blob.core.windows.net"
        );
        let emulator = Target {
            endpoint: Some("http://127.0.0.1:10000/devstoreaccount1/".into()),
            auth: AuthMode::EmulatorSharedKey,
            client_id: None,
            ..good.clone()
        };
        assert!(emulator.validate().is_ok());
        assert_eq!(
            emulator.endpoint_url().unwrap(),
            "http://127.0.0.1:10000/devstoreaccount1"
        );
        let bad: [fn(&mut Target); 13] = [
            |t| t.account = "UPPER".into(),
            |t| t.container = "a--b".into(),
            |t| t.coordination_container = Some("vlite-data".into()),
            |t| t.prefix = "prod".into(),
            |t| t.prefix = "/prod/".into(),
            |t| t.prefix = "prod//x/".into(),
            |t| t.prefix = "prod/../x/".into(),
            |t| t.prefix = "Prod/".into(),
            |t| t.endpoint = Some("http://example.com".into()),
            |t| t.endpoint = Some("https://example.com/?sig=x".into()),
            |t| t.endpoint = Some("https://user:pw@example.com".into()),
            |t| t.client_id = Some("not-a-guid".into()),
            |t| t.auth = AuthMode::EmulatorSharedKey,
        ];
        for (index, change) in bad.iter().enumerate() {
            let mut target = good.clone();
            change(&mut target);
            assert!(target.validate().is_err(), "case {index}");
        }
        let unknown = json!({"account":"a1b","container":"abc","prefix":"p/","sas":"x"});
        assert!(serde_json::from_value::<Target>(unknown).is_err());
    }

    #[test]
    fn target_prefix_cases_match_the_shared_fixture() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/ha/storage-prefix-cases.json"
        ))
        .expect("valid storage-prefix fixture");
        let cases = fixture["cases"].as_array().expect("storage-prefix cases");
        assert!(!cases.is_empty());

        let mut target = Target {
            account: "vlitebackup".into(),
            container: "vlite-data".into(),
            coordination_container: Some("vlite-coord".into()),
            prefix: "a/".into(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: None,
        };
        for (index, case) in cases.iter().enumerate() {
            let base = case["prefix"].as_str().expect("case prefix");
            let repeat = case["repeat"].as_u64().unwrap_or(1) as usize;
            let suffix = case["suffix"].as_str().unwrap_or_default();
            target.prefix = format!("{}{}", base.repeat(repeat), suffix);
            assert_eq!(
                target.validate().is_ok(),
                case["valid"].as_bool().expect("expected validity"),
                "case {index}: {:?}",
                target.prefix
            );
        }
    }

    #[test]
    fn managed_identity_tokens_go_only_to_the_account_blob_host() {
        let base = Target {
            account: "vlitebackup".into(),
            container: "vlite-data".into(),
            coordination_container: None,
            prefix: "prod/".into(),
            endpoint: None,
            auth: AuthMode::ManagedIdentity,
            client_id: None,
        };
        let with = |endpoint: &str| Target {
            endpoint: Some(endpoint.into()),
            ..base.clone()
        };
        assert!(base.validate().is_ok());
        assert!(
            with("https://vlitebackup.blob.core.windows.net/")
                .validate()
                .is_ok()
        );
        for endpoint in [
            "https://attacker.example.com",
            "https://other.blob.core.windows.net",
            "https://vlitebackup.blob.core.windows.net.example.com",
            "https://vlitebackup.blob.core.windows.net/devstoreaccount1",
            "https://vlitebackup.blob.core.windows.net:8443",
            "http://127.0.0.1:10000/devstoreaccount1",
            "https://localhost/",
        ] {
            let error = with(endpoint).validate().unwrap_err();
            assert!(error.contains("managed_identity"), "{endpoint}: {error}");
        }
    }

    #[test]
    fn published_set_round_trips_through_a_pinned_fetch() {
        let env = setup();
        let id = publish(&env, BASE);
        let listing = env.sets.list().unwrap();
        assert_eq!(listing.sets.len(), 1);
        assert_eq!(listing.sets[0].data_objects, 3);
        let dir = tempfile::tempdir().unwrap();
        let pin = env
            .sets
            .pin(&id, "restore drill", PinKind::Operator, BASE + 1)
            .unwrap();
        let fetched = env.sets.fetch(&id, &pin.id, dir.path()).unwrap();
        assert!(fetched.ha.is_none());
        assert_eq!(fetched.verification.inspection.live_records, 5);
        assert_eq!(fetched.bundle.installation_id, INSTALL);
        assert_eq!(
            fetched.manifest.source_lineage,
            maintenance::inspect_detail(&fetched.database)
                .unwrap()
                .lineage
                .map(lineage_hex)
        );
        assert!(fetched.manifest.source_lineage.is_some());
        env.sets.unpin(&id, &pin.id, false, BASE + 2).unwrap();
        assert!(record(&env, &id).pins.is_empty());
    }

    #[test]
    fn oversized_sets_and_short_space_are_refused_before_any_payload_read() {
        // Review CR-04.
        assert!(check_database_size(MAX_DATABASE_BYTES).is_ok());
        let err = check_database_size(MAX_DATABASE_BYTES + 1).err().unwrap();
        assert_eq!(err.code, "cloud_database_too_large");
        let needed = restore_space_needed(MAX_DATABASE_BYTES, 1024);
        assert_eq!(needed, 2 * MAX_DATABASE_BYTES + 1024 + RESTORE_SPACE_MARGIN);
        assert_eq!(restore_space_needed(u64::MAX, u64::MAX), u64::MAX);
        assert!(check_restore_space(None, needed).is_ok());
        assert!(check_restore_space(Some(needed), needed).is_ok());
        let err = check_restore_space(Some(needed - 1), needed).err().unwrap();
        assert_eq!(err.code, "restore_insufficient_space");
        assert_eq!(err.status, StatusCode::INSUFFICIENT_STORAGE);

        // A published set whose manifest claims more than the envelope is
        // refused without reading its objects.
        let env = setup();
        let id = publish(&env, BASE);
        let manifest_key = env.sets.manifest_key(&id);
        let mut manifest: Manifest =
            serde_json::from_slice(&env.data.raw(&manifest_key).unwrap()).unwrap();
        for object in &mut manifest.objects {
            if object.role == ROLE_DATABASE {
                object.bytes = MAX_DATABASE_BYTES + 1;
            }
        }
        let bytes = serde_json::to_vec(&manifest).unwrap();
        env.data.set_raw(&manifest_key, &bytes);
        let mut published = record(&env, &id);
        published.manifest_sha256 = sha_hex(&bytes);
        env.meta.set_raw(
            &env.sets.record_key(&id),
            &serde_json::to_vec(&published).unwrap(),
        );
        env.data.fault(Op::Get, "/objects/", Fault::Refuse, 0, 10);
        let pin = env.sets.pin(&id, "check", PinKind::Operator, BASE).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let err = env.sets.fetch(&id, &pin.id, dir.path()).err().unwrap();
        assert_eq!(err.code, "cloud_database_too_large", "{}", err.message);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_manifest_without_a_valid_policy_capture_is_refused() {
        let env = setup();
        let (mut manifest, _) = prepare(&env, BASE);
        let id = manifest.set_id.clone();
        assert!(manifest.check(&id, INSTALL).is_ok());
        let mut value = serde_json::to_value(&manifest).unwrap();
        value.as_object_mut().unwrap().remove("policy");
        assert!(serde_json::from_value::<Manifest>(value).is_err());
        manifest.policy.sha256 = "not-a-digest".into();
        let err = manifest.check(&id, INSTALL).err().unwrap();
        assert_eq!(err.code, "cloud_set_corrupt");

        // Review F004-VALIDATE: the capture holds the admitted policy's
        // retention bounds, checked on publish, fetch and bundle parse.
        let good = fake::policy_capture();
        for (keep_sets, keep_days, valid) in [
            (3, 30, true),
            (1000, 3650, true),
            (0, 30, false),
            (2, 30, false),
            (1001, 30, false),
            (3, 0, false),
            (3, 29, false),
            (3, 3651, false),
        ] {
            let capture = PolicyCapture {
                keep_sets,
                keep_days,
                ..good.clone()
            };
            assert_eq!(capture.check().is_ok(), valid, "{keep_sets}/{keep_days}");
        }
        let (mut manifest, uploads) = prepare(&env, BASE + 1);
        let id = manifest.set_id.clone();
        manifest.policy.keep_days = 0;
        let err = manifest.check(&id, INSTALL).err().unwrap();
        assert_eq!(err.code, "cloud_set_corrupt");
        assert!(
            env.sets
                .publish(&manifest, &uploads, BASE + 1, &open)
                .is_err()
        );
        assert!(
            env.meta.raw(&env.sets.record_key(&id)).is_none(),
            "refused before any write"
        );
    }

    #[test]
    fn a_bundle_bound_to_another_database_or_policy_is_refused_on_fetch() {
        // RB-01: the bundle names the database object and policy it was
        // captured with; a set pairing it with anything else is corrupt.
        let env = setup();
        let path = env.db.path().join("source.vlite");
        let verification = maintenance::verify(&path).unwrap();
        let detail = maintenance::inspect_detail(&path).unwrap();
        let other_db = bundle_bytes(detail.lineage, &"ab".repeat(32));
        let mut other_policy: Value =
            serde_json::from_slice(&bundle_bytes(detail.lineage, "")).unwrap();
        other_policy["policy"]["keep_sets"] = json!(9);
        for (n, bundle) in [other_db, Vec::new()].into_iter().enumerate() {
            let now = BASE + n as u64;
            let database = Upload::file(ROLE_DATABASE, path.clone()).unwrap();
            let bundle = if bundle.is_empty() {
                other_policy["database_sha256"] = json!(database.sha256);
                serde_json::to_vec(&other_policy).unwrap()
            } else {
                bundle
            };
            let uploads = vec![database, Upload::bytes(ROLE_BUNDLE, bundle)];
            let id = new_set_id(now).unwrap();
            let manifest = Manifest::new(
                &id,
                INSTALL,
                now,
                &verification,
                &detail,
                &uploads,
                fake::policy_capture(),
            );
            assert!(matches!(
                env.sets.publish(&manifest, &uploads, now, &open).unwrap(),
                Publication::Published(_)
            ));
            let pin = env.sets.pin(&id, "check", PinKind::Operator, now).unwrap();
            let dir = tempfile::tempdir().unwrap();
            let err = env.sets.fetch(&id, &pin.id, dir.path()).err().unwrap();
            assert_eq!(err.code, "cloud_set_corrupt", "case {n}");
            assert!(err.message.contains("another capture"), "{}", err.message);
        }
    }

    #[test]
    fn fetch_requires_a_pin_and_detects_tampering() {
        let env = setup();
        let id = publish(&env, BASE);
        let dir = tempfile::tempdir().unwrap();
        let err = env
            .sets
            .fetch(&id, "pin-0000000000000000", dir.path())
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_set_unavailable");
        let pin = env.sets.pin(&id, "check", PinKind::Operator, BASE).unwrap();
        let (manifest, _) = prepare(&env, BASE);
        let key = env.sets.object_key(&id, &manifest.objects[0].sha256);
        let mut bytes = env.data.raw(&key).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        env.data.set_raw(&key, &bytes);
        let err = env.sets.fetch(&id, &pin.id, dir.path()).err().unwrap();
        assert_eq!(err.code, "cloud_set_corrupt");
    }

    #[test]
    fn committed_bytes_that_differ_from_the_manifest_never_publish() {
        // Review F-002: the source changes after hashing (or the store
        // commits other bytes); the read-back refuses before the manifest
        // and the publication CAS.
        let env = setup();
        let now = BASE;
        let (manifest, uploads) = prepare(&env, now);
        let path = env.db.path().join("source.vlite");
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x01;
        std::fs::write(&path, &bytes).unwrap();
        let err = env
            .sets
            .publish(&manifest, &uploads, now, &open)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_object_mismatch", "{}", err.message);
        let id = &manifest.set_id;
        assert_eq!(record(&env, id).state, SetState::Staging);
        assert!(env.data.raw(&env.sets.manifest_key(id)).is_none());
        let listing = env.sets.list().unwrap();
        assert!(listing.sets.iter().all(|s| {
            s.record
                .as_ref()
                .is_none_or(|r| r.state != SetState::Published)
        }));
        // A store that silently truncates a committed bundle is caught too.
        let env = setup();
        let (manifest, uploads) = prepare(&env, now);
        let bundle = env
            .sets
            .object_key(&manifest.set_id, &manifest.objects[1].sha256);
        let truncate = env.data.clone();
        let key = bundle.clone();
        env.data.hook(Op::Get, &bundle, move || {
            let mut bytes = truncate.raw(&key).unwrap();
            bytes.pop();
            truncate.set_raw(&key, &bytes);
        });
        let err = env
            .sets
            .publish(&manifest, &uploads, now, &open)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_object_mismatch", "{}", err.message);
        assert_eq!(record(&env, &manifest.set_id).state, SetState::Staging);
    }

    #[test]
    fn failed_publication_is_never_restorable_and_is_orphan_collected() {
        for needle in ["/objects/", "manifest.json"] {
            let env = setup();
            env.data.fault(Op::Put, needle, Fault::Refuse, 0, 1);
            let (manifest, uploads) = prepare(&env, BASE);
            let err = env
                .sets
                .publish(&manifest, &uploads, BASE, &open)
                .err()
                .unwrap();
            assert_eq!(err.code, "cloud_store_failed");
            let id = manifest.set_id.clone();
            assert_eq!(record(&env, &id).state, SetState::Staging);
            let err = env
                .sets
                .pin(&id, "restore", PinKind::Operator, BASE)
                .err()
                .unwrap();
            assert_eq!(err.code, "cloud_set_unavailable");
            // Within the grace period nothing is collected.
            let early = env
                .sets
                .collect(INSTALL, &retention(false), BASE + HOUR / 2)
                .unwrap();
            assert!(early.orphans_deleted.is_empty());
            let out = env
                .sets
                .collect(INSTALL, &retention(false), BASE + 2 * HOUR)
                .unwrap();
            assert_eq!(out.orphans_deleted, vec![id.clone()]);
            assert_eq!(record(&env, &id).state, SetState::Tombstoned);
            assert_eq!(data_objects(&env, &id), 0);
            assert!(env.meta.raw(&env.sets.tombstone_key(&id)).is_some());
        }
    }

    #[test]
    fn unknown_publication_results_converge() {
        // Applied but unconfirmed: the read-back proves publication.
        let env = setup();
        env.meta.fault(Op::Put, "record.json", Fault::After, 1, 1);
        let id = publish(&env, BASE);
        assert_eq!(record(&env, &id).state, SetState::Published);

        // Not applied and unreadable: a pending handle, resolved later.
        let env = setup();
        env.meta.fault(Op::Put, "record.json", Fault::Before, 1, 1);
        env.meta.fault(Op::Get, "record.json", Fault::Before, 0, 1);
        let (manifest, uploads) = prepare(&env, BASE);
        let pending = match env.sets.publish(&manifest, &uploads, BASE, &open).unwrap() {
            Publication::Pending(pending) => pending,
            Publication::Published(_) => panic!("expected pending"),
        };
        assert_eq!(record(&env, &pending.set_id).state, SetState::Staging);
        match env.sets.resolve_pending(&pending, BASE + 1, &open).unwrap() {
            Publication::Published(record) => assert_eq!(record.set_id, pending.set_id),
            Publication::Pending(_) => panic!("expected publication"),
        }
        // Resolving again is idempotent.
        assert!(matches!(
            env.sets.resolve_pending(&pending, BASE + 2, &open).unwrap(),
            Publication::Published(_)
        ));
    }

    #[test]
    fn a_publication_commits_only_while_its_caller_is_authorized() {
        // Review NEW-FW3-01: authority is asked again right before every
        // commit, so a caller fenced while blocked never publishes a set.
        use std::sync::atomic::{AtomicUsize, Ordering};
        let fenced = || Err::<(), _>(conflict("cloud_backup_closed", "fenced"));
        let env = setup();
        let asked = AtomicUsize::new(0);
        let first_only = || match asked.fetch_add(1, Ordering::SeqCst) {
            0 => Ok(()),
            _ => fenced(),
        };
        let (manifest, uploads) = prepare(&env, BASE);
        let id = manifest.set_id.clone();
        let err = env
            .sets
            .publish(&manifest, &uploads, BASE, &first_only)
            .err()
            .unwrap();
        assert_eq!(
            (err.code, asked.load(Ordering::SeqCst)),
            ("cloud_backup_closed", 2)
        );
        let staging = record(&env, &id);
        assert_eq!(staging.state, SetState::Staging);
        assert_eq!(data_objects(&env, &id), 3);

        let pending = Pending {
            set_id: id.clone(),
            manifest_sha256: staging.manifest_sha256.clone(),
            staging_revision: staging.revision.clone(),
        };
        let err = env
            .sets
            .resolve_pending(&pending, BASE + 1, &fenced)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_backup_closed");
        assert_eq!(record(&env, &id).state, SetState::Staging);
        assert!(matches!(
            env.sets.resolve_pending(&pending, BASE + 2, &open).unwrap(),
            Publication::Published(_)
        ));
    }

    #[test]
    fn unknown_object_and_record_creation_is_verified_not_duplicated() {
        let env = setup();
        env.data.fault(Op::Put, "/objects/", Fault::After, 0, 2);
        env.meta.fault(Op::Put, "record.json", Fault::After, 0, 1);
        env.data.fault(Op::Put, "manifest.json", Fault::After, 0, 1);
        let id = publish(&env, BASE);
        assert_eq!(data_objects(&env, &id), 3);
    }

    #[test]
    fn a_collected_staging_set_cannot_be_published_or_recreated() {
        let env = setup();
        env.data
            .fault(Op::Put, "manifest.json", Fault::Refuse, 0, 1);
        let (manifest, uploads) = prepare(&env, BASE);
        assert!(env.sets.publish(&manifest, &uploads, BASE, &open).is_err());
        let id = manifest.set_id.clone();
        let staging = record(&env, &id);
        env.sets
            .collect(INSTALL, &retention(false), BASE + 2 * HOUR)
            .unwrap();
        // The paused publisher resumes after collection.
        let pending = Pending {
            set_id: id.clone(),
            manifest_sha256: staging.manifest_sha256.clone(),
            staging_revision: staging.revision.clone(),
        };
        let err = env
            .sets
            .resolve_pending(&pending, BASE + 3 * HOUR, &open)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_publication_lost");
        let err = env
            .sets
            .publish(&manifest, &uploads, BASE, &open)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_object_conflict");
        assert_eq!(record(&env, &id).state, SetState::Tombstoned);
        // Objects a stale writer adds after the tombstone are swept.
        let late = env.sets.object_key(&id, &uploads[1].sha256);
        env.data.set_raw(&late, b"late");
        let out = env
            .sets
            .collect(INSTALL, &retention(false), BASE + 4 * HOUR)
            .unwrap();
        assert_eq!(out.swept, vec![id.clone()]);
        assert_eq!(data_objects(&env, &id), 0);
    }

    #[test]
    fn sets_from_one_second_are_ordered_by_creation_time() {
        let env = setup();
        let second = &new_set_id(BASE).unwrap()[..17];
        // Later sets get lower random suffixes than earlier ones.
        let ids: Vec<String> = ["ffffffffffffffff", "8888888888888888", "0000000000000000"]
            .iter()
            .enumerate()
            .map(|(i, suffix)| {
                let (id, now) = (format!("{second}{suffix}"), BASE + i as u64);
                let (manifest, uploads) = prepare_as(&env, now, &id);
                let published = env.sets.publish(&manifest, &uploads, now, &open).unwrap();
                assert!(matches!(published, Publication::Published(_)));
                id
            })
            .collect();
        let listed: Vec<String> = env
            .sets
            .list()
            .unwrap()
            .sets
            .into_iter()
            .map(|l| l.set_id)
            .collect();
        assert_eq!(listed, vec![ids[2].clone(), ids[1].clone(), ids[0].clone()]);
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.deleted, vec![ids[0].clone()], "the oldest set goes");
    }

    #[test]
    fn retention_keeps_newest_pinned_and_last_drilled_sets() {
        let env = setup();
        let ids: Vec<String> = (0..5).map(|i| publish(&env, BASE + i * 1000)).collect();
        env.sets
            .pin(&ids[0], "legal", PinKind::Operator, BASE)
            .unwrap();
        let drill = env
            .sets
            .pin(&ids[1], "drill", PinKind::Operator, BASE)
            .unwrap();
        let ok = DrillResult {
            ok: true,
            unix_ms: BASE,
            detail: "ok".into(),
        };
        env.sets
            .record_drill(&ids[1], &drill.id, &ok, BASE)
            .unwrap();
        // Age protection keeps everything.
        let young = Retention {
            keep_days: 1,
            ..retention(true)
        };
        let out = env.sets.collect(INSTALL, &young, BASE + HOUR).unwrap();
        assert!(out.deleted.is_empty() && out.decision.is_none());
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 3 * 86_400_000)
            .unwrap();
        assert_eq!(out.deleted, vec![ids[2].clone()]);
        assert!(out.decision.is_some() && out.failures.is_empty());
        assert_eq!(record(&env, &ids[2]).state, SetState::Tombstoned);
        assert_eq!(data_objects(&env, &ids[2]), 0);
        for kept in [&ids[0], &ids[1], &ids[3], &ids[4]] {
            assert_eq!(record(&env, kept).state, SetState::Published);
            assert_eq!(data_objects(&env, kept), 3);
        }
        let catalog: Catalog =
            serde_json::from_slice(&env.meta.raw(&env.sets.catalog_key()).unwrap()).unwrap();
        assert!(catalog.decision.is_none());
        // A deleted set can no longer be pinned.
        let err = env
            .sets
            .pin(&ids[2], "late", PinKind::Operator, BASE)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_set_unavailable");
    }

    #[test]
    fn a_stale_janitor_cannot_delete_a_set_verified_after_its_decision() {
        // Review F-003 reproducer: J1 decides to delete A (B is the verified
        // survivor). Before J1's set transition, A is pinned, J2 resumes and
        // clears the decision, A passes a drill and B fails a recheck. J1's
        // retry must not act on its stale eligibility.
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let verified = DrillResult {
            ok: true,
            unix_ms: BASE,
            detail: "ok".into(),
        };
        let pin = env
            .sets
            .pin(&ids[1], "initial drill", PinKind::Operator, BASE)
            .unwrap();
        env.sets
            .record_drill(&ids[1], &pin.id, &verified, BASE)
            .unwrap();
        env.sets.collect(INSTALL, &retention(false), BASE).unwrap();
        let sets = env.sets.clone();
        let victim = ids[0].clone();
        let previous_verified = ids[1].clone();
        let meta = env.meta.clone();
        let target = format!("{victim}/record.json");
        let check = verified.clone();
        env.meta.hook(Op::Put, &target, move || {
            let pin = sets
                .pin(&victim, "concurrent drill", PinKind::Operator, BASE)
                .unwrap();
            let resumed = sets
                .collect(INSTALL, &retention(false), BASE + 86_400_000)
                .unwrap();
            assert_eq!(resumed.skipped, vec![victim.clone()]);
            let catalog: Catalog =
                serde_json::from_slice(&meta.raw(&sets.catalog_key()).unwrap()).unwrap();
            assert!(catalog.decision.is_none());
            sets.record_drill(&victim, &pin.id, &check, BASE).unwrap();
            let pin = sets
                .pin(
                    &previous_verified,
                    "failed recheck",
                    PinKind::Operator,
                    BASE,
                )
                .unwrap();
            let failed = DrillResult {
                ok: false,
                unix_ms: BASE,
                detail: "failed".into(),
            };
            sets.record_drill(&previous_verified, &pin.id, &failed, BASE)
                .unwrap();
        });
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.skipped, vec![ids[0].clone()], "{out:?}");
        assert!(out.deleted.is_empty(), "{out:?}");
        let kept = record(&env, &ids[0]);
        assert_eq!(kept.state, SetState::Published);
        assert!(kept.last_drill.is_some_and(|d| d.ok));
        assert_eq!(data_objects(&env, &ids[0]), 3);
        // A later pass sees the current state: A is the newest set whose last
        // drill passed and B (inside keep_sets) keeps its verification despite
        // the failed recheck, so nothing is eligible.
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 2 * 86_400_000)
            .unwrap();
        assert!(out.deleted.is_empty(), "{out:?}");
        for id in &ids {
            assert_eq!(record(&env, id).state, SetState::Published);
        }
    }

    #[test]
    fn a_failed_recheck_does_not_revoke_verification_protection() {
        // C (oldest) and B were verified; the decision deletes C because B is
        // the newest verified set. B then fails a recheck before C goes:
        // B still counts as verified (protection only grows), so at least one
        // verified set always remains.
        let env = setup();
        let ids: Vec<String> = (0..4).map(|i| publish(&env, BASE + i * 1000)).collect();
        let ok = DrillResult {
            ok: true,
            unix_ms: BASE,
            detail: "ok".into(),
        };
        for id in [&ids[0], &ids[1]] {
            let pin = env.sets.pin(id, "drill", PinKind::Operator, BASE).unwrap();
            env.sets.record_drill(id, &pin.id, &ok, BASE).unwrap();
        }
        let sets = env.sets.clone();
        let survivor = ids[1].clone();
        env.meta
            .hook(Op::Put, &format!("{}/record.json", ids[0]), move || {
                let pin = sets
                    .pin(&survivor, "recheck", PinKind::Operator, BASE)
                    .unwrap();
                let failed = DrillResult {
                    ok: false,
                    unix_ms: BASE + 1,
                    detail: "failed".into(),
                };
                let after = sets
                    .record_drill(&survivor, &pin.id, &failed, BASE)
                    .unwrap();
                assert_eq!(after.verified_unix_ms, Some(BASE));
            });
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.deleted, vec![ids[0].clone()], "{out:?}");
        let survivor = record(&env, &ids[1]);
        assert_eq!(survivor.state, SetState::Published);
        assert!(survivor.verified_unix_ms.is_some());
        assert!(survivor.last_drill.is_some_and(|d| !d.ok));
    }

    #[test]
    fn a_concurrent_pin_wins_over_a_retention_deletion() {
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let sets = env.sets.clone();
        let victim = ids[0].clone();
        let target = format!("{victim}/record.json");
        env.meta.hook(Op::Put, &target, move || {
            sets.pin(&victim, "operator hold", PinKind::Operator, BASE)
                .unwrap();
        });
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.skipped, vec![ids[0].clone()]);
        assert!(out.deleted.is_empty());
        let kept = record(&env, &ids[0]);
        assert_eq!(kept.state, SetState::Published);
        assert_eq!(kept.pins.len(), 1);
        assert_eq!(data_objects(&env, &ids[0]), 3);
    }

    #[test]
    fn an_interrupted_retention_decision_is_resumed() {
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        env.data
            .fault(Op::Delete, "manifest.json", Fault::Refuse, 0, 1);
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.failures.len(), 1);
        assert_eq!(record(&env, &ids[0]).state, SetState::DeletePending);
        // Simulate the janitor crashing before it cleared the decision.
        let decision = Catalog {
            schema: CATALOG_SCHEMA.into(),
            revision: 9,
            updated_unix_ms: BASE,
            decision: Some(Decision {
                id: "feedfacefeedface".into(),
                created_unix_ms: BASE,
                delete: vec![Victim {
                    set_id: ids[0].clone(),
                    revision: record(&env, &ids[0]).revision,
                }],
                survivors: vec![ids[1].clone(), ids[2].clone()],
            }),
        };
        env.meta.set_raw(
            &env.sets.catalog_key(),
            &serde_json::to_vec(&decision).unwrap(),
        );
        let out = env
            .sets
            .collect(INSTALL, &retention(false), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.resumed, vec![ids[0].clone()]);
        assert_eq!(record(&env, &ids[0]).state, SetState::Tombstoned);
        assert_eq!(data_objects(&env, &ids[0]), 0);
        let catalog: Catalog =
            serde_json::from_slice(&env.meta.raw(&env.sets.catalog_key()).unwrap()).unwrap();
        assert!(catalog.decision.is_none());
    }

    #[test]
    fn a_legal_hold_after_a_persisted_decision_wins_when_it_is_resumed() {
        // AC-002: a janitor recorded its decision to delete the oldest set
        // and stopped; an operator then placed a legal hold on that set. The
        // next janitor resumes the decision but must keep the held set.
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let decision = Catalog {
            schema: CATALOG_SCHEMA.into(),
            revision: 9,
            updated_unix_ms: BASE,
            decision: Some(Decision {
                id: "feedfacefeedface".into(),
                created_unix_ms: BASE,
                delete: vec![Victim {
                    set_id: ids[0].clone(),
                    revision: record(&env, &ids[0]).revision,
                }],
                survivors: vec![ids[1].clone(), ids[2].clone()],
            }),
        };
        env.meta.set_raw(
            &env.sets.catalog_key(),
            &serde_json::to_vec(&decision).unwrap(),
        );
        let hold = env
            .sets
            .pin(&ids[0], "legal hold", PinKind::Operator, BASE)
            .unwrap();
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.skipped, vec![ids[0].clone()], "{out:?}");
        assert!(out.resumed.is_empty() && out.deleted.is_empty(), "{out:?}");
        let kept = record(&env, &ids[0]);
        assert_eq!(kept.state, SetState::Published);
        assert_eq!(kept.pins.len(), 1);
        assert_eq!(kept.pins[0].id, hold.id);
        assert_eq!(data_objects(&env, &ids[0]), 3);
        let catalog: Catalog =
            serde_json::from_slice(&env.meta.raw(&env.sets.catalog_key()).unwrap()).unwrap();
        assert!(catalog.decision.is_none());
    }

    #[test]
    fn a_resumed_decision_naming_the_current_revision_keeps_a_held_set() {
        // The pin guard on its own: the persisted decision names the held
        // record's CURRENT revision (read after the pin), so the revision
        // check passes and only the pin keeps the set.
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let hold = env
            .sets
            .pin(&ids[0], "legal hold", PinKind::Operator, BASE)
            .unwrap();
        let held = record(&env, &ids[0]);
        assert_eq!(held.pins.len(), 1);
        let decision = Catalog {
            schema: CATALOG_SCHEMA.into(),
            revision: 9,
            updated_unix_ms: BASE,
            decision: Some(Decision {
                id: "feedfacefeedface".into(),
                created_unix_ms: BASE,
                delete: vec![Victim {
                    set_id: ids[0].clone(),
                    revision: held.revision.clone(),
                }],
                survivors: vec![ids[1].clone(), ids[2].clone()],
            }),
        };
        env.meta.set_raw(
            &env.sets.catalog_key(),
            &serde_json::to_vec(&decision).unwrap(),
        );
        let out = env
            .sets
            .collect(INSTALL, &retention(false), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.skipped, vec![ids[0].clone()], "{out:?}");
        assert!(out.resumed.is_empty() && out.deleted.is_empty(), "{out:?}");
        let kept = record(&env, &ids[0]);
        assert_eq!(kept.state, SetState::Published);
        assert_eq!(kept.revision, held.revision);
        assert_eq!(kept.pins.len(), 1);
        assert_eq!(kept.pins[0].id, hold.id);
        assert_eq!(data_objects(&env, &ids[0]), 3);
        let catalog: Catalog =
            serde_json::from_slice(&env.meta.raw(&env.sets.catalog_key()).unwrap()).unwrap();
        assert!(catalog.decision.is_none());
    }

    #[test]
    fn a_concurrent_catalog_change_stops_collection() {
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        env.sets.collect(INSTALL, &retention(false), BASE).unwrap();
        let meta = env.meta.clone();
        let key = env.sets.catalog_key();
        let bytes = meta.raw(&key).unwrap();
        env.meta
            .hook(Op::Put, "catalog.json", move || meta.set_raw(&key, &bytes));
        let err = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_collection_conflict");
        for id in &ids {
            assert_eq!(record(&env, id).state, SetState::Published);
        }
    }

    #[test]
    fn pins_are_bounded_and_unpin_is_idempotent_after_unknown_results() {
        let env = setup();
        let id = publish(&env, BASE);
        let err = env
            .sets
            .unpin(&id, "pin-0000000000000000", false, BASE)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_pin_not_found");
        let pins: Vec<Pin> = (0..MAX_PINS)
            .map(|_| env.sets.pin(&id, "hold", PinKind::Operator, BASE).unwrap())
            .collect();
        let err = env
            .sets
            .pin(&id, "hold", PinKind::Operator, BASE)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_pins_full");
        env.meta.fault(Op::Put, "record.json", Fault::After, 0, 1);
        env.sets.unpin(&id, &pins[0].id, false, BASE).unwrap();
        assert_eq!(record(&env, &id).pins.len(), MAX_PINS - 1);
        let err = env.sets.unpin(&id, &pins[0].id, false, BASE).err().unwrap();
        assert_eq!(err.code, "cloud_pin_not_found");
        let err = env
            .sets
            .pin(
                "20231114T221320Z-0000000000000000",
                "x",
                PinKind::Operator,
                BASE,
            )
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_set_not_found");
    }

    #[test]
    fn an_operation_pin_is_released_by_its_owner_or_by_force() {
        let env = setup();
        let id = publish(&env, BASE);
        let pin = env
            .sets
            .pin(&id, "restore", PinKind::Operation, BASE)
            .unwrap();
        let err = env.sets.unpin(&id, &pin.id, false, BASE).err().unwrap();
        assert_eq!(err.code, "cloud_pin_owned");
        assert_eq!(record(&env, &id).pins, vec![pin.clone()]);
        // A pin written before kinds existed is an operator hold.
        let mut legacy = serde_json::to_value(&pin).unwrap();
        legacy.as_object_mut().unwrap().remove("kind");
        let legacy: Pin = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.kind, PinKind::Operator);

        env.sets.release(&id, &pin.id, BASE).unwrap();
        env.sets.release(&id, &pin.id, BASE).unwrap();
        assert!(record(&env, &id).pins.is_empty());

        let crashed = env
            .sets
            .pin(&id, "drill", PinKind::Operation, BASE)
            .unwrap();
        let kind = env.sets.unpin(&id, &crashed.id, true, BASE).unwrap();
        assert_eq!(kind, Some(PinKind::Operation));
        assert!(record(&env, &id).pins.is_empty());
    }

    // ----------------------- design-tenant-provisioning ITEM-008 follow-up

    /// Every coordination object except reader pins, byte for byte.
    fn control_objects(env: &Env) -> Vec<(String, Vec<u8>)> {
        env.meta
            .names()
            .into_iter()
            .filter(|name| !name.starts_with("vlite/prod/reader-pins/"))
            .map(|name| {
                let bytes = env.meta.raw(&name).unwrap();
                (name, bytes)
            })
            .collect()
    }

    fn reader_pin_names(env: &Env) -> Vec<String> {
        env.meta
            .names()
            .into_iter()
            .filter(|name| name.starts_with("vlite/prod/reader-pins/"))
            .collect()
    }

    #[test]
    fn reader_pin_objects_need_no_record_authority_or_data_write() {
        let env = setup();
        let (authority, claim) = setup_ha(&env);
        let (manifest, uploads) = prepare_ha(&env, &authority, &claim, BASE);
        env.sets
            .publish_ha(&authority, &claim, &manifest, &uploads, BASE, &open)
            .unwrap();
        let id = &manifest.manifest.set_id;
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        let before = control_objects(&env);
        assert!(
            before
                .iter()
                .any(|(name, _)| name.ends_with("authority.json"))
        );
        // The record-embedded pin needs a set record write, so a reader
        // limited to its pin path cannot take one: the old layout's blocker.
        assert_eq!(
            reader
                .pin(id, "reader-apply:r1", PinKind::Operation, BASE)
                .unwrap_err()
                .code,
            "cloud_store_failed"
        );
        let pin = reader.pin_reader(id, "reader-apply:r1", BASE).unwrap();
        assert_eq!(pin.kind, PinKind::Operation);
        assert_eq!(reader_pin_names(&env).len(), 1);
        let dir = tempfile::tempdir().unwrap();
        let fetched = reader.fetch(id, &pin.id, dir.path()).unwrap();
        assert_eq!(fetched.manifest, manifest.manifest);
        assert_eq!(
            reader.reader_pins().unwrap(),
            vec![(id.clone(), pin.clone())]
        );
        reader.release_reader(id, &pin.id).unwrap();
        reader.release_reader(id, &pin.id).unwrap();
        assert!(reader_pin_names(&env).is_empty());
        // Authority, set record, owner and catalog are untouched throughout.
        assert_eq!(control_objects(&env), before);
        assert!(record(&env, id).pins.is_empty());
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            reader.fetch(id, &pin.id, dir.path()).err().unwrap().code,
            "cloud_set_unavailable"
        );
    }

    #[test]
    fn reader_probe_snapshot_requires_every_listed_pin_and_its_version() {
        let env = setup();
        let id = publish(&env, BASE);
        let pin = env.sets.pin_reader(&id, "reader-apply:r1", BASE).unwrap();
        let key = env.sets.reader_pin_key(&id, &pin.id);
        let first = env.sets.reader_pin_snapshot(&id).unwrap();
        assert_eq!(first[0].pin, pin);
        env.meta.set_raw(&key, &encode(&pin).unwrap());
        assert_ne!(env.sets.reader_pin_snapshot(&id).unwrap(), first);
        env.meta.set_raw(&key, b"{");
        assert!(env.sets.reader_pins().unwrap().is_empty());
        assert!(env.sets.reader_pin_snapshot(&id).is_err());
        let mut other = pin;
        other.id = "pin-0000000000000000".into();
        env.meta.set_raw(&key, &encode(&other).unwrap());
        assert!(env.sets.reader_pin_snapshot(&id).is_err());
    }

    #[test]
    fn reader_pin_objects_are_validated_and_bounded() {
        let env = setup();
        let id = publish(&env, BASE);
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        for reason in ["", "bad\nreason"] {
            assert_eq!(
                reader.pin_reader(&id, reason, BASE).unwrap_err().status,
                StatusCode::UNPROCESSABLE_ENTITY
            );
        }
        assert_eq!(
            reader
                .pin_reader("20231114T221320Z-0000000000000000", "r", BASE)
                .unwrap_err()
                .code,
            "cloud_set_not_found"
        );
        for _ in 0..MAX_PINS {
            reader.pin_reader(&id, "r", BASE).unwrap();
        }
        assert_eq!(
            reader.pin_reader(&id, "r", BASE).unwrap_err().code,
            "cloud_pins_full"
        );
        assert_eq!(reader_pin_names(&env).len(), MAX_PINS);
        assert_eq!(
            reader.release_reader(&id, "../record").unwrap_err().code,
            "cloud_pin_not_found"
        );
        let staging = {
            let mut record = record(&env, &id);
            record.state = SetState::Staging;
            record.set_id = new_set_id(BASE + 5_000).unwrap();
            env.meta.set_raw(
                &env.sets.record_key(&record.set_id),
                &encode(&record).unwrap(),
            );
            record.set_id
        };
        assert_eq!(
            reader.pin_reader(&staging, "r", BASE).unwrap_err().code,
            "cloud_set_unavailable"
        );
    }

    #[test]
    fn retention_and_deletion_wait_for_reader_pin_objects() {
        let env = setup();
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        let pin = reader.pin_reader(&ids[0], "reader-apply:r1", BASE).unwrap();
        let later = BASE + 3 * 86_400_000;
        let out = env.sets.collect(INSTALL, &retention(true), later).unwrap();
        assert!(out.deleted.is_empty() && out.decision.is_none());
        assert_eq!(record(&env, &ids[0]).state, SetState::Published);
        // A decision taken before the pin (or a stale janitor) still cannot
        // sweep a reader-pinned set: deletion waits in delete_pending.
        let seen = record(&env, &ids[0]).revision;
        let why = Condemn::Retention("d", &seen);
        let janitor = env.sets.janitor().unwrap();
        assert!(!env.sets.delete_set(&janitor, &ids[0], &why, later).unwrap());
        env.sets
            .update(&ids[0], later, |record, _| {
                record.state = SetState::DeletePending;
                Ok(Step::Write)
            })
            .unwrap();
        let out = env.sets.collect(INSTALL, &retention(true), later).unwrap();
        assert_eq!(out.failures.len(), 1, "{:?}", out.failures);
        assert_eq!(data_objects(&env, &ids[0]), 3);
        assert_eq!(record(&env, &ids[0]).state, SetState::DeletePending);
        reader.release_reader(&ids[0], &pin.id).unwrap();
        let out = env.sets.collect(INSTALL, &retention(true), later).unwrap();
        assert_eq!(out.deleted, vec![ids[0].clone()]);
        assert_eq!(record(&env, &ids[0]).state, SetState::Tombstoned);
        assert_eq!(data_objects(&env, &ids[0]), 0);
    }

    #[test]
    fn a_reader_pin_racing_a_deletion_withdraws() {
        let env = setup();
        let id = publish(&env, BASE);
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        // The set leaves `published` after the reader's first read and
        // before its pin object exists.
        let sets = env.sets.clone();
        let condemned = id.clone();
        env.meta.hook(Op::Put, "reader-pins/", move || {
            sets.update(&condemned, BASE, |record, _| {
                record.state = SetState::DeletePending;
                Ok(Step::Write)
            })
            .unwrap();
        });
        assert_eq!(
            reader
                .pin_reader(&id, "reader-apply:r1", BASE)
                .unwrap_err()
                .code,
            "cloud_set_unavailable"
        );
        assert!(reader_pin_names(&env).is_empty());
        let janitor = env.sets.janitor().unwrap();
        env.sets.finish_delete(&janitor, &id, BASE).unwrap();
        assert_eq!(record(&env, &id).state, SetState::Tombstoned);
    }

    #[test]
    fn overlapping_reader_pins_never_exceed_the_cap() {
        let env = setup();
        let id = publish(&env, BASE);
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        for _ in 0..MAX_PINS - 1 {
            reader.pin_reader(&id, "r", BASE).unwrap();
        }
        // A second reader pins the last slot after the first reader counted
        // and before its object exists.
        let (meta, data, inner_id) = (env.meta.clone(), env.data.clone(), id.clone());
        env.meta.hook(Op::Put, "reader-pins/", move || {
            fake::reader_view(&meta, &data, "vlite/prod/")
                .pin_reader(&inner_id, "r2", BASE)
                .unwrap();
        });
        assert_eq!(
            reader.pin_reader(&id, "r1", BASE).unwrap_err().code,
            "cloud_pins_full"
        );
        assert_eq!(reader_pin_names(&env).len(), MAX_PINS);
        assert!(record(&env, &id).pins.is_empty());
    }

    #[test]
    fn reader_and_record_pins_share_one_cap_even_when_they_overlap() {
        let env = setup();
        let id = publish(&env, BASE);
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        let total = |env: &Env| record(env, &id).pins.len() + reader_pin_names(env).len();
        for _ in 0..MAX_PINS - 1 {
            env.sets.pin(&id, "op", PinKind::Operation, BASE).unwrap();
        }
        let reader_pin = reader.pin_reader(&id, "r", BASE).unwrap();
        assert_eq!(
            reader.pin_reader(&id, "r", BASE).unwrap_err().code,
            "cloud_pins_full"
        );
        assert_eq!(
            env.sets
                .pin(&id, "op", PinKind::Operation, BASE)
                .unwrap_err()
                .code,
            "cloud_pins_full"
        );
        assert_eq!(total(&env), MAX_PINS);

        // A record pin lands between the reader's count and its object.
        reader.release_reader(&id, &reader_pin.id).unwrap();
        let (sets, inner_id) = (env.sets.clone(), id.clone());
        env.meta.hook(Op::Put, "reader-pins/", move || {
            sets.pin(&inner_id, "op", PinKind::Operation, BASE).unwrap();
        });
        assert_eq!(
            reader.pin_reader(&id, "r", BASE).unwrap_err().code,
            "cloud_pins_full"
        );
        assert_eq!(record(&env, &id).pins.len(), MAX_PINS);
        assert!(reader_pin_names(&env).is_empty());

        // A reader pin lands between the record pin's count and its write.
        let record_pins = record(&env, &id).pins;
        env.sets.release(&id, &record_pins[0].id, BASE).unwrap();
        let (meta, data, inner_id) = (env.meta.clone(), env.data.clone(), id.clone());
        env.meta.hook(Op::Put, "record.json", move || {
            fake::reader_view(&meta, &data, "vlite/prod/")
                .pin_reader(&inner_id, "r", BASE)
                .unwrap();
        });
        assert_eq!(
            env.sets
                .pin(&id, "op", PinKind::Operation, BASE)
                .unwrap_err()
                .code,
            "cloud_pins_full"
        );
        assert_eq!(record(&env, &id).pins.len(), MAX_PINS - 1);
        assert_eq!(reader_pin_names(&env).len(), 1);
        assert_eq!(total(&env), MAX_PINS);
    }

    /// Log entries of `event` recorded after `since` that name `set`.
    fn logged(event: &str, since: u64, set: &str) -> Vec<serde_json::Value> {
        let (entries, ..) = super::super::logs::buffer().snapshot();
        entries
            .into_iter()
            .filter(|e| e.seq > since && e.fields["event"] == event && e.fields["set"] == set)
            .map(|e| e.fields)
            .collect()
    }

    #[test]
    fn a_failed_withdrawal_is_logged_as_retained_pin_cleanup_debt() {
        let env = setup();
        let id = publish(&env, BASE);
        let reader = fake::reader_view(&env.meta, &env.data, "vlite/prod/");
        let (_, _, _, since) = super::super::logs::buffer().snapshot();
        // The create is applied but unconfirmed, and the withdrawal fails:
        // the caller gets the original failure and the pin is reported.
        env.meta.fault(Op::Put, "reader-pins/", Fault::After, 0, 1);
        env.meta
            .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
        assert_eq!(
            reader.pin_reader(&id, "r1", BASE).unwrap_err().code,
            "cloud_store_unavailable"
        );
        let names = reader_pin_names(&env);
        assert_eq!(names.len(), 1);
        let debt = logged("cloud_reader_pin_withdraw_failed", since, &id);
        assert_eq!(debt.len(), 1, "{debt:?}");
        assert_eq!(debt[0]["cause"], "cloud_store_unavailable");
        assert_eq!(debt[0]["code"], "cloud_store_failed");
        let pin = debt[0]["pin"].as_str().unwrap();
        assert!(names[0].ends_with(&format!("/{pin}.json")), "{names:?}");

        // The set leaves `published` before the object exists and the
        // withdrawal fails: the original refusal is kept.
        let sets = env.sets.clone();
        let condemned = id.clone();
        env.meta.hook(Op::Put, "reader-pins/", move || {
            sets.update(&condemned, BASE, |record, _| {
                record.state = SetState::DeletePending;
                Ok(Step::Write)
            })
            .unwrap();
        });
        env.meta
            .fault(Op::Delete, "reader-pins/", Fault::Refuse, 0, 1);
        assert_eq!(
            reader.pin_reader(&id, "r2", BASE).unwrap_err().code,
            "cloud_set_unavailable"
        );
        assert_eq!(reader_pin_names(&env).len(), 2);
        let debt = logged("cloud_reader_pin_withdraw_failed", since, &id);
        assert_eq!(debt.len(), 2, "{debt:?}");
        assert_eq!(debt[1]["cause"], "cloud_set_unavailable");
    }

    #[test]
    fn a_failed_record_pin_revert_is_logged_as_retained_pin_cleanup_debt() {
        let env = setup();
        let id = publish(&env, BASE);
        for _ in 0..MAX_PINS - 1 {
            env.sets.pin(&id, "op", PinKind::Operation, BASE).unwrap();
        }
        let (_, _, _, since) = super::super::logs::buffer().snapshot();
        let (meta, data, inner_id) = (env.meta.clone(), env.data.clone(), id.clone());
        env.meta.hook(Op::Put, "record.json", move || {
            fake::reader_view(&meta, &data, "vlite/prod/")
                .pin_reader(&inner_id, "r", BASE)
                .unwrap();
        });
        // The pin write lands; the revert of the over-cap pin is refused.
        env.meta.fault(Op::Put, "record.json", Fault::Refuse, 1, 1);
        assert_eq!(
            env.sets
                .pin(&id, "op", PinKind::Operation, BASE)
                .unwrap_err()
                .code,
            "cloud_pins_full"
        );
        assert_eq!(record(&env, &id).pins.len(), MAX_PINS);
        let debt = logged("cloud_pin_revert_failed", since, &id);
        assert_eq!(debt.len(), 1, "{debt:?}");
        assert_eq!(debt[0]["code"], "cloud_store_failed");
    }

    #[test]
    fn the_prefix_owner_refuses_another_installation() {
        let env = setup();
        env.sets.ensure_owner(INSTALL, BASE).unwrap();
        env.sets.ensure_owner(INSTALL, BASE).unwrap();
        let err = env
            .sets
            .ensure_owner("fedcba9876543210", BASE)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_prefix_owned");
        assert_eq!(env.sets.owner().unwrap().as_deref(), Some(INSTALL));
        // Another installation never collects (or applies retention) here.
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let far = BASE + 30 * 86_400_000;
        let err = env
            .sets
            .collect("fedcba9876543210", &retention(true), far)
            .err()
            .unwrap();
        assert_eq!(err.code, "cloud_prefix_owned");
        assert_eq!(data_objects(&env, &ids[0]), 3);
        let out = env.sets.collect(INSTALL, &retention(true), far).unwrap();
        assert_eq!(out.deleted, vec![ids[0].clone()]);
    }

    #[test]
    fn listing_reports_unrecorded_data_without_collecting_it() {
        let env = setup();
        let stray = "vlite/prod/sets/20231114T221320Z-00000000000000aa/objects/x";
        env.data.set_raw(stray, b"x");
        let listing = env.sets.list().unwrap();
        assert_eq!(listing.sets.len(), 1);
        assert!(listing.sets[0].record.is_none() && listing.sets[0].error.is_some());
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.unreadable.len(), 1);
        assert!(env.data.raw(stray).is_some());
    }

    #[test]
    fn a_shared_container_keeps_records_out_of_data_counts() {
        let store = Arc::new(Memory::default());
        let mut env = setup();
        env.sets = Sets::new(store.clone(), store.clone(), true, "p/".into());
        env.meta = store.clone();
        env.data = store;
        let ids: Vec<String> = (0..3).map(|i| publish(&env, BASE + i * 1000)).collect();
        let listing = env.sets.list().unwrap();
        assert!(listing.sets.iter().all(|s| s.data_objects == 3));
        let out = env
            .sets
            .collect(INSTALL, &retention(true), BASE + 86_400_000)
            .unwrap();
        assert_eq!(out.deleted, vec![ids[0].clone()]);
        assert_eq!(record(&env, &ids[0]).state, SetState::Tombstoned);
        assert!(env.meta.raw(&env.sets.tombstone_key(&ids[0])).is_some());
    }
}
