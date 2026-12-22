//! Read-only DD-009 image-volume measurement, independent of writer authority.

use std::{ffi::OsString, fs, path::Path};

use serde_json::{Value, json};

use super::capacity;
use crate::server::gateway_mode::flags;

const USAGE: &str = "vlite-server writer-image-probe --writer-image-root <dir>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::server) struct VolumeMeasurement {
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub total_inodes: u64,
    pub available_inodes: u64,
}

/// `vlite-server writer-image-probe --writer-image-root <dir>`.
pub fn command(args: &[OsString]) -> Result<Value, String> {
    let mut values = flags(args, &["--writer-image-root"], USAGE)?;
    let root = values.remove("--writer-image-root").ok_or_else(|| {
        format!("invalid_arguments: --writer-image-root is required; usage: {USAGE}")
    })?;
    let (directory, measured) = measured_directory(Path::new(&root))?;
    let volume = volume(directory)?;
    let platform = capacity::observe_platform(directory)
        .map_err(|_| unavailable("cannot observe the running platform"))?;
    Ok(manifest(measured, &platform, volume))
}

pub(in crate::server::writer_authority) fn manifest(
    measured: &str,
    platform: &capacity::Platform,
    volume: VolumeMeasurement,
) -> Value {
    json!({
        "schema": "vlite.writer-image-measurement/1",
        "platform": platform,
        "volume": {
            "measured": measured,
            "total_bytes": volume.total_bytes,
            "available_bytes": volume.available_bytes,
            "total_inodes": volume.total_inodes,
            "available_inodes": volume.available_inodes,
        }
    })
}

fn measured_directory(root: &Path) -> Result<(&Path, &'static str), String> {
    let refused = || {
        "writer_image_root_unverified: the root or its immediate parent is not a real directory"
            .to_owned()
    };
    match fs::symlink_metadata(root) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            Ok((root, "root"))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let parent = root
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let metadata = fs::symlink_metadata(parent).map_err(|_| refused())?;
            if metadata.is_dir() && !metadata.file_type().is_symlink() {
                Ok((parent, "parent"))
            } else {
                Err(refused())
            }
        }
        _ => Err(refused()),
    }
}

fn unavailable(reason: &str) -> String {
    format!("writer_image_measurement_unavailable: {reason}")
}

// Diagnostics only. Keep these observations out of the byte-exact S8 manifest.
pub(in crate::server::writer_authority) fn memory() -> Value {
    #[cfg(target_os = "linux")]
    let read = |path: &str| {
        use std::io::Read;
        let mut text = String::new();
        fs::File::open(path)
            .ok()?
            .take(65537)
            .read_to_string(&mut text)
            .ok()?;
        (text.len() <= 65536).then_some(text)
    };
    #[cfg(not(target_os = "linux"))]
    let read = |_: &str| None;
    memory_from(read)
}

fn memory_from(read: impl Fn(&str) -> Option<String>) -> Value {
    let status = read("/proc/self/status");
    let bytes = |field: &str| {
        let line = status
            .as_ref()?
            .lines()
            .find_map(|s| s.strip_prefix(field))?;
        let mut parts = line.split_ascii_whitespace();
        let kib = parts.next()?.parse::<u64>().ok()?;
        if parts.next()? != "kB" || parts.next().is_some() {
            return None;
        }
        kib.checked_mul(1024)
    };
    let cgroup = read("/proc/self/cgroup").and_then(|membership| {
        // On a hybrid hierarchy the memory controller can still be on v1.
        let v1 = membership.lines().find_map(|line| {
            let (_, rest) = line.split_once(':')?;
            let (controllers, path) = rest.split_once(':')?;
            controllers.split(',').any(|c| c == "memory").then_some(path)
        });
        let (version, mount, path, current, peak) = match v1 {
            Some(path) => (1, "/sys/fs/cgroup/memory", path, "memory.usage_in_bytes", "memory.max_usage_in_bytes"),
            None => (2, "/sys/fs/cgroup", membership.lines().find_map(|line| line.strip_prefix("0::"))?, "memory.current", "memory.peak"),
        };
        if !path.starts_with('/') || path.split('/').any(|s| matches!(s, ".." | ".")) {
            return None;
        }
        // A container's cgroup namespace and visible mounts may have
        // different roots. Never substitute an ancestor's counters.
        let dir = format!("{mount}{}", path.trim_end_matches('/'));
        let pid = std::process::id().to_string();
        let member = || read(&format!("{dir}/cgroup.procs"))?.lines().any(|p| p == pid).then_some(());
        member()?;
        let counter = |name: &str| read(&format!("{dir}/{name}"))?.trim().parse::<u64>().ok();
        let sample = json!({"version":version, "current_bytes":counter(current), "peak_bytes":counter(peak)});
        member()?;
        Some(sample)
    });
    json!({"rss_bytes":bytes("VmRSS:"), "hwm_bytes":bytes("VmHWM:"), "cgroup":cgroup})
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
type VolumeInjections = std::collections::HashMap<std::path::PathBuf, Option<VolumeMeasurement>>;
#[cfg(any(test, feature = "ha-fault-barriers"))]
static VOLUMES: std::sync::LazyLock<std::sync::Mutex<VolumeInjections>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(VolumeInjections::new()));

#[cfg(any(test, feature = "ha-fault-barriers"))]
fn injection_key(dir: &Path) -> std::path::PathBuf {
    fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) fn inject_volume(dir: &Path, volume: Option<VolumeMeasurement>) {
    VOLUMES
        .lock()
        .expect("probe volume injection poisoned")
        .insert(injection_key(dir), volume);
}

pub(in crate::server) fn volume(dir: &Path) -> Result<VolumeMeasurement, String> {
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    if let Some(value) = VOLUMES
        .lock()
        .map_err(|_| unavailable("volume injection poisoned"))?
        .get(&injection_key(dir))
    {
        return value.ok_or_else(|| unavailable("injected volume is unmeasurable"));
    }
    native_volume(dir)
}

#[cfg(target_os = "linux")]
fn native_volume(dir: &Path) -> Result<VolumeMeasurement, String> {
    use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
    let directory = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(dir)
        .map_err(|_| unavailable("cannot open the measured directory"))?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: the live directory fd and output buffer are valid for fstatvfs.
    if unsafe { libc::fstatvfs(directory.as_raw_fd(), stat.as_mut_ptr()) } != 0 {
        return Err(unavailable("cannot measure the volume"));
    }
    // SAFETY: fstatvfs succeeded and initialized the buffer.
    volume_from_stat(&unsafe { stat.assume_init() })
}

#[cfg(target_os = "linux")]
fn volume_from_stat(stat: &libc::statvfs) -> Result<VolumeMeasurement, String> {
    if stat.f_frsize == 0 || stat.f_files == 0 {
        return Err(unavailable("unmeasurable block size or inode count"));
    }
    Ok(VolumeMeasurement {
        total_bytes: stat
            .f_blocks
            .checked_mul(stat.f_frsize)
            .ok_or_else(|| unavailable("total byte count overflow"))?,
        available_bytes: stat
            .f_bavail
            .checked_mul(stat.f_frsize)
            .ok_or_else(|| unavailable("available byte count overflow"))?,
        total_inodes: stat.f_files,
        available_inodes: stat.f_favail,
    })
}

#[cfg(not(target_os = "linux"))]
fn native_volume(_: &Path) -> Result<VolumeMeasurement, String> {
    Err(unavailable("Linux statvfs required"))
}

#[cfg(test)]
mod tests;
