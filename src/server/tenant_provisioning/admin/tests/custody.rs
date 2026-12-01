use super::*;
use crate::server::tenant_provisioning::{archive_target::tests::linked, seed_tests};

fn request(key: &str) -> Submission {
    let mut value = create_request(key, "encrypted");
    let reference = aca::seed_key_reference(&Operations::operation_id(CLI_ACTOR, key)).unwrap();
    let mut profile: Value = serde_json::from_str(PROFILE).unwrap();
    profile["seed_configuration"] = json!({
        "dimensions": 3, "encryption": {"mode": "secret_reference", "secretRef": reference},
    });
    seed_tests::create::launch(&mut profile);
    let profile = profile.to_string();
    let init = r#"{"mode":"empty"}"#;
    value["contents"] = json!([profile, init]);
    value["request"]["writer_profile"] = json!(sha(&profile));
    value["request"]["initialization"] = json!(sha(init));
    value["request"]["secret_versions"] = json!([reference]);
    let mut target = linked(1);
    target.deployment_id = Some(key.into());
    value["request"]["archive_target"] = serde_json::to_value(target).unwrap();
    serde_json::from_value(value).unwrap()
}

fn submit(d: &Deployments, key: &str) -> Result<Accepted, ApiError> {
    accept(d, CLI_ACTOR, Kind::Create, None, request(key), NOW)
}

#[test]
fn encrypted_create_without_local_custody_refuses_before_writing() {
    let memory = Arc::new(Memory::default());
    let d = Deployments::new(memory.clone(), CONTROL, PREFIX);
    assert_eq!(
        submit(&d, "contoso").unwrap_err().code,
        "seed_key_custody_unproven"
    );
    assert!(memory.names().is_empty());
}

#[test]
fn conflicting_encrypted_retry_preserves_plain_create_without_needing_custody() {
    let memory = Arc::new(Memory::default());
    let d = Deployments::new(memory.clone(), CONTROL, PREFIX);
    let plain = || serde_json::from_value(create_request("contoso", "original")).unwrap();
    let accepted = accept(&d, CLI_ACTOR, Kind::Create, None, plain(), NOW).unwrap();
    let before = memory.names();
    assert_eq!(
        submit(&d, "contoso").unwrap_err().code,
        "operation_request_conflict"
    );
    let retried = accept(&d, CLI_ACTOR, Kind::Create, None, plain(), NOW).unwrap();
    assert_eq!(retried.intent, accepted.intent);
    assert!(retried.duplicate);
    assert_eq!(memory.names(), before);
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::server::gateway_mode::CONTROL_STATE_LOCK;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn open(memory: &Arc<Memory>, path: &Path) -> Deployments {
        // Unit fixtures can be on a CI container's overlay. Model only the
        // filesystem type; locking, inode, mode, bytes and sync are real.
        crate::server::cloud_recovery::clear_simulated_file_system();
        if crate::server::cloud_recovery::opened_filesystem(path, &fs::File::open(path).unwrap())
            .unwrap()
            == libc::OVERLAYFS_SUPER_MAGIC as u32
        {
            let root = path.to_owned();
            crate::server::cloud_recovery::simulate_file_system(move |p| {
                (p == root).then_some(Ok(libc::EXT4_SUPER_MAGIC as u32))
            });
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(path.join(CONTROL_STATE_LOCK))
            .unwrap();
        lock.try_lock().unwrap();
        Deployments {
            locked_admin: Some((path.into(), lock)),
            ..Deployments::new(memory.clone(), CONTROL, PREFIX)
        }
    }

    fn view(d: &Deployments, deployment: &str) -> Result<Value, ApiError> {
        archive_target::writer_secret_with_custody(&d.ops, deployment, || d.custody())
    }

    fn key_path(root: &Path, key: &str) -> PathBuf {
        root.join(format!(
            "tenant-seed-{}.key",
            Operations::operation_id(CLI_ACTOR, key)
        ))
    }

    #[test]
    fn restart_reuses_the_original_for_the_exact_writer_and_never_exports_it() {
        use seed::SeedKeySource;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        memory.fault(Op::Put, "seed-key-custody.json", Fault::After, 0, 1);
        let accepted = submit(&d, "contoso").unwrap();
        let id = accepted.intent.operation_id;
        let bytes = fs::read(key_path(dir.path(), "contoso")).unwrap();
        let encoded = hex(&bytes[32..]);
        let before = view(&d, "contoso").unwrap();
        let projection = &before["writer_key"];
        assert_eq!(
            projection["writer_resource"],
            serde_json::from_str::<Value>(PROFILE).unwrap()["resources"][0]["id"]
        );
        assert_eq!(projection["projected_sha256"], sha(&encoded));
        assert_eq!(
            projection["reference"],
            aca::seed_key_reference(&id).unwrap()
        );
        assert!(!before.to_string().contains(&encoded));
        for name in memory.names() {
            let stored = memory.raw(&name).unwrap();
            assert!(!stored.windows(32).any(|s| s == &bytes[32..]));
            assert!(!String::from_utf8_lossy(&stored).contains(&encoded));
        }
        drop(d);
        let d = open(&memory, dir.path());
        assert!(submit(&d, "contoso").unwrap().duplicate);
        assert_eq!(view(&d, "contoso").unwrap(), before);
        let loaded = d.ops.load(&id).unwrap();
        let original = d
            .custody()
            .unwrap()
            .original(
                &d.ops,
                &loaded,
                &aca::Profile::resolve(&loaded).unwrap(),
                None,
            )
            .unwrap();
        assert!(
            original
                .resolve(projection["reference"].as_str().unwrap())
                .unwrap()
                .is_some()
        );
        assert_eq!(
            original.resolve("another-key").unwrap_err().code,
            "seed_key_custody_unproven"
        );
    }

    #[test]
    fn ambiguous_intent_never_mints_an_original_on_readback_or_retry() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        memory.fault(Op::Put, "intent.json", Fault::After, 0, 1);
        for _ in 0..2 {
            assert_eq!(
                submit(&d, "contoso").unwrap_err().code,
                "seed_key_custody_unproven"
            );
            assert!(!key_path(dir.path(), "contoso").exists());
        }
        assert!(
            memory
                .names()
                .iter()
                .any(|name| name.ends_with("/intent.json"))
        );
        assert!(
            !memory
                .names()
                .iter()
                .any(|name| name.ends_with("/seed-key-custody.json"))
        );
    }

    #[test]
    fn missing_tampered_foreign_or_nonprivate_original_is_never_replaced() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let id = submit(&d, "contoso").unwrap().intent.operation_id;
        submit(&d, "fabrikam").unwrap();
        let p = key_path(dir.path(), "contoso");
        let bytes = fs::read(&p).unwrap();
        let record = d.ops.name(&id, "seed-key-custody.json");
        let commitment = memory.raw(&record).unwrap();
        let refused = || {
            assert_eq!(
                submit(&d, "contoso").unwrap_err().code,
                "seed_key_custody_unproven"
            );
            assert_eq!(
                view(&d, "contoso").unwrap_err().code,
                "seed_key_custody_unproven"
            );
        };
        memory.remove(&record);
        refused();
        assert!(memory.raw(&record).is_none());
        memory.set_raw(&record, b"{}");
        refused();
        memory.set_raw(&record, &commitment);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        refused();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let mut tampered = bytes;
        tampered[40] ^= 1;
        fs::write(&p, &tampered).unwrap();
        refused();
        assert_eq!(fs::read(&p).unwrap(), tampered);
        fs::copy(key_path(dir.path(), "fabrikam"), &p).unwrap();
        refused();
        fs::remove_file(&p).unwrap();
        refused();
        assert!(!p.exists());
        assert_eq!(memory.raw(&record).unwrap(), commitment);
    }

    #[test]
    fn shared_or_unknown_filesystem_refuses_before_writing_an_intent_or_key() {
        use crate::server::cloud_recovery::{SMB2_SUPER_MAGIC, simulate_file_system};
        let memory = Arc::new(Memory::default());
        let dir = seed_tests::private_dir();
        let d = open(&memory, dir.path());
        for magic in [SMB2_SUPER_MAGIC, 0] {
            simulate_file_system(move |_| Some(Ok(magic)));
            assert_eq!(
                submit(&d, "contoso").unwrap_err().code,
                "seed_key_custody_unproven"
            );
            assert!(!key_path(dir.path(), "contoso").exists());
            assert!(memory.names().is_empty());
        }
    }

    #[test]
    fn foreign_lock_or_shared_directory_refuses_even_an_initial_create() {
        let memory = Arc::new(Memory::default());
        let dir = seed_tests::private_dir();
        let mut d = open(&memory, dir.path());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            submit(&d, "contoso").unwrap_err().code,
            "seed_key_custody_unproven"
        );
        let other = seed_tests::private_dir();
        fs::File::create(other.path().join(CONTROL_STATE_LOCK)).unwrap();
        d.locked_admin.as_mut().unwrap().0 = other.path().into();
        assert_eq!(
            submit(&d, "contoso").unwrap_err().code,
            "seed_key_custody_unproven"
        );
        assert!(memory.names().is_empty());
    }
}
