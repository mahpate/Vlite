//! Offline maintenance: locked validation and non-destructive copy-out operations.
//!
//! No function repairs sources, overwrites destinations, or replaces open files.

use crate::compact::catalog;
use crate::crypto::Cipher;
pub use crate::logops::{
    LogSegment, RestoreReport, RestoreTarget, export_log_segment, reencrypt, restore_to,
};
use crate::property_graph::engine::GraphId;
#[doc(no_inline)]
pub use crate::property_graph::{
    GraphCounts, GraphInspection, GraphVerification, StripGraphReport, enable_graph, inspect_graph,
    strip_graph, verify_graph,
};
use crate::{Database, EncryptionKey, Error, LockedFile, Result, format, import};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tempfile::NamedTempFile;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inspection {
    pub format_version: u32,
    pub dimensions: usize,
    pub live_records: usize,
    /// Validated log frames, not a lifetime mutation counter after compaction.
    pub commits: u64,
    pub file_bytes: u64,
    pub valid_bytes: u64,
    pub incomplete_tail_bytes: u64,
}

/// `inspect` plus v4 structure. `inspection.live_records` counts all collections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectionDetail {
    pub inspection: Inspection,
    /// Nonzero v4 lineage; None for v1–v3.
    pub lineage: Option<u64>,
    /// Live collections including `default` (always 1 for v1–v3).
    pub collections: usize,
    pub open_imports: usize,
}

/// Result of `verify`: full validation plus a whole-file IEEE CRC-32.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verification {
    pub inspection: Inspection,
    pub bytes: u64,
    pub crc32: u32,
}

/// Result of a successful `drill`. The scratch file has already been deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillReport {
    pub backup: Inspection,
    /// Lineage assigned to the scratch restore (v4 only).
    pub scratch_lineage: Option<u64>,
    pub collections: usize,
    /// Non-empty collections whose smallest ID was found by exact k=1 search.
    pub probes: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactionReport {
    pub source: Inspection,
    pub output: Inspection,
}

/// Successful checked, identity-preserving copy-out compaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityPreservingCompactionReport {
    pub lineage: u64,
    pub sequence: u64,
    /// Change-feed history below this sequence is not present in the candidate.
    pub history_floor_sequence: u64,
    pub source_bytes: u64,
    pub candidate_bytes: u64,
    pub bytes_reclaimed: u64,
}

/// A checked identity-preserving compaction refusal or failure.
#[derive(Debug)]
#[non_exhaustive]
pub enum IdentityPreservingCompactionError {
    HistoryAcknowledgementRequired,
    OutputPathConflict,
    OutputAlreadyExists(PathBuf),
    SourceRefused {
        code: &'static str,
        detail: String,
    },
    CandidateMismatch(String),
    Operation(Error),
    SpaceNotReclaimed {
        source_bytes: u64,
        candidate_bytes: u64,
    },
}

impl std::fmt::Display for IdentityPreservingCompactionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HistoryAcknowledgementRequired => {
                write!(
                    f,
                    "history_ack_required: acknowledge feed-history truncation"
                )
            }
            Self::OutputPathConflict => {
                write!(
                    f,
                    "output_path_conflict: source, staging and candidate paths must differ"
                )
            }
            Self::OutputAlreadyExists(path) => {
                write!(f, "output_exists: {} already exists", path.display())
            }
            Self::SourceRefused { code, detail } => write!(f, "{code}: {detail}"),
            Self::CandidateMismatch(detail) => write!(f, "validation_failed: {detail}"),
            Self::Operation(error) => write!(f, "{error}"),
            Self::SpaceNotReclaimed {
                source_bytes,
                candidate_bytes,
            } => write!(
                f,
                "space_not_reclaimed: source_bytes={source_bytes} candidate_bytes={candidate_bytes}"
            ),
        }
    }
}

impl std::error::Error for IdentityPreservingCompactionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Operation(error) => Some(error),
            _ => None,
        }
    }
}

fn prospective_canonical_path(path: &Path) -> io::Result<PathBuf> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                resolved.pop();
            }
            std::path::Component::Normal(name) => {
                let next = resolved.join(name);
                match std::fs::canonicalize(&next) {
                    Ok(canonical) => resolved = canonical,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => resolved = next,
                    Err(error) => return Err(error),
                }
            }
            _ => resolved.push(component.as_os_str()),
        }
    }
    Ok(resolved)
}

fn paths_alias(left: &Path, right: &Path) -> bool {
    #[cfg(windows)]
    {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        left == right
    }
}

/// Builds a fresh identity-preserving candidate from a closed, frozen v5
/// single-file copy. The source and outputs must be distinct; both output
/// paths must be new. This checked path refuses unsupported source state,
/// validates the candidate's preserved logical state, and succeeds only when
/// the candidate is smaller than the frozen source.
///
/// The caller must explicitly acknowledge that feed history below the final
/// sequence is truncated. The source is never modified. The staging directory
/// and candidate are not automatically removed if an operation fails.
pub fn compact_identity_preserving(
    frozen_source: impl AsRef<Path>,
    staging_directory: impl AsRef<Path>,
    candidate_file: impl AsRef<Path>,
    acknowledge_history_truncation: bool,
) -> std::result::Result<IdentityPreservingCompactionReport, IdentityPreservingCompactionError> {
    identity_preserving(
        frozen_source.as_ref(),
        staging_directory.as_ref(),
        candidate_file.as_ref(),
        None,
        acknowledge_history_truncation,
    )
}

/// [`compact_identity_preserving`] for an encrypted frozen source. The source
/// is authenticated with `key` while it is scanned; the staging directory and
/// candidate are written with the same key and keep the source's encryption
/// profile (key ID and descriptor), which validation checks along with the
/// logical state. A wrong key is `EncryptionKeyMismatch` and a key for a plain
/// source `NotEncrypted`, both before any output exists. The keyless function
/// keeps refusing encrypted sources.
pub fn compact_identity_preserving_with_key(
    frozen_source: impl AsRef<Path>,
    staging_directory: impl AsRef<Path>,
    candidate_file: impl AsRef<Path>,
    key: &EncryptionKey,
    acknowledge_history_truncation: bool,
) -> std::result::Result<IdentityPreservingCompactionReport, IdentityPreservingCompactionError> {
    identity_preserving(
        frozen_source.as_ref(),
        staging_directory.as_ref(),
        candidate_file.as_ref(),
        Some(key),
        acknowledge_history_truncation,
    )
}

fn identity_preserving(
    frozen_source: &Path,
    staging_directory: &Path,
    candidate_file: &Path,
    key: Option<&EncryptionKey>,
    acknowledge_history_truncation: bool,
) -> std::result::Result<IdentityPreservingCompactionReport, IdentityPreservingCompactionError> {
    if !acknowledge_history_truncation {
        return Err(IdentityPreservingCompactionError::HistoryAcknowledgementRequired);
    }

    if frozen_source == staging_directory
        || frozen_source == candidate_file
        || staging_directory == candidate_file
    {
        return Err(IdentityPreservingCompactionError::OutputPathConflict);
    }
    if frozen_source.is_dir() {
        return Err(IdentityPreservingCompactionError::SourceRefused {
            code: "unsupported_source",
            detail: "source must be a frozen single-file database".into(),
        });
    }
    for output in [staging_directory, candidate_file] {
        let exists = match std::fs::symlink_metadata(output) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => {
                return Err(IdentityPreservingCompactionError::Operation(Error::Io(
                    error,
                )));
            }
        };
        if exists {
            return Err(IdentityPreservingCompactionError::OutputAlreadyExists(
                output.to_path_buf(),
            ));
        }
    }
    let frozen_identity = prospective_canonical_path(frozen_source)
        .map_err(|error| IdentityPreservingCompactionError::Operation(Error::Io(error)))?;
    let staging_identity = prospective_canonical_path(staging_directory)
        .map_err(|error| IdentityPreservingCompactionError::Operation(Error::Io(error)))?;
    let candidate_identity = prospective_canonical_path(candidate_file)
        .map_err(|error| IdentityPreservingCompactionError::Operation(Error::Io(error)))?;
    if paths_alias(&frozen_identity, &staging_identity)
        || paths_alias(&frozen_identity, &candidate_identity)
        || paths_alias(&staging_identity, &candidate_identity)
    {
        return Err(IdentityPreservingCompactionError::OutputPathConflict);
    }

    let transformed =
        match compaction::transform_keyed(frozen_source, staging_directory, candidate_file, key) {
            Ok(transformed) => transformed,
            Err(compaction::TransformError::Refused(refusal)) => {
                return Err(IdentityPreservingCompactionError::SourceRefused {
                    code: refusal.code,
                    detail: refusal.detail,
                });
            }
            Err(compaction::TransformError::Mismatch(detail)) => {
                return Err(IdentityPreservingCompactionError::CandidateMismatch(detail));
            }
            Err(compaction::TransformError::Failed(error)) => {
                return Err(IdentityPreservingCompactionError::Operation(error));
            }
        };

    let source_bytes = transformed.before.file_bytes;
    let candidate_bytes = transformed.after.file_bytes;
    if candidate_bytes >= source_bytes {
        return Err(IdentityPreservingCompactionError::SpaceNotReclaimed {
            source_bytes,
            candidate_bytes,
        });
    }

    Ok(IdentityPreservingCompactionReport {
        lineage: transformed.before.lineage,
        sequence: transformed.before.sequence,
        history_floor_sequence: transformed.after.sequence,
        source_bytes,
        candidate_bytes,
        bytes_reclaimed: source_bytes - candidate_bytes,
    })
}

/// Read-only source under an exclusive lock. A directory store reads as its
/// logical byte stream, so every tool accepts it (and `backup` packs it into
/// a single file).
pub(crate) fn source(path: &Path) -> Result<LockedFile> {
    if path.is_dir() {
        return Ok(LockedFile::chain(crate::directory::open(
            path,
            crate::directory::Access::ReadExclusive,
        )?));
    }
    let file = File::open(path)?;
    let lock = crate::lock_read_exclusive(&file, path)?;
    Ok(crate::LockedFile(crate::Backing::Disk(file), lock))
}

pub(crate) fn inspection(loaded: &format::Loaded) -> Inspection {
    Inspection {
        format_version: loaded.version,
        dimensions: loaded.dimensions,
        live_records: loaded.live_records(),
        commits: loaded.sequence,
        file_bytes: loaded.end + loaded.incomplete_bytes,
        valid_bytes: loaded.end,
        incomplete_tail_bytes: loaded.incomplete_bytes,
    }
}

pub(crate) fn require_complete(loaded: &format::Loaded) -> Result<()> {
    if loaded.incomplete_bytes != 0 {
        return Err(Error::IncompleteTail {
            offset: loaded.end,
            bytes: loaded.incomplete_bytes,
        });
    }
    Ok(())
}

/// Fully validates a closed source while holding its exclusive OS lock.
///
/// An incomplete tail is reported, not repaired. Corruption is returned as an
/// error. The source is opened read-only and its bytes are never modified.
pub fn inspect(path: impl AsRef<Path>) -> Result<Inspection> {
    inspect_inner(path.as_ref(), None)
}

/// `inspect` for an encrypted file; validates every frame's authentication tag.
pub fn inspect_with_key(path: impl AsRef<Path>, key: &EncryptionKey) -> Result<Inspection> {
    inspect_inner(path.as_ref(), Some(key))
}

fn inspect_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<Inspection> {
    let mut file = source(path)?;
    Ok(inspection(&format::load_with(&mut file, key)?))
}

/// Like `inspect`, also reporting lineage, collections and open import jobs.
pub fn inspect_detail(path: impl AsRef<Path>) -> Result<InspectionDetail> {
    inspect_detail_inner(path.as_ref(), None)
}

/// `inspect_detail` for an encrypted file; validates every frame's
/// authentication tag.
pub fn inspect_detail_with_key(
    path: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<InspectionDetail> {
    inspect_detail_inner(path.as_ref(), Some(key))
}

/// The detail needs no records, so an encrypted file is summarized without
/// holding its payloads (ITEM-010); an incomplete tail is still reported.
fn inspect_detail_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<InspectionDetail> {
    let mut file = source(path)?;
    Ok(detail(&format::summarize_with(&mut file, key)?))
}

/// Fully validates a complete closed file and computes a CRC-32 over all of
/// its bytes. An incomplete tail is an error. The file is never modified.
pub fn verify(path: impl AsRef<Path>) -> Result<Verification> {
    verify_inner(path.as_ref(), None)
}

/// `verify` for an encrypted file.
pub fn verify_with_key(path: impl AsRef<Path>, key: &EncryptionKey) -> Result<Verification> {
    verify_inner(path.as_ref(), Some(key))
}

fn verify_inner(path: &Path, key: Option<&EncryptionKey>) -> Result<Verification> {
    verify_loaded(path, key).map(|(verification, _)| verification)
}

/// `verify` that also returns the replayed file.
pub(crate) fn verify_loaded(
    path: &Path,
    key: Option<&EncryptionKey>,
) -> Result<(Verification, format::Loaded)> {
    let mut file = source(path)?;
    let loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    let verification = checksummed(&mut file, inspection(&loaded))?;
    Ok((verification, loaded))
}

/// `verify` and `inspect_detail` in one pass, for a check that needs no
/// records: the same lock, replay checks and CRC as `verify_loaded`, without
/// holding the payloads of an encrypted file (ITEM-010).
#[cfg_attr(not(feature = "server"), allow(dead_code))]
pub(crate) fn verify_summary(
    path: &Path,
    key: Option<&EncryptionKey>,
) -> Result<(Verification, InspectionDetail)> {
    let mut file = source(path)?;
    let summary = format::summarize_with(&mut file, key)?;
    let detail = complete_detail(&summary)?;
    let verification = checksummed(&mut file, detail.inspection.clone())?;
    Ok((verification, detail))
}

/// The detail of a replayed `summary`; an incomplete tail is an error, as
/// `require_complete`.
#[cfg_attr(not(feature = "server"), allow(dead_code))]
pub(crate) fn complete_detail(summary: &format::Summary) -> Result<InspectionDetail> {
    if summary.incomplete_bytes != 0 {
        return Err(Error::IncompleteTail {
            offset: summary.end,
            bytes: summary.incomplete_bytes,
        });
    }
    Ok(detail(summary))
}

/// The detail of a replayed `summary`, an incomplete tail included.
fn detail(summary: &format::Summary) -> InspectionDetail {
    InspectionDetail {
        inspection: Inspection {
            format_version: summary.version,
            dimensions: summary.dimensions,
            live_records: summary.live_records,
            commits: summary.sequence,
            file_bytes: summary.end + summary.incomplete_bytes,
            valid_bytes: summary.end,
            incomplete_tail_bytes: summary.incomplete_bytes,
        },
        lineage: summary.lineage,
        collections: summary.collections,
        open_imports: summary.open_imports,
    }
}

/// A whole-file CRC-32 of `file`, which must still hold the bytes replay
/// read.
fn checksummed(file: &mut LockedFile, inspection: Inspection) -> Result<Verification> {
    file.seek(SeekFrom::Start(0))?;
    let mut crc = 0u32;
    let mut bytes = 0u64;
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        crc = format::crc32_update(crc, &buffer[..read]);
        bytes += read as u64;
    }
    if bytes != inspection.file_bytes {
        return Err(io::Error::other("file size changed during verification").into());
    }
    Ok(Verification {
        inspection,
        bytes,
        crc32: crc,
    })
}

/// Creates a validated, byte-identical snapshot at a previously nonexistent path.
///
/// The source must be complete, valid and not owned by another database handle.
/// Output is staged in its destination directory, synced and published without
/// overwrite. Unix also syncs that directory; Windows directory-entry power-loss
/// durability is not guaranteed. On Unix, a directory-sync error after publication
/// returns PublicationIndeterminate with the already-published destination.
pub fn backup(source_path: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<Inspection> {
    backup_inner(source_path.as_ref(), destination.as_ref(), None)
}

/// `backup` of an encrypted file: a byte-identical copy that stays encrypted
/// under the same key.
pub fn backup_with_key(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<Inspection> {
    backup_inner(source_path.as_ref(), destination.as_ref(), Some(key))
}

/// Converts a V5 single-file database into a new directory store at
/// `destination` (which must not exist): one checkpoint image holding every
/// record revision, compare-and-set state and graph, plus an empty log. The
/// lineage is kept, so change-feed cursors at or after the source's last
/// commit stay valid. The source is never modified.
///
/// Pack a directory store back into one file with `backup`. Older formats
/// (`UnsupportedVersion`; run `upgrade` first) and files with commit
/// timestamps (`UnsupportedFeature`) are rejected. A failure before the
/// destination's manifest is in place removes it again; on Unix, a
/// directory-sync error after that returns `PublicationIndeterminate` and
/// keeps the store.
pub fn convert_to_directory(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> Result<Inspection> {
    convert_inner(source_path.as_ref(), destination.as_ref(), None)
}

/// `convert_to_directory` of an encrypted file; the store stays encrypted
/// under the same key.
pub fn convert_to_directory_with_key(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<Inspection> {
    convert_inner(source_path.as_ref(), destination.as_ref(), Some(key))
}

fn convert_inner(
    source_path: &Path,
    destination: &Path,
    key: Option<&EncryptionKey>,
) -> Result<Inspection> {
    let mut file = source(source_path)?;
    let loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    if loaded.version != format::V5 {
        return Err(Error::UnsupportedVersion(loaded.version));
    }
    if loaded.flags & format::FLAG_TIMESTAMPS != 0 {
        return Err(Error::UnsupportedFeature(format::FLAG_TIMESTAMPS));
    }
    let converted = crate::directory::create_converted(destination, &loaded)?;
    converted.unlock()?;
    drop(converted);
    drop(file);
    inspect_inner(destination, key)
}

/// Private P3a copy-out candidate. Selection is explicit by collection name;
/// neither the precision intent nor this entry point exists in release builds.
/// A new lineage invalidates feed/replica history, not numeric CAS revisions.
#[cfg(test)]
pub(crate) fn convert_precision(
    source_path: &Path,
    destination: &Path,
    key: Option<&EncryptionKey>,
    selected: &[(&str, catalog::Precision)],
    directory: bool,
) -> Result<Inspection> {
    if !crate::compact::precision_supported() {
        return Err(Error::UnsupportedFeature(format::FLAG_PRECISION));
    }
    let mut file = source(source_path)?;
    let mut loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    if loaded.version != format::V5 {
        return Err(Error::UnsupportedVersion(loaded.version));
    }
    let supported = format::FLAG_ENCRYPTED
        | format::FLAG_GRAPH
        | format::FLAG_HISTORY
        | format::FLAG_COMPACT
        | format::FLAG_PRECISION;
    if loaded.flags & !supported != 0 {
        return Err(Error::UnsupportedFeature(loaded.flags & !supported));
    }
    if import::Registry::from_markers(&loaded.imports)
        .open_jobs()
        .next()
        .is_some()
    {
        return Err(Error::InvalidQuery(
            "precision conversion requires closed imports",
        ));
    }
    if selected.is_empty() {
        return Err(Error::InvalidQuery(
            "precision conversion requires a selection",
        ));
    }
    let mut targets = std::collections::BTreeMap::new();
    for &(name, precision) in selected {
        let (&id, collection) = loaded
            .collections
            .iter()
            .find(|(_, collection)| collection.name == name)
            .ok_or(Error::CollectionNotFound)?;
        if targets.insert(id, precision).is_some() {
            return Err(Error::InvalidQuery(
                "duplicate precision conversion selection",
            ));
        }
        // Check all retained values, including expired rows and every named
        // history/staged version, before modifying state or creating output.
        for record in collection.records.values() {
            crate::validate_stored(collection.dimensions, Some(precision), &record.vector)?;
        }
        for record in collection.vectors.records.values() {
            for (name, versions) in &record.dense {
                let dimensions = collection.vectors.specs[name].dimensions;
                for version in versions {
                    crate::validate_stored(dimensions, Some(precision), &version.vector)?;
                }
            }
        }
    }
    for (&id, collection) in &mut loaded.collections {
        let precision = targets
            .get(&id)
            .copied()
            .unwrap_or(collection.precision.unwrap_or(catalog::Precision::Float32));
        collection.precision = Some(precision);
        if !targets.contains_key(&id) {
            continue;
        }
        let ids: Vec<_> = collection.records.keys().copied().collect();
        for id in ids {
            crate::round_stored(
                Some(precision),
                &mut collection.records.get_mut(&id).unwrap().vector,
            )?;
        }
        for record in collection.vectors.records.values_mut() {
            for version in record.dense.values_mut().flatten() {
                crate::round_stored(Some(precision), &mut version.vector)?;
            }
        }
    }
    loaded.lineage = Some(format::new_lineage()?);
    loaded.sequence = loaded.sequence.max(1);
    loaded.flags |= format::FLAG_PRECISION;
    if directory {
        let converted = crate::directory::create_converted(destination, &loaded)?;
        converted.unlock()?;
        drop(converted);
        inspect_inner(destination, key)
    } else {
        publish_with(destination, key, |output| {
            write_v5_image(
                output,
                &loaded,
                loaded.lineage.unwrap(),
                None,
                None,
                loaded.cipher.as_ref(),
                loaded.flags & (format::FLAG_GRAPH | format::FLAG_PRECISION),
                loaded.sequence,
            )
        })
    }
}

fn backup_inner(
    source_path: &Path,
    destination: &Path,
    key: Option<&EncryptionKey>,
) -> Result<Inspection> {
    let mut file = source(source_path)?;
    let loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    let expected = inspection(&loaded);
    publish_with(destination, key, |output| {
        file.seek(SeekFrom::Start(0))?;
        let copied = io::copy(&mut file, output)?;
        if copied != expected.file_bytes {
            return Err(io::Error::other("source size changed during backup").into());
        }
        Ok(())
    })
}

/// Restores a valid backup into a new path. Existing paths are never replaced.
///
/// This is the same validated byte-copy contract as backup, not an in-place
/// disaster-recovery overwrite or an implicit tail repair.
/// v1–v3 backups are restored byte-identically. v4 restores are identical
/// except for a fresh lineage in the header (bytes 16..24 and header CRC), so a
/// restored copy never shares an identity with the database it came from.
pub fn restore(backup_path: impl AsRef<Path>, destination: impl AsRef<Path>) -> Result<Inspection> {
    restore_inner(backup_path.as_ref(), destination.as_ref(), None)
}

/// `restore` of an encrypted backup (same key; the restored copy keeps its
/// salt and key ID but gets a new lineage).
pub fn restore_with_key(
    backup_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<Inspection> {
    restore_inner(backup_path.as_ref(), destination.as_ref(), Some(key))
}

fn restore_inner(
    backup_path: &Path,
    destination: &Path,
    key: Option<&EncryptionKey>,
) -> Result<Inspection> {
    let mut file = source(backup_path)?;
    let loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    let expected = inspection(&loaded);
    let lineage = if loaded.version >= format::V4 {
        Some(format::new_lineage()?)
    } else {
        None
    };
    publish_with(destination, key, |output| {
        file.seek(SeekFrom::Start(0))?;
        let copied = io::copy(&mut file, output)?;
        if copied != expected.file_bytes {
            return Err(io::Error::other("source size changed during restore").into());
        }
        if let Some(lineage) = lineage {
            output.seek(SeekFrom::Start(0))?;
            output.write_all(&if loaded.version >= format::V5 {
                format::header_v5_flags(
                    loaded.dimensions,
                    lineage,
                    loaded.collection_floor,
                    loaded.flags,
                    None,
                )
            } else {
                format::header_v4(loaded.dimensions, lineage, loaded.collection_floor)
            })?;
        }
        Ok(())
    })
}

/// Writes only live records to a new standalone file: v3 for v1–v3 sources,
/// v4 (with a new lineage) for v4 sources.
///
/// v4 output contains, in order: collection create frames (original IDs, names,
/// dimensions and settings), a `default` settings frame if one was persisted,
/// live records per collection, and one snapshot checkpoint per open import
/// job (cumulative row counts, last digest). Closed import jobs are not carried.
/// The original database remains untouched. IDs, component bits, dimensions and
/// payloads are preserved; tombstones and old values are removed. Log sequences
/// restart at one. Close all handles before choosing the new file as the active
/// database; this function never renames over the source.
pub fn compact(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> Result<CompactionReport> {
    compact_at(source_path, destination, crate::current_time_ms())
}

/// Compacts at an explicit Unix-millisecond clock; v5 records expired at or
/// before `now_ms` are omitted, and so are graph nodes and edges due by then
/// with every edge of an omitted node.
pub fn compact_at(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    now_ms: u64,
) -> Result<CompactionReport> {
    compact_inner(source_path.as_ref(), destination.as_ref(), now_ms, None)
}

/// Compacts an encrypted v5 file into a new encrypted file under the same key
/// (fresh salt, so every ciphertext differs from the source).
pub fn compact_with_key(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<CompactionReport> {
    compact_inner(
        source_path.as_ref(),
        destination.as_ref(),
        crate::current_time_ms(),
        Some(key),
    )
}

fn compact_inner(
    source_path: &Path,
    destination: &Path,
    now_ms: u64,
    key: Option<&EncryptionKey>,
) -> Result<CompactionReport> {
    let mut file = source(source_path)?;
    let loaded = format::load_with(&mut file, key)?;
    require_complete(&loaded)?;
    let source = inspection(&loaded);
    let cipher = key.map(Cipher::create).transpose()?;
    // Graph-enabled sources keep `FLAG_GRAPH` and their graph state; like
    // vector files, the rewrite carries no commit timestamps. Gap 4: a
    // temporal source keeps its capability with its temporal edges.
    let graph_flags = loaded.flags & (format::FLAG_GRAPH | format::FLAG_TEMPORAL);
    let output = if loaded.version >= format::V4 {
        let lineage = format::new_lineage()?;
        publish_with(destination, key, |output| {
            if loaded.version >= format::V5 {
                write_v5(
                    output,
                    &loaded,
                    lineage,
                    now_ms,
                    cipher.as_ref(),
                    graph_flags,
                )
            } else {
                write_v4(output, &loaded, lineage)
            }
        })?
    } else {
        publish(destination, |output| {
            output.write_all(&format::header(loaded.dimensions))?;
            let mut sequence = 0u64;
            for (&id, record) in loaded.default_records() {
                sequence = sequence.checked_add(1).ok_or(Error::SequenceExhausted)?;
                output.write_all(&format::frame(sequence, id, Some(record)))?;
            }
            Ok(())
        })?
    };
    Ok(CompactionReport { source, output })
}

/// Explicit offline upgrade of a closed v1–v4 file to v4; v5 sources stay v5.
///
/// IDs, vector bits, payloads and metadata are preserved in the `default`
/// collection; the output gets a new lineage. The source is never modified and
/// the destination must not exist. A v4 source is compacted as by `compact`;
/// a graph-enabled source (always v5) is copied like a plain v5 source and
/// keeps `FLAG_GRAPH`, its graph state and its node/edge high-water marks.
pub fn upgrade(
    source_path: impl AsRef<Path>,
    destination: impl AsRef<Path>,
) -> Result<CompactionReport> {
    let mut file = source(source_path.as_ref())?;
    let loaded = format::load(&mut file)?;
    require_complete(&loaded)?;
    let source = inspection(&loaded);
    // Gap 4: like `compact`, a temporal source keeps its capability.
    let graph_flags = loaded.flags & (format::FLAG_GRAPH | format::FLAG_TEMPORAL);
    let lineage = format::new_lineage()?;
    let output = publish(destination.as_ref(), |output| {
        if loaded.version >= format::V5 {
            write_v5(
                output,
                &loaded,
                lineage,
                crate::current_time_ms(),
                None,
                graph_flags,
            )
        } else {
            write_v4(output, &loaded, lineage)
        }
    })?;
    Ok(CompactionReport { source, output })
}

fn write_v4(output: &mut File, loaded: &format::Loaded, lineage: u64) -> Result<()> {
    let mut sequence = 0u64;
    let mut next = || -> Result<u64> {
        sequence = sequence.checked_add(1).ok_or(Error::SequenceExhausted)?;
        Ok(sequence)
    };
    // The new lineage inherits the source's collection-ID high-water mark, so
    // IDs of dropped collections are never assigned again after a rewrite.
    output.write_all(&format::header_v4(
        loaded.dimensions,
        lineage,
        loaded.collection_high,
    ))?;
    for (&id, collection) in loaded.collections.range(1..) {
        output.write_all(&format::collection_create_frame(
            next()?,
            id,
            &collection.name,
            collection.dimensions,
            &collection.settings,
        ))?;
    }
    let default = &loaded.collections[&0];
    if default.settings_persisted {
        output.write_all(&format::settings_frame(next()?, 0, &default.settings))?;
    }
    for (&collection_id, collection) in &loaded.collections {
        for (&id, record) in &collection.records {
            output.write_all(&format::record_frame(
                next()?,
                collection_id,
                id,
                Some(record),
            ))?;
        }
    }
    let registry = import::Registry::from_markers(&loaded.imports);
    for (job, state) in registry.open_jobs() {
        let marker = import::snapshot_marker(job, state);
        output.write_all(&format::FrameWriter::bare(next()?).batch(
            state.collection,
            &[],
            0,
            Some(&marker),
        ))?;
    }
    Ok(())
}

fn drill_failure(reason: &'static str) -> Error {
    Error::Corrupt { offset: 0, reason }
}

/// Restore drill: restores `backup_path` to a new `drill-<ms>-<random>.vlite`
/// in `workdir` (fresh lineage for v4), opens it with full validation,
/// compares collections and live counts with the backup, and for every
/// non-empty collection runs an exact k=1 squared-L2 search with the vector of
/// its smallest ID, expecting that ID at distance 0. The scratch file is always
/// deleted. Mismatches are reported as `Corrupt` with offset 0. Neither the
/// backup nor any other file is modified.
pub fn drill(backup_path: impl AsRef<Path>, workdir: impl AsRef<Path>) -> Result<DrillReport> {
    drill_inner(backup_path.as_ref(), workdir.as_ref(), None)
}

/// `drill` of an encrypted backup: the scratch restore keeps the backup's
/// encryption and is opened with `key`. A missing, wrong or unneeded key is
/// refused before any scratch file is created.
pub fn drill_with_key(
    backup_path: impl AsRef<Path>,
    workdir: impl AsRef<Path>,
    key: &EncryptionKey,
) -> Result<DrillReport> {
    drill_inner(backup_path.as_ref(), workdir.as_ref(), Some(key))
}

fn drill_inner(
    backup_path: &Path,
    workdir: &Path,
    key: Option<&EncryptionKey>,
) -> Result<DrillReport> {
    let (expected, same_graph) = {
        let mut file = source(backup_path)?;
        let loaded = format::load_with(&mut file, key)?;
        require_complete(&loaded)?;
        let expected: Vec<(String, usize)> = loaded
            .collections
            .values()
            .map(|collection| (collection.name.clone(), collection.records.len()))
            .collect();
        (expected, graph_check(loaded))
    };
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let scratch: PathBuf = workdir.join(format!(
        "drill-{millis}-{:016x}.vlite",
        format::new_lineage()?
    ));
    let backup = restore_inner(backup_path, &scratch, key)?;
    let result = probe(&scratch, key, &expected, same_graph);
    let removed = std::fs::remove_file(&scratch);
    let (scratch_lineage, probes) = result?;
    removed?;
    Ok(DrillReport {
        backup,
        scratch_lineage,
        collections: expected.len(),
        probes,
    })
}

/// The drill's graph check: a graph-enabled backup must reopen to exactly
/// its replayed graph state (LEG-011).
fn graph_check(loaded: format::Loaded) -> impl FnOnce(&Database) -> bool {
    let graph = loaded.graph;
    move |db| db.graph == graph
}

fn probe(
    path: &Path,
    key: Option<&EncryptionKey>,
    expected: &[(String, usize)],
    same_graph: impl FnOnce(&Database) -> bool,
) -> Result<(Option<u64>, usize)> {
    let db = match key {
        Some(key) => Database::open_encrypted(path, key)?,
        None => Database::open(path)?,
    };
    let infos = db.collections()?;
    if infos.len() != expected.len()
        || infos
            .iter()
            .zip(expected)
            .any(|(info, (name, live))| info.name != *name || info.live_records != *live)
    {
        return Err(drill_failure(
            "drill collection names or live counts differ",
        ));
    }
    if !same_graph(&db) {
        return Err(drill_failure("drill graph state differs"));
    }
    let mut probes = 0;
    for info in &infos {
        let collection = db.collection(&info.name)?;
        let Some(smallest) = collection.first_id() else {
            continue;
        };
        let record = collection
            .get(smallest)?
            .ok_or_else(|| drill_failure("drill smallest ID is missing"))?;
        let hits = collection.search(&record.vector, 1)?;
        if hits.len() != 1 || hits[0].id != smallest || hits[0].distance != 0.0 {
            return Err(drill_failure(
                "drill exact self-search did not return the probe",
            ));
        }
        probes += 1;
    }
    let lineage = db.lineage();
    db.close()?;
    Ok((lineage, probes))
}

fn publish(destination: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<Inspection> {
    publish_with(destination, None, write)
}

pub(crate) fn publish_with(
    destination: &Path,
    key: Option<&EncryptionKey>,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<Inspection> {
    publish_held(destination, key, write).map(|(report, _held)| report)
}

/// Publishes the complete, validated and synced output of `write` at
/// `destination`, which must not exist, and returns it still holding the
/// exclusive lock taken before its name became visible, where supported:
/// nobody opens a store before its publisher is done with it. A failure
/// before that leaves nothing behind; once the name is visible the file is
/// never removed, and a failed directory sync (Unix; Windows offers none) is
/// `PublicationIndeterminate`.
pub(crate) fn publish_held(
    destination: &Path,
    key: Option<&EncryptionKey>,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<(Inspection, LockedFile)> {
    let parent = destination
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staging = NamedTempFile::new_in(parent)?;
    write(staging.as_file_mut())?;
    // Each writer loaded (and reported) its source first.
    let loaded = format::reload_with(staging.as_file_mut(), key)?;
    require_complete(&loaded)?;
    let report = inspection(&loaded);
    staging.as_file().sync_all()?;
    #[cfg(not(test))]
    let lock_result = staging.as_file().try_lock();
    #[cfg(test)]
    let lock_result = publication_lock::try_lock(staging.as_file());
    match lock_result {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Err(Error::Locked),
        // Preserve publication on filesystems/platforms that do not support locking.
        Err(std::fs::TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {}
        Err(std::fs::TryLockError::Error(error)) => return Err(Error::Io(error)),
    }
    #[cfg(test)]
    failpoint::hit(failpoint::Stage::Staged)?;
    let published = staging
        .persist_noclobber(destination)
        .map_err(|error| Error::Io(error.error))?;
    // Keep the staged file's restrictive permissions and never recreate output
    // via a truncating open. A final name is visible only after a complete sync.
    let held = LockedFile::disk(published);
    #[cfg(test)]
    failpoint::hit(failpoint::Stage::Visible).map_err(|source| {
        Error::PublicationIndeterminate {
            destination: destination.to_path_buf(),
            source,
        }
    })?;
    #[cfg(unix)]
    File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|source| Error::PublicationIndeterminate {
            destination: destination.to_path_buf(),
            source,
        })?;
    Ok((report, held))
}

#[cfg_attr(not(any(test, feature = "server")), allow(dead_code))]
pub(crate) mod compaction;

#[cfg(test)]
mod publication_lock {
    use std::{cell::RefCell, fs::File, fs::TryLockError};

    type Hook = Box<dyn FnMut(&File) -> Result<(), TryLockError>>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn arm(hook: impl FnMut(&File) -> Result<(), TryLockError> + 'static) -> Armed {
        HOOK.with(|slot| {
            assert!(slot.borrow_mut().replace(Box::new(hook)).is_none());
        });
        Armed
    }

    pub(super) struct Armed;

    impl Drop for Armed {
        fn drop(&mut self) {
            HOOK.with(|slot| slot.borrow_mut().take());
        }
    }

    pub(super) fn try_lock(file: &File) -> Result<(), TryLockError> {
        HOOK.with(|slot| match slot.borrow_mut().as_mut() {
            Some(hook) => hook(file),
            None => file.try_lock(),
        })
    }
}

/// Test failpoints of a publication (P3a qualification), per thread:
/// `Staged` once the output is complete and synced but its final name
/// (file or manifest) is not visible yet, `Visible` right after that name
/// appeared, where the directory sync follows (none on Windows). A hook
/// error fails the stage as that step's I/O error would.
#[cfg(test)]
pub(crate) mod failpoint {
    use std::cell::RefCell;
    use std::io;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Stage {
        Staged,
        Visible,
    }

    type Hook = Box<dyn FnMut(Stage) -> io::Result<()>>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// Runs `hook` at every stage this thread reaches until the guard drops.
    pub(crate) fn arm(hook: impl FnMut(Stage) -> io::Result<()> + 'static) -> Armed {
        HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
        Armed
    }

    pub(crate) struct Armed;

    impl Drop for Armed {
        fn drop(&mut self) {
            HOOK.with(|slot| slot.borrow_mut().take());
        }
    }

    pub(crate) fn hit(stage: Stage) -> io::Result<()> {
        // Taken out while it runs, so the hook may open stores itself.
        let Some(mut hook) = HOOK.with(|slot| slot.borrow_mut().take()) else {
            return Ok(());
        };
        let result = hook(stage);
        HOOK.with(|slot| *slot.borrow_mut() = Some(hook));
        result
    }
}

/// Writes frames to a file, sealing them when the output is encrypted. In
/// a compact image it counts the frames and digests their prefixes for the
/// end block.
struct Sink<'a> {
    file: &'a mut dyn Write,
    cipher: Option<&'a Cipher>,
    image: Option<(u64, Sha256)>,
}

impl Sink<'_> {
    fn write_all(&mut self, frame: &[u8]) -> Result<()> {
        if let Some((frames, digest)) = &mut self.image {
            *frames += 1;
            digest.update(&frame[..format::PREFIX_SIZE]);
        }
        self.write_raw(frame)
    }

    fn write_raw(&mut self, frame: &[u8]) -> Result<()> {
        match self.cipher {
            Some(cipher) => self.file.write_all(&cipher.seal_frame(frame)?)?,
            None => self.file.write_all(frame)?,
        }
        Ok(())
    }
}

/// Writes a compacted v5 file: `extra_flags` are added to the header flags
/// (the encryption flag follows `cipher`), and with `FLAG_GRAPH` the source's
/// graph state follows the vector data.
pub(crate) fn write_v5(
    file: &mut File,
    loaded: &format::Loaded,
    lineage: u64,
    now_ms: u64,
    cipher: Option<&Cipher>,
    extra_flags: u16,
) -> Result<()> {
    // A rewrite restarts sequences without an image, where a precision
    // store keeps its catalog (P3a): refused before any output.
    if loaded.flags & format::FLAG_PRECISION != 0 {
        return Err(Error::UnsupportedFeature(format::FLAG_PRECISION));
    }
    write_v5_image(
        file,
        loaded,
        lineage,
        Some(now_ms),
        Some(now_ms),
        cipher,
        extra_flags,
        0,
    )
}

/// `write_v5` with a history `floor`: when nonzero the output has
/// `FLAG_HISTORY` and starts with an advance frame at `floor`, the
/// directory-store checkpoint image. Collection frames restate at sequence
/// 1; live records follow as op-14 record blocks per collection in ID order,
/// each record keeping its original sequence (revision) so compare-and-set
/// tokens survive the checkpoint; vector and import frames restate at
/// `floor`, and the graph as op-15 snapshot frames at `floor` (Speed P2b).
/// Without a floor, sequences restart at one and every record and graph body
/// gets its own frame. Records expired at `now_ms` are dropped (S6), and so
/// are graph nodes and edges due at `graph_now_ms` with every edge of a
/// dropped node (Gap 3). Without a clock nothing is dropped: a P3a
/// preserving relocation keeps even records and graph entities that are
/// already expired.
///
/// With `FLAG_PRECISION` (P3a) the image is a compact one: after the
/// collection frames come the capability table, the precision catalog and
/// the whole import registry (instead of open-job markers), and after each
/// graph's snapshot frames its node and edge revisions; the end block
/// closes it. It needs a floor.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_v5_image(
    file: &mut dyn Write,
    loaded: &format::Loaded,
    lineage: u64,
    now_ms: Option<u64>,
    graph_now_ms: Option<u64>,
    cipher: Option<&Cipher>,
    extra_flags: u16,
    floor: u64,
) -> Result<()> {
    let mut sequence = 0u64;
    let mut next = |revision: u64| -> Result<u64> {
        if floor != 0 {
            return Ok(revision);
        }
        sequence = sequence.checked_add(1).ok_or(Error::SequenceExhausted)?;
        Ok(sequence)
    };
    // Recomputed below from the state this image restates.
    let extra_flags = extra_flags & !format::FLAG_GRAPH_REVISIONS;
    let mut flags = if cipher.is_some() {
        format::FLAG_ENCRYPTED | extra_flags
    } else {
        extra_flags
    };
    if floor != 0 {
        flags |= format::FLAG_HISTORY;
    }
    let precise = extra_flags & format::FLAG_PRECISION != 0;
    if precise {
        if floor == 0 {
            return Err(Error::UnsupportedFeature(format::FLAG_PRECISION));
        }
        flags |= format::FLAG_COMPACT;
    }
    // A precision image keeps revisions in its catalog supplement instead.
    if !precise
        && extra_flags & format::FLAG_GRAPH != 0
        && loaded.graph.as_ref().is_some_and(|state| {
            crate::property_graph::frame::restates_revisions(state, graph_now_ms, floor)
        })
    {
        flags |= format::FLAG_GRAPH_REVISIONS;
    }
    let graph_revisions = flags & format::FLAG_GRAPH_REVISIONS != 0;
    #[cfg(test)]
    let graph_blocks = crate::compact::graph_blocks_for(loaded, flags);
    #[cfg(test)]
    if graph_blocks && let Some(state) = loaded.graph.as_ref() {
        crate::compact::graph::framing::preflight(state, graph_now_ms)?;
    }
    file.write_all(&format::header_v5_flags(
        loaded.dimensions,
        lineage,
        loaded.collection_high,
        flags,
        cipher,
    ))?;
    let mut output = Sink {
        file,
        cipher,
        image: precise.then(|| (0, Sha256::new())),
    };
    if floor != 0 {
        output.write_all(&format::advance_frame(floor))?;
    }
    for (&id, collection) in loaded.collections.range(1..) {
        output.write_all(&format::collection_create_frame(
            next(1)?,
            id,
            &collection.name,
            collection.dimensions,
            &collection.settings,
        ))?;
    }
    let default = &loaded.collections[&0];
    if default.settings_persisted {
        output.write_all(&format::settings_frame(next(1)?, 0, &default.settings))?;
    }
    let graph = loaded
        .graph
        .as_ref()
        .filter(|_| extra_flags & format::FLAG_GRAPH != 0);
    let registry = import::Registry::from_markers(&loaded.imports);
    if precise {
        let entries = loaded
            .collections
            .iter()
            .map(|(&collection, state)| {
                Ok(catalog::Entry {
                    collection,
                    precision: state
                        .precision
                        .ok_or_else(|| format::corrupt(0, "collection without a precision"))?,
                    dimensions: state.dimensions,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let graphs = graph.is_some_and(|state| state.graphs().next().is_some());
        let table = crate::compact::table_frame(floor, graphs);
        // P3a: complete-record source blocks have a separate test-only gate.
        #[cfg(test)]
        let table = if graph_blocks {
            crate::compact::precision_table_frame(floor, graphs, loaded, now_ms, flags)
        } else if crate::compact::catalog::payload::enabled() {
            crate::compact::records_table_frame(floor, graphs, loaded, now_ms)
        } else {
            table
        };
        output.write_all(&table)?;
        output.write_all(&catalog::catalog_frame(floor, &entries))?;
        output.write_all(&catalog::imports_frame(floor, &registry)?)?;
    }
    let expired =
        |expiry: Option<u64>| expiry.is_some_and(|expiry| now_ms.is_some_and(|now| expiry <= now));
    for (&collection_id, collection) in &loaded.collections {
        // P3a: the private complete-record codec replaces op 14 only in tests.
        #[cfg(test)]
        if precise && crate::compact::catalog::payload::enabled() {
            crate::compact::write_records(collection_id, collection, floor, now_ms, |frame| {
                output.write_all(frame)
            })?;
            continue;
        }
        let mut block = format::RecordBlock::new(collection_id);
        for (&id, record) in &collection.records {
            let expiry = collection.expiries.get(&id).copied();
            if expired(expiry) {
                continue;
            }
            if floor == 0 {
                output.write_all(&format::record_frame_v5(
                    next(1)?,
                    collection_id,
                    id,
                    record,
                    expiry,
                ))?;
                continue;
            }
            let revision = collection.revisions.get(&id).copied().unwrap_or(1);
            block.push(id, revision.clamp(1, floor), expiry, record);
            if block.is_full() {
                output.write_all(&block.take_frame(floor))?;
            }
        }
        if !block.is_empty() {
            output.write_all(&block.take_frame(floor))?;
        }
    }
    for (&collection_id, collection) in &loaded.collections {
        let mut data = collection.vectors.clone();
        data.records
            .retain(|id, _| !expired(collection.expiries.get(id).copied()));
        let bytes = data.encode()?;
        output.write_all(&format::vector_frame(next(floor)?, collection_id, &bytes))?;
    }
    // A precision image restated the whole registry instead.
    for (job, state) in registry.open_jobs().filter(|_| !precise) {
        let marker = import::snapshot_marker(job, state);
        output.write_all(&format::FrameWriter::bare(next(floor)?).batch(
            state.collection,
            &[],
            0,
            Some(&marker),
        ))?;
    }
    if let Some(state) = graph {
        // Each graph's revisions follow its snapshot frames in a precision
        // image.
        let revisions = |output: &mut Sink<'_>, graph: GraphId| {
            let graph_state = state
                .graph(graph)
                .ok_or_else(|| format::corrupt(0, "graph state cannot be re-encoded"))?;
            let (nodes, edges) =
                crate::property_graph::frame::kept_revisions(graph_state, graph_now_ms);
            catalog::revision_frames(floor, graph.0, &nodes, &edges, |frame| {
                output.write_all(frame)
            })
        };
        let mut write_snapshots = |output: &mut Sink<'_>| -> Result<()> {
            let mut current = None;
            crate::property_graph::frame::compacted_bodies(
                state,
                graph_now_ms,
                floor,
                graph_revisions,
                |graph, count, body| {
                    if precise
                        && let Some(previous) = current.replace(graph).filter(|&id| id != graph)
                    {
                        revisions(output, previous)?;
                    }
                    if floor != 0 {
                        output.write_all(&format::graph_snapshot_frame(floor, count, body))
                    } else {
                        output.write_all(&format::graph_frame(next(floor)?, 0, count, body))
                    }
                },
            )?;
            if precise && let Some(last) = current {
                revisions(output, last)?;
            }
            Ok(())
        };
        #[cfg(test)]
        if precise && graph_blocks {
            for graph in state.graphs() {
                let (count, body) =
                    crate::compact::graph::framing::encode_graph(graph, graph_now_ms)?;
                output.write_all(&format::compact_block_frame(
                    floor,
                    graph.id().0,
                    u64::from(crate::compact::graph::framing::KIND),
                    count,
                    &body,
                ))?;
                revisions(&mut output, graph.id())?;
            }
        } else {
            write_snapshots(&mut output)?;
        }
        #[cfg(not(test))]
        write_snapshots(&mut output)?;
    }
    if let Some((frames, digest)) = output.image.take() {
        output.write_raw(&crate::compact::end_frame(
            floor,
            frames,
            digest.finalize().into(),
        ))?;
    }
    Ok(())
}

/// ITEM-010: a payload-heavy encrypted snapshot and a peak-heap probe, shared
/// by the summary-verification tests here and in the server modules.
#[cfg(test)]
pub(crate) mod heavy {
    use crate::test_globals::{LIVE, PEAK, measuring};
    use crate::{CreateOptions, Database, EncryptionKey};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering::Relaxed;

    pub(crate) const RECORDS: u64 = 48;
    pub(crate) const PAYLOAD: usize = 512 << 10;
    /// Payload bytes the fixture stores: 24 MiB, three times the 8 MiB
    /// frame read buffer replay always holds.
    pub(crate) const PAYLOAD_TOTAL: isize = (RECORDS as usize * PAYLOAD) as isize;

    pub(crate) fn key() -> EncryptionKey {
        EncryptionKey::from_bytes([7; 32])
    }

    pub(crate) fn payload(id: u64) -> Vec<u8> {
        vec![id as u8; PAYLOAD]
    }

    /// An ordinary encrypted v5 file (`commit_timestamps` adds the flag
    /// summary verification must fall back on).
    pub(crate) fn create(dir: &Path, key: Option<&EncryptionKey>, timestamps: bool) -> PathBuf {
        let path = dir.join("heavy.vlite");
        let options = CreateOptions {
            encryption: key.cloned(),
            commit_timestamps: timestamps,
            ..CreateOptions::default()
        };
        let mut db = Database::create_with_options(&path, 4, options).unwrap();
        for id in 1..=RECORDS {
            db.put(id, &[id as f32, 0.5, -1.0, 2.0], &payload(id))
                .unwrap();
        }
        db.delete(RECORDS).unwrap();
        db.close().unwrap();
        path
    }

    /// `f`'s result and the most heap bytes the calling thread held above
    /// what was live when it started.
    pub(crate) fn peak<T>(f: impl FnOnce() -> T) -> (T, isize) {
        let open = measuring();
        open.session().enroll();
        let live = LIVE.load(Relaxed);
        let outer = PEAK.swap(live, Relaxed);
        let value = f();
        let peak = PEAK.fetch_max(outer, Relaxed) - live;
        (value, peak)
    }

    /// Summary verification must not hold the payloads beside the buffer.
    pub(crate) fn assert_bounded(peak: isize, what: &str) {
        assert!(
            peak < PAYLOAD_TOTAL / 2,
            "{what} peaked at {peak} heap bytes for {PAYLOAD_TOTAL} payload bytes"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn history_image_round_trip(key: Option<&crate::EncryptionKey>) {
        use crate::{CreateOptions, Database, Error, Expected, Metadata};
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let options = CreateOptions {
            encryption: key.cloned(),
            ..CreateOptions::default()
        };
        let mut db = Database::create_with_options(&source, 2, options).unwrap();
        db.put(1, &[1.0, 0.0], b"a").unwrap();
        db.put(2, &[0.0, 1.0], b"b").unwrap();
        db.put(1, &[1.0, 1.0], b"c").unwrap();
        db.put(3, &[0.5, 0.5], b"d").unwrap();
        db.delete(3).unwrap();
        let lineage = db.lineage().unwrap();
        db.close().unwrap();

        let loaded = format::load_with(&mut File::open(&source).unwrap(), key).unwrap();
        assert_eq!(loaded.sequence, 5);
        let image = directory.path().join("image.vlite");
        let mut output = File::create_new(&image).unwrap();
        write_v5_image(
            &mut output,
            &loaded,
            lineage,
            Some(0),
            Some(0),
            loaded.cipher.as_ref(),
            loaded.flags & format::FLAG_GRAPH,
            loaded.sequence,
        )
        .unwrap();
        drop(output);

        let reloaded = format::load_with(&mut File::open(&image).unwrap(), key).unwrap();
        assert_eq!(reloaded.sequence, 5);
        assert_eq!(reloaded.history_floor, 5);
        assert_ne!(reloaded.flags & format::FLAG_HISTORY, 0);

        let open = |path: &Path| match key {
            Some(key) => Database::open_encrypted(path, key),
            None => Database::open(path),
        };
        let mut db = open(&image).unwrap();
        assert_eq!(db.lineage(), Some(lineage));
        assert_eq!(db.revision(1).unwrap(), Some(3));
        assert_eq!(db.revision(2).unwrap(), Some(2));
        assert_eq!(db.revision(3).unwrap(), None);
        assert!(matches!(
            db.put_with_metadata_if(
                2,
                &[0.0, 1.0],
                b"x",
                &Metadata::new(),
                Expected::Revision(1)
            ),
            Err(Error::RevisionMismatch { .. })
        ));
        let revision = db
            .put_with_metadata_if(
                2,
                &[0.0, 1.0],
                b"x",
                &Metadata::new(),
                Expected::Revision(2),
            )
            .unwrap();
        assert_eq!(revision, 6);
        let before = crate::changes::FeedCursor {
            lineage,
            sequence: 4,
        };
        assert!(matches!(
            db.changes_after(&before, 10),
            Err(Error::CursorBeforeHistory {
                cursor: 4,
                floor: 5
            })
        ));
        let at_floor = crate::changes::FeedCursor {
            lineage,
            sequence: 5,
        };
        let batch = db.changes_after(&at_floor, 10).unwrap();
        assert_eq!(batch.changes.len(), 1);
        assert_eq!(batch.head, 6);
        assert!(matches!(
            db.export_log(0, 1 << 20),
            Err(Error::CursorBeforeHistory {
                cursor: 0,
                floor: 5
            })
        ));
        assert!(db.export_log(5, 1 << 20).is_ok());
        db.close().unwrap();

        let db = open(&image).unwrap();
        assert_eq!(db.revision(1).unwrap(), Some(3));
        assert_eq!(db.revision(2).unwrap(), Some(6));
        db.close().unwrap();

        let restored = directory.path().join("restored.vlite");
        assert!(matches!(
            crate::logops::restore_to(
                None,
                &image,
                &restored,
                crate::logops::RestoreTarget::Sequence(4),
                key
            ),
            Err(Error::InvalidRestoreTarget(_))
        ));
        assert!(!restored.exists());
        crate::logops::restore_to(
            None,
            &image,
            &restored,
            crate::logops::RestoreTarget::Sequence(5),
            key,
        )
        .unwrap();
        let db = open(&restored).unwrap();
        assert_eq!(db.revision(2).unwrap(), Some(2));
        assert_ne!(db.lineage(), Some(lineage));
        db.close().unwrap();

        // Compaction drops the history flag and renumbers from one.
        let compacted = directory.path().join("compacted.vlite");
        match key {
            Some(key) => compact_with_key(&image, &compacted, key).map(|_| ()),
            None => compact(&image, &compacted).map(|_| ()),
        }
        .unwrap();
        let loaded = format::load_with(&mut File::open(&compacted).unwrap(), key).unwrap();
        assert_eq!(loaded.flags & format::FLAG_HISTORY, 0);
        assert_eq!(loaded.history_floor, 0);
    }

    #[test]
    fn history_image_preserves_revisions_and_rejects_cursors_below_floor() {
        history_image_round_trip(None);
    }

    #[test]
    fn encrypted_history_image_preserves_revisions() {
        let key = crate::EncryptionKey::from_bytes([7; 32]);
        history_image_round_trip(Some(&key));
    }

    #[test]
    fn history_image_keeps_graphs_and_open_imports_writable() {
        use crate::{Database, ImportChunkOutcome, InvalidRowPolicy, Metadata, Mutation};
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let row = |id| Mutation::Put {
            id,
            vector: vec![1.0, 0.0],
            payload: Vec::new(),
        };
        let mut db = Database::create(&source, 2).unwrap();
        db.create_graph("g").unwrap();
        {
            let mut graph = db.graph_mut("g").unwrap();
            graph
                .create_node("a", &["Person"], &Metadata::new())
                .unwrap();
            graph
                .create_node("b", &["Person"], &Metadata::new())
                .unwrap();
            graph
                .create_edge(None, "a", "KNOWS", "b", &Metadata::new())
                .unwrap();
        }
        db.import_chunk(1, 1, &[row(10)], InvalidRowPolicy::RejectChunk)
            .unwrap();
        let lineage = db.lineage().unwrap();
        db.close().unwrap();

        let loaded = format::load(&mut File::open(&source).unwrap()).unwrap();
        let floor = loaded.sequence;
        let image = directory.path().join("image.vlite");
        let mut output = File::create_new(&image).unwrap();
        write_v5_image(
            &mut output,
            &loaded,
            lineage,
            Some(0),
            Some(0),
            None,
            loaded.flags & format::FLAG_GRAPH,
            floor,
        )
        .unwrap();
        drop(output);

        let mut db = Database::open(&image).unwrap();
        let info = db.graph("g").unwrap().info();
        assert_eq!((info.node_count, info.edge_count), (2, 1));
        assert_eq!(db.import_status(1).unwrap().last_chunk, 1);
        assert_eq!(
            db.import_chunk(1, 1, &[row(10)], InvalidRowPolicy::RejectChunk)
                .unwrap()
                .outcome,
            ImportChunkOutcome::AlreadyCommitted
        );
        db.import_chunk(1, 2, &[row(11)], InvalidRowPolicy::RejectChunk)
            .unwrap();
        db.graph_mut("g")
            .unwrap()
            .create_node("c", &["Person"], &Metadata::new())
            .unwrap();
        db.close().unwrap();

        let db = Database::open(&image).unwrap();
        assert_eq!(db.graph("g").unwrap().info().node_count, 3);
        assert_eq!(db.import_status(1).unwrap().last_chunk, 2);
        assert_eq!(db.len(), 2);
        db.close().unwrap();
    }

    /// The P2a checkpoint image of `loaded`: one op-9 frame per live record
    /// in revision order and op-12 graph frames. P2b snapshot frames must
    /// load to exactly the state this image replays to.
    fn replayed_history_image(
        loaded: &format::Loaded,
        lineage: u64,
        now_ms: u64,
        floor: u64,
    ) -> Vec<u8> {
        let cipher = loaded.cipher.as_ref();
        let seal = |frame: Vec<u8>| match cipher {
            Some(cipher) => cipher.seal_frame(&frame).unwrap(),
            None => frame,
        };
        let live = |collection: &format::LoadedCollection, id: &u64| {
            !collection
                .expiries
                .get(id)
                .is_some_and(|expiry| *expiry <= now_ms)
        };
        let revisions = loaded.graph.as_ref().is_some_and(|state| {
            crate::property_graph::frame::restates_revisions(state, Some(now_ms), floor)
        });
        let mut flags =
            (loaded.flags & (format::FLAG_ENCRYPTED | format::FLAG_GRAPH)) | format::FLAG_HISTORY;
        if revisions {
            flags |= format::FLAG_GRAPH_REVISIONS;
        }
        let mut bytes = format::header_v5_flags(
            loaded.dimensions,
            lineage,
            loaded.collection_high,
            flags,
            cipher,
        );
        bytes.extend(seal(format::advance_frame(floor)));
        for (&id, collection) in loaded.collections.range(1..) {
            bytes.extend(seal(format::collection_create_frame(
                1,
                id,
                &collection.name,
                collection.dimensions,
                &collection.settings,
            )));
        }
        let default = &loaded.collections[&0];
        if default.settings_persisted {
            bytes.extend(seal(format::settings_frame(1, 0, &default.settings)));
        }
        let mut records = Vec::new();
        for (&collection_id, collection) in &loaded.collections {
            for id in collection.records.keys().filter(|id| live(collection, id)) {
                records.push((collection.revisions[id], collection_id, *id));
            }
        }
        records.sort_unstable();
        for (revision, collection_id, id) in records {
            let collection = &loaded.collections[&collection_id];
            bytes.extend(seal(format::record_frame_v5(
                revision,
                collection_id,
                id,
                &collection.records[&id],
                collection.expiries.get(&id).copied(),
            )));
        }
        for (&collection_id, collection) in &loaded.collections {
            let mut data = collection.vectors.clone();
            data.records.retain(|id, _| live(collection, id));
            bytes.extend(seal(format::vector_frame(
                floor,
                collection_id,
                &data.encode().unwrap(),
            )));
        }
        let registry = import::Registry::from_markers(&loaded.imports);
        for (job, state) in registry.open_jobs() {
            let marker = import::snapshot_marker(job, state);
            bytes.extend(seal(format::FrameWriter::bare(floor).batch(
                state.collection,
                &[],
                0,
                Some(&marker),
            )));
        }
        if let Some(state) = &loaded.graph {
            crate::property_graph::frame::compacted_bodies(
                state,
                Some(now_ms),
                floor,
                revisions,
                |_, count, body| {
                    // Revision entries are only valid in snapshot frames.
                    let frame = if revisions {
                        format::graph_snapshot_frame(floor, count, body)
                    } else {
                        format::graph_frame(floor, 0, count, body)
                    };
                    bytes.extend(seal(frame));
                    Ok(())
                },
            )
            .unwrap();
        }
        bytes
    }

    fn frame_operations(path: &Path, key: Option<&EncryptionKey>) -> Vec<u8> {
        let mut file = File::open(path).unwrap();
        let header = format::read_log_header(&mut file, key).unwrap();
        let mut offset = header.start;
        let mut operations = Vec::new();
        while let Some(frame) = format::next_frame(&mut file, &header, offset).unwrap() {
            offset += frame.disk.len() as u64;
            operations.push(frame.operation);
        }
        assert_eq!(offset, header.length);
        operations
    }

    fn assert_same_loaded_state(actual: &format::Loaded, expected: &format::Loaded) {
        assert_eq!(actual.sequence, expected.sequence);
        assert_eq!(actual.history_floor, expected.history_floor);
        assert_eq!(actual.lineage, expected.lineage);
        assert_eq!(actual.flags, expected.flags);
        assert_eq!(actual.collection_high, expected.collection_high);
        assert_eq!(actual.incomplete_bytes, 0);
        assert_eq!(actual.imports, expected.imports);
        assert_eq!(actual.graph, expected.graph);
        assert_eq!(
            actual.collections.keys().collect::<Vec<_>>(),
            expected.collections.keys().collect::<Vec<_>>()
        );
        for (id, collection) in &actual.collections {
            let reference = &expected.collections[id];
            assert_eq!(collection.name, reference.name);
            assert_eq!(collection.dimensions, reference.dimensions);
            assert_eq!(collection.settings, reference.settings);
            assert_eq!(collection.settings_persisted, reference.settings_persisted);
            assert_eq!(collection.records, reference.records);
            assert_eq!(collection.revisions, reference.revisions);
            assert_eq!(collection.expiries, reference.expiries);
            assert_eq!(collection.live_body_bytes, reference.live_body_bytes);
            assert_eq!(
                collection.vectors.encode().unwrap(),
                reference.vectors.encode().unwrap()
            );
        }
    }

    fn snapshot_image_loads_like_replayed_image(key: Option<&EncryptionKey>) {
        use crate::property_graph::{
            GraphSchema, LabelDefinition, PropertyDefinition, PropertyType,
        };
        use crate::{
            CollectionSpec, CreateOptions, InvalidRowPolicy, Metadata, MetadataValue, Mutation,
        };
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let options = CreateOptions {
            encryption: key.cloned(),
            ..CreateOptions::default()
        };
        let mut db = Database::create_with_options(&source, 2, options).unwrap();
        let tagged = |value: u64| {
            Metadata::from([("tag".to_string(), MetadataValue::Integer(value as i64))])
        };
        // About 1.5 MB of records: the default collection needs two blocks.
        let ids: Vec<u64> = (0..2_400).collect();
        for chunk in ids.chunks(400) {
            let operations: Vec<Mutation> = chunk
                .iter()
                .map(|&id| Mutation::PutWithMetadata {
                    id: id * 3,
                    vector: vec![id as f32, 1.0],
                    payload: vec![(id % 251) as u8; 600],
                    metadata: tagged(id),
                })
                .collect();
            db.write_batch(&operations).unwrap();
        }
        db.put(6, &[0.5, 0.5], b"overwritten").unwrap();
        db.delete(9).unwrap();
        let (far, near, now) = (4_000_000_000_000, 3_000_000_000_000, 3_500_000_000_000);
        db.put_with_expiry(10_000, &[1.0, 1.0], b"kept", &Metadata::new(), Some(far))
            .unwrap();
        db.put_with_expiry(10_001, &[1.0, 2.0], b"gone", &Metadata::new(), Some(near))
            .unwrap();
        db.create_collection(
            "docs",
            CollectionSpec {
                dimensions: 3,
                settings: Default::default(),
            },
        )
        .unwrap();
        {
            let mut docs = db.collection_mut("docs").unwrap();
            for id in [4, 2, 8] {
                docs.put_with_metadata(id, &[id as f32, 0.0, 1.0], b"doc", &tagged(id))
                    .unwrap();
            }
        }
        db.create_graph("people").unwrap();
        {
            let mut graph = db.graph_mut("people").unwrap();
            let schema = GraphSchema::default().label(
                "Person",
                LabelDefinition::new("a person")
                    .property("age", PropertyDefinition::new(PropertyType::Integer)),
            );
            graph.put_schema(&schema).unwrap();
            let age =
                |years: i64| Metadata::from([("age".to_string(), MetadataValue::Integer(years))]);
            graph.create_node("ann", &["Person"], &age(31)).unwrap();
            graph.create_node("bob", &["Person"], &age(27)).unwrap();
            graph
                .create_node("cid", &["Team"], &Metadata::new())
                .unwrap();
            graph
                .create_edge(Some("ab"), "ann", "KNOWS", "bob", &Metadata::new())
                .unwrap();
            graph
                .create_edge(None, "bob", "MEMBER", "cid", &Metadata::new())
                .unwrap();
            graph.attach("ann", "docs", 4).unwrap();
            graph.attach("bob", "default", 6).unwrap();
        }
        db.create_graph("empty").unwrap();
        let row = Mutation::Put {
            id: 20_000,
            vector: vec![2.0, 2.0],
            payload: Vec::new(),
        };
        db.import_chunk(1, 1, &[row], InvalidRowPolicy::RejectChunk)
            .unwrap();
        let lineage = db.lineage().unwrap();
        db.close().unwrap();

        let loaded = format::load_with(&mut File::open(&source).unwrap(), key).unwrap();
        let floor = loaded.sequence;
        let image = directory.path().join("image.vlite");
        let mut output = File::create_new(&image).unwrap();
        write_v5_image(
            &mut output,
            &loaded,
            lineage,
            Some(now),
            Some(now),
            loaded.cipher.as_ref(),
            loaded.flags & format::FLAG_GRAPH,
            floor,
        )
        .unwrap();
        drop(output);
        let reference = directory.path().join("reference.vlite");
        fs::write(
            &reference,
            replayed_history_image(&loaded, lineage, now, floor),
        )
        .unwrap();

        let operations = frame_operations(&image, key);
        let count = |operation: u8| operations.iter().filter(|op| **op == operation).count();
        assert!(count(format::OP_RECORD_BLOCK) >= 3, "{operations:?}");
        assert!(count(format::OP_GRAPH_SNAPSHOT) >= 2, "{operations:?}");
        assert_eq!((count(9), count(12)), (0, 0), "{operations:?}");
        let reference_operations = frame_operations(&reference, key);
        assert!(!reference_operations.contains(&format::OP_RECORD_BLOCK));

        let actual = format::load_with(&mut File::open(&image).unwrap(), key).unwrap();
        let expected = format::load_with(&mut File::open(&reference).unwrap(), key).unwrap();
        assert_same_loaded_state(&actual, &expected);
        let default = &actual.collections[&0];
        assert_eq!(default.expiries.get(&10_000), Some(&far));
        assert!(!default.records.contains_key(&10_001));
        assert!(!default.records.contains_key(&9));
        assert_eq!(default.records[&6].payload, b"overwritten");
        let graph = actual.graph.as_ref().unwrap();
        assert_eq!(graph.graphs().count(), 2);
        assert_ne!(actual.flags & format::FLAG_GRAPH_REVISIONS, 0);
        let source = loaded.graph.as_ref().unwrap();
        let revisions = |state: &crate::property_graph::engine::GraphState| {
            state
                .graphs()
                .flat_map(|g| {
                    g.nodes()
                        .map(|n| n.revision)
                        .chain(g.edges().map(|e| e.revision))
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(revisions(graph), revisions(source));
        assert!(revisions(graph).iter().any(|revision| *revision < floor));
        assert_eq!(graph.last_sequence(), floor);
        graph.check_invariants().unwrap();

        // The image opens and accepts writes against restated revisions.
        let open = |path: &Path| match key {
            Some(key) => Database::open_encrypted(path, key),
            None => Database::open(path),
        };
        let mut db = open(&image).unwrap();
        assert_eq!(db.revision(6).unwrap(), Some(default.revisions[&6]));
        assert_eq!(db.graph("people").unwrap().info().node_count, 3);
        db.graph_mut("people")
            .unwrap()
            .create_node("dan", &["Person"], &Metadata::new())
            .unwrap();
        db.close().unwrap();
        let db = open(&image).unwrap();
        assert_eq!(db.graph("people").unwrap().info().node_count, 4);
        db.close().unwrap();
    }

    #[test]
    fn history_image_uses_snapshot_frames_and_loads_like_replayed_image() {
        snapshot_image_loads_like_replayed_image(None);
    }

    #[test]
    fn encrypted_history_image_uses_snapshot_frames() {
        let key = crate::EncryptionKey::from_bytes([9; 32]);
        snapshot_image_loads_like_replayed_image(Some(&key));
    }

    #[test]
    fn publication_unsupported_lock_matches_unlocked_output() {
        let directory = tempfile::tempdir().unwrap();
        let original = format::header(1);
        let unlocked = directory.path().join("unlocked.vlite");
        let unsupported = directory.path().join("unsupported.vlite");
        {
            let _hook = publication_lock::arm(|_| Ok(()));
            let (_report, _held) = publish_held(&unlocked, None, |file| {
                file.write_all(&original)?;
                Ok(())
            })
            .unwrap();
            File::open(&unlocked).unwrap().try_lock().unwrap();
        }
        {
            let _hook = publication_lock::arm(|_| {
                Err(std::fs::TryLockError::Error(
                    io::ErrorKind::Unsupported.into(),
                ))
            });
            let (_report, _held) = publish_held(&unsupported, None, |file| {
                file.write_all(&original)?;
                Ok(())
            })
            .unwrap();
            File::open(&unsupported).unwrap().try_lock().unwrap();
            assert_eq!(
                fs::read(&unsupported).unwrap(),
                fs::read(&unlocked).unwrap()
            );
        }
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
    }

    fn rejected_publication_lock(kind: Option<io::ErrorKind>) {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let destination = directory.path().join("output.vlite");
        let original = format::header(1);
        fs::write(&source, &original).unwrap();
        let _hook = publication_lock::arm(move |_| {
            Err(match kind {
                Some(kind) => std::fs::TryLockError::Error(kind.into()),
                None => std::fs::TryLockError::WouldBlock,
            })
        });
        let result = publish(&destination, |file| {
            file.write_all(&fs::read(&source)?)?;
            Ok(())
        });
        match kind {
            Some(kind) => assert!(matches!(result, Err(Error::Io(error)) if error.kind() == kind)),
            None => assert!(matches!(result, Err(Error::Locked))),
        }
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        assert_eq!(fs::read(&source).unwrap(), original);
    }

    #[test]
    fn publication_would_block_never_publishes_or_changes_source() {
        rejected_publication_lock(None);
    }

    #[test]
    fn publication_lock_io_fault_never_publishes_or_changes_source() {
        for kind in [io::ErrorKind::PermissionDenied, io::ErrorKind::Other] {
            rejected_publication_lock(Some(kind));
        }
    }

    #[test]
    fn failed_staging_write_or_validation_never_publishes_output() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("output.vlite");
        let result = publish(&destination, |file| {
            file.write_all(b"partial")?;
            Err(io::Error::other("injected disk full").into())
        });
        assert!(result.is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        assert!(
            publish(&destination, |file| {
                file.write_all(b"invalid file")?;
                Ok(())
            })
            .is_err()
        );
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn every_interrupted_frame_prefix_is_rejected_before_publication() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("output.vlite");
        let record = crate::Record {
            vector: vec![1.0],
            payload: b"payload".to_vec(),
            metadata: crate::Metadata::new(),
        };
        let frame = format::frame(1, 1, Some(&record));
        for cut in 1..frame.len() {
            let result = publish(&destination, |file| {
                file.write_all(&format::header(1))?;
                file.write_all(&frame[..cut])?;
                Ok(())
            });
            assert!(result.is_err(), "incomplete frame accepted at {cut}");
            assert!(!destination.exists());
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
        }
    }

    #[test]
    fn publication_never_replaces_a_destination_created_during_staging() {
        let directory = tempfile::tempdir().unwrap();
        let destination = directory.path().join("output.vlite");
        let result = publish(&destination, |file| {
            file.write_all(&format::header(1))?;
            fs::write(&destination, b"racing writer")?;
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&destination).unwrap(), b"racing writer");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn interrupted_stage_child() {
        let Some(destination) = std::env::var_os("VLITE_INTERRUPTED_STAGE") else {
            return;
        };
        let _: Result<Inspection> = publish(Path::new(&destination), |file| {
            file.write_all(&format::header(1))?;
            file.sync_all()?;
            std::process::exit(73);
        });
        panic!("child should exit before publication");
    }

    #[test]
    fn process_exit_before_publication_does_not_expose_partial_output_or_damage_source() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source.vlite");
        let destination = directory.path().join("output.vlite");
        crate::Database::create(&source, 1)
            .unwrap()
            .close()
            .unwrap();
        let original = fs::read(&source).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "maintenance::tests::interrupted_stage_child"])
            .env("VLITE_INTERRUPTED_STAGE", &destination)
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(73));
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        // The unlinked staging name can survive process termination. Never
        // silently delete it on startup; the original remains authoritative.
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 2);
        compact(&source, &destination).unwrap();
        crate::Database::open(destination).unwrap().close().unwrap();
    }

    /// ITEM-010: an ordinary v5 file with puts, a batch, metadata updates,
    /// expiry, deletes, a second collection, a graph with attachments and
    /// an open import job.
    fn rich(dir: &Path, key: Option<&EncryptionKey>, timestamps: bool) -> PathBuf {
        use crate::{
            CollectionSpec, CreateOptions, InvalidRowPolicy, Metadata, MetadataValue, Mutation,
        };
        let path = dir.join("rich.vlite");
        let options = CreateOptions {
            encryption: key.cloned(),
            commit_timestamps: timestamps,
            ..CreateOptions::default()
        };
        let mut db = Database::create_with_options(&path, 2, options).unwrap();
        let tagged = |value: u64| {
            Metadata::from([("tag".to_string(), MetadataValue::Integer(value as i64))])
        };
        let operations: Vec<Mutation> = (0..40)
            .map(|id| Mutation::PutWithMetadata {
                id,
                vector: vec![id as f32, 1.0],
                payload: vec![id as u8; 300],
                metadata: tagged(id),
            })
            .chain([Mutation::Delete { id: 3 }])
            .collect();
        db.write_batch(&operations).unwrap();
        db.put(6, &[0.5, 0.5], b"overwritten").unwrap();
        db.update_metadata(7, &tagged(70)).unwrap();
        db.delete(9).unwrap();
        db.put_with_expiry(
            100,
            &[1.0, 1.0],
            b"kept",
            &Metadata::new(),
            Some(4e12 as u64),
        )
        .unwrap();
        db.create_collection(
            "docs",
            CollectionSpec {
                dimensions: 3,
                settings: Default::default(),
            },
        )
        .unwrap();
        db.collection_mut("docs")
            .unwrap()
            .put_with_metadata(4, &[4.0, 0.0, 1.0], b"doc", &tagged(4))
            .unwrap();
        db.create_graph("people").unwrap();
        {
            let mut graph = db.graph_mut("people").unwrap();
            graph
                .create_node("ann", &["Person"], &Metadata::new())
                .unwrap();
            graph
                .create_node("bob", &["Person"], &Metadata::new())
                .unwrap();
            graph
                .create_edge(None, "ann", "KNOWS", "bob", &Metadata::new())
                .unwrap();
            graph.attach("ann", "docs", 4).unwrap();
            graph.attach("bob", "default", 6).unwrap();
        }
        let row = Mutation::Put {
            id: 200,
            vector: vec![2.0, 2.0],
            payload: b"imported".to_vec(),
        };
        db.import_chunk(1, 1, &[row], InvalidRowPolicy::RejectChunk)
            .unwrap();
        db.close().unwrap();
        path
    }

    /// The detail of a fully replayed file, as `inspect_detail` built it
    /// before ITEM-010.
    fn loaded_detail(loaded: &format::Loaded) -> InspectionDetail {
        InspectionDetail {
            inspection: inspection(loaded),
            lineage: loaded.lineage,
            collections: loaded.collections.len(),
            open_imports: import::Registry::from_markers(&loaded.imports)
                .open_jobs()
                .count(),
        }
    }

    /// What the summary checks returned before ITEM-010: `verify_loaded`
    /// and the detail of its replayed file.
    fn full_detail(
        path: &Path,
        key: Option<&EncryptionKey>,
    ) -> Result<(Verification, InspectionDetail)> {
        let (verification, loaded) = verify_loaded(path, key)?;
        Ok((verification, loaded_detail(&loaded)))
    }

    /// What `inspect_detail` returned before ITEM-010: the detail of a full
    /// replay under the same lock, an incomplete tail included.
    fn replayed_detail(path: &Path, key: Option<&EncryptionKey>) -> Result<InspectionDetail> {
        Ok(loaded_detail(&format::load_with(&mut source(path)?, key)?))
    }

    /// `inspect_detail`, authenticated with `key` for an encrypted file, as
    /// `writer_authority` calls it.
    fn inspected(path: &Path, key: Option<&EncryptionKey>) -> Result<InspectionDetail> {
        match key {
            Some(key) => inspect_detail_with_key(path, key),
            None => inspect_detail(path),
        }
    }

    /// `summarize_known` after the header read, as `Upload::check_database`.
    fn known_detail(path: &Path, key: Option<&EncryptionKey>) -> Result<InspectionDetail> {
        let mut file = source(path)?;
        let header = format::read_log_header(&mut file, key)?;
        complete_detail(&format::summarize_known(&mut file, header.cipher.as_ref())?)
    }

    #[test]
    fn verify_summary_matches_full_verification() {
        let key = heavy::key();
        // Eligible (encrypted), and the full-replay fallbacks: commit
        // timestamps and plaintext.
        for (key, timestamps) in [(Some(&key), false), (Some(&key), true), (None, false)] {
            let dir = tempfile::tempdir().unwrap();
            let path = rich(dir.path(), key, timestamps);
            let expected = full_detail(&path, key).unwrap();
            assert_eq!(expected.1.collections, 2);
            assert_eq!(expected.1.open_imports, 1);
            assert_eq!(verify_summary(&path, key).unwrap(), expected);
            assert_eq!(known_detail(&path, key).unwrap(), expected.1);
        }
    }

    #[test]
    fn verify_summary_refuses_what_full_verification_refuses() {
        let key = heavy::key();
        let dir = tempfile::tempdir().unwrap();
        let path = rich(dir.path(), Some(&key), false);
        let original = fs::read(&path).unwrap();
        let len = original.len();
        let flipped = |at: usize| {
            let mut bytes = original.clone();
            bytes[at] ^= 0x40;
            bytes
        };
        let appended = |tail: &[u8]| [original.as_slice(), tail].concat();
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("incomplete magic", appended(b"VRE")),
            ("invalid trailing magic", appended(b"XY")),
            ("truncated last frame", original[..len - 5].to_vec()),
            ("tampered frame body", flipped(len / 2)),
            ("tampered last frame", flipped(len - 40)),
        ];
        for (case, bytes) in cases {
            fs::write(&path, &bytes).unwrap();
            let full = full_detail(&path, Some(&key)).unwrap_err().to_string();
            let summary = verify_summary(&path, Some(&key)).unwrap_err().to_string();
            assert_eq!(summary, full, "{case}");
            let known = known_detail(&path, Some(&key)).unwrap_err().to_string();
            assert_eq!(known, full, "{case}");
        }
        fs::write(&path, &original).unwrap();
        let other = EncryptionKey::from_bytes([8; 32]);
        let full = full_detail(&path, Some(&other)).unwrap_err().to_string();
        assert_eq!(
            verify_summary(&path, Some(&other)).unwrap_err().to_string(),
            full
        );
        assert_eq!(
            verify_summary(&path, None).unwrap_err().to_string(),
            full_detail(&path, None).unwrap_err().to_string()
        );
        // An incomplete tail is the same typed error.
        fs::write(&path, [original.as_slice(), b"VR"].concat()).unwrap();
        assert!(matches!(
            verify_summary(&path, Some(&key)),
            Err(Error::IncompleteTail { bytes: 2, .. })
        ));
    }

    #[test]
    fn full_replay_still_keeps_payloads() {
        let key = heavy::key();
        let dir = tempfile::tempdir().unwrap();
        let path = heavy::create(dir.path(), Some(&key), false);
        let (summary, peak) = heavy::peak(|| verify_summary(&path, Some(&key)));
        summary.unwrap();
        heavy::assert_bounded(peak, "verify_summary");
        let check = |loaded: &format::Loaded| {
            let records = &loaded.collections[&0].records;
            assert_eq!(records.len(), heavy::RECORDS as usize - 1);
            for id in 1..heavy::RECORDS {
                assert_eq!(records[&id].payload, heavy::payload(id), "record {id}");
            }
        };
        check(&format::load_with(&mut File::open(&path).unwrap(), Some(&key)).unwrap());
        check(&verify_loaded(&path, Some(&key)).unwrap().1);
        let db = Database::open_encrypted(&path, &key).unwrap();
        assert_eq!(db.get(2).unwrap().unwrap().payload, heavy::payload(2));
        db.close().unwrap();
    }

    /// ITEM-010: the writer authority's inspection of a maintained or
    /// restored encrypted database needs only its detail, so it must not
    /// hold the payloads a full replay holds.
    #[test]
    fn inspect_detail_does_not_retain_payloads() {
        let key = heavy::key();
        let dir = tempfile::tempdir().unwrap();
        let path = heavy::create(dir.path(), Some(&key), false);
        let (expected, full) = heavy::peak(|| replayed_detail(&path, Some(&key)));
        assert!(
            full >= heavy::PAYLOAD_TOTAL,
            "full replay peaked at {full} heap bytes"
        );
        let (detail, peak) = heavy::peak(|| inspect_detail_with_key(&path, &key));
        assert_eq!(detail.unwrap(), expected.unwrap());
        heavy::assert_bounded(peak, "inspect_detail");
        // The same exclusive lock: an open database refuses the inspection.
        let db = Database::open_encrypted(&path, &key).unwrap();
        assert!(matches!(
            inspect_detail_with_key(&path, &key),
            Err(Error::Locked)
        ));
        db.close().unwrap();
    }

    /// ITEM-010: `inspect_detail` reports what a full replay reports, for an
    /// encrypted log it summarizes and the full-replay fallbacks (commit
    /// times, plaintext): the same detail, an incomplete tail reported but
    /// neither refused nor repaired, and the same error for corruption and
    /// a wrong or missing key. `verify_summary` still refuses the tail.
    #[test]
    fn inspect_detail_matches_full_replay() {
        let key = heavy::key();
        let other = EncryptionKey::from_bytes([8; 32]);
        for (key, timestamps) in [(Some(&key), false), (Some(&key), true), (None, false)] {
            let dir = tempfile::tempdir().unwrap();
            let path = rich(dir.path(), key, timestamps);
            let expected = replayed_detail(&path, key).unwrap();
            assert_eq!((expected.collections, expected.open_imports), (2, 1));
            assert_eq!(expected.inspection.incomplete_tail_bytes, 0);
            assert_eq!(inspected(&path, key).unwrap(), expected);
            let original = fs::read(&path).unwrap();
            let len = original.len();
            let flipped = |at: usize| {
                let mut bytes = original.clone();
                bytes[at] ^= 0x40;
                bytes
            };
            let appended = |tail: &[u8]| [original.as_slice(), tail].concat();
            let incomplete = [
                ("incomplete magic", appended(b"VRE")),
                ("partial magic", appended(b"VR")),
                ("truncated last frame", original[..len - 5].to_vec()),
            ];
            for (case, bytes) in incomplete {
                fs::write(&path, &bytes).unwrap();
                let expected = replayed_detail(&path, key).unwrap();
                assert_ne!(expected.inspection.incomplete_tail_bytes, 0, "{case}");
                assert_eq!(inspected(&path, key).unwrap(), expected, "{case}");
                assert_eq!(fs::read(&path).unwrap(), bytes, "{case}: repaired");
                assert!(
                    matches!(
                        verify_summary(&path, key),
                        Err(Error::IncompleteTail { .. })
                    ),
                    "{case}"
                );
            }
            let corrupt = [
                ("invalid trailing magic", appended(b"XY")),
                ("tampered frame body", flipped(len / 2)),
                ("tampered last frame", flipped(len - 40)),
            ];
            for (case, bytes) in corrupt {
                fs::write(&path, &bytes).unwrap();
                let expected = replayed_detail(&path, key).unwrap_err().to_string();
                let actual = inspected(&path, key).unwrap_err().to_string();
                assert_eq!(actual, expected, "{case}");
            }
            fs::write(&path, &original).unwrap();
            // A wrong key, a missing key or a key for a plaintext file.
            let wrong = match key {
                Some(_) => vec![Some(&other), None],
                None => vec![Some(&other)],
            };
            for wrong in wrong {
                let expected = replayed_detail(&path, wrong).unwrap_err().to_string();
                let actual = inspected(&path, wrong).unwrap_err().to_string();
                assert_eq!(actual, expected, "key {:?}", wrong.is_some());
            }
        }
    }
}
