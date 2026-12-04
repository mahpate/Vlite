//! DD-009 S2 slice C2c: the register-before-work history of one epoch's
//! attempts. Coordinator approval of 2026-12-03 with its amendments, after
//! the S6 wiring plan's register-before-work event (`dd009-s6-wiring.md`,
//! 2.2, `AttemptInventory` and `ProcessWitness`).
//!
//! ```text
//! <root>/<fp>/e-<E:020>/history/<nonce>.json         the registration, before the intent
//! <root>/<fp>/e-<E:020>/history/<nonce>.claim.json   the claim request, before the claim CAS
//! <root>/<fp>/e-<E:020>/history-staging/             where each is written before it is published
//! ```
//!
//! A start registers its attempt after the restore's reservation and before
//! its intent, so every intent and attempt directory a disposable writer
//! makes has a registration. The registration names the start operation, the
//! attempt (its expected base, revision and ETag), the directory it is about
//! to create, S6's context with the measurement, the volume's lifetime and
//! the reservation, the replica (a diagnostic only), the process and the
//! running binary. The claim request is written immediately before the
//! attempt's one claim CAS. It is write-ahead (pool review 5f67da02 F2): with
//! a request, the CAS may have been sent, and a request without a receipt is
//! unresolved. It proves neither that the CAS was sent nor that it was not,
//! so a consumer corroborates with the authority and the attempt's receipt.
//!
//! Each record is created new and owner-only in `history-staging/`, synced,
//! published into `history/` by a rename that never replaces, and read back
//! byte for byte before the step it precedes. `history/` therefore holds only
//! whole records: a crash or a full volume mid-write leaves the record
//! unpublished. No record is rewritten or deleted on its own: the records
//! leave with their epoch directory, under S6's terminal release. [`read`]
//! is the closed, fail-closed reader S6's attempt inventory builds on.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    io::Read,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::server::{
    cloud_backup::lower_hex,
    cloud_recovery::{rename_no_replace, sync_directory},
    image_quarantine::{Context, Evidence, Reservation, Unknown},
};

use super::{
    AttemptRecord, Root, attempt_exists, capacity, ensure_private_dir, fingerprint, io_refusal,
    journal::ReservationRecord, layout, write_new,
};

#[cfg(test)]
mod tests;

pub(in crate::server) const REGISTRATION_SCHEMA: &str = "vlite.writer-image-history/1";
pub(in crate::server) const CLAIM_REQUEST_SCHEMA: &str = "vlite.writer-image-claim-request/1";
/// The published records of an epoch's attempts.
pub(in crate::server) const HISTORY: &str = "history";
/// Where a record is written before it is published.
pub(in crate::server) const STAGING: &str = "history-staging";
/// The largest record written or read, as for the attempt's witnesses.
pub(in crate::server) const MAX_RECORD_BYTES: u64 = 64 * 1024;
/// The platform's replica name, a diagnostic only (coordinator amendment 1).
const REPLICA_ENV: &str = "CONTAINER_APP_REPLICA_NAME";
const MAX_REPLICA_BYTES: usize = 256;

/// This process's identity (coordinator amendments 1 and 2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(in crate::server) enum Process {
    /// One process of one boot: its pid, its start time in clock ticks after
    /// boot (`/proc/self/stat`, field 22) and the boot's
    /// `/proc/sys/kernel/random/boot_id`.
    Linux {
        pid: u32,
        start_ticks: u64,
        boot_id: String,
    },
    /// Off Linux nothing is claimed: S6 reads it as Unknown for liveness.
    Unavailable,
}

impl<'de> Deserialize<'de> for Process {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // An empty struct variant refuses unknown fields, as in the journal.
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Wire {
            Linux {
                pid: u32,
                start_ticks: u64,
                boot_id: String,
            },
            Unavailable {},
        }
        Ok(match Wire::deserialize(deserializer)? {
            Wire::Linux {
                pid,
                start_ticks,
                boot_id,
            } => Self::Linux {
                pid,
                start_ticks,
                boot_id,
            },
            Wire::Unavailable {} => Self::Unavailable,
        })
    }
}

/// What a start knows of itself before its attempt's first effect: its
/// process, its replica (a diagnostic, never decisive alone) and its binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Provenance {
    pub process: Process,
    pub replica: Option<String>,
    pub binary_sha256: String,
}

impl Provenance {
    /// Observed once, after the capacity file's platform check hashed the
    /// running binary and the authority's checks passed, and before the
    /// attempt's first effect (its nonce, announcement and reservation), so a
    /// refusal creates no attempt. On Linux an unreadable or malformed process
    /// identity is refused; off Linux the identity is `Unavailable`.
    pub(in crate::server) fn observe() -> Result<Self, String> {
        let binary_sha256 = capacity::running_binary_sha256().ok_or_else(|| {
            super::capacity_invalid("the running binary cannot be hashed for its attempt history")
        })?;
        Ok(Self {
            process: process()?,
            replica: replica_from(std::env::var_os(REPLICA_ENV)),
            binary_sha256,
        })
    }
}

/// `history/<nonce>.json`: one attempt, registered before its intent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct Registration {
    pub schema: String,
    /// `start-<nonce>`: the start operation, from its nonce.
    pub operation_id: String,
    /// The attempt as its intent will name it: the expected base, the
    /// observed revision and ETag the claim conditions on, E and the nonce.
    pub attempt: AttemptRecord,
    /// `a-<nonce>`: the attempt directory, fixed before it is created.
    pub child: String,
    /// S6's context of the restore's reservation, with the measurement.
    pub context: Context,
    /// The image volume's lifetime ID (C1).
    pub volume: String,
    /// The restore's reservation on that volume's ledger.
    pub reservation: ReservationRecord,
    pub replica: Option<String>,
    pub process: Process,
    pub binary_sha256: String,
    pub registered_unix_ms: u64,
}

impl Registration {
    pub(in crate::server) fn new(
        attempt: AttemptRecord,
        context: Context,
        volume: &str,
        reservation: &Reservation,
        provenance: &Provenance,
        now_ms: u64,
    ) -> Self {
        Self {
            schema: REGISTRATION_SCHEMA.into(),
            operation_id: operation_id(&attempt.nonce),
            child: child(&attempt.nonce),
            attempt,
            context,
            volume: volume.into(),
            reservation: ReservationRecord {
                id: reservation.id.clone(),
                sample_revision: reservation.sample_revision,
                additional_bytes: reservation.peak.additional_bytes,
                inodes: reservation.peak.inodes,
            },
            replica: provenance.replica.clone(),
            process: provenance.process.clone(),
            binary_sha256: provenance.binary_sha256.clone(),
            registered_unix_ms: now_ms,
        }
    }
}

/// `history/<nonce>.claim.json`: the attempt is about to send its one claim
/// CAS, conditioned on `revision` and `etag` at `epoch`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::server) struct ClaimRequest {
    pub schema: String,
    pub operation_id: String,
    pub nonce: String,
    pub epoch: u64,
    pub revision: String,
    pub etag: String,
    pub requested_unix_ms: u64,
}

impl ClaimRequest {
    /// The request is its registration's: the same operation, attempt, E and
    /// expected revision and ETag.
    fn requests(&self, registration: &Registration) -> bool {
        let attempt = &registration.attempt;
        self.operation_id == registration.operation_id
            && self.nonce == attempt.nonce
            && self.epoch == attempt.epoch
            && self.revision == attempt.revision
            && self.etag == attempt.etag
    }
}

/// One registered attempt of an epoch, with its claim request when it
/// published one before its claim CAS (the CAS may then have been sent).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Registered {
    pub registration: Registration,
    pub claim: Option<ClaimRequest>,
}

fn operation_id(nonce: &str) -> String {
    format!("start-{nonce}")
}

fn child(nonce: &str) -> String {
    format!("a-{nonce}")
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && lower_hex(value.as_bytes())
}

fn nonce(value: &str) -> bool {
    hex(value, 32) && value.bytes().any(|b| b != b'0')
}

fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A replica name recorded verbatim: 1 to 256 bytes of `[A-Za-z0-9._-]`,
/// the reader follower's rule for an isolated pin owner.
fn valid_replica(name: &str) -> bool {
    (1..=MAX_REPLICA_BYTES).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// A boot ID as the kernel prints it: a lowercase 8-4-4-4-12 UUID.
fn boot_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

/// A history record: strict JSON that `check` accepts.
trait Record: Serialize + DeserializeOwned {
    fn check(&self) -> Result<(), &'static str>;
}

impl Record for Registration {
    fn check(&self) -> Result<(), &'static str> {
        let attempt = &self.attempt;
        attempt.validate()?;
        let context = &self.context;
        let measured = context.measurement.as_ref().is_some_and(|measurement| {
            identifier(&measurement.measurement_profile_id)
                && hex(&measurement.capacity_profile_digest, 64)
        });
        let reservation = &self.reservation;
        let process = match &self.process {
            Process::Linux {
                pid, boot_id: id, ..
            } => *pid > 0 && boot_id(id),
            Process::Unavailable => true,
        };
        if self.schema != REGISTRATION_SCHEMA
            || self.operation_id != operation_id(&attempt.nonce)
            || self.child != child(&attempt.nonce)
            || context.writer_profile != "disposable-v1"
            || context.incarnation != attempt.installation_id
            || context.scope != attempt.scope_id
            || context.lineage != attempt.lineage
            || context.store_prefix != attempt.target.prefix
            || !measured
            || !nonce(&self.volume)
            || !nonce(&reservation.id)
            || reservation.sample_revision == 0
            || reservation.additional_bytes == 0
            || reservation.inodes == 0
            || self
                .replica
                .as_deref()
                .is_some_and(|name| !valid_replica(name))
            || !process
            || !hex(&self.binary_sha256, 64)
        {
            return Err("the writer image history registration is invalid");
        }
        Ok(())
    }
}

impl Record for ClaimRequest {
    fn check(&self) -> Result<(), &'static str> {
        if self.schema != CLAIM_REQUEST_SCHEMA
            || !nonce(&self.nonce)
            || self.operation_id != operation_id(&self.nonce)
            || self.epoch == 0
            || !hex(&self.revision, 32)
            || !(1..=256).contains(&self.etag.len())
            || self.etag.chars().any(char::is_control)
        {
            return Err("the writer image claim request is invalid");
        }
        Ok(())
    }
}

/// Encodes a valid record within [`MAX_RECORD_BYTES`], so a record this
/// module writes is one [`read`] accepts.
fn encode<T: Record>(record: &T) -> Result<Vec<u8>, String> {
    record
        .check()
        .map_err(|message| format!("internal_error: {message}"))?;
    let bytes = serde_json::to_vec(record).map_err(|error| format!("internal_error: {error}"))?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(format!(
            "internal_error: the writer image history record is larger than {MAX_RECORD_BYTES} bytes"
        ));
    }
    Ok(bytes)
}

fn invalid() -> Unknown {
    Unknown::Invalid("attempt history record")
}

/// Decodes a record strictly: unknown fields, invalid values and any
/// encoding other than this module's exact bytes are `Invalid`.
fn decode<T: Record>(bytes: &[u8]) -> Evidence<T> {
    let record: T = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    record.check().map_err(|_| invalid())?;
    if serde_json::to_vec(&record).ok().as_deref() != Some(bytes) {
        return Err(invalid());
    }
    Ok(record)
}

fn unreadable() -> Unknown {
    Unknown::Unreadable("attempt history")
}

/// A link or reparse point on the way to the history (pool review 5f67da02
/// F1).
fn linked_path() -> Unknown {
    Unknown::Invalid("attempt history path is linked")
}

/// An epoch's `history/`, reached without following a link or reparse point
/// at the root above `<fp>`, `<fp>`, the epoch directory or `history/`
/// itself (pool review 5f67da02 F1). The root's own ancestors are trusted,
/// as the root's validation trusts them.
///
/// On Linux each directory is opened `O_NOFOLLOW | O_DIRECTORY` relative to
/// the handle of the one above it, through `/proc/self/fd` as the seed
/// custody does, so no name is resolved again after its check: the history
/// is listed, and its records opened, through its own handle. Elsewhere,
/// where only test builds validate a root, each directory's own metadata is
/// checked before the history is listed by path.
struct HistoryDir {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    _handle: std::fs::File,
}

impl HistoryDir {
    fn open(epoch: &Path) -> Evidence<Self> {
        let location = || Unknown::Invalid("attempt history location");
        let fp = epoch.parent().ok_or_else(location)?;
        let root = fp
            .parent()
            .filter(|root| !root.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let names = [
            fp.file_name().ok_or_else(location)?,
            epoch.file_name().ok_or_else(location)?,
            std::ffi::OsStr::new(HISTORY),
        ];
        Self::walk(root, names)
    }

    #[cfg(target_os = "linux")]
    fn walk(root: &Path, names: [&std::ffi::OsStr; 3]) -> Evidence<Self> {
        use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
        let open = |path: &Path| {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
                .open(path)
                .map_err(|error| component_refusal(path, &error))
        };
        let at =
            |handle: &std::fs::File| PathBuf::from(format!("/proc/self/fd/{}", handle.as_raw_fd()));
        let mut handle = open(root)?;
        for name in names {
            handle = open(&at(&handle).join(name))?;
        }
        Ok(Self {
            path: at(&handle),
            _handle: handle,
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn walk(root: &Path, names: [&std::ffi::OsStr; 3]) -> Evidence<Self> {
        let check = |path: &Path| {
            let metadata =
                std::fs::symlink_metadata(path).map_err(|error| component_refusal(path, &error))?;
            if super::reader::linked(&metadata) {
                return Err(linked_path());
            }
            if !metadata.is_dir() {
                return Err(unreadable());
            }
            Ok(())
        };
        let mut path = root.to_path_buf();
        check(&path)?;
        for name in names {
            path.push(name);
            check(&path)?;
        }
        Ok(Self { path })
    }
}

/// Classifies a directory on the way to the history that could not be
/// opened: a link is `Invalid`; an absent one inside a directory that is
/// there is `Missing`; anything else, including a `/proc` that cannot be
/// resolved, is `Unreadable`.
fn component_refusal(path: &Path, error: &std::io::Error) -> Unknown {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if super::reader::linked(&metadata) => linked_path(),
        Err(_)
            if error.kind() == std::io::ErrorKind::NotFound
                && path
                    .parent()
                    .and_then(|above| std::fs::metadata(above).ok())
                    .is_some_and(|above| above.is_dir()) =>
        {
            Unknown::Missing("attempt history")
        }
        _ => unreadable(),
    }
}

/// Reads one record: a regular file, never followed through a link, of at
/// most [`MAX_RECORD_BYTES`].
fn read_record(path: &Path) -> Evidence<Vec<u8>> {
    let not_regular = || Unknown::Invalid("attempt history entry is not a regular file");
    if !std::fs::symlink_metadata(path)
        .map_err(|_| unreadable())?
        .is_file()
    {
        return Err(not_regular());
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path).map_err(|_| unreadable())?;
    if !file.metadata().map_err(|_| unreadable())?.is_file() {
        return Err(not_regular());
    }
    let mut bytes = Vec::new();
    file.take(MAX_RECORD_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    if bytes.len() as u64 > MAX_RECORD_BYTES {
        return Err(Unknown::Invalid("attempt history record size"));
    }
    Ok(bytes)
}

#[cfg(test)]
thread_local! {
    /// Test-only: the next record this thread publishes reads back changed.
    static TAMPER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Test-only: the next record this thread publishes reads back with one
/// more byte, as from a volume that lost or changed the write.
#[cfg(test)]
pub(in crate::server) fn tamper_next_publication() {
    TAMPER.with(|tamper| tamper.set(true));
}

/// One attempt's published registration, which its claim request extends.
pub(in crate::server) struct History {
    dir: PathBuf,
    staging: PathBuf,
    registration: Registration,
}

impl History {
    /// Publishes `registration` in its epoch's history under `root`: after
    /// the restore's reservation and before the attempt's intent. A record
    /// already there is `writer_image_attempt_exists` and is never opened
    /// or replaced; a full volume is `writer_image_space_insufficient`; any
    /// other failure, or a record that does not read back exactly, is
    /// `writer_authority_unavailable`. A refusal creates no intent, and the
    /// caller releases the reservation once (review F1).
    pub(in crate::server) fn register(
        root: &Root,
        registration: Registration,
    ) -> Result<Self, String> {
        let [lineage, epoch, dir] = layout(root, &registration.attempt);
        if dir.file_name() != Some(registration.child.as_ref()) {
            return Err("internal_error: the history names another attempt directory".into());
        }
        let bytes = encode(&registration)?;
        for dir in [&lineage, &epoch] {
            ensure_private_dir(dir)
                .map_err(|error| io_refusal("create the writer image layout", error))?;
        }
        Self::publish_registration(&epoch, registration, &bytes)
    }

    /// Publishes the encoded `registration` in the history of the existing
    /// epoch directory `epoch`, creating the history directories if absent.
    fn publish_registration(
        epoch: &Path,
        registration: Registration,
        bytes: &[u8],
    ) -> Result<Self, String> {
        let history = Self {
            dir: epoch.join(HISTORY),
            staging: epoch.join(STAGING),
            registration,
        };
        for dir in [&history.staging, &history.dir] {
            ensure_private_dir(dir)
                .map_err(|error| io_refusal("create the attempt history", error))?;
        }
        let name = format!("{}.json", history.registration.attempt.nonce);
        history.publish(&name, bytes, "history registration")?;
        Ok(history)
    }

    /// Publishes this attempt's claim request, immediately before its one
    /// claim CAS, and returns it: decision 38 publishes the same request,
    /// with the same bytes, as its central twin. A refusal sends no CAS; the
    /// caller quarantines the attempt. A published request is write-ahead:
    /// the CAS may or may not follow (pool review 5f67da02 F2).
    pub(in crate::server) fn request_claim(&self, now_ms: u64) -> Result<ClaimRequest, String> {
        let attempt = &self.registration.attempt;
        let request = ClaimRequest {
            schema: CLAIM_REQUEST_SCHEMA.into(),
            operation_id: self.registration.operation_id.clone(),
            nonce: attempt.nonce.clone(),
            epoch: attempt.epoch,
            revision: attempt.revision.clone(),
            etag: attempt.etag.clone(),
            requested_unix_ms: now_ms,
        };
        let bytes = encode(&request)?;
        self.publish(
            &format!("{}.claim.json", attempt.nonce),
            &bytes,
            "claim request",
        )?;
        Ok(request)
    }

    /// Writes `name` create-new in the staging directory and syncs it, then
    /// renames it into the history without replacing, syncs the history and
    /// reads the record back byte for byte.
    fn publish(&self, name: &str, bytes: &[u8], what: &str) -> Result<(), String> {
        let refusal = |action: &str, error: std::io::Error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                attempt_exists(what)
            } else {
                io_refusal(&format!("{action} the attempt's {what}"), error)
            }
        };
        let published = self.dir.join(name);
        write_new(&self.staging, name, bytes).map_err(|error| refusal("write", error))?;
        rename_no_replace(&self.staging.join(name), &published)
            .map_err(|error| refusal("publish", error))?;
        sync_directory(&self.dir).map_err(|error| refusal("make durable", error))?;
        #[cfg(test)]
        if TAMPER.with(|tamper| tamper.replace(false)) {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .append(true)
                .open(&published)
                .expect("the published record opens");
            file.write_all(b" ").expect("the published record changes");
        }
        match read_record(&published) {
            Ok(read) if read == bytes => Ok(()),
            _ => Err(format!(
                "writer_authority_unavailable: the attempt's {what} did not read back exactly"
            )),
        }
    }
}

/// This process's identity: on Linux, its pid, start time and boot; off
/// Linux, `Unavailable`. Never fabricated: an unreadable or malformed
/// identity on Linux is refused.
fn process() -> Result<Process, String> {
    #[cfg(target_os = "linux")]
    {
        process_at(
            Path::new("/proc/self/stat"),
            Path::new("/proc/sys/kernel/random/boot_id"),
        )
    }
    #[cfg(not(target_os = "linux"))]
    Ok(Process::Unavailable)
}

/// Linux: this process's identity from its `stat` file and the boot ID
/// file, refused when either cannot be read or is malformed.
#[cfg(target_os = "linux")]
fn process_at(stat: &Path, boot: &Path) -> Result<Process, String> {
    match (std::fs::read_to_string(stat), std::fs::read_to_string(boot)) {
        (Ok(stat), Ok(boot)) => process_from(std::process::id(), &stat, &boot).ok_or_else(|| {
            "writer_authority_unavailable: this process's identity in /proc is malformed".to_owned()
        }),
        _ => Err(
            "writer_authority_unavailable: this process's identity cannot be read from /proc"
                .into(),
        ),
    }
}

/// Pure: the identity of process `pid` from its `/proc/<pid>/stat` line and
/// the boot ID, or `None` when either is malformed or names another process.
/// The command name may hold spaces and parentheses, so the fields are
/// counted after its last `)`: the state is field 3, the start time 22.
#[cfg(any(test, target_os = "linux"))]
fn process_from(pid: u32, stat: &str, boot: &str) -> Option<Process> {
    let (head, fields) = stat.rsplit_once(')')?;
    let (named, _) = head.split_once(" (")?;
    let start_ticks = fields.split_whitespace().nth(19)?.parse().ok()?;
    let boot = boot.strip_suffix('\n').unwrap_or(boot);
    (pid > 0 && named.parse::<u32>().ok()? == pid && boot_id(boot)).then(|| Process::Linux {
        pid,
        start_ticks,
        boot_id: boot.to_owned(),
    })
}

/// Pure: the replica name verbatim when it is valid ([`valid_replica`]), and
/// otherwise nothing: an unset, empty, oversized, non-UTF-8 or out-of-charset
/// name is recorded as null, never rewritten or truncated.
fn replica_from(value: Option<OsString>) -> Option<String> {
    let name = value?.into_string().ok()?;
    valid_replica(&name).then_some(name)
}

/// `<nonce>` and whether the entry is a claim request, for a published
/// record's name; `None` for any other name.
fn entry(name: &str) -> Option<(&str, bool)> {
    let (id, claim) = match name.strip_suffix(".claim.json") {
        Some(id) => (id, true),
        None => (name.strip_suffix(".json")?, false),
    };
    nonce(id).then_some((id, claim))
}

/// The registered attempts of the epoch directory `epoch`
/// (`<root>/<fp>/e-<E:020>`), in nonce order, each with its claim request
/// when it published one before its claim CAS. Closed and fail-closed
/// (coordinator amendment 4):
/// - an entry of another name or kind, or a record that is malformed,
///   oversized, not this module's exact encoding, or of another attempt,
///   epoch or lineage than its name and directory, is `Invalid`;
/// - so is a claim request without its registration, or that differs from
///   it;
/// - so is a link or reparse point at `<fp>`, the epoch directory or
///   `history/` (pool review 5f67da02 F1), refused before anything is
///   enumerated. The root above them is the caller's validated root;
/// - a history that is absent or cannot be read whole is `Missing` or
///   `Unreadable`, never an empty roster.
///
/// Nothing is written. `history-staging/` is never read: what it holds was
/// never published, so no intent of it exists. The result is one listing,
/// not a closed roster: a start that runs concurrently may register after
/// it.
pub(in crate::server) fn read(epoch: &Path) -> Evidence<Vec<Registered>> {
    let location = || Unknown::Invalid("attempt history location");
    let number = epoch
        .file_name()
        .and_then(|name| name.to_str()?.strip_prefix("e-"))
        .filter(|digits| digits.len() == 20 && digits.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|digits| digits.parse::<u64>().ok())
        .ok_or_else(location)?;
    let directory_fingerprint = epoch
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .ok_or_else(location)?;
    let history = HistoryDir::open(epoch)?;
    let entries = std::fs::read_dir(&history.path).map_err(|_| unreadable())?;
    let unknown = || Unknown::Invalid("unknown attempt history entry");
    let mut registrations = BTreeMap::new();
    let mut claims = BTreeMap::new();
    for found in entries {
        let found = found.map_err(|_| unreadable())?;
        let name = found.file_name();
        let (id, claim) = entry(name.to_str().ok_or_else(unknown)?).ok_or_else(unknown)?;
        let bytes = read_record(&found.path())?;
        if claim {
            let request: ClaimRequest = decode(&bytes)?;
            if request.nonce != id {
                return Err(invalid());
            }
            claims.insert(id.to_owned(), request);
        } else {
            let registration: Registration = decode(&bytes)?;
            let attempt = &registration.attempt;
            if attempt.nonce != id
                || attempt.epoch != number
                || fingerprint(
                    &attempt.installation_id,
                    &attempt.scope_id,
                    &attempt.lineage,
                ) != directory_fingerprint
            {
                return Err(invalid());
            }
            registrations.insert(id.to_owned(), registration);
        }
    }
    let mut roster = Vec::with_capacity(registrations.len());
    for (id, registration) in registrations {
        let claim = claims.remove(&id);
        if claim
            .as_ref()
            .is_some_and(|request| !request.requests(&registration))
        {
            return Err(invalid());
        }
        roster.push(Registered {
            registration,
            claim,
        });
    }
    if !claims.is_empty() {
        return Err(Unknown::Invalid("a claim request without its registration"));
    }
    Ok(roster)
}
