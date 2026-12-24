use super::*;
use serde_json::{Value, json};

fn input() -> Value {
    json!({
        "schema": CAPACITY_SCHEMA,
        "writer_profile": "disposable-v1",
        "measurement_profile_id": "test-profile.1",
        "measurement_sha256": "a".repeat(64),
        "platform": {
            "os": std::env::consts::OS, "architecture": std::env::consts::ARCH,
            "filesystem": "test", "binary_sha256": "b".repeat(64)
        },
        "budget_bytes": 1000, "overhead_bytes": 10, "free_reserve_bytes": 20,
        "restore_envelope": {
            "max_database_bytes": 100, "max_bundle_bytes": 50,
            "max_replay_segment_bytes": 30, "max_restored_bytes": 130,
            "additional_peak_bytes": 1000000000, "additional_peak_inodes": 2
        }
    })
}

fn profile() -> CapacityFile {
    CapacityFile::parse(&serde_json::to_vec(&input()).unwrap()).unwrap()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn pending_allocation_checks_the_opened_volume_and_leaves_no_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    let mut file = profile();
    file.measurement_profile_id = PENDING_PROFILE.into();
    file.budget_bytes = 128 << 20;
    file.free_reserve_bytes = 8 << 20;
    file.platform = observe_platform(&path).unwrap();
    for change in 0..5 {
        let mut wrong = file.clone();
        match change {
            0 => wrong.measurement_profile_id = "legacy".into(),
            1 => wrong.budget_bytes -= 1,
            2 => wrong.free_reserve_bytes -= 1,
            3 => wrong.platform.binary_sha256 = "0".repeat(64),
            _ => wrong.platform.filesystem = "tmpfs".into(),
        }
        assert!(wrong.check_pending_storage(&path).is_err());
    }
    if file.platform.filesystem == "ext4" {
        file.check_pending_storage(&path).unwrap();
        let alias = tempfile::tempdir().unwrap();
        let link = alias.path().join("alias");
        std::os::unix::fs::symlink(path.parent().unwrap(), &link).unwrap();
        assert!(
            file.check_pending_storage(&link.join(path.file_name().unwrap()))
                .is_err()
        );
    } else {
        assert!(file.check_pending_storage(&path).is_err());
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
}

#[test]
fn parser_requires_all_fields_and_integer_numbers_at_every_level() {
    let original = input();
    for level in ["", "/platform", "/restore_envelope"] {
        let fields = original.pointer(level).unwrap().as_object().unwrap();
        for field in fields.keys() {
            let mut v = original.clone();
            v.pointer_mut(level)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(CapacityFile::parse(&serde_json::to_vec(&v).unwrap()).is_err());
            if fields[field].is_u64() {
                for bad in [json!(-1), json!(1.0), json!("1"), json!(null)] {
                    let mut v = original.clone();
                    v.pointer_mut(level).unwrap()[field] = bad;
                    assert!(CapacityFile::parse(&serde_json::to_vec(&v).unwrap()).is_err());
                }
            }
        }
    }
    let text = serde_json::to_string(&original).unwrap();
    for (field, value) in [("os", "\"linux\""), ("max_database_bytes", "100")] {
        let duplicate = text.replacen(
            &format!("\"{field}\":"),
            &format!("\"{field}\":{value},\"{field}\":"),
            1,
        );
        assert!(CapacityFile::parse(duplicate.as_bytes()).is_err());
    }
}

#[test]
fn parser_accepts_exact_bytes() {
    let bytes = serde_json::to_vec(&input()).unwrap();
    let file = CapacityFile::parse(&bytes).unwrap();
    assert_eq!(file.measurement_profile_id, "test-profile.1");
    assert_eq!(
        file.file_sha256,
        crate::server::cloud_backup::sha_hex(&bytes)
    );
    assert_eq!(file.bytes(), bytes.as_slice());
}

#[test]
fn parser_refuses_invalid_inputs_without_echoing_content() {
    let cases = [
        ("/schema", json!("secret")),
        ("/writer_profile", json!("secret")),
        ("/measurement_profile_id", json!("")),
        ("/measurement_profile_id", json!("x".repeat(129))),
        ("/measurement_profile_id", json!("secret/")),
        ("/measurement_sha256", json!("A".repeat(64))),
        ("/platform/binary_sha256", json!("z".repeat(64))),
        ("/budget_bytes", json!(0)),
        ("/budget_bytes", json!(-1)),
        ("/budget_bytes", json!(1.5)),
        ("/budget_bytes", json!("12")),
        ("/restore_envelope/additional_peak_inodes", json!(0)),
        ("/restore_envelope/max_restored_bytes", json!(99)),
    ];
    for (pointer, value) in cases {
        let mut v = input();
        *v.pointer_mut(pointer).unwrap() = value;
        let error = CapacityFile::parse(&serde_json::to_vec(&v).unwrap()).unwrap_err();
        assert!(error.starts_with("writer_image_capacity_invalid: "));
        assert!(!error.contains("secret"));
    }
}

#[test]
fn load_bounds_and_hashes_the_exact_regular_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input.json");
    let bytes = serde_json::to_vec_pretty(&input()).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert_eq!(
        CapacityFile::load(&path).unwrap().file_sha256,
        digest(&bytes)
    );
    let mut padded = bytes.clone();
    padded.resize(MAX_CAPACITY_FILE_BYTES as usize, b' ');
    assert!(CapacityFile::parse(&padded).is_ok());
    fs::write(&path, &padded).unwrap();
    assert!(CapacityFile::load(&path).is_ok());
    padded.push(b' ');
    assert!(CapacityFile::parse(&padded).is_err());
    fs::write(&path, &padded).unwrap();
    assert!(CapacityFile::load(&path).is_err());
    assert!(CapacityFile::load(dir.path()).is_err());
    assert!(CapacityFile::load(&dir.path().join("missing")).is_err());
}

#[test]
fn restore_envelope_limits_and_checked_arithmetic() {
    let original = profile();
    for (field, plan) in [
        (
            "database",
            RestorePlan {
                database: 100,
                bundle: 0,
                segments: 0,
            },
        ),
        (
            "bundle",
            RestorePlan {
                database: 0,
                bundle: 50,
                segments: 0,
            },
        ),
        (
            "segments",
            RestorePlan {
                database: 0,
                bundle: 0,
                segments: 30,
            },
        ),
        (
            "restored",
            RestorePlan {
                database: 100,
                bundle: 0,
                segments: 30,
            },
        ),
        (
            "peak",
            RestorePlan {
                database: 100,
                bundle: 50,
                segments: 30,
            },
        ),
    ] {
        let mut file = original.clone();
        if field == "peak" {
            file.restore_envelope.additional_peak_bytes = plan.needed();
        }
        let peak = file.restore_peak(&plan).unwrap();
        assert_eq!(
            peak.additional_bytes,
            file.restore_envelope.additional_peak_bytes
        );
        assert_eq!(peak.inodes, 2);
        let mut over = plan;
        match field {
            "database" => over.database += 1,
            "bundle" => over.bundle += 1,
            "segments" => over.segments += 1,
            "restored" => {
                file.restore_envelope.max_database_bytes += 1;
                over.database += 1;
            }
            "peak" => file.restore_envelope.additional_peak_bytes -= 1,
            _ => unreachable!(),
        }
        assert_eq!(file.restore_peak(&over), Err(Unknown::Capacity), "{field}");
    }
    let mut file = original;
    file.restore_envelope = RestoreEnvelope {
        max_database_bytes: u64::MAX,
        max_bundle_bytes: u64::MAX,
        max_replay_segment_bytes: u64::MAX,
        max_restored_bytes: u64::MAX,
        additional_peak_bytes: u64::MAX,
        additional_peak_inodes: 1,
    };
    for plan in [
        RestorePlan {
            database: u64::MAX,
            segments: 1,
            bundle: 0,
        },
        RestorePlan {
            database: u64::MAX / 2,
            segments: 0,
            bundle: 100,
        },
    ] {
        assert_eq!(file.restore_peak(&plan), Err(Unknown::Capacity));
    }
}

fn fixture() -> (tempfile::TempDir, Volume, Work) {
    let dir = tempfile::tempdir().unwrap();
    let volume = Volume::open_path(dir.path(), &profile()).unwrap();
    inject_measurement(
        dir.path(),
        Some(Measured {
            used: 100,
            available_bytes: 1000,
            available_inodes: 100,
        }),
    );
    let work = volume.work(&"a".repeat(32), "restore");
    (dir, volume, work)
}

fn peak() -> Peak {
    Peak {
        additional_bytes: 100,
        inodes: 2,
    }
}

#[test]
fn fresh_volume_is_durable_and_incomplete_or_nonempty_roots_refuse() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Volume>();
    let dir = tempfile::tempdir().unwrap();
    let first = Volume::open_path(dir.path(), &profile()).unwrap();
    let id = first.id().to_owned();
    assert!(hex(&id, 32));
    assert_eq!(first.read_ledger().unwrap().revision, 1);
    drop(first);
    assert_eq!(Volume::open_path(dir.path(), &profile()).unwrap().id(), id);
    let nonempty = tempfile::tempdir().unwrap();
    fs::create_dir(nonempty.path().join("attempt")).unwrap();
    assert!(matches!(
        Volume::open_path(nonempty.path(), &profile()),
        Err(Unknown::Missing(_))
    ));
    let incomplete = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(incomplete.path().join(CAPACITY_DIR))
            .unwrap();
    }
    #[cfg(not(unix))]
    fs::create_dir(incomplete.path().join(CAPACITY_DIR)).unwrap();
    private_file(&incomplete.path().join(CAPACITY_DIR).join("ledger.lock")).unwrap();
    assert!(matches!(
        Volume::open_path(incomplete.path(), &profile()),
        Err(Unknown::Missing(_))
    ));
}

#[cfg(unix)]
#[test]
fn capacity_directory_with_public_permissions_refuses_without_writing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let capacity = dir.path().join(CAPACITY_DIR);
    fs::create_dir(&capacity).unwrap();
    private_file(&capacity.join("ledger.lock")).unwrap();
    fs::set_permissions(&capacity, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        Volume::open_path(dir.path(), &profile()),
        Err(Unknown::Invalid(_))
    ));
    assert!(!capacity.join("volume.json").exists());
    assert!(!capacity.join("ledger.json").exists());
}

#[test]
fn reservations_cas_and_partial_release_preserve_charge() {
    let (_dir, volume, work) = fixture();
    let sample = work.sample().unwrap();
    assert_eq!(sample.measurement, Some(profile().measurement()));
    let reservation = work.reserve_atomic(&sample, &peak()).unwrap();
    assert_eq!(work.reserve_atomic(&sample, &peak()), Err(Unknown::Changed));
    assert_eq!(volume.outstanding(&reservation.id).unwrap(), peak());
    let before = fs::read(volume.directory().join("ledger.json")).unwrap();
    assert!(matches!(
        volume.release(&reservation.id, 101, 0),
        Err(Unknown::Invalid(_))
    ));
    assert!(matches!(
        volume.release(&reservation.id, 0, 3),
        Err(Unknown::Invalid(_))
    ));
    assert_eq!(
        fs::read(volume.directory().join("ledger.json")).unwrap(),
        before
    );
    volume.release(&reservation.id, 40, 1).unwrap();
    assert_eq!(
        volume.outstanding(&reservation.id).unwrap(),
        Peak {
            additional_bytes: 60,
            inodes: 1
        }
    );
    assert_eq!(work.sample().unwrap().reserved, 60);
    volume.release(&reservation.id, 60, 1).unwrap();
    assert_eq!(work.sample().unwrap().reserved, 0);
    assert!(matches!(
        volume.release(&"f".repeat(32), 1, 0),
        Err(Unknown::Missing(_))
    ));
    assert!(matches!(
        volume.outstanding(&"f".repeat(32)),
        Err(Unknown::Missing(_))
    ));
}

#[test]
fn sample_file_and_ledger_fields_are_bound() {
    let (_dir, _volume, work) = fixture();
    let original = work.sample().unwrap();
    let mut variants = Vec::new();
    macro_rules! altered {
        ($field:ident, $value:expr) => {{
            let mut s = original.clone();
            s.$field = $value;
            variants.push(s);
        }};
    }
    altered!(writer_profile, "other".into());
    altered!(volume, "other".into());
    altered!(reserved, 1);
    altered!(overhead, 1);
    altered!(budget, 1);
    altered!(reserved_inodes, 1);
    altered!(free_reserve, 1);
    altered!(revision, 100);
    altered!(measurement, None);
    for sample in variants {
        assert_eq!(work.reserve_atomic(&sample, &peak()), Err(Unknown::Changed));
    }
}

#[test]
fn each_capacity_inequality_allows_equality_and_refuses_one_over() {
    for inequality in 0..3 {
        for over in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut file = profile();
            file.budget_bytes = if inequality == 0 { 210 } else { 1000 };
            let volume = Volume::open_path(dir.path(), &file).unwrap();
            inject_measurement(
                dir.path(),
                Some(Measured {
                    used: 100 + u64::from(inequality == 0 && over),
                    available_bytes: if inequality == 1 {
                        120 - u64::from(over)
                    } else {
                        1000
                    },
                    available_inodes: if inequality == 2 {
                        2 - u64::from(over)
                    } else {
                        100
                    },
                }),
            );
            let work = volume.work(&"a".repeat(32), "spool-1");
            let result = work.reserve_atomic(&work.sample().unwrap(), &peak());
            assert_eq!(
                result.is_ok(),
                !over,
                "inequality {inequality}, over {over}: {result:?}"
            );
            if over {
                assert_eq!(result, Err(Unknown::Capacity));
            }
        }
    }
}

#[test]
fn unknown_and_fresh_measurements_fail_without_writes() {
    let (dir, volume, work) = fixture();
    let sample = work.sample().unwrap();
    let before = fs::read(volume.directory().join("ledger.json")).unwrap();
    inject_measurement(dir.path(), None);
    assert!(matches!(work.sample(), Err(Unknown::Unreadable(_))));
    assert!(matches!(
        work.reserve_atomic(&sample, &peak()),
        Err(Unknown::Unreadable(_))
    ));
    assert_eq!(
        fs::read(volume.directory().join("ledger.json")).unwrap(),
        before
    );
    inject_measurement(
        dir.path(),
        Some(Measured {
            used: 1000,
            available_bytes: 1000,
            available_inodes: 100,
        }),
    );
    assert_eq!(
        work.reserve_atomic(&sample, &peak()),
        Err(Unknown::Capacity)
    );
    assert_eq!(
        fs::read(volume.directory().join("ledger.json")).unwrap(),
        before
    );
}

#[test]
fn outstanding_bytes_and_inodes_participate_in_every_bound() {
    for bound in 0..3 {
        for over in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let mut file = profile();
            file.budget_bytes = if bound == 0 {
                310 - u64::from(over)
            } else {
                1000
            };
            let volume = Volume::open_path(dir.path(), &file).unwrap();
            inject_measurement(
                dir.path(),
                Some(Measured {
                    used: 100,
                    available_bytes: if bound == 1 {
                        220 - u64::from(over)
                    } else {
                        1000
                    },
                    available_inodes: if bound == 2 { 4 - u64::from(over) } else { 100 },
                }),
            );
            let work = volume.work(&"a".repeat(32), "restore");
            work.reserve_atomic(&work.sample().unwrap(), &peak())
                .unwrap();
            let next = work.sample().unwrap();
            assert_eq!(next.reserved, 100);
            assert_eq!(next.reserved_inodes, 2);
            assert_eq!(work.reserve_atomic(&next, &peak()).is_ok(), !over);
        }
    }
}

#[test]
fn zero_peaks_invalid_owners_and_arithmetic_overflow_refuse() {
    let (_dir, _volume, work) = fixture();
    let sample = work.sample().unwrap();
    for p in [
        Peak {
            additional_bytes: 0,
            inodes: 1,
        },
        Peak {
            additional_bytes: 1,
            inodes: 0,
        },
    ] {
        assert!(matches!(
            work.reserve_atomic(&sample, &p),
            Err(Unknown::Invalid(_))
        ));
    }
    assert!(matches!(
        work.volume
            .work("bad", "restore")
            .reserve_atomic(&sample, &peak()),
        Err(Unknown::Invalid(_))
    ));
    for field in 0..3 {
        let mut s = sample.clone();
        match field {
            0 => s.used = u64::MAX,
            1 => s.free_reserve = u64::MAX,
            _ => s.reserved_inodes = u64::MAX,
        }
        assert_eq!(admit(&s, &peak()), Err(Unknown::Capacity));
    }
    assert!(matches!(
        availability(0, 1, 1, 1, 1, 0),
        Err(Unknown::Unreadable(_))
    ));
    assert!(matches!(
        availability(0, 1, u64::MAX, 2, 1, 1),
        Err(Unknown::Unreadable(_))
    ));
}

// Each worker has its own process and injection table, but shares the actual lock and ledger.
#[test]
fn capacity_process_worker() {
    let Some(root) = std::env::var_os("VLITE_C1_CHILD_ROOT") else {
        return;
    };
    let root = PathBuf::from(root);
    let name = std::env::var("VLITE_C1_CHILD_NAME").unwrap();
    let mut file = profile();
    file.budget_bytes = std::env::var("VLITE_C1_CHILD_BUDGET")
        .unwrap()
        .parse()
        .unwrap();
    let volume = Volume::open_path(&root, &file).unwrap();
    #[cfg(not(target_os = "linux"))]
    inject_measurement(
        &root,
        Some(Measured {
            used: 100,
            available_bytes: u64::MAX,
            available_inodes: u64::MAX,
        }),
    );
    let work = volume.work(&"a".repeat(32), "restore");
    let sample = work.sample().unwrap();
    fs::write(
        root.parent().unwrap().join(format!("{name}.ready")),
        b"ready",
    )
    .unwrap();
    let gate = root.parent().unwrap().join("go");
    let deadline = Instant::now() + Duration::from_secs(30);
    while !gate.exists() {
        assert!(Instant::now() < deadline, "child gate timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Both contenders reach this boundary before either holds the exclusive lock.
    let mut result = work.reserve_atomic(&sample, &peak());
    if result == Err(Unknown::Changed) {
        result = work.reserve_atomic(&work.sample().unwrap(), &peak());
    }
    let result = match result {
        Ok(r) => r.id,
        Err(Unknown::Capacity) => "capacity".into(),
        Err(e) => panic!("unexpected child refusal: {e:?}"),
    };
    fs::write(
        root.parent().unwrap().join(format!("{name}.result")),
        result,
    )
    .unwrap();
}

fn child(root: &Path, name: &str, budget: u64) -> std::process::Child {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "server::writer_authority::image::capacity::tests::capacity_process_worker",
            "--nocapture",
        ])
        .env("VLITE_C1_CHILD_ROOT", root)
        .env("VLITE_C1_CHILD_NAME", name)
        .env("VLITE_C1_CHILD_BUDGET", budget.to_string())
        // The child's own libtest lines must not join the parent's stdout,
        // which CI reads as one section per required group (W2).
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

fn ready(parent: &Path, name: &str) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !parent.join(format!("{name}.ready")).exists() {
        assert!(Instant::now() < deadline, "child ready timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn two_real_processes_cannot_oversubscribe_and_exit_stays_charged() {
    for fits in [1, 2] {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        fs::create_dir(&root).unwrap();
        let mut file = profile();
        let volume = Volume::open_path(&root, &file).unwrap();
        #[cfg(target_os = "linux")]
        {
            let measured = measure(&root).unwrap();
            // A reservation adds one small ledger record, remaining in the same allocated block.
            file.budget_bytes =
                measured.used + file.overhead_bytes + fits * peak().additional_bytes;
        }
        #[cfg(not(target_os = "linux"))]
        {
            file.budget_bytes = 100 + file.overhead_bytes + fits * peak().additional_bytes;
        }
        let mut a = child(&root, "a", file.budget_bytes);
        let mut b = child(&root, "b", file.budget_bytes);
        ready(parent.path(), "a");
        ready(parent.path(), "b");
        let guard = volume.locked(true).unwrap();
        fs::write(parent.path().join("go"), b"go").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let bypassed =
            parent.path().join("a.result").exists() || parent.path().join("b.result").exists();
        drop(guard);
        assert!(a.wait().unwrap().success());
        assert!(b.wait().unwrap().success());
        assert!(!bypassed, "child bypassed cross-process lock");
        let results: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|name| fs::read_to_string(parent.path().join(format!("{name}.result"))).unwrap())
            .collect();
        assert_eq!(results.iter().filter(|r| hex(r, 32)).count(), fits as usize);
        assert_eq!(
            results.iter().filter(|r| r.as_str() == "capacity").count(),
            (2 - fits) as usize
        );
        let ledger = volume.read_ledger().unwrap();
        assert_eq!(ledger.reservations.len(), fits as usize);
        drop(volume);
        let reopened = Volume::open_path(&root, &file).unwrap();
        for winner in results.iter().filter(|r| hex(r, 32)) {
            assert_eq!(reopened.outstanding(winner).unwrap(), peak());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn reincarnated_root_and_copied_identity_refuse() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    fs::create_dir(&root).unwrap();
    let volume = Volume::open_path(&root, &profile()).unwrap();
    let old = parent.path().join("old");
    fs::rename(&root, &old).unwrap();
    fs::create_dir(&root).unwrap();
    fs::rename(old.join(CAPACITY_DIR), root.join(CAPACITY_DIR)).unwrap();
    assert!(matches!(
        Volume::open_path(&root, &profile()),
        Err(Unknown::Invalid(_))
    ));
    assert!(matches!(
        volume.work(&"a".repeat(32), "restore").sample(),
        Err(Unknown::Invalid(_))
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn walk_includes_subtrees_temporary_files_and_deduplicates_hardlinks() {
    use std::os::unix::fs::{MetadataExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let volume = Volume::open_path(dir.path(), &profile()).unwrap();
    let subtree = dir.path().join("attempt");
    fs::create_dir(&subtree).unwrap();
    let data = subtree.join("data");
    let baseline = native_measure(dir.path()).unwrap().used;
    let inodes = native_measure(dir.path()).unwrap().used_inodes.unwrap();
    assert!(inodes >= 3, "root, private directory and subtree: {inodes}");
    fs::write(&data, vec![1; 128 * 1024]).unwrap();
    let allocated = fs::symlink_metadata(&data).unwrap().blocks() * 512;
    assert!(native_measure(dir.path()).unwrap().used >= baseline + allocated);
    assert_eq!(
        native_measure(dir.path()).unwrap().used_inodes,
        Some(inodes + 1)
    );
    let before = native_measure(dir.path()).unwrap().used;
    fs::hard_link(&data, subtree.join("hardlink")).unwrap();
    symlink(&data, subtree.join("symlink")).unwrap();
    assert!(native_measure(dir.path()).unwrap().used < before + allocated);
    // The hardlink is the same inode; only the symlink adds one.
    assert_eq!(
        native_measure(dir.path()).unwrap().used_inodes,
        Some(inodes + 2)
    );
    let before = native_measure(dir.path()).unwrap().used;
    fs::write(
        volume.directory().join("ledger.json.0123456789abcdef.tmp"),
        vec![1; 128 * 1024],
    )
    .unwrap();
    assert!(native_measure(dir.path()).unwrap().used >= before + allocated);
    assert_eq!(
        native_measure(dir.path()).unwrap().used_inodes,
        Some(inodes + 3)
    );
}

fn check_injected_platform(file: &CapacityFile, path: &Path) -> Evidence<()> {
    let result = file.check_platform_path(path);
    #[cfg(any(target_os = "linux", feature = "ha-fault-barriers"))]
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let root = super::super::validate_root(path).unwrap();
        assert_eq!(file.check_platform(&root), result);
    }
    result
}

fn executable_profile() -> CapacityFile {
    let mut file = profile();
    file.platform.os = std::env::consts::OS.into();
    file.platform.architecture = std::env::consts::ARCH.into();
    file.platform.filesystem = "ext4".into();
    file.platform.binary_sha256 = digest(&fs::read(std::env::current_exe().unwrap()).unwrap());
    file
}

#[test]
fn injected_filesystem_matches_platform_and_latest_value_wins_per_root() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let file = executable_profile();
    inject_filesystem(dir.path(), Some("different"));
    inject_filesystem(other.path(), None);
    inject_filesystem(dir.path(), Some(&file.platform.filesystem));
    assert_eq!(filesystem(dir.path()), Ok(file.platform.filesystem.clone()));
    assert_eq!(check_injected_platform(&file, dir.path()), Ok(()));
    assert!(matches!(
        filesystem(other.path()),
        Err(Unknown::Unreadable(_))
    ));
}

#[test]
fn injected_filesystem_drift_refuses_platform() {
    let dir = tempfile::tempdir().unwrap();
    let file = executable_profile();
    inject_filesystem(dir.path(), Some(&file.platform.filesystem));
    inject_filesystem(dir.path(), Some("different"));
    assert!(matches!(
        check_injected_platform(&file, dir.path()),
        Err(Unknown::Invalid(_))
    ));
}

#[test]
fn injected_unreadable_filesystem_refuses_platform() {
    let dir = tempfile::tempdir().unwrap();
    let file = executable_profile();
    inject_filesystem(dir.path(), Some(&file.platform.filesystem));
    inject_filesystem(dir.path(), None);
    assert!(matches!(
        filesystem(dir.path()),
        Err(Unknown::Unreadable(_))
    ));
    assert!(matches!(
        check_injected_platform(&file, dir.path()),
        Err(Unknown::Invalid(_))
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn platform_checks_binary_filesystem_os_and_architecture() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = super::super::validate_root(dir.path()).unwrap();
    let mut file = profile();
    file.platform.filesystem = filesystem(dir.path()).unwrap();
    file.platform.binary_sha256 = digest(&fs::read(std::env::current_exe().unwrap()).unwrap());
    assert_eq!(file.check_platform(&root), Ok(()));
    for field in 0..4 {
        let mut changed = file.clone();
        match field {
            0 => changed.platform.os.push('x'),
            1 => changed.platform.architecture.push('x'),
            2 => changed.platform.filesystem.push('x'),
            _ => changed.platform.binary_sha256 = "0".repeat(64),
        }
        assert!(matches!(
            changed.check_platform(&root),
            Err(Unknown::Invalid(_))
        ));
    }
}

thread_local! {
    static EXECUTABLE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// [`fresh_binary_sha256`]'s test seam: this thread's stand-in executable.
pub(super) fn executable() -> Option<PathBuf> {
    EXECUTABLE.with(|executable| executable.borrow().clone())
}

/// Decision 41: D9's `runtime()` hashes the executable on every call, so a
/// changed file changes the hash; the start's per-process memo is never
/// consulted. Without a stand-in both hash the same running binary.
#[test]
fn the_fresh_binary_hash_reads_the_executable_on_every_call() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vlite-server");
    fs::write(&path, b"first").unwrap();
    EXECUTABLE.with(|executable| *executable.borrow_mut() = Some(path.clone()));
    let first = fresh_binary_sha256();
    fs::write(&path, b"second").unwrap();
    let second = fresh_binary_sha256();
    EXECUTABLE.with(|executable| *executable.borrow_mut() = None);
    assert_eq!(first, Some(digest(b"first")));
    assert_eq!(second, Some(digest(b"second")));
    let running = fresh_binary_sha256();
    assert_eq!(running, running_binary_sha256());
    assert!(running.is_some_and(|digest| hex(&digest, 64)));
}

#[test]
fn parser_rejects_unknown_duplicate_and_oversized_documents() {
    for pointer in ["", "/platform", "/restore_envelope"] {
        let mut v = input();
        v.pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("secret".into(), json!(1));
        assert!(CapacityFile::parse(&serde_json::to_vec(&v).unwrap()).is_err());
    }

    let text = serde_json::to_string(&input()).unwrap();
    let duplicate = text.replacen('{', "{\"schema\":\"duplicate\",", 1);
    assert!(CapacityFile::parse(duplicate.as_bytes()).is_err());
    let overflow = text.replace(
        "\"budget_bytes\":1000",
        "\"budget_bytes\":18446744073709551616",
    );
    assert_ne!(overflow, text);
    assert!(CapacityFile::parse(overflow.as_bytes()).is_err());
    assert!(CapacityFile::parse(&vec![b' '; MAX_CAPACITY_FILE_BYTES as usize + 1]).is_err());
}

#[test]
fn walk_accounting_is_platform_neutral_and_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("subtree")).unwrap();
    fs::write(dir.path().join("subtree").join("data"), b"x").unwrap();
    fs::write(dir.path().join("subtree").join("unique"), b"x").unwrap();
    fs::write(dir.path().join("alias"), b"x").unwrap();
    let inspect = |path: &Path| -> Evidence<Entry> {
        let directory = path.is_dir();
        Ok(Entry {
            device: 1,
            inode: if path.file_name().is_some_and(|name| name == "unique") {
                4
            } else if path == dir.path() {
                1
            } else if directory {
                2
            } else {
                3
            },
            blocks: if directory {
                1
            } else if path.file_name().is_some_and(|name| name == "unique") {
                8
            } else {
                4
            },
            directory,
        })
    };
    assert_eq!(
        walk(dir.path(), 1, MAX_WALK_ENTRIES, inspect),
        Ok((14 * 512, 4))
    );
    assert!(matches!(
        walk(dir.path(), 2, MAX_WALK_ENTRIES, inspect),
        Err(Unknown::Invalid(_))
    ));
    assert!(matches!(
        walk(dir.path(), 1, MAX_WALK_ENTRIES, |_| Err(
            Unknown::Unreadable("test")
        )),
        Err(Unknown::Unreadable(_))
    ));
    assert!(matches!(
        walk(dir.path(), 1, MAX_WALK_ENTRIES, |_| Ok(Entry {
            device: 1,
            inode: 1,
            blocks: u64::MAX,
            directory: false,
        })),
        Err(Unknown::Unreadable(_))
    ));
}

#[test]
fn walk_cap_accepts_exactly_the_cap_including_root() {
    assert_eq!(MAX_WALK_ENTRIES, 100_000);
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("one"), b"x").unwrap();
    let inspect = |path: &Path| {
        Ok(Entry {
            device: 1,
            inode: if path == dir.path() { 1 } else { 2 },
            blocks: 1,
            directory: path == dir.path(),
        })
    };
    assert_eq!(walk(dir.path(), 1, 2, inspect), Ok((1024, 2)));
    fs::write(dir.path().join("two"), b"x").unwrap();
    assert!(matches!(
        walk(dir.path(), 1, 2, inspect),
        Err(Unknown::Unreadable(_))
    ));
}

#[test]
fn walk_counts_root_inclusive_distinct_inodes_once_per_hardlink_alias() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["one", "two", "three"] {
        fs::write(dir.path().join(name), b"x").unwrap();
    }
    let entry = |path: &Path, inode: u64| Entry {
        device: 1,
        inode,
        blocks: 8,
        directory: path == dir.path(),
    };
    let distinct = |path: &Path| {
        let inode = match path.file_name().and_then(|name| name.to_str()) {
            Some("one") => 2,
            Some("two") => 3,
            Some("three") => 4,
            _ => 1,
        };
        Ok(entry(path, inode))
    };
    assert_eq!(
        walk(dir.path(), 1, MAX_WALK_ENTRIES, distinct),
        Ok((4 * 8 * 512, 4))
    );
    let aliased = |path: &Path| Ok(entry(path, if path == dir.path() { 1 } else { 2 }));
    assert_eq!(
        walk(dir.path(), 1, MAX_WALK_ENTRIES, aliased),
        Ok((2 * 8 * 512, 2))
    );
}

#[test]
fn corrupted_ledger_and_replaced_volume_identity_fail_closed() {
    let (_dir, volume, work) = fixture();
    let path = volume.directory().join("ledger.json");
    let original = fs::read(&path).unwrap();
    for (field, value) in [
        ("revision", json!(0)),
        ("volume", json!("0".repeat(32))),
        ("file_sha256", json!("A".repeat(64))),
        ("file_sha256", json!("a".repeat(63))),
        ("extra", json!(1)),
    ] {
        let mut ledger: Value = serde_json::from_slice(&original).unwrap();
        ledger[field] = value;
        fs::write(&path, serde_json::to_vec(&ledger).unwrap()).unwrap();
        assert!(matches!(work.sample(), Err(Unknown::Invalid(_))));
    }

    fs::write(&path, original).unwrap();
    let record_path = volume.directory().join("volume.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&record_path).unwrap()).unwrap();
    record["filesystem_id"] = json!("different");
    fs::write(record_path, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(matches!(
        Volume::open_path(&volume.0.root, &profile()),
        Err(Unknown::Invalid(_))
    ));
}

#[test]
fn capacity_file_binding_refuses_live_charges_and_rebinds_only_when_drained() {
    let (dir, a, aw) = fixture();
    let mut document = input();
    document["budget_bytes"] = json!(1001);
    let file = CapacityFile::parse(&serde_json::to_vec(&document).unwrap()).unwrap();
    let b = Volume::open_path(dir.path(), &file).unwrap();
    assert_eq!(a.read_ledger().unwrap().file_sha256, profile().file_sha256);
    let bw = b.work(&"b".repeat(32), "restore");
    let mut bs = bw.sample().unwrap();
    let charge = aw.reserve_atomic(&aw.sample().unwrap(), &peak()).unwrap();
    bs.revision += 1;
    bs.reserved = 100;
    bs.reserved_inodes = 2;
    let path = a.directory().join("ledger.json");
    let before = fs::read(&path).unwrap();
    assert_eq!(bw.sample(), Err(Unknown::Invalid("capacity file mismatch")));
    assert_eq!(
        bw.reserve_atomic(&bs, &peak()),
        Err(Unknown::Invalid("capacity file mismatch"))
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    a.release(&charge.id, 100, 2).unwrap();
    let stale = aw.sample().unwrap();
    let charge = bw.reserve_atomic(&bw.sample().unwrap(), &peak()).unwrap();
    let ledger: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(ledger["file_sha256"], file.file_sha256);
    assert_eq!(aw.sample(), Err(Unknown::Invalid("capacity file mismatch")));
    assert_eq!(a.outstanding(&charge.id).unwrap(), peak());
    a.release(&charge.id, 100, 2).unwrap();
    assert_eq!(aw.reserve_atomic(&stale, &peak()), Err(Unknown::Changed));
}

#[test]
fn drained_ledger_rebind_invalidates_an_older_sample() {
    let (dir, a, aw) = fixture();
    let stale = aw.sample().unwrap();
    let mut document = input();
    document["budget_bytes"] = json!(1001);
    let file = CapacityFile::parse(&serde_json::to_vec(&document).unwrap()).unwrap();
    let b = Volume::open_path(dir.path(), &file).unwrap();
    let bw = b.work(&"b".repeat(32), "restore");
    bw.reserve_atomic(&bw.sample().unwrap(), &peak()).unwrap();
    assert_eq!(aw.reserve_atomic(&stale, &peak()), Err(Unknown::Changed));
    assert_eq!(a.id(), b.id());
}

#[test]
fn full_release_compacts_but_partial_release_keeps_the_charge() {
    let (_dir, volume, work) = fixture();
    let charge = work
        .reserve_atomic(&work.sample().unwrap(), &peak())
        .unwrap();
    volume.release(&charge.id, 100, 0).unwrap();
    assert_eq!(volume.read_ledger().unwrap().reservations.len(), 1);
    let revision = volume.read_ledger().unwrap().revision;
    volume.release(&charge.id, 0, 2).unwrap();
    let ledger = volume.read_ledger().unwrap();
    assert!(ledger.reservations.is_empty());
    assert_eq!(ledger.revision, revision + 1);
    assert!(matches!(
        volume.outstanding(&charge.id),
        Err(Unknown::Missing(_))
    ));
    assert!(matches!(
        volume.release(&charge.id, 1, 0),
        Err(Unknown::Missing(_))
    ));
}

#[test]
fn ledger_and_volume_reads_are_bounded_at_the_exact_limit() {
    let (_dir, volume, _work) = fixture();
    for (name, limit) in [
        ("ledger.json", MAX_LEDGER_BYTES),
        ("volume.json", MAX_VOLUME_BYTES),
    ] {
        let path = volume.directory().join(name);
        let original = fs::read(&path).unwrap();
        let mut bytes = original.clone();
        bytes.resize(limit as usize, b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(Volume::open_path(&volume.0.root, &profile()).is_ok());
        bytes.push(b' ');
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(
            Volume::open_path(&volume.0.root, &profile()),
            Err(Unknown::Invalid(_))
        ));
        fs::write(&path, original).unwrap();
    }
}

/// S3's review of C1'' (ruling 6): a ledger write over `MAX_LEDGER_BYTES` is
/// a full ledger, `Invalid("capacity ledger full")` (503), never `Capacity`
/// (507): growing the volume would not clear it.
#[test]
fn oversized_ledger_write_is_refused_before_any_file_is_written() {
    let (_dir, volume, work) = fixture();
    work.reserve_atomic(&work.sample().unwrap(), &peak())
        .unwrap();
    let mut ledger = volume.read_ledger().unwrap();
    let template = ledger.reservations[0].clone();
    ledger.reservations = (0..6000)
        .map(|i| Charge {
            id: format!("{i:032x}"),
            ..template.clone()
        })
        .collect();
    assert!(serde_json::to_vec(&ledger).unwrap().len() as u64 > MAX_LEDGER_BYTES);
    let path = volume.directory().join("ledger.json");
    let before = fs::read(&path).unwrap();
    let entries = fs::read_dir(volume.directory()).unwrap().count();
    assert_eq!(
        volume.write_ledger(&ledger),
        Err(Unknown::Invalid("capacity ledger full"))
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read_dir(volume.directory()).unwrap().count(), entries);
}

#[test]
fn a_new_volume_at_the_same_path_has_a_new_random_id() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    fs::create_dir(&root).unwrap();
    let old = Volume::open_path(&root, &profile()).unwrap();
    fs::remove_dir_all(&root).unwrap();
    fs::create_dir(&root).unwrap();
    let new = Volume::open_path(&root, &profile()).unwrap();
    assert_ne!(old.id(), new.id());
    #[cfg(target_os = "linux")]
    assert!(matches!(
        old.work(&"a".repeat(32), "restore").sample(),
        Err(Unknown::Invalid(_))
    ));
}

#[test]
fn empty_release_changes_nothing() {
    let (_dir, volume, work) = fixture();
    let charge = work
        .reserve_atomic(&work.sample().unwrap(), &peak())
        .unwrap();
    let path = volume.directory().join("ledger.json");
    let before = fs::read(&path).unwrap();
    assert_eq!(
        volume.release(&charge.id, 0, 0),
        Err(Unknown::Invalid("empty release"))
    );
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn ledger_sum_overflow_is_invalid_not_capacity() {
    for inodes in [false, true] {
        let (_dir, volume, work) = fixture();
        work.reserve_atomic(&work.sample().unwrap(), &peak())
            .unwrap();
        let path = volume.directory().join("ledger.json");
        let mut ledger: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let mut second = ledger["reservations"][0].clone();
        second["id"] = json!("f".repeat(32));
        ledger["reservations"].as_array_mut().unwrap().push(second);
        let (amount, peak) = if inodes {
            ("inodes", "peak_inodes")
        } else {
            ("bytes", "peak_bytes")
        };
        ledger["reservations"][0][amount] = json!(u64::MAX);
        ledger["reservations"][0][peak] = json!(u64::MAX);
        fs::write(&path, serde_json::to_vec(&ledger).unwrap()).unwrap();
        assert_eq!(work.sample(), Err(Unknown::Invalid("capacity ledger")));
    }
}

#[test]
fn injections_use_canonical_roots_and_latest_values() {
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join(".");
    let canonical = fs::canonicalize(dir.path()).unwrap();
    inject_measurement(
        &alias,
        Some(Measured {
            used: 7,
            available_bytes: 8,
            available_inodes: 9,
        }),
    );
    assert_eq!(measure(&canonical).unwrap().used, 7);
    assert_eq!(measure(&canonical).unwrap().used_inodes, None);
    inject_measurement(&canonical, None);
    assert!(matches!(measure(&alias), Err(Unknown::Unreadable(_))));
    inject_filesystem(&alias, Some("ext4"));
    assert_eq!(filesystem(&canonical), Ok("ext4".into()));
    inject_filesystem(&canonical, Some("xfs"));
    assert_eq!(filesystem(&alias), Ok("xfs".into()));
    inject_walk_cap(&alias, Some(2));
    inject_walk_cap(&canonical, Some(3));
    assert_eq!(WALK_CAPS.lock().unwrap().get(&canonical), Some(&3));
    inject_walk_cap(&alias, None);
    assert!(!WALK_CAPS.lock().unwrap().contains_key(&canonical));
}

#[cfg(target_os = "linux")]
#[test]
fn native_walk_errors_are_never_counted_as_zero() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("one"), b"x").unwrap();
    fs::write(dir.path().join("two"), b"x").unwrap();
    inject_walk_cap(dir.path(), Some(2));
    assert!(matches!(measure(dir.path()), Err(Unknown::Unreadable(_))));
    inject_walk_cap(dir.path(), None);
    assert!(measure(dir.path()).is_ok());
}

#[cfg(target_os = "linux")]
#[test]
fn replaced_lock_file_refuses_after_locking() {
    let (_dir, volume, _work) = fixture();
    let path = volume.directory().join("ledger.lock");
    let file = regular(&path, true).unwrap();
    lock(&file, true).unwrap();
    fs::rename(&path, volume.directory().join("old.lock")).unwrap();
    private_file(&path).unwrap();
    assert_eq!(
        check_lock_path(&file, &path),
        Err(Unknown::Invalid("capacity lock replaced"))
    );
}

/// The threads that have found a ledger lock held ([`lock`]'s test seam).
static LOCK_WAITERS: std::sync::Mutex<Vec<std::thread::ThreadId>> =
    std::sync::Mutex::new(Vec::new());

/// Called by [`lock`] while this thread waits for a held lock.
pub(super) fn waiting_for_lock() {
    let id = std::thread::current().id();
    let mut waiters = LOCK_WAITERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !waiters.contains(&id) {
        waiters.push(id);
    }
}

/// C1'' review (LR6b): `locked` checks the root's identity again once it
/// holds the lock. A reserve that passed the first check and is waiting for
/// the lock when the root path is made to name another directory (one that
/// holds the same capacity directory, lock file and ledger, so the lock's own
/// inode check passes) refuses `Invalid("volume identity")` and writes
/// nothing.
#[cfg(target_os = "linux")]
#[test]
fn a_root_replaced_while_a_reserve_waits_for_the_lock_is_refused_after_locking() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    let volume = Volume::open_path(&root, &profile()).unwrap();
    inject_measurement(
        &root,
        Some(Measured {
            used: 100,
            available_bytes: 1000,
            available_inodes: 100,
        }),
    );
    let work = volume.work(&"a".repeat(32), "restore");
    let sample = work.sample().unwrap();
    let ledger = volume.directory().join("ledger.json");
    let before = fs::read(&ledger).unwrap();
    let holder = regular(&volume.directory().join("ledger.lock"), true).unwrap();
    lock(&holder, true).unwrap();
    let contender = std::thread::spawn(move || work.reserve_atomic(&sample, &peak()));
    let id = contender.thread().id();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !LOCK_WAITERS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&id)
    {
        assert!(
            Instant::now() < deadline,
            "the reserve never waited for the lock"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let replacement = dir.path().join("replacement");
    fs::create_dir(&replacement).unwrap();
    fs::rename(root.join(CAPACITY_DIR), replacement.join(CAPACITY_DIR)).unwrap();
    fs::rename(&root, dir.path().join("replaced")).unwrap();
    fs::rename(&replacement, &root).unwrap();
    drop(holder);
    assert_eq!(
        contender.join().unwrap(),
        Err(Unknown::Invalid("volume identity"))
    );
    assert_eq!(fs::read(&ledger).unwrap(), before);
}
