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
    let cgroup = cgroup_dir(&read).and_then(|(version, dir)| {
        let pid = std::process::id().to_string();
        let member = || {
            read(&format!("{dir}/cgroup.procs"))?
                .lines()
                .any(|p| p == pid)
                .then_some(())
        };
        member()?;
        let file = |name: &str| read(&format!("{dir}/{name}"));
        let counter = |name: &str| decimal(file(name)?.trim());
        let (current, peak, limit, failcnt, events) = if version == 1 {
            // Unlimited v1 limits are page-aligned values near i64::MAX.
            (
                counter("memory.usage_in_bytes"),
                counter("memory.max_usage_in_bytes"),
                counter("memory.limit_in_bytes").filter(|n| *n < 1 << 62),
                counter("memory.failcnt"),
                file("memory.oom_control"),
            )
        } else {
            (
                counter("memory.current"),
                counter("memory.peak"),
                counter("memory.max"),
                None,
                file("memory.events"),
            )
        };
        let event = |key: &str| {
            let mut lines = events
                .as_ref()?
                .lines()
                .map(str::split_ascii_whitespace)
                .filter_map(|mut fields| (fields.next()? == key).then_some(fields));
            let mut fields = lines.next()?;
            let value = decimal(fields.next()?)?;
            (fields.next().is_none() && lines.next().is_none()).then_some(value)
        };
        let sample = json!({
            "version":version, "current_bytes":current, "peak_bytes":peak,
            "limit_bytes":limit, "failcnt":failcnt, "oom_kill":event("oom_kill"),
            "oom":if version == 2 { event("oom") } else { None },
            "oom_group_kill":if version == 2 { event("oom_group_kill") } else { None },
        });
        member()?;
        Some(sample)
    });
    json!({"rss_bytes":bytes("VmRSS:"), "hwm_bytes":bytes("VmHWM:"), "cgroup":cgroup})
}

fn decimal(text: &str) -> Option<u64> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// A container may mount just a subtree of the memory hierarchy. Map the
/// process's exact membership relative to that root; never try ancestors.
fn cgroup_dir(read: &impl Fn(&str) -> Option<String>) -> Option<(u8, String)> {
    fn relative(path: &str) -> Option<&str> {
        if path == "/" {
            return Some("");
        }
        let path = path.strip_prefix('/')?;
        let path = path.strip_suffix('/').unwrap_or(path);
        path.split('/')
            .all(|s| !matches!(s, "" | "." | "..") && !s.contains('\\'))
            .then_some(path)
    }
    let membership = read("/proc/self/cgroup")?;
    let (mut v1, mut v2) = (None, None);
    for line in membership.lines() {
        let (id, rest) = line.split_once(':')?;
        let (controllers, path) = rest.split_once(':')?;
        let slot = if controllers.split(',').any(|c| c == "memory") {
            &mut v1
        } else if id == "0" && controllers.is_empty() {
            &mut v2
        } else {
            continue;
        };
        if slot.replace(path).is_some() {
            return None;
        }
    }
    // On a hybrid hierarchy the memory controller can still be on v1.
    let (version, mount, path) = match v1 {
        Some(path) => (1, "/sys/fs/cgroup/memory", path),
        None => (2, "/sys/fs/cgroup", v2?),
    };
    let path = relative(path)?;
    let mountinfo = read("/proc/self/mountinfo")?;
    let mut mounts = mountinfo
        .lines()
        .filter(|line| line.split(' ').nth(4) == Some(mount));
    let line = mounts.next()?;
    if mounts.next().is_some() {
        return None;
    }
    // id parent major:minor root mountpoint options [optional...] - fstype source super
    let mut fields = line.split(' ');
    let root = relative(fields.nth(3)?)?;
    if fields.nth(1)?.is_empty() || !fields.any(|f| f == "-") {
        return None;
    }
    let fstype = fields.next()?;
    let options = fields.nth(1)?;
    if fields.next().is_some()
        || (version == 1 && (fstype != "cgroup" || !options.split(',').any(|o| o == "memory")))
        || (version == 2 && fstype != "cgroup2")
    {
        return None;
    }
    let below = if root.is_empty() {
        path
    } else if path == root {
        ""
    } else {
        path.strip_prefix(root)?.strip_prefix('/')?
    };
    Some((
        version,
        if below.is_empty() {
            mount.to_owned()
        } else {
            format!("{mount}/{below}")
        },
    ))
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
