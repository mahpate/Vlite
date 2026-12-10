//! The writer-image capacity file (`vlite.writer-image-capacity/1`) that a
//! disposable-v1 start takes as `--writer-image-capacity-file` (decision
//! 24(d)). It is generated from the binary's own read-only probe,
//! `vlite-server writer-image-probe`, of the exact binary the harness
//! launches, on the authority's image root: startup refuses any drift in the
//! OS, the architecture, the root's filesystem or its own SHA-256. Before it
//! is written, the file checks itself against the server's parser
//! (`CapacityFile::parse`), the restore envelope's own permit and decision
//! 31(b)'s budget bound, and fails loudly if any check does not hold; nothing
//! is skipped or defaulted around a failed check. It is written private and
//! outside the image root. It holds no secret.
//!
//! S2's slice C2d makes the flag mandatory for every disposable-v1 start, so
//! each one the fixture spawns takes its image root's generated file
//! (`Fixture::generated_capacity`: once per root, then reused), unless the
//! row gives the start its own (`WriterSpec::capacity_file`,
//! `CapacityFile::apply`).

use super::fixture::{AuthorityFiles, Fixture};
use super::process::WriterSpec;
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::ffi::{CString, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// The probe's output schema.
pub const MEASUREMENT_SCHEMA: &str = "vlite.writer-image-measurement/1";
/// The capacity file's schema.
pub const CAPACITY_SCHEMA: &str = "vlite.writer-image-capacity/1";
/// The server's bound on a capacity file (`MAX_CAPACITY_FILE_BYTES`).
pub const MAX_FILE_BYTES: usize = 16 * 1024;
/// The fixed, test-only measurement profile (coordinator, 2026-12-03).
pub const PROFILE_ID: &str = "s7-harness-fixture-v1";
pub const KIB: u64 = 1024;
pub const MIB: u64 = 1024 * KIB;
pub const GIB: u64 = 1024 * MIB;
/// M: `RESTORE_SPACE_MARGIN` in `src/server/cloud_backup.rs`.
pub const RESTORE_SPACE_MARGIN: u64 = 64 * MIB;
/// The least overhead H: twice the server's `MAX_LEDGER_BYTES`, for the
/// ledger and its one temporary copy (decision 31(b)).
pub const MIN_OVERHEAD: u64 = 2 * MIB;
/// ℓ and σ: a work-journal record and segment at their worst case for a
/// short test (coordinator, 2026-12-03).
pub const JOURNAL_RECORD: u64 = 64 * KIB;
pub const JOURNAL_SEGMENT: u64 = 16 * MIB;
/// A journal segment holds at most this many records, or this many bytes.
const SEGMENT_RECORDS: u64 = 4096;
const SEGMENT_BYTES: u64 = MIB;

/// The four values startup compares (`check_platform`), as the probe
/// printed them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    pub os: String,
    pub architecture: String,
    pub filesystem: String,
    pub binary_sha256: String,
}

/// Which directory the probe measured: the root, or its direct parent when
/// the root did not exist yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measured {
    Root,
    Parent,
}

/// The probe's volume block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeMeasurement {
    pub measured: Measured,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub total_inodes: u64,
    pub available_inodes: u64,
}

/// One `writer-image-probe` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Measurement {
    pub platform: Platform,
    pub volume: VolumeMeasurement,
    /// The SHA-256 of the probe's exact stdout bytes, trailing newline
    /// included: the file's `measurement_sha256`, provenance only.
    pub sha256: String,
}

impl Measurement {
    /// The probe's exact stdout: one line of printable ASCII ending in a
    /// newline, holding one JSON object with exactly the schema's fields.
    /// Anything else is refused, never partly read.
    pub fn parse(bytes: &[u8]) -> HarnessResult<Self> {
        let line = bytes
            .strip_suffix(b"\n")
            .ok_or_else(|| malformed("does not end with a newline"))?;
        if line.is_empty() || !line.iter().all(|byte| (0x20..=0x7e).contains(byte)) {
            return Err(malformed("is not one line of printable ASCII"));
        }
        let value: Value =
            serde_json::from_slice(line).map_err(|_| malformed("is not one JSON document"))?;
        let top = fields(&value, "the measurement", &["schema", "platform", "volume"])?;
        if top["schema"] != MEASUREMENT_SCHEMA {
            return Err(malformed("has another schema"));
        }
        let platform = fields(
            &top["platform"],
            "its platform",
            &["os", "architecture", "filesystem", "binary_sha256"],
        )?;
        let name = |key: &str| -> HarnessResult<String> {
            platform[key]
                .as_str()
                .filter(|text| {
                    (1..=64).contains(&text.len())
                        && text
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
                })
                .map(str::to_owned)
                .ok_or_else(|| malformed(&format!("has an invalid platform {key}")))
        };
        let binary_sha256 = platform["binary_sha256"]
            .as_str()
            .filter(|text| lower_hex(text, 64))
            .ok_or_else(|| malformed("has an invalid binary_sha256"))?
            .to_owned();
        let volume = fields(
            &top["volume"],
            "its volume",
            &[
                "measured",
                "total_bytes",
                "available_bytes",
                "total_inodes",
                "available_inodes",
            ],
        )?;
        let measured = match volume["measured"].as_str() {
            Some("root") => Measured::Root,
            Some("parent") => Measured::Parent,
            _ => return Err(malformed("measured neither the root nor its parent")),
        };
        let count = |key: &str| -> HarnessResult<u64> {
            volume[key]
                .as_u64()
                .ok_or_else(|| malformed(&format!("has a {key} that is not a u64")))
        };
        let volume = VolumeMeasurement {
            measured,
            total_bytes: count("total_bytes")?,
            available_bytes: count("available_bytes")?,
            total_inodes: count("total_inodes")?,
            available_inodes: count("available_inodes")?,
        };
        if volume.total_bytes == 0
            || volume.total_inodes == 0
            || volume.available_bytes > volume.total_bytes
            || volume.available_inodes > volume.total_inodes
        {
            return Err(malformed("has inconsistent volume counts"));
        }
        Ok(Self {
            platform: Platform {
                os: name("os")?,
                architecture: name("architecture")?,
                filesystem: name("filesystem")?,
                binary_sha256,
            },
            volume,
            sha256: sha256_hex(bytes),
        })
    }
}

/// The restore envelope: the largest restore the file admits, and the
/// constant peak each restore's permit reserves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub max_database_bytes: u64,
    pub max_bundle_bytes: u64,
    pub max_replay_segment_bytes: u64,
    pub max_restored_bytes: u64,
    pub additional_peak_bytes: u64,
    pub additional_peak_inodes: u64,
}

impl Default for Envelope {
    /// Generous for the harness's small databases, and exactly what a
    /// restore at all three maxima needs (`RestorePlan::needed`):
    /// 2 × (96 + 64) + 128 + 64 = 512 MiB.
    fn default() -> Self {
        Self {
            max_database_bytes: 96 * MIB,
            max_bundle_bytes: 128 * MIB,
            max_replay_segment_bytes: 64 * MIB,
            max_restored_bytes: 160 * MIB,
            additional_peak_bytes: 512 * MIB,
            additional_peak_inodes: 4096,
        }
    }
}

/// What one scenario's writer volume holds at most, for decision 31(b)'s
/// bound: S retained snapshot spools of at most L bytes each, and n
/// work-journal records. A row that keeps more declares more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scenario {
    pub snapshots: u64,
    pub largest_spool_bytes: u64,
    pub journal_records: u64,
}

impl Default for Scenario {
    fn default() -> Self {
        Self {
            snapshots: 4,
            largest_spool_bytes: 96 * MIB,
            journal_records: 64,
        }
    }
}

/// The file's fixed, generous numbers and the scenario they must cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapacityOptions {
    /// C.
    pub budget_bytes: u64,
    /// H.
    pub overhead_bytes: u64,
    pub free_reserve_bytes: u64,
    pub envelope: Envelope,
    pub scenario: Scenario,
}

impl Default for CapacityOptions {
    fn default() -> Self {
        Self {
            budget_bytes: 2 * GIB,
            overhead_bytes: 64 * MIB,
            free_reserve_bytes: 256 * MIB,
            envelope: Envelope::default(),
            scenario: Scenario::default(),
        }
    }
}

/// J for `records` work-journal records: n·ℓ + r·σ, with
/// r = max(⌈n/4096⌉, ⌈n·ℓ/1 MiB⌉), in checked arithmetic.
pub fn journal_bound(records: u64) -> Option<u64> {
    let bytes = records.checked_mul(JOURNAL_RECORD)?;
    let segments = records
        .div_ceil(SEGMENT_RECORDS)
        .max(bytes.div_ceil(SEGMENT_BYTES));
    bytes.checked_add(segments.checked_mul(JOURNAL_SEGMENT)?)
}

/// Decision 31(b)'s least budget: U₀ + E + (S+1)·L + H + J, where U₀ is
/// the largest restored image and E the permit's peak. `None` on overflow.
pub fn least_budget(options: &CapacityOptions) -> Option<u64> {
    let envelope = &options.envelope;
    let scenario = &options.scenario;
    let spools = scenario
        .snapshots
        .checked_add(1)?
        .checked_mul(scenario.largest_spool_bytes)?;
    envelope
        .max_restored_bytes
        .checked_add(envelope.additional_peak_bytes)?
        .checked_add(spools)?
        .checked_add(options.overhead_bytes)?
        .checked_add(journal_bound(scenario.journal_records)?)
}

/// The peak a restore at the envelope's three maxima needs:
/// 2 × (D + S_seg) + B + M (`RestorePlan::needed`). `None` on overflow.
pub fn envelope_need(envelope: &Envelope) -> Option<u64> {
    envelope
        .max_database_bytes
        .checked_add(envelope.max_replay_segment_bytes)?
        .checked_mul(2)?
        .checked_add(envelope.max_bundle_bytes)?
        .checked_add(RESTORE_SPACE_MARGIN)
}

/// The capacity document for `measurement` under `options`, once every
/// check holds:
/// - the server's own rules: the digests' form, a nonzero budget and inode
///   peak, and a restored image no smaller than its database;
/// - the overhead is at least [`MIN_OVERHEAD`];
/// - the permit's peak covers a restore at the envelope's maxima;
/// - decision 31(b): C ≥ U₀ + E + (S+1)·L + H + J;
/// - the measured volume has C plus the free reserve available.
///
/// The platform is the probe's, value for value.
pub fn document(measurement: &Measurement, options: &CapacityOptions) -> HarnessResult<Value> {
    let envelope = &options.envelope;
    let platform = &measurement.platform;
    if !lower_hex(&measurement.sha256, 64) || !lower_hex(&platform.binary_sha256, 64) {
        return Err(refused("a digest is not 64 lowercase hex digits"));
    }
    if options.budget_bytes == 0 {
        return Err(refused("the budget is zero"));
    }
    if envelope.additional_peak_inodes == 0 {
        return Err(refused("the restore envelope reserves no inode"));
    }
    if envelope.max_restored_bytes < envelope.max_database_bytes {
        return Err(refused(
            "the largest restored image is smaller than the largest database",
        ));
    }
    if options.overhead_bytes < MIN_OVERHEAD {
        return Err(refused(&format!(
            "the overhead {} is below {MIN_OVERHEAD}",
            options.overhead_bytes
        )));
    }
    let need =
        envelope_need(envelope).ok_or_else(|| refused("the restore envelope's need overflows"))?;
    if envelope.additional_peak_bytes < need {
        return Err(refused(&format!(
            "the permit's peak {} is below the {need} a restore at the envelope's maxima needs",
            envelope.additional_peak_bytes
        )));
    }
    let least = least_budget(options).ok_or_else(|| refused("decision 31(b)'s bound overflows"))?;
    if options.budget_bytes < least {
        return Err(refused(&format!(
            "the budget {} is below decision 31(b)'s bound {least} (U0 + E + (S+1)L + H + J)",
            options.budget_bytes
        )));
    }
    let wanted = options
        .budget_bytes
        .checked_add(options.free_reserve_bytes)
        .ok_or_else(|| refused("the budget and free reserve overflow"))?;
    if measurement.volume.available_bytes < wanted {
        return Err(refused(&format!(
            "the measured volume has {} bytes available, below the budget and free reserve {wanted}",
            measurement.volume.available_bytes
        )));
    }
    Ok(json!({
        "schema": CAPACITY_SCHEMA,
        "writer_profile": "disposable-v1",
        "measurement_profile_id": PROFILE_ID,
        "measurement_sha256": measurement.sha256,
        "platform": {
            "os": platform.os,
            "architecture": platform.architecture,
            "filesystem": platform.filesystem,
            "binary_sha256": platform.binary_sha256,
        },
        "budget_bytes": options.budget_bytes,
        "overhead_bytes": options.overhead_bytes,
        "free_reserve_bytes": options.free_reserve_bytes,
        "restore_envelope": {
            "max_database_bytes": envelope.max_database_bytes,
            "max_bundle_bytes": envelope.max_bundle_bytes,
            "max_replay_segment_bytes": envelope.max_replay_segment_bytes,
            "max_restored_bytes": envelope.max_restored_bytes,
            "additional_peak_bytes": envelope.additional_peak_bytes,
            "additional_peak_inodes": envelope.additional_peak_inodes,
        },
    }))
}

/// The file's bytes: compact JSON and a newline, refused over the server's
/// bound.
pub fn encode(document: &Value) -> HarnessResult<Vec<u8>> {
    let mut bytes = serde_json::to_vec(document)
        .map_err(|error| refused(&format!("the document does not serialize: {error}")))?;
    bytes.push(b'\n');
    if bytes.len() > MAX_FILE_BYTES {
        return Err(refused(&format!(
            "the file would be {} bytes, above the server's {MAX_FILE_BYTES}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// A capacity file the harness generated and wrote.
#[derive(Clone, Debug)]
pub struct CapacityFile {
    pub path: PathBuf,
    /// The SHA-256 of the file's exact bytes: the server's
    /// `capacity_profile_digest`.
    pub sha256: String,
    pub measurement: Measurement,
    pub document: Value,
}

impl CapacityFile {
    /// `spec` with this file as its `--writer-image-capacity-file`.
    pub fn apply(&self, spec: WriterSpec) -> WriterSpec {
        spec.capacity_file(&self.path)
    }
}

impl Fixture {
    /// Probes `files`' image root with the exact binary the harness
    /// launches, checks the probe against the harness's own observations,
    /// and writes the capacity file for `options` as
    /// `authority-<label>/capacity-<label>.json`: owner-only, created new,
    /// outside the image root. A file that would be inside the image root,
    /// or whose label's file exists, is refused before the probe runs. The
    /// probe must leave an absent root absent.
    pub fn capacity_file(
        &mut self,
        label: &str,
        files: &AuthorityFiles,
        options: &CapacityOptions,
    ) -> HarnessResult<CapacityFile> {
        let valid = (1..=24).contains(&label.len())
            && label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !valid {
            return Err(HarnessError::new(
                Kind::Fixture,
                format!("capacity label {label:?} is not 1-24 of [a-z0-9-]"),
            ));
        }
        self.write_capacity(
            &format!("probe-{label}"),
            &files.dir.join(format!("capacity-{label}.json")),
            &files.image_root,
            options,
        )
    }

    /// [`Self::capacity_file`]'s probe, checks and write: `root` probed by
    /// the operator `probe`, and the file written at `path`.
    pub(super) fn write_capacity(
        &mut self,
        probe: &str,
        path: &Path,
        root: &Path,
        options: &CapacityOptions,
    ) -> HarnessResult<CapacityFile> {
        if path.starts_with(root) {
            return Err(refused("the capacity file would be inside the image root"));
        }
        if present(path)? {
            return Err(refused(&format!("{} already exists", path.display())));
        }
        let root_existed = present(root)?;
        let args: Vec<OsString> = vec![
            "writer-image-probe".into(),
            "--writer-image-root".into(),
            root.into(),
        ];
        let stdout = self.operator_bytes(probe, &args)?;
        let measurement = Measurement::parse(&stdout)?;
        if !root_existed && present(root)? {
            return Err(refused("the probe created the image root"));
        }
        let (expected, directory) = if root_existed {
            (Measured::Root, root.to_path_buf())
        } else {
            let parent = root
                .parent()
                .ok_or_else(|| refused("the image root has no parent"))?;
            (Measured::Parent, parent.to_path_buf())
        };
        let observed = Platform {
            os: std::env::consts::OS.into(),
            architecture: std::env::consts::ARCH.into(),
            filesystem: filesystem_name(&directory)?,
            binary_sha256: binary_sha256(WriterSpec::program())?,
        };
        check_probe(&measurement, expected, &observed)?;
        let document = document(&measurement, options)?;
        let bytes = encode(&document)?;
        write_private(path, &bytes)?;
        Ok(CapacityFile {
            path: path.to_path_buf(),
            sha256: sha256_hex(&bytes),
            measurement,
            document,
        })
    }
}

/// The probe measured the directory it should have, and its platform is the
/// harness's own observation of the same binary and directory, value for
/// value: startup compares exactly these.
pub fn check_probe(
    measurement: &Measurement,
    measured: Measured,
    observed: &Platform,
) -> HarnessResult<()> {
    if measurement.volume.measured != measured {
        return Err(refused(&format!(
            "the probe measured the {:?}, not the {measured:?}",
            measurement.volume.measured
        )));
    }
    if measurement.platform != *observed {
        return Err(refused(&format!(
            "the probe's platform {:?} is not the harness's own observation {observed:?}",
            measurement.platform
        )));
    }
    Ok(())
}

/// The SHA-256 of the file at `path`, as startup hashes `current_exe`.
pub fn binary_sha256(path: &Path) -> HarnessResult<String> {
    let failed = |error: std::io::Error| {
        HarnessError::io(Kind::Fixture, &format!("hash {}", path.display()), &error)
    };
    let mut file = File::open(path).map_err(failed)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let count = match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(failed(error)),
        };
        hash.update(&buffer[..count]);
    }
    Ok(hex_digest(&hash.finalize()))
}

/// The filesystem name startup compares, from the harness's own `statfs` of
/// `directory`, in the server's spelling: `ext4`, `xfs`, `tmpfs`, `overlay`
/// or `btrfs`, and otherwise `0x` and the magic number in hex.
// `f_type` is `u32` on macOS but signed or wider on Linux.
#[allow(clippy::unnecessary_cast)]
pub fn filesystem_name(directory: &Path) -> HarnessResult<String> {
    let path = CString::new(directory.as_os_str().as_bytes())
        .map_err(|_| refused("the measured directory's path holds a NUL"))?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: a NUL-terminated path and a buffer of the right type.
    if unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(HarnessError::io(
            Kind::Fixture,
            &format!("statfs {}", directory.display()),
            &std::io::Error::last_os_error(),
        ));
    }
    // SAFETY: statfs succeeded and initialized the buffer.
    let magic = u64::from(unsafe { stat.assume_init() }.f_type as u32);
    Ok(match magic {
        0xef53 => "ext4".into(),
        0x5846_5342 => "xfs".into(),
        0x0102_1994 => "tmpfs".into(),
        0x794c_7630 => "overlay".into(),
        0x9123_683e => "btrfs".into(),
        _ => format!("0x{magic:x}"),
    })
}

/// The lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes))
}

fn hex_digest(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// `value` as an object with exactly `keys`.
fn fields<'a>(
    value: &'a Value,
    what: &str,
    keys: &[&str],
) -> HarnessResult<&'a Map<String, Value>> {
    let object = value
        .as_object()
        .ok_or_else(|| malformed(&format!("has {what} that is not an object")))?;
    if object.len() != keys.len() || !keys.iter().all(|key| object.contains_key(*key)) {
        return Err(malformed(&format!("has {what} without exactly its fields")));
    }
    Ok(object)
}

fn present(path: &Path) -> HarnessResult<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(HarnessError::io(
            Kind::Fixture,
            &format!("inspect {}", path.display()),
            &error,
        )),
    }
}

/// Created new and owner-only, written, synced, then read back exactly.
fn write_private(path: &Path, bytes: &[u8]) -> HarnessResult<()> {
    let failed = |error: std::io::Error| {
        HarnessError::io(Kind::Fixture, &format!("write {}", path.display()), &error)
    };
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(failed)?;
    file.write_all(bytes).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    drop(file);
    let mode = fs::symlink_metadata(path)
        .map_err(failed)?
        .permissions()
        .mode();
    if mode & 0o777 != 0o600 {
        return Err(refused(&format!(
            "the capacity file's mode is {:o}",
            mode & 0o777
        )));
    }
    if fs::read(path).map_err(failed)? != bytes {
        return Err(refused("the capacity file did not read back exactly"));
    }
    Ok(())
}

fn malformed(why: &str) -> HarnessError {
    HarnessError::new(Kind::Protocol, format!("the probe's output {why}"))
}

fn refused(why: &str) -> HarnessError {
    HarnessError::new(Kind::Fixture, format!("capacity file: {why}"))
}
