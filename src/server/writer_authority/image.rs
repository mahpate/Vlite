//! DD-009 S2: the disposable writer image of `--writer-profile disposable-v1`.
//!
//! A disposable writer never serves a database it did not restore in this
//! process. Each start validates a private root, takes one authority
//! observation, registers a fresh attempt (a durable intent, then a new
//! owner-only directory named by a 128-bit nonce), restores the exact base
//! into it and claims once against that same observation. An attempt is
//! never reopened, rediscovered, resumed or re-claimed, and a failed one is
//! quarantined in place: nothing here deletes. The interface is frozen in
//! `docs/projects/feature-aca-ha/design-tenant-provisioning/dd009-s2-interface.md`.
//!
//! ```text
//! <root>/<fp>/e-<E:020>/history/<nonce>.json     the registration, before the intent (C2c)
//! <root>/<fp>/e-<E:020>/history/<nonce>.claim.json   the claim request, before the claim CAS
//! <root>/<fp>/e-<E:020>/intents/a-<nonce>.json   the intent, before the directory
//! <root>/<fp>/e-<E:020>/a-<nonce>/               this attempt, mode 0700
//!     download/ database.vlite image.json receipt.json quarantine.json backup-state/ work/
//! ```
#![cfg_attr(
    any(
        not(test),
        all(not(target_os = "linux"), not(feature = "ha-fault-barriers"))
    ),
    allow(dead_code)
)]

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use axum::http::StatusCode;
use serde_json::{Value, json};

use super::super::{
    ApiError,
    authority::Claim,
    cloud_backup::{create_private_file, create_private_subdir, sha_hex},
    cloud_recovery::sync_directory,
    image_quarantine::Unknown,
    writer_fence::attempt::AttemptNonce,
};

pub(in crate::server) mod capacity;
pub(in crate::server) mod history;
pub(in crate::server) mod journal;
pub(in crate::server) mod membership;
mod root;
#[cfg(test)]
mod tests;
mod witness;

pub(in crate::server) mod probe;
pub(in crate::server) mod reader;

pub(in crate::server) use root::{Root, validate_root};
pub(super) use witness::MAX_WITNESS_BYTES;
pub(in crate::server) use witness::{AttemptRecord, BaseRef, Receipt, Restored};
use witness::{Image, Intent, Quarantine, Stage};

const INTENTS: &str = "intents";
pub(in crate::server) const IMAGE_FILE: &str = "image.json";
pub(in crate::server) const RECEIPT_FILE: &str = "receipt.json";
pub(in crate::server) const QUARANTINE_FILE: &str = "quarantine.json";
pub(in crate::server) const DATABASE_FILE: &str = "database.vlite";
/// Decision 26: an attempt's claim receipt published in the authority store.
pub(in crate::server) const CLAIM_FILE: &str = "claim.json";
const DOWNLOAD: &str = "download";
const BACKUP_STATE: &str = "backup-state";
/// Slice C2d: the attempt's own work journal (C2b), beside its backup-state.
const WORK: &str = "work";

/// Decision 26 I-2: the name of `leaf` among epoch `epoch`'s attempt objects
/// in the authority store under `prefix`, outside `sets/` and `reader-pins/`
/// so that collection never sees it.
pub(in crate::server) fn coordination_name(prefix: &str, epoch: u64, leaf: &str) -> String {
    format!("{prefix}writer-attempts/v1/{}/{leaf}", epoch_name(epoch))
}

/// Decision 26 I-2: decodes a published claim receipt strictly (unknown
/// fields and invalid values refuse).
pub(in crate::server) fn decode_claim_receipt(bytes: &[u8]) -> Result<Receipt, String> {
    witness::decode(bytes)
}

/// Decision 26 I-1: a restored attempt's claim receipt, encoded once.
/// `receipt.json` and the published `claim.json` hold exactly these bytes.
pub(in crate::server) struct ClaimReceipt {
    receipt: Receipt,
    bytes: Vec<u8>,
}

impl ClaimReceipt {
    pub(in crate::server) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
/// Draws of the random source before an all-zero one is refused.
const NONCE_DRAWS: usize = 8;

fn refusal(status: StatusCode, code: &'static str, message: impl Into<String>) -> String {
    let error = ApiError::new(status, code, message);
    format!("{}: {}", error.code, error.message)
}

fn internal(message: &str) -> String {
    format!("internal_error: {message}")
}

/// `writer_image_root_unverified`: root validation failed, or cannot be
/// done on this platform.
pub(in crate::server) fn root_unverified(message: impl Into<String>) -> String {
    refusal(
        StatusCode::CONFLICT,
        "writer_image_root_unverified",
        message,
    )
}

/// 507 `writer_image_space_insufficient`: free space below the restore
/// requirement, or unmeasurable.
pub(in crate::server) fn space_error(message: impl Into<String>) -> ApiError {
    ApiError::new(
        StatusCode::INSUFFICIENT_STORAGE,
        "writer_image_space_insufficient",
        message,
    )
}

fn space_insufficient(message: impl Into<String>) -> String {
    let error = space_error(message);
    format!("{}: {}", error.code, error.message)
}

/// Slice C (C1's approved decision 4): 409 `writer_image_capacity_invalid`,
/// a capacity file that is not this start's measured profile.
pub(in crate::server) fn capacity_invalid(message: impl Into<String>) -> String {
    refusal(
        StatusCode::CONFLICT,
        "writer_image_capacity_invalid",
        message,
    )
}

/// Slice C: a startup's answer when the image volume's capacity ledger (C1)
/// refuses `what` or cannot answer for it.
/// - No room is 507 `writer_image_space_insufficient`. So is a volume that
///   cannot be measured while `measuring`, which fails closed.
/// - Live charges admitted under another capacity file are 409
///   `writer_image_capacity_invalid`.
/// - A full ledger, whose next write would pass C1's bound, is 503
///   `writer_attempt_work_unavailable` (S3's review of C1'', ruling 6): no
///   retry clears it, and growing the volume would not.
/// - Ledger metadata or a volume identity that is missing, invalid, replaced
///   or unreadable is 409 `writer_image_root_unverified`: the volume's
///   lifetime cannot be proved.
/// - A ledger that kept changing, or a write whose durability is unproven,
///   is 503 `writer_attempt_work_unavailable`.
pub(in crate::server) fn capacity_refusal(what: &str, error: &Unknown, measuring: bool) -> String {
    match error {
        Unknown::Capacity => space_insufficient(format!(
            "the image volume has no reservable space to {what}"
        )),
        Unknown::Unreadable(reason) if measuring => space_insufficient(format!(
            "the image volume cannot be measured to {what}: {reason}"
        )),
        Unknown::Invalid("capacity file mismatch") => capacity_invalid(format!(
            "cannot {what}: the volume's live charges were admitted under another capacity file"
        )),
        Unknown::Invalid("capacity ledger full") => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_attempt_work_unavailable",
            format!(
                "cannot {what}: the image volume's capacity ledger is full (capacity ledger full); no retry clears it"
            ),
        ),
        Unknown::Missing(reason) | Unknown::Invalid(reason) | Unknown::Unreadable(reason) => {
            root_unverified(format!(
                "cannot {what}: the image volume's capacity ledger is unproven ({reason})"
            ))
        }
        Unknown::Changed | Unknown::Persistence => refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_attempt_work_unavailable",
            format!(
                "cannot {what}: the image volume's capacity ledger changed or its write is unproven ({error:?})"
            ),
        ),
    }
}

/// The platform's own full-volume and quota error codes: `ENOSPC` and
/// `EDQUOT` (122 on Linux, 69 on macOS), or Windows `ERROR_DISK_FULL` (112)
/// and `ERROR_HANDLE_DISK_FULL` (39).
#[cfg(unix)]
const FULL_CODES: [i32; 2] = [libc::ENOSPC, libc::EDQUOT];
#[cfg(windows)]
const FULL_CODES: [i32; 2] = [112, 39];
#[cfg(not(any(unix, windows)))]
const FULL_CODES: [i32; 0] = [];

/// Decision 16a and the decision-3 conditions (S2c ruling): a full volume
/// or quota, recognized from the io::Error itself while it still exists, by
/// its kind or its raw platform code. Anything else still refuses, under
/// another code.
pub(in crate::server) fn is_full(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::StorageFull
        || error
            .raw_os_error()
            .is_some_and(|code| FULL_CODES.contains(&code))
}

/// A local file failure: a full volume is `writer_image_space_insufficient`,
/// anything else `writer_authority_unavailable`, as for a legacy base install.
pub(in crate::server) fn io_refusal(action: &str, error: std::io::Error) -> String {
    if is_full(&error) {
        space_insufficient(format!("cannot {action}: {error}"))
    } else {
        format!("writer_authority_unavailable: cannot {action}: {error}")
    }
}

/// `writer_image_base_missing`: the authority record names no base, and a
/// disposable writer never creates a database (interface section 3).
pub(in crate::server) fn base_missing() -> String {
    refusal(
        StatusCode::CONFLICT,
        "writer_image_base_missing",
        "the writer authority names no archived base to restore; a disposable writer never creates a database",
    )
}

/// `writer_image_attempt_exists` (review G6): the attempt's intent or
/// directory already exists. Neither is ever opened, adopted or written.
pub(in crate::server) fn attempt_exists(what: &str) -> String {
    refusal(
        StatusCode::CONFLICT,
        "writer_image_attempt_exists",
        format!(
            "the attempt's {what} already exists; it is kept as it is and this start never uses it"
        ),
    )
}

/// Decision 16a and review F5: a restore whose own local download or replay
/// write reported a full volume to `watch` ([`note_local_write`], while the
/// io::Error was still typed) is `writer_image_space_insufficient`, whatever
/// its error text. Text is never read: an error that only mentions a full
/// volume, such as a remote store's message or a quoted reason, is returned
/// unchanged.
pub(in crate::server) fn full_volume(watch: &LocalFull, error: String) -> String {
    if watch.seen() {
        space_insufficient(format!("the volume filled during the restore: {error}"))
    } else {
        error
    }
}

thread_local! {
    /// Review F5: whether the restore watching this thread saw one of its
    /// local writes fail with a full volume; `None` while none watches.
    static LOCAL_FULL: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Review F5: a disposable restore's watch over the local writes of its own
/// thread, where the download and the replay run. Each local write site
/// reports its failure through [`note_local_write`] or [`note_engine_write`]
/// while the error is still typed; only a full volume is recorded, and only
/// while a watch is open.
pub(in crate::server) struct LocalFull(());

impl LocalFull {
    pub(in crate::server) fn watch() -> Self {
        LOCAL_FULL.with(|seen| seen.set(Some(false)));
        Self(())
    }

    /// Whether a local write failed with a full volume since [`Self::watch`].
    pub(in crate::server) fn seen(&self) -> bool {
        LOCAL_FULL.with(|seen| seen.get() == Some(true))
    }
}

impl Drop for LocalFull {
    fn drop(&mut self) {
        LOCAL_FULL.with(|seen| seen.set(None));
    }
}

/// Reports a failed local restore write on this thread: a full volume
/// ([`is_full`]) is recorded for the watching restore, if any.
pub(in crate::server) fn note_local_write(error: &std::io::Error) {
    if is_full(error) {
        LOCAL_FULL.with(|seen| {
            if seen.get().is_some() {
                seen.set(Some(true));
            }
        });
    }
}

/// [`note_local_write`] for an engine error that carries the io error of a
/// local write.
pub(in crate::server) fn note_engine_write(error: &crate::Error) {
    match error {
        crate::Error::Io(error)
        | crate::Error::CommitIndeterminate(error)
        | crate::Error::RepairIndeterminate(error)
        | crate::Error::PublicationIndeterminate { source: error, .. } => note_local_write(error),
        _ => {}
    }
}

/// A local restore writer whose failures are reported, typed, to the
/// watching restore ([`note_local_write`]); the error itself is unchanged.
pub(in crate::server) struct LocalWrites<'a>(pub(in crate::server) &'a mut dyn Write);

impl Write for LocalWrites<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write(bytes).inspect_err(note_local_write)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush().inspect_err(note_local_write)
    }
}

/// The directory of one tenant lineage's attempts: the lowercase hex SHA-256
/// of `installation_id \0 scope_id \0 lineage`.
pub(in crate::server) fn fingerprint(
    installation_id: &str,
    scope_id: &str,
    lineage: &str,
) -> String {
    sha_hex([installation_id, scope_id, lineage].join("\0").as_bytes())
}

fn epoch_name(epoch: u64) -> String {
    format!("e-{epoch:020}")
}

/// Section 4's lineage, epoch and attempt directories of `attempt` under
/// `root`. Pure: nothing on disk is read or changed (review G6).
fn layout(root: &Root, attempt: &AttemptRecord) -> [PathBuf; 3] {
    let lineage = root.path().join(fingerprint(
        &attempt.installation_id,
        &attempt.scope_id,
        &attempt.lineage,
    ));
    let epoch = lineage.join(epoch_name(attempt.epoch));
    let dir = epoch.join(format!("a-{}", attempt.nonce));
    [lineage, epoch, dir]
}

/// Review G6: where `attempt`'s restore stages its download
/// ([`Attempt::download`] once allocated), derived before the attempt is
/// allocated, with no filesystem effect, for the injection seam.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn planned_download(root: &Root, attempt: &AttemptRecord) -> PathBuf {
    layout(root, attempt)[2].join(DOWNLOAD)
}

#[cfg(test)]
thread_local! {
    /// Test-only: bytes the next draws of this thread's random source return.
    static NONCES: std::cell::RefCell<std::collections::VecDeque<[u8; 16]>> =
        const { std::cell::RefCell::new(std::collections::VecDeque::new()) };
}

/// Test-only: the next draw of this thread's random source returns `bytes`,
/// so a test knows the attempt (and so its barrier sites) in advance.
#[cfg(test)]
pub(in crate::server) fn queue_nonce(bytes: [u8; 16]) {
    NONCES.with(|queue| queue.borrow_mut().push_back(bytes));
}

/// A fresh attempt nonce: 16 bytes from `getrandom`, redrawn when all zero.
pub(in crate::server) fn new_nonce() -> Result<AttemptNonce, String> {
    draw_nonce(&mut |bytes| {
        #[cfg(test)]
        if let Some(queued) = NONCES.with(|queue| queue.borrow_mut().pop_front()) {
            *bytes = queued;
            return Ok(());
        }
        getrandom::fill(bytes).map_err(|error| error.to_string())
    })
}

fn draw_nonce(
    fill: &mut dyn FnMut(&mut [u8; 16]) -> Result<(), String>,
) -> Result<AttemptNonce, String> {
    for _ in 0..NONCE_DRAWS {
        let mut bytes = [0u8; 16];
        fill(&mut bytes).map_err(|error| internal(&format!("no attempt nonce: {error}")))?;
        if bytes != [0; 16] {
            return Ok(AttemptNonce::new(bytes));
        }
    }
    Err(internal(
        "the random source returned only all-zero attempt nonces",
    ))
}

/// Creates `path` owner-only (0700 on Unix) if it is absent, without
/// following a link at it, refuses anything there but a real directory, and
/// makes its entry durable.
fn ensure_private_dir(path: &Path) -> std::io::Result<()> {
    match create_private_subdir(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if !std::fs::symlink_metadata(path)?.is_dir() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a directory", path.display()),
                ));
            }
        }
        Err(error) => return Err(error),
    }
    sync_directory(path.parent().unwrap_or(Path::new(".")))
}

/// Creates `dir/name` (create_new, owner-only) with `bytes`, and makes the
/// file and its directory entry durable.
fn write_new(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = create_private_file(&dir.join(name))?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    sync_directory(dir)
}

/// Replaces `dir/name` atomically: temporary file, sync, rename, then the
/// directory sync.
fn write_replace(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let temporary = dir.join(format!(".{name}.tmp"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = options.open(&temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, dir.join(name))?;
    sync_directory(dir)
}

/// The refusal code of a startup error, `internal_error` if it has none.
fn reason_code(error: &str) -> &str {
    let code = error.split(':').next().unwrap_or_default();
    if (1..=64).contains(&code.len())
        && code
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    {
        code
    } else {
        "internal_error"
    }
}

/// Section 8 (decision 24: before the attempt exists): the free space where
/// a restore lands, measured at the validated root, must cover `needed`, the
/// restore plan's peak. Unmeasurable free space fails closed: a disposable
/// writer never restores without a measurement.
pub(in crate::server) fn check_space(dir: &Path, needed: u64) -> Result<(), String> {
    match free_bytes(dir) {
        Some(free) if free >= needed => Ok(()),
        Some(free) => Err(space_insufficient(format!(
            "the restore needs {needed} free bytes and {free} are free"
        ))),
        None => Err(space_insufficient(format!(
            "the free space at {} cannot be measured, and the restore needs {needed} bytes",
            dir.display()
        ))),
    }
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
static INJECTED_FREE_BYTES: std::sync::Mutex<Vec<(PathBuf, Option<u64>)>> =
    std::sync::Mutex::new(Vec::new());

/// Test and fault-barrier images only, never a release: free space measured
/// under `root` is `free` (`None`: unmeasurable) on every thread. The latest
/// injection for a root replaces the previous one.
#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_free_bytes(root: &Path, free: Option<u64>) {
    let mut injected = INJECTED_FREE_BYTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    injected.retain(|(path, _)| path != root);
    injected.push((root.to_path_buf(), free));
}

fn free_bytes(dir: &Path) -> Option<u64> {
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    if let Some((_, free)) = INJECTED_FREE_BYTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .find(|(root, _)| dir.starts_with(root))
    {
        return *free;
    }
    super::super::compaction::free_bytes(dir)
}

/// One startup attempt: its directory and witnesses. A process allocates one
/// and never reopens another.
pub(in crate::server) struct Attempt {
    dir: PathBuf,
    image: Image,
}

impl Attempt {
    /// Section 9 steps 3 and 4: writes and syncs the intent (create_new, file
    /// and directory), and only then creates the attempt directory
    /// (create_new, owner-only) and its `image.json` at stage `intent`. An
    /// attempt directory without an intent is therefore foreign, and a crash
    /// before the intent implies no claim. An intent or directory already
    /// there is `writer_image_attempt_exists` and is never opened or written
    /// (review G6; an intent written before a foreign directory stays, an
    /// attempt that never existed). A failure once the directory exists
    /// quarantines the attempt.
    pub(in crate::server) fn allocate(
        root: &Root,
        attempt: AttemptRecord,
        now_ms: u64,
    ) -> Result<Self, String> {
        attempt.validate().map_err(internal)?;
        let [lineage, epoch, dir] = layout(root, &attempt);
        let intents = epoch.join(INTENTS);
        for dir in [&lineage, &epoch, &intents] {
            ensure_private_dir(dir)
                .map_err(|error| io_refusal("create the writer image layout", error))?;
        }
        let exists = |what: &str, action: &str, error: std::io::Error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                attempt_exists(what)
            } else {
                io_refusal(action, error)
            }
        };
        let name = format!("a-{}", attempt.nonce);
        let intent = Intent {
            schema: witness::INTENT_SCHEMA.into(),
            attempt: attempt.clone(),
            created_unix_ms: now_ms,
        };
        write_new(
            &intents,
            &format!("{name}.json"),
            &witness::encode(&intent)?,
        )
        .map_err(|error| exists("intent", "register the attempt intent", error))?;
        create_private_subdir(&dir)
            .map_err(|error| exists("directory", "create the attempt directory", error))?;
        let mut allocated = Self {
            dir,
            image: Image {
                schema: witness::IMAGE_SCHEMA.into(),
                attempt,
                stage: Stage::Intent,
                restored: None,
                created_unix_ms: now_ms,
            },
        };
        let created = sync_directory(&epoch)
            .map_err(|error| io_refusal("make the attempt directory durable", error))
            .and_then(|()| allocated.write_image());
        match created {
            Ok(()) => Ok(allocated),
            Err(error) => Err(allocated.quarantine(error, now_ms)),
        }
    }

    pub(in crate::server) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where the restored database lives (its ANN cache beside it).
    pub(in crate::server) fn database(&self) -> PathBuf {
        self.dir.join(DATABASE_FILE)
    }

    /// The restore staging directory of this attempt only.
    pub(in crate::server) fn download(&self) -> PathBuf {
        self.dir.join(DOWNLOAD)
    }

    /// This attempt's private backup and archive state.
    pub(in crate::server) fn backup_state(&self) -> PathBuf {
        self.dir.join(BACKUP_STATE)
    }

    /// This attempt's work journal (C2b), which its work port writes.
    pub(in crate::server) fn work(&self) -> PathBuf {
        self.dir.join(WORK)
    }

    pub(in crate::server) fn record(&self) -> &AttemptRecord {
        &self.image.attempt
    }

    pub(in crate::server) fn stage(&self) -> Stage {
        self.image.stage
    }

    pub(super) fn restored_image(&self) -> Option<&Restored> {
        self.image.restored.as_ref()
    }

    fn write_image(&self) -> Result<(), String> {
        write_replace(&self.dir, IMAGE_FILE, &witness::encode(&self.image)?)
            .map_err(|error| io_refusal("write image.json", error))
    }

    /// Decisions 20c and 25c: the attempt identity both witness events
    /// carry, the attempt record without its storage target. Each event adds
    /// only its own fields; never a key or the full writer ID.
    fn event(&self, event: &str) -> Value {
        let attempt = &self.image.attempt;
        json!({
            "event": event,
            "installation_id": attempt.installation_id,
            "scope_id": attempt.scope_id,
            "lineage": attempt.lineage,
            "epoch": attempt.epoch,
            "nonce": attempt.nonce,
            "revision": attempt.revision,
            "etag": attempt.etag,
            "base": {
                "set_id": attempt.base.set_id,
                "epoch": attempt.base.epoch,
                "sequence": attempt.base.sequence,
                "manifest_sha256": attempt.base.manifest_sha256,
            },
        })
    }

    /// The exact base is restored and verified into this attempt.
    pub(in crate::server) fn restored(&mut self, restored: Restored) -> Result<(), String> {
        if self.image.stage != Stage::Intent {
            return Err(internal("only a new attempt is restored, once"));
        }
        self.image.stage = Stage::Restored;
        self.image.restored = Some(restored);
        self.write_image()
    }

    /// The receipt of a confirmed claim of this restored attempt at its own
    /// epoch, encoded once (decision 26 I-1) and written by [`Self::claimed`].
    pub(in crate::server) fn receipt(
        &self,
        claim: &Claim,
        now_ms: u64,
    ) -> Result<ClaimReceipt, String> {
        if self.image.stage != Stage::Restored || claim.epoch != self.image.attempt.epoch {
            return Err(internal(
                "only a restored attempt records its own epoch's claim, once",
            ));
        }
        let receipt = Receipt {
            schema: witness::RECEIPT_SCHEMA.into(),
            attempt: self.image.attempt.clone(),
            writer_id: claim.writer_id.clone(),
            claim_epoch: claim.epoch,
            claim_revision: claim.revision.clone(),
            claimed_unix_ms: now_ms,
        };
        let bytes = witness::encode(&receipt)?;
        Ok(ClaimReceipt { receipt, bytes })
    }

    /// Section 9 step 10, after a confirmed claim: `receipt.json`
    /// (create_new, exactly the receipt's bytes) and its info event
    /// `writer_image_receipt`, then `image.json` at stage `claimed`. Only a
    /// restored attempt records its own receipt, once.
    pub(in crate::server) fn claimed(&mut self, receipt: &ClaimReceipt) -> Result<(), String> {
        if self.image.stage != Stage::Restored || receipt.receipt.attempt != self.image.attempt {
            return Err(internal(
                "only a restored attempt records its own claim, once",
            ));
        }
        // The authority already names this attempt's writer: a failure from
        // here is quarantined at stage `claimed`.
        self.image.stage = Stage::Claimed;
        write_new(&self.dir, RECEIPT_FILE, &receipt.bytes)
            .map_err(|error| io_refusal("write receipt.json", error))?;
        let receipt = &receipt.receipt;
        let mut event = self.event("writer_image_receipt");
        event["writer_id_prefix"] = json!(receipt.writer_id.chars().take(8).collect::<String>());
        event["claim_epoch"] = json!(receipt.claim_epoch);
        event["claim_revision"] = json!(receipt.claim_revision);
        event["claimed_unix_ms"] = json!(receipt.claimed_unix_ms);
        crate::server::log_stderr("info", "writer_image", event.to_string());
        self.write_image()
    }

    /// Quarantines the attempt in place and returns `error`, its reason:
    /// `quarantine.json` (create_new) names the reason code and the stage
    /// reached, then `image.json` moves to `quarantined`. A quarantined
    /// attempt never serves, and quarantine is final. The warn event
    /// `writer_image_quarantined` (decisions 20c and 25c) is emitted even
    /// when the witness could not be written, and never panics, because it
    /// may run while a startup thread unwinds.
    pub(in crate::server) fn quarantine(&mut self, error: String, now_ms: u64) -> String {
        if self.image.stage == Stage::Quarantined {
            return error;
        }
        let reached = self.image.stage;
        let record = Quarantine {
            schema: witness::QUARANTINE_SCHEMA.into(),
            attempt: self.image.attempt.clone(),
            reason: reason_code(&error).into(),
            stage: reached,
            quarantined_unix_ms: now_ms,
        };
        self.image.stage = Stage::Quarantined;
        let durable = witness::encode(&record).and_then(|bytes| {
            write_new(&self.dir, QUARANTINE_FILE, &bytes)
                .map_err(|failure| io_refusal("write quarantine.json", failure))
        });
        let completed = durable.and_then(|()| self.write_image());
        let mut event = self.event("writer_image_quarantined");
        event["reason"] = json!(record.reason);
        event["stage"] = json!(reached);
        event["quarantined_unix_ms"] = json!(record.quarantined_unix_ms);
        crate::server::logs::stderr_quiet("warn", "writer_image", event.to_string());
        match completed {
            Ok(()) => error,
            Err(failure) => format!("{error}; the attempt was not fully quarantined: {failure}"),
        }
    }
}
