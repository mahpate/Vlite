//! DD-009 decision 31(c) (`dd009-s3-admission.md`, "Decision 31(c)"): the
//! live attempt reclaims its own superseded snapshot spools.
//!
//! The runtime records a spool only when its set is confirmed in the same
//! cycle, the port settled it as materialized, and its file's identity was
//! read when it was copied. Each confirmed snapshot supersedes the recorded
//! spool, so the record holds at most one: the latest. The superseded spool
//! is journaled through the port, the fence is rechecked, and the file is
//! checked immediately before its unlink. Any refusal keeps it for the
//! attempt's life. Nothing here scans a directory, and a runtime without a
//! port records nothing.
use super::*;
use crate::server::cloud_backup::work::{AttemptWork, Reclamation, Spool, Superseding};

#[cfg(test)]
thread_local! {
    /// Test fault: the next reclamation's unlink fails with this error kind.
    pub(super) static UNLINK_FAULT: std::cell::Cell<Option<std::io::ErrorKind>> =
        const { std::cell::Cell::new(None) };
    /// Test fault: the next spool's identity cannot be read.
    pub(super) static NO_IDENTITY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A file's identity, read from an open handle: the Unix device and inode,
/// or the Windows volume serial and 64-bit file index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) struct FileId(u64, u64);

/// `file`'s identity, read as `tenant_provisioning::seed` reads it. `None`
/// where it cannot be read: such a spool is never recorded, so it is kept.
pub(in crate::server) fn identity(file: &std::fs::File) -> Option<FileId> {
    #[cfg(test)]
    if NO_IDENTITY.with(|fault| fault.replace(false)) {
        return None;
    }
    read_identity(file).ok()
}

#[cfg(unix)]
fn read_identity(file: &std::fs::File) -> std::io::Result<FileId> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    Ok(FileId(meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn read_identity(file: &std::fs::File) -> std::io::Result<FileId> {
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
    Ok(FileId(u64::from(information.volume_serial), index))
}

#[cfg(not(any(unix, windows)))]
fn read_identity(_: &std::fs::File) -> std::io::Result<FileId> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Opens `path` read-only; a link at its last component is opened, or
/// refused, but never followed.
fn open_unfollowed(path: &FilePath) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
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

/// A spool the port settled as materialized, with its file's identity: it
/// is recorded once its set is confirmed.
pub(super) struct Settled {
    /// The port that registered and settled it.
    work: Arc<dyn AttemptWork>,
    spool: Spool,
    bytes: u64,
    identity: FileId,
}

impl Settled {
    pub(super) fn new(
        work: Arc<dyn AttemptWork>,
        spool: Spool,
        bytes: u64,
        identity: FileId,
    ) -> Self {
        Self {
            work,
            spool,
            bytes,
            identity,
        }
    }
}

/// A recorded spool and the receipt of its confirmed set.
struct Confirmed {
    settled: Settled,
    receipt: Superseding,
}

/// This attempt's latest confirmed spool, while it is reclaimable. Only the
/// cycle that holds the run slot changes it.
#[derive(Default)]
pub(super) struct Spools(Mutex<Option<Confirmed>>);

impl Spools {
    /// A snapshot's set was confirmed with `receipt`. It supersedes the
    /// recorded spool, which is reclaimed. The snapshot's own spool, if
    /// `settled`, is recorded in its place. Never fails: a refusal keeps
    /// the superseded spool for the attempt's life.
    pub(super) fn confirmed(
        &self,
        fence: &writer_fence::WriterFence,
        receipt: Superseding,
        settled: Option<Settled>,
    ) {
        let latest = settled.map(|settled| Confirmed {
            settled,
            receipt: receipt.clone(),
        });
        let earlier = std::mem::replace(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            latest,
        );
        if let Some(earlier) = earlier {
            reclaim(fence, &earlier, &receipt);
        }
    }
}

/// Reclaims `earlier`, superseded by `by`, and logs the outcome:
/// 1. the port journals the reclamation;
/// 2. the fence is rechecked;
/// 3. the file must still be the recorded spool, checked immediately before
/// 4. the unlink and the directory sync.
///
/// No remote I/O sits between the identity check and the unlink (review
/// 9e5b16c8 F1): a spool renamed aside and replaced while the fence reads
/// the authority is caught by the check. Only local syscalls separate the
/// fence from the unlink. A transfer in that window deletes an already
/// superseded own spool, the accepted residual.
///
/// The first refusal keeps the spool. Nothing is retried.
fn reclaim(fence: &writer_fence::WriterFence, earlier: &Confirmed, by: &Superseding) {
    let Confirmed { settled, receipt } = earlier;
    let reclamation = Reclamation {
        spool: settled.spool.name.clone(),
        path: settled.spool.path.clone(),
        bytes: settled.bytes,
        set_id: receipt.set_id.clone(),
        head: receipt.head.clone(),
        superseded_by: by.clone(),
    };
    let outcome = (|| -> Result<(), (&'static str, String)> {
        settled
            .work
            .reclaim_spool(&reclamation)
            .map_err(|error| ("journal", format!("{error:?}")))?;
        fence
            .archive_authorized()
            .map_err(|error| ("fence", error.code.to_owned()))?;
        unchanged(&reclamation.path, settled.bytes, settled.identity)
            .map_err(|detail| ("identity", detail))?;
        unlink(&reclamation.path).map_err(|detail| ("unlink", detail))
    })();
    let (level, event) = match outcome {
        Ok(()) => (
            "info",
            json!({"event":"writer_spool_reclaimed","spool":reclamation.spool,
                "set_id":reclamation.set_id,"bytes":reclamation.bytes,
                "superseded_by":by.set_id}),
        ),
        Err((reason, detail)) => (
            "warn",
            json!({"event":"writer_spool_retained","spool":reclamation.spool,
                "set_id":reclamation.set_id,"superseded_by":by.set_id,
                "reason":reason,"detail":detail}),
        ),
    };
    logs::stderr(level, "cloud_backup", event.to_string());
}

/// The file at `path` is still the recorded spool: a regular file, not a
/// link, of exactly `bytes`, with `identity`.
fn unchanged(path: &FilePath, bytes: u64, identity: FileId) -> Result<(), String> {
    let file = open_unfollowed(path).map_err(|error| error.to_string())?;
    let meta = file.metadata().map_err(|error| error.to_string())?;
    if !meta.file_type().is_file() {
        return Err("not a regular file".into());
    }
    if meta.len() != bytes {
        return Err(format!("{} bytes, not {bytes}", meta.len()));
    }
    if read_identity(&file).ok() != Some(identity) {
        return Err("another file".into());
    }
    Ok(())
}

/// Unlinks the spool, then syncs its directory.
fn unlink(path: &FilePath) -> Result<(), String> {
    #[cfg(test)]
    if let Some(kind) = UNLINK_FAULT.with(std::cell::Cell::take) {
        return Err(std::io::Error::from(kind).to_string());
    }
    std::fs::remove_file(path).map_err(|error| error.to_string())?;
    if let Some(directory) = path.parent() {
        admin::sync_directory(directory).map_err(|error| error.message)?;
    }
    Ok(())
}
