//! DD-009 S2 root validation (interface section 5, coordinator decision 11).
//!
//! The root is created if absent (one `mkdir` with mode 0700, which never
//! follows a link at the root, inside a parent that must be a real directory)
//! and then validated. Linux opens it with
//! `O_NOFOLLOW|O_DIRECTORY|O_CLOEXEC` and checks the opened directory: owned
//! by this process's effective user, no group or other access, and not on
//! SMB/CIFS or NFS. It is never changed (no chmod). Every other platform
//! refuses, except a build with the test-only `ha-fault-barriers` feature,
//! which checks a degraded subset and warns on every start.

use std::path::{Path, PathBuf};

use super::root_unverified;

/// A validated writer image root. On Linux the validated directory stays open
/// for the life of the attempt.
#[cfg_attr(
    all(not(target_os = "linux"), not(feature = "ha-fault-barriers")),
    allow(dead_code)
)]
pub(in crate::server) struct Root {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    _dir: std::fs::File,
}

#[cfg_attr(
    all(not(target_os = "linux"), not(feature = "ha-fault-barriers")),
    allow(dead_code)
)]
impl Root {
    pub(in crate::server) fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(all(test, target_os = "linux"))]
thread_local! {
    /// Test-only: the effective user ID the owner check compares with.
    pub(in crate::server) static EUID: std::cell::Cell<Option<u32>> =
        const { std::cell::Cell::new(None) };
}

/// Validates the writer image root, creating it first if it is absent.
#[cfg(target_os = "linux")]
pub(in crate::server) fn validate_root(path: &Path) -> Result<Root, String> {
    create(path)?;
    check(path)
}

/// Degraded subset, test-only feature builds off Linux: a real local
/// directory, checked before and after it is created.
#[cfg(all(not(target_os = "linux"), feature = "ha-fault-barriers"))]
pub(in crate::server) fn validate_root(path: &Path) -> Result<Root, String> {
    local_path(path)?;
    create(path)?;
    degraded(path)
}

/// Default and release builds off Linux: always refused, before anything is
/// created.
#[cfg(all(not(target_os = "linux"), not(feature = "ha-fault-barriers")))]
pub(in crate::server) fn validate_root(path: &Path) -> Result<Root, String> {
    Err(root_unverified(format!(
        "{} cannot be verified: a disposable writer image root is verified only on Linux",
        path.display()
    )))
}

#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
fn create(path: &Path) -> Result<(), String> {
    // Decision 11: the parent is checked only to be a real directory; the
    // root's own owner-only mode is the boundary.
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match std::fs::symlink_metadata(parent) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
        Ok(_) => {
            return Err(root_unverified(format!(
                "the parent of the writer image root {} is not a real directory",
                path.display()
            )));
        }
        Err(error) => {
            return Err(root_unverified(format!(
                "the parent of the writer image root {} cannot be inspected: {error}",
                path.display()
            )));
        }
    }
    match super::create_private_subdir(path) {
        Ok(()) => super::sync_directory(parent).map_err(|error| {
            root_unverified(format!(
                "the new writer image root {} cannot be made durable: {error}",
                path.display()
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(root_unverified(format!(
            "the writer image root {} cannot be created: {error}",
            path.display()
        ))),
    }
}

#[cfg(target_os = "linux")]
fn effective_uid() -> u32 {
    #[cfg(test)]
    if let Some(uid) = EUID.with(std::cell::Cell::get) {
        return uid;
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

#[cfg(target_os = "linux")]
fn check(path: &Path) -> Result<Root, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

    use crate::server::cloud_recovery::{
        CIFS_SUPER_MAGIC, NFS_SUPER_MAGIC, SMB_SUPER_MAGIC, SMB2_SUPER_MAGIC, opened_filesystem,
    };
    let shown = path.display();
    let dir = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| {
            root_unverified(format!(
                "{shown} cannot be opened as a directory without following a link: {error}"
            ))
        })?;
    let metadata = dir
        .metadata()
        .map_err(|error| root_unverified(format!("{shown} cannot be inspected: {error}")))?;
    let euid = effective_uid();
    if metadata.uid() != euid {
        return Err(root_unverified(format!(
            "{shown} is owned by uid {}, not by this process's effective uid {euid}",
            metadata.uid()
        )));
    }
    if metadata.mode() & 0o077 != 0 {
        return Err(root_unverified(format!(
            "{shown} has mode {:o}; group and other must have no access",
            metadata.mode() & 0o7777
        )));
    }
    match opened_filesystem(path, &dir) {
        Ok(CIFS_SUPER_MAGIC | SMB2_SUPER_MAGIC | SMB_SUPER_MAGIC) => Err(root_unverified(format!(
            "{shown} is on SMB/CIFS, which a writer image never uses"
        ))),
        Ok(NFS_SUPER_MAGIC) => Err(root_unverified(format!(
            "{shown} is on NFS, which a writer image never uses"
        ))),
        Ok(_) => Ok(Root {
            path: path.to_path_buf(),
            _dir: dir,
        }),
        Err(error) => Err(root_unverified(format!(
            "the file system of {shown} cannot be identified: {error}"
        ))),
    }
}

/// Refuses a UNC, device or network path before anything is created there.
#[cfg(all(not(target_os = "linux"), feature = "ha-fault-barriers"))]
fn local_path(path: &Path) -> Result<(), String> {
    let text = path.as_os_str().to_string_lossy();
    if text.starts_with(r"\\") || text.starts_with("//") {
        return Err(root_unverified(format!(
            "{} is a UNC, device or network path",
            path.display()
        )));
    }
    #[cfg(windows)]
    if remote_drive(path)? {
        return Err(root_unverified(format!(
            "{} is on a network drive",
            path.display()
        )));
    }
    Ok(())
}

/// Windows: whether `path` is on a drive `GetDriveTypeW` reports as remote.
/// Any prefix other than a drive letter counts as remote.
#[cfg(all(windows, feature = "ha-fault-barriers"))]
fn remote_drive(path: &Path) -> Result<bool, String> {
    use std::path::{Component, Prefix};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_REMOTE: u32 = 4;
    let absolute = std::path::absolute(path).map_err(|error| {
        root_unverified(format!(
            "{} cannot be made absolute: {error}",
            path.display()
        ))
    })?;
    let letter = match absolute.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => letter,
            _ => return Ok(true),
        },
        _ => return Ok(true),
    };
    let root: Vec<u16> = format!("{}:\\", char::from(letter))
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    Ok(unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE)
}

/// The checkable subset off Linux. Ownership, permissions and the file
/// system type are not checked: the test harness must create the root fresh.
#[cfg(all(not(target_os = "linux"), feature = "ha-fault-barriers"))]
fn degraded(path: &Path) -> Result<Root, String> {
    let shown = path.display();
    let metadata = std::fs::symlink_metadata(path)
        .map_err(|error| root_unverified(format!("{shown} cannot be inspected: {error}")))?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(root_unverified(format!("{shown} is not a real directory")));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(root_unverified(format!("{shown} is a reparse point")));
        }
    }
    crate::server::log_stderr(
        "warn",
        "writer_image",
        serde_json::json!({
            "event": "writer_image_root_degraded",
            "platform": std::env::consts::OS,
            "message": "test-only ha-fault-barriers build: the writer image root's owner, permissions and file system are not verified on this platform",
        })
        .to_string(),
    );
    Ok(Root {
        path: path.to_path_buf(),
    })
}
