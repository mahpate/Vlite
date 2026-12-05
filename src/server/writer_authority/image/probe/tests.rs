use super::*;
use crate::server::writer_authority::image::capacity;
use serde_json::Value;
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

const VOLUME: VolumeMeasurement = VolumeMeasurement {
    total_bytes: 4096,
    available_bytes: 2048,
    total_inodes: 100,
    available_inodes: 70,
};

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    capacity::inject_filesystem(dir.path(), Some("test-fs"));
    inject_volume(dir.path(), Some(VOLUME));
    dir
}

fn probe(path: &Path) -> Result<Value, String> {
    command(&["--writer-image-root".into(), path.as_os_str().into()])
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn the_manifest_has_exactly_the_schema_keys_and_types() {
    let dir = fixture();
    let value = probe(dir.path()).unwrap();
    assert_eq!(keys(&value), ["platform", "schema", "volume"]);
    assert_eq!(value["schema"], "vlite.writer-image-measurement/1");
    assert_eq!(
        keys(&value["platform"]),
        ["architecture", "binary_sha256", "filesystem", "os"]
    );
    for field in ["architecture", "binary_sha256", "filesystem", "os"] {
        assert!(value["platform"][field].is_string(), "{field}");
    }
    assert_eq!(
        keys(&value["volume"]),
        [
            "available_bytes",
            "available_inodes",
            "measured",
            "total_bytes",
            "total_inodes"
        ]
    );
    assert_eq!(value["volume"]["measured"], "root");
    for (field, expected) in [
        ("total_bytes", VOLUME.total_bytes),
        ("available_bytes", VOLUME.available_bytes),
        ("total_inodes", VOLUME.total_inodes),
        ("available_inodes", VOLUME.available_inodes),
    ] {
        assert_eq!(value["volume"][field].as_u64(), Some(expected));
    }
}

#[test]
fn the_platform_is_the_running_binary_os_architecture_and_filesystem() {
    let dir = fixture();
    let platform = &probe(dir.path()).unwrap()["platform"];
    assert_eq!(platform["os"], std::env::consts::OS);
    assert_eq!(platform["architecture"], std::env::consts::ARCH);
    assert_eq!(platform["filesystem"], "test-fs");
    let hash = format!(
        "{:x}",
        Sha256::digest(fs::read(std::env::current_exe().unwrap()).unwrap())
    );
    assert_eq!(platform["binary_sha256"], hash);
    assert_eq!(hash.len(), 64);
    assert!(
        hash.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
}

#[test]
#[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
fn a_capacity_file_built_from_the_manifest_passes_check_platform() {
    let dir = fixture();
    let manifest = probe(dir.path()).unwrap();
    let input = json!({
        "schema": "vlite.writer-image-capacity/1",
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "probe-round-trip",
        "measurement_sha256": "a".repeat(64),
        "platform": manifest["platform"],
        "budget_bytes": 1000, "overhead_bytes": 10, "free_reserve_bytes": 20,
        "restore_envelope": {
            "max_database_bytes": 100, "max_bundle_bytes": 50,
            "max_replay_segment_bytes": 30, "max_restored_bytes": 130,
            "additional_peak_bytes": 1000000000, "additional_peak_inodes": 2
        }
    });
    let file = capacity::CapacityFile::parse(&serde_json::to_vec(&input).unwrap()).unwrap();
    // The probe measures any real directory, but an image root must be
    // owner-only (decision 11), and a fresh temporary directory follows the
    // umask (0755 on CI runners).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let root = super::super::validate_root(dir.path()).unwrap();
    assert_eq!(file.check_platform(&root), Ok(()));
}

#[test]
fn an_absent_root_is_measured_through_its_parent_and_never_created() {
    let dir = fixture();
    let root = dir.path().join("absent");
    let value = probe(&root).unwrap();
    assert_eq!(value["volume"]["measured"], "parent");
    assert_eq!(value["volume"]["available_bytes"], VOLUME.available_bytes);
    assert!(!root.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert!(
        probe(&root.join("two-levels"))
            .unwrap_err()
            .starts_with("writer_image_root_unverified: ")
    );
}

#[derive(Debug, PartialEq, Eq)]
struct Entry {
    path: PathBuf,
    length: u64,
    modified: std::time::SystemTime,
    mode: u32,
}

fn snapshot(root: &Path) -> Vec<Entry> {
    fn walk(root: &Path, path: &Path, result: &mut Vec<Entry>) {
        let metadata = fs::symlink_metadata(path).unwrap();
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            metadata.permissions().mode()
        };
        #[cfg(not(unix))]
        let mode = u32::from(metadata.permissions().readonly());
        result.push(Entry {
            path: path.strip_prefix(root).unwrap().to_path_buf(),
            length: metadata.len(),
            modified: metadata.modified().unwrap(),
            mode,
        });
        if metadata.is_dir() {
            let mut children: Vec<_> = fs::read_dir(path)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            children.sort();
            for child in children {
                walk(root, &child, result);
            }
        }
    }
    let mut result = Vec::new();
    walk(root, root, &mut result);
    result
}

#[test]
fn the_probe_writes_nothing() {
    let dir = fixture();
    fs::create_dir(dir.path().join("child")).unwrap();
    fs::write(dir.path().join("child").join("evidence"), b"keep").unwrap();
    let before = snapshot(dir.path());
    probe(dir.path()).unwrap();
    probe(&dir.path().join("absent")).unwrap();
    assert_eq!(before, snapshot(dir.path()));
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        let before = snapshot(dir.path());
        let result = probe(&dir.path().join("absent"));
        let after = snapshot(dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        result.unwrap();
        assert_eq!(before, after);
    }
}

#[test]
fn a_file_symlink_or_missing_parent_root_is_refused() {
    let dir = fixture();
    let file = dir.path().join("file");
    fs::write(&file, b"unchanged").unwrap();
    let link = dir.path().join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), &link).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(dir.path(), &link).unwrap();
    for path in [
        file.clone(),
        link.clone(),
        link.join("absent"),
        file.join("absent"),
        dir.path().join("missing").join("absent"),
    ] {
        let error = probe(&path).unwrap_err();
        assert!(
            error.starts_with("writer_image_root_unverified: "),
            "{path:?}: {error}"
        );
    }
    fs::remove_dir(&link)
        .or_else(|_| fs::remove_file(&link))
        .unwrap();
    assert_eq!(fs::read(file).unwrap(), b"unchanged");
}

#[test]
fn an_unmeasurable_value_is_refused_never_zero() {
    let dir = fixture();
    inject_volume(dir.path(), None);
    let error = probe(dir.path()).unwrap_err();
    assert!(
        error.starts_with("writer_image_measurement_unavailable: "),
        "{error}"
    );
    inject_volume(dir.path(), Some(VOLUME));
    capacity::inject_filesystem(dir.path(), None);
    let error = probe(dir.path()).unwrap_err();
    assert!(
        error.starts_with("writer_image_measurement_unavailable: "),
        "{error}"
    );
    #[cfg(not(target_os = "linux"))]
    {
        let native = tempfile::tempdir().unwrap();
        let error = probe(native.path()).unwrap_err();
        assert!(
            error.starts_with("writer_image_measurement_unavailable: "),
            "{error}"
        );
        assert!(
            native_volume(native.path())
                .unwrap_err()
                .contains("Linux statvfs required")
        );
    }
}

#[test]
#[cfg(target_os = "linux")]
fn the_volume_is_statvfs_of_the_measured_directory() {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    fn stat(path: &Path) -> libc::statvfs {
        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        let mut stat = std::mem::MaybeUninit::zeroed();
        // SAFETY: the C path and output buffer are valid for statvfs.
        assert_eq!(
            unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) },
            0
        );
        // SAFETY: statvfs succeeded.
        unsafe { stat.assume_init() }
    }
    let dir = tempfile::tempdir().unwrap();
    let before = stat(dir.path());
    let value = probe(dir.path()).unwrap();
    let after = stat(dir.path());
    // Totals don't move, so they compare exactly. Free counts move with
    // every concurrent writer on the volume (tests share /tmp in parallel),
    // and the probe hashes its binary after its own statvfs, so they only
    // need to lie in the bracket of the two samples around the probe,
    // widened by a churn allowance. The synthetic sample below pins which
    // fields are read (`f_bavail`, not `f_bfree`; `f_favail`, not `f_ffree`).
    const CHURN_BYTES: u64 = 1 << 30;
    const CHURN_INODES: u64 = 1 << 16;
    let total_bytes = before.f_blocks * before.f_frsize;
    assert_eq!(value["volume"]["total_bytes"], total_bytes);
    assert_eq!(value["volume"]["total_inodes"], before.f_files);
    for (field, low, high, churn, total) in [
        (
            "available_bytes",
            before.f_bavail * before.f_frsize,
            after.f_bavail * after.f_frsize,
            CHURN_BYTES,
            total_bytes,
        ),
        (
            "available_inodes",
            before.f_favail,
            after.f_favail,
            CHURN_INODES,
            before.f_files,
        ),
    ] {
        let actual = value["volume"][field].as_u64().unwrap();
        assert!(
            actual <= total,
            "{field}: {actual} exceeds the total {total}"
        );
        let bracket = low.min(high).saturating_sub(churn)..=low.max(high).saturating_add(churn);
        assert!(
            bracket.contains(&actual),
            "{field}: {actual} outside {low}..{high} widened by {churn}"
        );
    }
    let mut sample = before;
    sample.f_blocks = 100;
    sample.f_bfree = 90;
    sample.f_bavail = 70;
    sample.f_frsize = 4;
    sample.f_files = 50;
    sample.f_favail = 30;
    assert_eq!(
        volume_from_stat(&sample).unwrap(),
        VolumeMeasurement {
            total_bytes: 400,
            available_bytes: 280,
            total_inodes: 50,
            available_inodes: 30,
        }
    );
    sample.f_frsize = 0;
    assert!(volume_from_stat(&sample).is_err());
    sample.f_frsize = 4;
    sample.f_files = 0;
    assert!(volume_from_stat(&sample).is_err());
    sample.f_files = 50;
    sample.f_blocks = u64::MAX;
    assert!(volume_from_stat(&sample).is_err());
    sample.f_blocks = 100;
    sample.f_bavail = u64::MAX;
    assert!(volume_from_stat(&sample).is_err());
}
