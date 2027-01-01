//! One in-memory rehearsal per server. Only the copied backup and its
//! candidate enter the maintenance engine; neither is a restore target.

use super::*;
use crate::maintenance::{self, compaction::TransformError};
#[cfg(not(windows))]
use crate::server::compaction::free_bytes as scratch_free_bytes;
use std::fs::File;

/// Only the job slot is shared across live compaction generations. The
/// encryption state and identity belong to the actual owner of each one.
#[derive(Clone)]
pub(in crate::server) struct Previews {
    latest: Arc<Mutex<Option<Job>>>,
    encrypted: bool,
    active: Result<Option<FileId>, std::io::ErrorKind>,
}

impl Previews {
    pub(in crate::server) fn new(database: &Database, keyed: bool) -> Self {
        let active = match &database.file.0 {
            crate::Backing::Disk(file) => file_id(file).map(Some).map_err(|error| error.kind()),
            _ => Ok(None),
        };
        Self {
            latest: Arc::default(),
            encrypted: keyed || database.is_encrypted(),
            active,
        }
    }

    pub(in crate::server) fn inherit_job(&mut self, previous: &Self) {
        self.latest = previous.latest.clone();
    }

    pub(in crate::server) fn supported(&self) -> bool {
        !self.encrypted && self.active.is_ok()
    }

    pub(in crate::server) fn shutdown(&self) {
        let job = self
            .latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(mut job) = job {
            job.finish();
        }
    }
}

struct Job {
    name: String,
    id: String,
    worker: Option<JoinHandle<Result<Value, ApiError>>>,
    result: Option<Result<Value, ApiError>>,
}

impl Job {
    fn running(&self) -> bool {
        self.worker.as_ref().is_some_and(|h| !h.is_finished())
    }

    // Called only after is_finished, or outside the job lock during shutdown.
    fn finish(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.result = Some(
                worker
                    .join()
                    .unwrap_or_else(|_| Err(internal("preview worker"))),
            );
        }
    }

    fn response(&self) -> Json<Value> {
        let mut value = json!({"name": self.name, "id": self.id, "status": "running"});
        match &self.result {
            None => {}
            Some(Ok(report)) => {
                value["status"] = json!("succeeded");
                value["report"] = report.clone();
            }
            Some(Err(error)) => {
                value["status"] = json!("failed");
                value["error"] = json!({"code": error.code, "message": error.message});
            }
        }
        Json(value)
    }
}

fn validate(
    service: &Service,
    path: Result<Path<String>, PathRejection>,
) -> Result<String, ApiError> {
    if service.admin.is_open() {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "authentication_required",
            "configure administrator authentication to preview compaction",
        ));
    }
    if service.admin.directory.is_none() {
        return Err(admin_directory_disabled());
    }
    if service.serve.mode != ServeMode::Standalone {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "standalone_required",
            "backup compaction previews require a standalone server",
        ));
    }
    if service.previews.encrypted {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "encrypted_compaction_unqualified",
            "compaction preview requires an unencrypted server and backup",
        ));
    }
    let name = backup_name(path)?;
    if !admin::generated(&name, "backup-") {
        return Err(unprocessable(
            "select a generated local backup, not a path or restore",
        ));
    }
    Ok(name)
}

pub(super) async fn status(
    State(service): State<Service>,
    path: Result<Path<String>, PathRejection>,
) -> Result<Json<Value>, ApiError> {
    let name = validate(&service, path)?;
    let mut latest = lock(&service.previews.latest)?;
    let job = latest.as_mut().filter(|j| j.name == name).ok_or_else(|| {
        ApiError::new(
            StatusCode::NOT_FOUND,
            "preview_not_found",
            "no current preview for this backup; only the latest preview is kept until restart",
        )
    })?;
    if !job.running() {
        job.finish();
    }
    Ok(job.response())
}

pub(super) async fn start(
    State(service): State<Service>,
    path: Result<Path<String>, PathRejection>,
    input: Result<Json<Value>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let name = validate(&service, path)?;
    if body(input)? != json!({}) {
        return Err(unprocessable("preview expects an empty JSON object"));
    }
    let inner = lock(&service.ops.inner)?;
    if inner.stopped {
        return Err(unavailable());
    }
    let mut latest = lock(&service.previews.latest)?;
    if latest.as_ref().is_some_and(Job::running) {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "preview_busy",
            "a compaction preview is already running",
        ));
    }
    // Pass only backup inputs to the thread. Holding a database permit
    // here would make live compaction fence traffic while draining us.
    let directory = service
        .admin
        .directory
        .clone()
        .ok_or_else(admin_directory_disabled)?;
    let scratch_parent = scratch_parent(&service.admin)?;
    let credentials = service
        .admin
        .credentials
        .clone()
        .ok_or_else(admin_directory_disabled)?;
    let bindings = service.memory_bindings.clone();
    let active = service.previews.active.map_err(|_| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "identity_unavailable",
            "cannot establish the active database file identity",
        )
    })?;
    let ops = service.ops.clone();
    let id = cloud_backup::random_hex()?;
    let backup = name.clone();
    let worker = std::thread::Builder::new()
        .name("vlite-compaction-preview".into())
        .spawn(move || {
            let result = run(
                &directory,
                &scratch_parent,
                &backup,
                active,
                &credentials,
                &bindings,
            );
            ops.audit(json!({"event":"backup_compaction_preview", "name":backup,
                "ok":result.is_ok(), "code":result.as_ref().err().map(|error| error.code)}));
            result
        })
        .map_err(internal)?;
    let job = Job {
        name,
        id,
        worker: Some(worker),
        result: None,
    };
    let response = job.response();
    *latest = Some(job);
    Ok((StatusCode::ACCEPTED, response))
}

fn failed(code: &'static str, message: &'static str) -> ApiError {
    ApiError::new(StatusCode::UNPROCESSABLE_ENTITY, code, message)
}

#[cfg(not(windows))]
type FileId = (u64, u64);

#[cfg(unix)]
fn metadata_id(metadata: std::fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

#[cfg(unix)]
fn file_id(file: &File) -> std::io::Result<FileId> {
    file.metadata().map(metadata_id)
}

#[cfg(windows)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
struct FileId {
    volume: u64,
    id: [u8; 16],
}

#[cfg(windows)]
fn file_id(file: &File) -> std::io::Result<FileId> {
    use std::os::windows::io::AsRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            handle: std::os::windows::io::RawHandle,
            class: i32,
            info: *mut FileId,
            size: u32,
        ) -> i32;
    }
    const FILE_ID_INFO: i32 = 18;
    let mut id = FileId::default();
    // SAFETY: the handle stays open and id has the FILE_ID_INFO layout,
    // including the full 128-bit file identifier used by ReFS.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FILE_ID_INFO,
            &mut id,
            size_of::<FileId>() as u32,
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(id)
}

#[cfg(not(any(unix, windows)))]
fn file_id(_: &File) -> std::io::Result<FileId> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Exclude aliases of the owner before requesting data access, then
/// confirm the opened handle is still the inspected file.
fn open_input(path: &FilePath, active: Option<FileId>) -> Result<File, ApiError> {
    let invalid = |_| {
        failed(
            "verification_failed",
            "a readable backup and verified manifest are required; verify the selected backup first",
        )
    };
    #[cfg(unix)]
    let before = metadata_id(std::fs::symlink_metadata(path).map_err(invalid)?);
    #[cfg(windows)]
    let before = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        let attributes = unfollowed_options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .open(path)
            .map_err(invalid)?;
        file_id(&attributes).map_err(invalid)?
    };
    #[cfg(not(any(unix, windows)))]
    let before = Err(std::io::Error::from(std::io::ErrorKind::Unsupported)).map_err(invalid)?;
    if active == Some(before) {
        return Err(failed(
            "active_database",
            "select a backup, not the active database",
        ));
    }
    let file = open_unfollowed(path).map_err(invalid)?;
    if file_id(&file).map_err(invalid)? != before {
        return Err(failed(
            "verification_failed",
            "the selected backup or manifest was replaced",
        ));
    }
    Ok(file)
}

fn scratch_parent(admin: &admin::AdminState) -> Result<PathBuf, ApiError> {
    // Never put preview directories directly in the recovery inventory.
    // Windows needs a private parent from which to inherit ACLs.
    if cfg!(unix) {
        let temp = std::env::temp_dir();
        if admin.directory.as_ref() != Some(&temp) {
            return Ok(temp);
        }
    }
    Ok(admin
        .cloud
        .get()
        .ok_or_else(admin_directory_disabled)?
        .staging())
}

fn run(
    directory: &FilePath,
    scratch_parent: &FilePath,
    name: &str,
    active: Option<FileId>,
    credentials: &credentials::Store,
    bindings: &reserved::Served,
) -> Result<Value, ApiError> {
    let started = Instant::now();
    let scratch = cloud_backup::private_dir(scratch_parent, "vlite-preview-").map_err(internal)?;
    let result = stage(directory, name, scratch.path(), active)
        .and_then(|frozen| rehearse(&frozen, scratch.path(), credentials, bindings));
    scratch.close().map_err(|_| {
        failed(
            "preview_cleanup_failed",
            "could not remove private preview files; check the server's scratch storage",
        )
    })?;
    let mut report = result?;
    report["elapsed_ms"] = json!(started.elapsed().as_millis());
    Ok(report)
}

// Only preview scratch is measurable on Windows. The shared restore and
// writer admission checks must retain their existing platform restrictions.
#[cfg(windows)]
fn scratch_free_bytes(dir: &FilePath) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            available: *mut u64,
            total: *mut u64,
            free: *mut u64,
        ) -> i32;
    }
    let path: Vec<_> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0;
    // SAFETY: path is NUL-terminated, available is writable, and both
    // optional totals are omitted. Use the caller's quota, not volume size.
    let ok = unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut available, null_mut(), null_mut()) };
    (ok != 0).then_some(available)
}

fn stage(
    directory: &FilePath,
    name: &str,
    scratch: &FilePath,
    active: Option<FileId>,
) -> Result<PathBuf, ApiError> {
    let invalid = |message| failed("verification_failed", message);
    let path = admin::safe_file(directory, name, "backup-")?;
    let file = open_input(&path, active)?;
    let sidecar = open_input(&manifest_path(directory, name), active)?;
    let manifest = read_manifest_file(sidecar)
        .filter(|m| m["verified_unix_ms"].is_u64())
        .ok_or_else(|| {
            invalid("a verified manifest is required; verify the selected backup first")
        })?;
    let metadata = file.metadata().map_err(internal)?;
    let bytes = metadata.len();
    if !metadata.is_file() || manifest["bytes"].as_u64() != Some(bytes) {
        return Err(invalid("backup file or size does not match its manifest"));
    }
    if bytes > compaction::PROFILE_MAX {
        return Err(failed(
            "source_too_large",
            "preview supports backups up to 1 GiB",
        ));
    }
    let free = scratch_free_bytes(scratch).ok_or_else(|| {
        failed(
            "space_unavailable",
            "could not measure free space for the private preview",
        )
    })?;
    if free < compaction::space_needed(bytes) {
        return Err(failed(
            "insufficient_space",
            "not enough free space for private preview files",
        ));
    }
    // Require a closed backup, even if the same file is served read-only
    // under another name. The handle itself has no write access.
    file.try_lock()
        .map_err(|_| invalid("the backup is in use or could not be locked"))?;
    let frozen = scratch.join("source.vlite");
    let mut copy = cloud_backup::create_private_file(&frozen).map_err(internal)?;
    if std::io::copy(&mut file.take(bytes + 1), &mut copy).map_err(internal)? != bytes {
        return Err(invalid("the backup size changed while copying"));
    }
    copy.sync_all().map_err(internal)?;
    drop(copy);

    // Check the bytes we actually compact, not just the source before
    // copying. Unlike Verify, a preview must never write a sidecar.
    let (verification, detail) = maintenance::verify_summary(&frozen, None)
        .map_err(|_| invalid("backup failed validation; verify the selected backup"))?;
    let fresh = manifest_json(name, now_ms(), &verification, &detail);
    if let Some(message) = manifest_mismatch(&manifest, &fresh) {
        return Err(invalid(message));
    }
    Ok(frozen)
}

fn rehearse(
    frozen: &FilePath,
    scratch: &FilePath,
    credentials: &credentials::Store,
    served: &reserved::Served,
) -> Result<Value, ApiError> {
    let candidate = scratch.join("candidate.vlite");
    // The live installer rejects non-shrinking results. A rehearsal should
    // instead show both sizes even when there is no space to reclaim.
    let transformed =
        maintenance::compaction::transform(frozen, &scratch.join("staging"), &candidate)
            .map_err(transform_failed)?;
    let source_bytes = transformed.before.file_bytes;
    drop(transformed.before);
    let after = transformed.after;
    let db = Database::open_read_only(&candidate).map_err(|_| {
        failed(
            "validation_failed",
            "the compacted copy could not be reopened read-only",
        )
    })?;
    let now = now_ms();
    let (active_keys, unmatched_keys) = credentials.preview_scopes(&after, now)?;
    let bindings = served.current();
    let orphans = memory::preview_bindings(&db, &bindings, now);
    db.close().map_err(internal)?;
    Ok(json!({
        "source_bytes":source_bytes, "candidate_bytes":after.file_bytes,
        "saved_bytes":source_bytes.saturating_sub(after.file_bytes),
        "history_floor_sequence":after.sequence.to_string(),
        "records":after.collections.values().map(|c| c.records).sum::<usize>(),
        "graphs":after.graphs.as_ref().map_or(0, BTreeMap::len),
        "active_keys":active_keys, "unmatched_keys":unmatched_keys,
        "memory_bindings":bindings.set().bindings.len(), "memory_bindings_valid":orphans.is_ok(),
        "orphan_bindings":orphans.ok()
    }))
}

fn transform_failed(error: TransformError) -> ApiError {
    // Refusal details can include collection and graph names.
    match error {
        TransformError::Refused(reason) => failed(
            reason.code,
            match reason.code {
                "ttl_compaction_unsupported" => {
                    "the backup contains record or graph expiry deadlines"
                }
                "import_state_unsupported" => "the backup contains import job state",
                _ => "preview requires a supported format 5 single-file backup",
            },
        ),
        TransformError::Mismatch(_) => failed(
            "validation_failed",
            "the compacted copy did not preserve the backup's logical state",
        ),
        TransformError::Failed(_) => failed(
            "preview_failed",
            "could not compact the private backup copy; check scratch space and backup compatibility",
        ),
    }
}

#[cfg(test)]
#[tokio::test]
async fn preview_scratch_does_not_block_concurrent_recovery_inventory() {
    use crate::server::recovery_bundle::{capture, stable};

    let dir = tempfile::tempdir().unwrap();
    let (service, _router) = admin::configured_service(
        Service::new(Database::create_in_memory(1, Default::default()).unwrap()),
        ServerOptions {
            admin_directory: Some(dir.path().join("admin")),
            ..Default::default()
        },
        None,
    )
    .unwrap();
    let before = capture(&service.admin, &service.webhooks, 1).unwrap();
    let parent = scratch_parent(&service.admin).unwrap();
    let held = cloud_backup::private_dir(&parent, "vlite-preview-").unwrap();
    let during = capture(&service.admin, &service.webhooks, 1).unwrap();
    stable(&before, &during).unwrap();
    held.close().unwrap();
    service.close().await.unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn preview_can_measure_available_space_on_the_admin_volume() {
    let dir = tempfile::tempdir().unwrap();
    assert!(scratch_free_bytes(dir.path()).is_some());
    assert_eq!(scratch_free_bytes(&dir.path().join("missing")), None);
}
