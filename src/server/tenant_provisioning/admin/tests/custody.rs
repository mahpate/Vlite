use super::*;
use crate::server::tenant_provisioning::{archive_target::tests::linked, seed_tests};

fn request(key: &str) -> Submission {
    request_with(key, |_| {})
}

/// The writer's environment storage every seedable create here configures.
const STORAGE: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/vlite-env/storages/tenant-a-data";

fn request_with(key: &str, edit: impl FnOnce(&mut Value)) -> Submission {
    serde_json::from_value(request_for(CLI_ACTOR, key, edit)).unwrap()
}

fn request_for(actor: &str, key: &str, edit: impl FnOnce(&mut Value)) -> Value {
    let mut value = create_request(key, "encrypted");
    let reference = aca::seed_key_reference(&Operations::operation_id(actor, key)).unwrap();
    let mut profile: Value = serde_json::from_str(PROFILE).unwrap();
    profile["seed_configuration"] = json!({
        "dimensions": 3, "encryption": {"mode": "secret_reference", "secretRef": reference},
    });
    seed_tests::create::launch(&mut profile);
    profile["resources"].as_array_mut().unwrap().push(json!({
        "id": STORAGE, "ownership": "verified", "body": {"properties": {
            "azureFile": {"accountName": "account", "shareName": "tenant-data", "accessMode": "ReadWrite"}
        }}
    }));
    edit(&mut profile);
    if profile["resources"][0]["body"]["properties"]["template"]
        .get("initContainers")
        .is_some()
    {
        profile["resources"][0]["body"]["identity"] = json!({
            "type":"UserAssigned",
            "userAssignedIdentities": { (&linked(1).writer_identities[0].resource_id): {} }
        });
    }
    let resources: Vec<Value> = profile["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| resource["id"].clone())
        .collect();
    let profile = profile.to_string();
    let init = r#"{"mode":"empty"}"#;
    value["contents"] = json!([profile, init]);
    value["request"]["writer_profile"] = json!(sha(&profile));
    value["request"]["initialization"] = json!(sha(init));
    value["request"]["resources"] = json!(resources);
    value["request"]["secret_versions"] = json!([reference]);
    let mut target = linked(1);
    target.deployment_id = Some(key.into());
    // A linked generated installer stays in its own deployment namespace.
    let namespace = format!("tenants/{key}/");
    target.prefix.clone_from(&namespace);
    if let Some(projection) = target.control_projection.as_mut() {
        projection.prefix = namespace;
    }
    value["request"]["archive_target"] = serde_json::to_value(target).unwrap();
    value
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

    fn model_overlay(path: &Path) {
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
    }

    fn open(memory: &Arc<Memory>, path: &Path) -> Deployments {
        lock_admin(Deployments::new(memory.clone(), CONTROL, PREFIX), path)
    }

    fn dedicated_config(
        root: &Path,
        slots: Value,
        overrides: Value,
    ) -> Result<TenantDeploymentsConfig, String> {
        let (config, mut file) = runtime_files(root);
        file["auto_seed_installer"] = json!(true);
        file["watch_writer_publications"] = json!(true);
        file["watch_writer_pending"] = json!(true);
        file["ready"] = json!("successor");
        file["dedicated_aca_profiles"] = slots;
        file.as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        fs::write(&config, file.to_string()).unwrap();
        TenantDeploymentsConfig::read(&config)
    }

    fn lock_admin(deployments: Deployments, path: &Path) -> Deployments {
        model_overlay(path);
        let public = path.join("tenant-gateway-public.json");
        if !public.exists() {
            use crate::server::principal_envelope::tests::{public_bundle, signer};
            fs::write(&public, public_bundle(&[&signer("gateway", 8)], 1)).unwrap();
            fs::set_permissions(public, fs::Permissions::from_mode(0o600)).unwrap();
        }
        let lock = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(path.join(CONTROL_STATE_LOCK))
            .unwrap();
        let lock = ControlStateLock::acquire(lock).unwrap();
        Deployments {
            locked_admin: Some((path.into(), lock)),
            ..deployments
        }
    }

    /// [`submit`] as `submit` runs it: against published control state,
    /// reserving the new tenant unrouted.
    fn reserved(d: &Deployments, key: &str) -> Accepted {
        reserved_with(d, key, |_| {})
    }

    /// [`reserved`] of [`request_with`]'s `edit`ed profile.
    fn reserved_with(d: &Deployments, key: &str, edit: impl FnOnce(&mut Value)) -> Accepted {
        if d.objects.read().is_err() {
            let empty = tempfile::tempdir().unwrap();
            let credentials = credentials::Store::load(empty.path()).unwrap();
            let store = tenants::Store::load(empty.path()).unwrap();
            d.objects
                .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
                .unwrap();
        }
        let accepted = accept(
            d,
            CLI_ACTOR,
            Kind::Create,
            None,
            request_with(key, edit),
            NOW,
        )
        .unwrap();
        let tenant = tenants::Tenant::for_test(&accepted.intent.tenant_id, None);
        reserve_for(d, &accepted.intent, Some(&tenant), NOW).unwrap();
        accepted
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

    /// The automatic validator signer is created once in the locked private
    /// admin directory, committed by its public key, and reread unchanged;
    /// a lost, tampered, foreign or recommitted key refuses and is never
    /// regenerated under the recorded identity.
    #[test]
    fn automatic_validator_signer_is_created_once_and_never_replaced() {
        use crate::server::principal_envelope::{
            Verifier,
            tests::{TENANT, claims, policy},
        };
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let custody = d.custody().unwrap();
        let code = |tenant: &str| custody.validator(&d.ops, tenant).err().unwrap().code;
        for bad in ["", "ABCDEF0123456789abcdef0123456789", "0123456789abcdef"] {
            assert_eq!(code(bad), "validator_signer_custody_unproven");
        }
        assert!(memory.names().is_empty());

        let first = custody.validator(&d.ops, TENANT).unwrap();
        let kid = format!("validator-{TENANT}");
        assert_eq!(first.public["kid"], kid);
        assert_eq!(first.signer.signer.metadata().active_kid, kid);
        assert_eq!(first.signer.lifetime_ms, 60_000);
        let p = dir.path().join(format!("tenant-validator-{TENANT}.key"));
        let bytes = fs::read(&p).unwrap();
        assert_eq!(bytes.len(), 64);
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let names = memory.names();
        assert_eq!(names.len(), 1, "{names:?}");
        let record = names[0].clone();
        assert!(record.ends_with(&format!("/validators/{TENANT}.json")));
        let committed = memory.raw(&record).unwrap();
        let committed_json: Value = serde_json::from_slice(&committed).unwrap();
        assert_eq!(committed_json["public_key"], first.public["public_key"]);
        assert!(!committed.windows(32).any(|s| s == &bytes[32..]));

        // The exposed public entry verifies what the signer signs.
        let bundle = serde_json::to_vec(&json!({
            "schema_version": 1, "delivery_generation": 1, "keys": [first.public],
        }))
        .unwrap();
        let verifier = Verifier::from_bundle(&bundle, policy(Some(TENANT))).unwrap();
        let token = first.signer.signer.sign(&claims(1, 1_000, 2_000)).unwrap();
        verifier.verify(&token, 1_500).unwrap();

        // Reread, including across a restart, is the same key and record.
        let again = custody.validator(&d.ops, TENANT).unwrap();
        assert_eq!(again.public, first.public);
        drop(custody);
        drop(d);
        let d = open(&memory, dir.path());
        let custody = d.custody().unwrap();
        assert_eq!(
            custody.validator(&d.ops, TENANT).unwrap().public,
            first.public
        );
        // A crash after the key but before its record completes the record.
        memory.remove(&record);
        assert_eq!(
            custody.validator(&d.ops, TENANT).unwrap().public,
            first.public
        );
        assert_eq!(memory.raw(&record).unwrap(), committed);

        let refused = || {
            assert_eq!(
                custody.validator(&d.ops, TENANT).err().unwrap().code,
                "validator_signer_custody_unproven"
            );
        };
        // A foreign commitment refuses.
        let mut foreign = committed_json.clone();
        foreign["public_key"] = json!("A".repeat(43));
        memory.set_raw(&record, &serde_json::to_vec(&foreign).unwrap());
        refused();
        memory.set_raw(&record, &committed);
        // Non-private, tampered, truncated or another tenant's key refuses.
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        refused();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let mut tampered = bytes.clone();
        tampered[3] ^= 1;
        fs::write(&p, &tampered).unwrap();
        refused();
        fs::write(&p, &bytes[..63]).unwrap();
        refused();
        let other = "fedcba9876543210fedcba9876543210";
        custody.validator(&d.ops, other).unwrap();
        fs::copy(dir.path().join(format!("tenant-validator-{other}.key")), &p).unwrap();
        refused();
        // A lost key is never regenerated under its recorded identity.
        fs::remove_file(&p).unwrap();
        refused();
        assert!(!p.exists());
        assert_eq!(memory.raw(&record).unwrap(), committed);
        fs::write(&p, &bytes).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            custody.validator(&d.ops, TENANT).unwrap().public,
            first.public
        );
    }

    /// The per-tenant reader token is minted once, committed only by its
    /// SHA-256, reread across a restart and never regenerated when lost,
    /// tampered or non-private.
    #[test]
    fn automatic_reader_token_is_created_once_and_never_replaced() {
        use crate::server::principal_envelope::tests::TENANT;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let custody = d.custody().unwrap();
        for bad in ["", "ABCDEF0123456789abcdef0123456789", "0123456789abcdef"] {
            assert_eq!(
                custody.reader_token(&d.ops, bad).err().unwrap().code,
                "reader_token_custody_unproven"
            );
        }
        assert!(memory.names().is_empty());

        let first = custody.reader_token(&d.ops, TENANT).unwrap();
        let value = first.expose().to_owned();
        assert_eq!(value.len(), 64);
        assert!(
            value
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let p = dir.path().join(format!("tenant-reader-token-{TENANT}.key"));
        let bytes = fs::read(&p).unwrap();
        assert_eq!(bytes.len(), 64);
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let names = memory.names();
        assert_eq!(names.len(), 1, "{names:?}");
        let record = names[0].clone();
        assert!(record.ends_with(&format!("/reader-tokens/{TENANT}.json")));
        let committed = memory.raw(&record).unwrap();
        let committed_json: Value = serde_json::from_slice(&committed).unwrap();
        assert_eq!(
            committed_json["token_sha256"],
            crate::server::tenant_provisioning::sha256_hex(value.as_bytes())
        );
        assert!(!String::from_utf8_lossy(&committed).contains(&value));

        drop(first);
        drop(custody);
        drop(d);
        let d = open(&memory, dir.path());
        let custody = d.custody().unwrap();
        assert_eq!(
            custody.reader_token(&d.ops, TENANT).unwrap().expose(),
            value
        );
        // A crash after the token but before its record completes the record.
        memory.remove(&record);
        assert_eq!(
            custody.reader_token(&d.ops, TENANT).unwrap().expose(),
            value
        );
        assert_eq!(memory.raw(&record).unwrap(), committed);

        let refused = || {
            assert_eq!(
                custody.reader_token(&d.ops, TENANT).err().unwrap().code,
                "reader_token_custody_unproven"
            );
        };
        let mut foreign = committed_json.clone();
        foreign["token_sha256"] = json!("0".repeat(64));
        memory.set_raw(&record, &serde_json::to_vec(&foreign).unwrap());
        refused();
        memory.set_raw(&record, &committed);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        refused();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        let mut tampered = bytes.clone();
        tampered[3] ^= 1;
        fs::write(&p, &tampered).unwrap();
        refused();
        let other = "fedcba9876543210fedcba9876543210";
        custody.reader_token(&d.ops, other).unwrap();
        fs::copy(
            dir.path().join(format!("tenant-reader-token-{other}.key")),
            &p,
        )
        .unwrap();
        refused();
        fs::remove_file(&p).unwrap();
        refused();
        assert!(!p.exists());
        assert_eq!(memory.raw(&record).unwrap(), committed);
        fs::write(&p, &bytes).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            custody.reader_token(&d.ops, TENANT).unwrap().expose(),
            value
        );
    }
    /// Without a declared, live-proven isolation boundary under the locked
    /// admin directory, `deliver-writer-key` refuses before any intent,
    /// token or request; so does a create not held by the claim that seeded
    /// it, and an unlinked deployment or an unlocked control plane.
    #[test]
    fn deliver_writer_key_refuses_outside_a_proven_isolation_boundary() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        submit(&d, "contoso").unwrap();
        let names = memory.names();
        let key = fs::read(key_path(dir.path(), "contoso")).unwrap();
        let code = |d: &Deployments, deployment: &str| {
            deliver_writer_key(d, None, CLI_ACTOR, deployment, None, None, None)
                .unwrap_err()
                .code
        };
        assert_eq!(code(&d, "contoso"), "seed_install_unauthorized");
        assert_eq!(code(&d, "fabrikam"), "deployment_link_unbound");
        let unlocked = Deployments::new(memory.clone(), CONTROL, PREFIX);
        assert_eq!(code(&unlocked, "contoso"), "operation_request_invalid");
        assert_eq!(memory.names(), names);
        assert_eq!(fs::read(key_path(dir.path(), "contoso")).unwrap(), key);
    }

    /// `seed-writer` seeds the linked create with its retained original in
    /// the admin directory's private staging and publishes it for exactly
    /// its configured writer; a replay changes nothing. It never exports
    /// the key and leaves installation and activation refused.
    #[test]
    fn seed_writer_publishes_the_linked_create_once_for_its_configured_writer() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let id = reserved(&d, "contoso").intent.operation_id;
        let out = seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let seeded = &out["writer_seed"];
        let manifest = seed::published(&d.ops, d.handoff().unwrap(), &id).unwrap();
        assert_eq!(seeded["operation_id"], json!(id));
        assert_eq!(
            seeded["seed_digest"],
            json!(manifest.receipt.database_digest)
        );
        assert_eq!(seeded["seed_lineage"], json!(manifest.receipt.lineage));
        assert_eq!(
            seeded["destination_digest"],
            json!(manifest.destination_digest)
        );
        assert!(seeded["install"].as_str().unwrap().starts_with("refused"));
        assert!(
            seeded["activation"]
                .as_str()
                .unwrap()
                .starts_with("refused")
        );
        assert_eq!(
            fs::metadata(dir.path().join("tenant-seeds"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        let key = fs::read(key_path(dir.path(), "contoso")).unwrap();
        for name in memory.names() {
            let stored = memory.raw(&name).unwrap();
            assert!(!stored.windows(32).any(|s| s == &key[32..]));
            assert!(!String::from_utf8_lossy(&stored).contains(&hex(&key[32..])));
        }
        let names = memory.names();
        let snapshot: Vec<_> = names.iter().map(|n| memory.raw(n)).collect();
        drop(d);
        let d = open(&memory, dir.path());
        assert_eq!(
            seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap(),
            out
        );
        assert_eq!(memory.names(), names);
        let again: Vec<_> = names.iter().map(|n| memory.raw(n)).collect();
        assert_eq!(again, snapshot);
    }

    #[test]
    fn offline_encrypted_bootstrap_uses_the_reopened_create_and_its_original_handoff() {
        use crate::server::{
            authority::AuthorityStore,
            cloud_backup::{Sets, fake::policy_capture},
        };
        use seed::bootstrap::{Publish, publish_encrypted};

        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let id = reserved(&d, "contoso").intent.operation_id;
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let handoff = seed::published(&d.ops, d.handoff().unwrap(), &id).unwrap();
        let control = memory.raw(CONTROL).unwrap();
        let original_bytes = fs::read(key_path(dir.path(), "contoso")).unwrap();
        drop(d);

        // Exercise a separate archive, not the installed writer's live authority.
        let meta = Arc::new(Memory::default());
        let data = Arc::new(Memory::default());
        let sets = Sets::new(meta, data.clone(), false, "isolated/".into());
        let (store, prefix) = sets.coordination();
        let authority = AuthorityStore::new(store, prefix);
        let d = open(&memory, dir.path());
        let loaded = d.ops.load(&id).unwrap();
        let custody = d.custody().unwrap();
        let original = custody
            .original(
                &d.ops,
                &loaded,
                &aca::Profile::resolve(&loaded).unwrap(),
                None,
            )
            .unwrap();
        let input = Publish {
            authority: &authority,
            sets: &sets,
            guards: &crate::server::tenant_provisioning::guard::Guards::of(&authority),
            policy: &policy_capture(),
            installation: &seed::install::installation_id(&loaded.intent),
            scope: &loaded.intent.tenant_id,
            staging: &custody.seeds().unwrap(),
            seed_id: &id,
            config: &seed::SeedConfig::from_loaded(&loaded).unwrap(),
        };
        let receipt = publish_encrypted(&input, &handoff.receipt, &original).unwrap();
        assert_eq!(receipt.head.chain_sha256, handoff.receipt.database_digest);
        let name = format!(
            "isolated/sets/{}/objects/{}",
            receipt.head.set_id, receipt.head.chain_sha256
        );
        assert_eq!(
            data.raw(&name).unwrap(),
            fs::read(input.staging.join(format!("{id}.vlite"))).unwrap()
        );
        assert_eq!(
            publish_encrypted(&input, &handoff.receipt, &original).unwrap(),
            receipt
        );
        assert_eq!(memory.raw(CONTROL).unwrap(), control);
        assert_eq!(
            seed::published(&d.ops, d.handoff().unwrap(), &id).unwrap(),
            handoff
        );
        assert_eq!(
            fs::read(key_path(dir.path(), "contoso")).unwrap(),
            original_bytes
        );
    }

    /// Unlinked, unlocked, held by another attempt or without exactly one
    /// configured writer storage: nothing is seeded or published, and an
    /// unconfigured destination refuses before the operation is claimed.
    #[test]
    fn seed_writer_refuses_unbound_unlocked_foreign_or_unconfigured_creates() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let id = reserved(&d, "contoso").intent.operation_id;
        let names = memory.names();
        let code = |d: &Deployments, deployment: &str| {
            seed_writer(d, None, CLI_ACTOR, deployment, None)
                .unwrap_err()
                .code
        };
        assert_eq!(code(&d, "fabrikam"), "deployment_link_unbound");
        let unlocked = Deployments::new(memory.clone(), CONTROL, PREFIX);
        assert_eq!(code(&unlocked, "contoso"), "seed_key_custody_unproven");
        assert_eq!(memory.names(), names);
        d.ops.claim(&id, "worker-a", None).unwrap();
        assert_eq!(code(&d, "contoso"), "actuator_fence_unproven");
        assert!(!dir.path().join("tenant-seeds").exists());
        assert_eq!(
            seed::published(&d.ops, d.handoff().unwrap(), &id)
                .unwrap_err()
                .code,
            "seed_handoff_unpublished"
        );

        let other = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, other.path());
        let no_storage = request_with("contoso", |profile| {
            profile["resources"].as_array_mut().unwrap().pop();
        });
        let id = accept(&d, CLI_ACTOR, Kind::Create, None, no_storage, NOW)
            .unwrap()
            .intent
            .operation_id;
        assert_eq!(code(&d, "contoso"), "seed_destination_unconfigured");
        assert_eq!(d.ops.journal(&id).unwrap().attempt, None);
        assert!(!other.path().join("tenant-seeds").exists());
    }

    /// A dispatch-capable ARM port that only counts what reaches it.
    #[derive(Clone, Default)]
    struct Port(std::rc::Rc<std::cell::Cell<usize>>);

    impl Port {
        fn hit(&self) {
            self.0.set(self.0.get() + 1);
        }
    }

    impl aca::Arm for Port {
        fn dispatches_new_creates(&self) -> bool {
            true
        }
        fn dispatches_new_updates(&self) -> bool {
            true
        }
        fn dispatches_new_deletes(&self) -> bool {
            true
        }
        fn dispatches_new_stops(&self) -> bool {
            true
        }
        fn begin(&self, _: &aca::Call) -> Result<String, aca::ArmError> {
            self.hit();
            Err(aca::ArmError::Unknown)
        }
        fn poll(&self, _: &str) -> Result<aca::Poll, aca::ArmError> {
            self.hit();
            Err(aca::ArmError::Unknown)
        }
        fn read(&self, _: &str) -> Result<Option<aca::Observed>, aca::ArmError> {
            self.hit();
            Ok(None)
        }
    }

    /// EPIC-009 ITEM-022: the control worker can never provision an
    /// encrypted create (the driver refuses `seed_key_provenance_unproven`),
    /// so even with every offline proof, its bound archive target and a
    /// dispatch-capable adapter it refuses the same way before building
    /// that adapter or claiming. Nothing changes, so the create's own
    /// `seed-writer` claim stays free; earlier gates and a holder's fence
    /// still come first.
    #[test]
    fn the_worker_refuses_an_encrypted_create_before_its_claim() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let id = reserved(&d, "contoso").intent.operation_id;
        let journal = d.ops.journal(&id).unwrap();
        let names = memory.names();
        let stored = || names.iter().map(|n| memory.raw(n)).collect::<Vec<_>>();
        let before = stored();
        let (port, built) = (Port::default(), std::cell::Cell::new(0));
        let adapter = |_: Option<&str>, _: &BTreeMap<String, Value>| -> worker::Built {
            built.set(built.get() + 1);
            Ok(Box::new(port.clone()))
        };
        let full = worker::Proofs {
            qualification: Some(aca::Qualification::for_test()),
            quota: Some(aca::QuotaProof::for_test(aca::Demand {
                apps: 10,
                cores_milli: 10_000,
                memory_mib: 100_000,
            })),
            budget: Some(aca::BudgetApproval::for_test()),
            source: None,
        };
        let work = |proofs: &worker::Proofs, operation: Option<&str>, attempt: &str| {
            let done = worker::work(
                &d.objects, &d.ops, proofs, &adapter, operation, attempt, NOW,
            )
            .unwrap()
            .expect("an operation is selected");
            assert_eq!(done.intent.operation_id, id);
            (done.outcome, done.error.unwrap())
        };
        let (outcome, error) = work(&worker::Proofs::default(), None, "worker-0");
        assert_eq!(
            (outcome, error.code),
            (worker::Outcome::Blocked, "qualification_missing")
        );
        for attempt in ["worker-1", "worker-2"] {
            let (outcome, error) = work(&full, None, attempt);
            assert_eq!(d.ops.journal(&id).unwrap(), journal, "{}", error.message);
            assert_eq!(
                (outcome, error.code),
                (worker::Outcome::Blocked, "seed_key_provenance_unproven")
            );
            assert!(!error.message.contains("claimed"), "{}", error.message);
        }
        assert_eq!((built.get(), port.0.get()), (0, 0));
        assert_eq!(memory.names(), names);
        assert_eq!(stored(), before);
        // The create's own seed claim, then its fence, is still the first
        // thing any other attempt meets.
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let seeded = d.ops.journal(&id).unwrap();
        assert_eq!(seeded.attempt.as_deref(), Some("admin-seed"));
        assert!(
            worker::work(&d.objects, &d.ops, &full, &adapter, None, "worker-3", NOW)
                .unwrap()
                .is_none()
        );
        let (outcome, error) = work(&worker::Proofs::default(), Some(&id), "worker-3");
        assert_eq!(
            (outcome, error.code),
            (worker::Outcome::Blocked, "actuator_fence_unproven")
        );
        assert!(error.message.contains("admin-seed"), "{}", error.message);
        assert_eq!((built.get(), port.0.get()), (0, 0));
        assert_eq!(d.ops.journal(&id).unwrap(), seeded);
    }

    #[test]
    fn an_encrypted_create_waiting_for_custody_does_not_starve_a_plain_create() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let encrypted = reserved(&d, "contoso").intent;
        let key = (1..1000)
            .map(|n| format!("plain-{n}"))
            .find(|key| Operations::operation_id(CLI_ACTOR, key) > encrypted.operation_id)
            .unwrap();
        let mut request = create_request(&key, "plain");
        let mut target = linked(1);
        target.deployment_id = Some("plain".into());
        request["request"]["archive_target"] = json!(target);
        let plain = accept(
            &d,
            CLI_ACTOR,
            Kind::Create,
            None,
            serde_json::from_value(request).unwrap(),
            NOW,
        )
        .unwrap()
        .intent;
        let tenant = tenants::Tenant::for_test(&plain.tenant_id, None);
        reserve_for(&d, &plain, Some(&tenant), NOW).unwrap();
        let select = |operation| {
            worker::work(
                &d.objects,
                &d.ops,
                &worker::Proofs::default(),
                &|_, _| panic!("qualification missing"),
                operation,
                "worker-mixed",
                NOW,
            )
            .unwrap()
            .unwrap()
        };
        assert_eq!(select(None).intent, plain);
        assert_eq!(select(Some(&encrypted.operation_id)).intent, encrypted);
        let provisioned = worker::provision_with_fake(&d.objects, &d.ops, NOW);
        assert_eq!(provisioned.intent, plain);
        assert_eq!(provisioned.outcome, worker::Outcome::Provisioned);
        assert_eq!(select(None).intent, encrypted);
        assert!(
            d.ops
                .journal(&encrypted.operation_id)
                .unwrap()
                .attempt
                .is_none()
        );
    }

    fn bound_installer(p: &mut Value, op: &str) {
        seed_tests::create::installer_for(p, op);
        let id = p["resources"][0]["id"].as_str().unwrap();
        p["resources"][0]["id"] = json!(format!(
            "{}/{}",
            id.rsplit_once('/').unwrap().0,
            aca::bound_app_name(op, "writer").unwrap()
        ));
    }

    #[tokio::test]
    async fn linked_encrypted_create_without_an_installer_keeps_ordinary_write_grants() {
        let dir = seed_tests::private_dir();
        let rest = fixture();
        let d = open(&rest.memory, dir.path());
        let op = reserved(&d, "contoso").intent.operation_id;
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let (status, body) = rest
            .action(
                &rest.status(&op).await,
                "issue-credentials",
                "issue",
                json!({"grant":delivery_grant()}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{}", body["error"]);
        let id = id_of(body["token"].as_str().unwrap());
        assert!(
            rest.snapshot()
                .live_grant(id, now())
                .unwrap()
                .allows(credentials::Op::Write)
        );
        let (status, _) = rest
            .action(
                &body["operation"],
                "acknowledge-delivery",
                "ack",
                json!({"delivery_generation":1,"credential_id":id}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn installer_delivery_preserves_the_ability_to_replace_an_unusable_validator() {
        let dir = seed_tests::private_dir();
        let rest = fixture();
        let d = open(&rest.memory, dir.path());
        let op = &Operations::operation_id(CLI_ACTOR, "contoso");
        let intent = reserved_with(&d, "contoso", |p| bound_installer(p, op)).intent;
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let quote = rest.status(op).await;
        let refused = |(status, body): (StatusCode, Value)| {
            assert_eq!(status, StatusCode::CONFLICT);
            assert_eq!(body["error"]["code"], "pending_validation_read_only");
            assert!(body.get("token").is_none());
        };
        let before = rest.memory.names();
        refused(
            rest.action(
                &quote,
                "issue-credentials",
                "issue",
                json!({"grant":delivery_grant()}),
            )
            .await,
        );
        assert_eq!(rest.memory.names(), before);
        assert!(d.ops.delivery(op).unwrap().is_none());

        // A previous server could publish a write grant. Acknowledging it
        // would prevent both bootstrap and the only supported replacement.
        let mut old = direct_grant();
        old.operations.push("write".into());
        let issued = publish_candidate(&d.ops, &d.objects, &intent, &old, now()).unwrap();
        let old_id = id_of(issued.token());
        let quote = rest.status(op).await;
        let before = rest.memory.names();
        let ack = json!({"delivery_generation":1,"credential_id":old_id});
        refused(
            rest.action(&quote, "acknowledge-delivery", "ack", ack.clone())
                .await,
        );
        let mut replace = ack;
        replace["ack_irreversible"] = json!(true);
        replace["grant"] = delivery_grant();
        replace["grant"]["operations"] = json!(["search"]);
        refused(
            rest.action(&quote, "replace-credentials", "replace", replace.clone())
                .await,
        );
        assert_eq!(rest.memory.names(), before);
        assert!(!d.ops.delivery(op).unwrap().unwrap().acknowledged);
        assert!(rest.snapshot().live_grant(old_id, now()).is_some());

        replace["grant"]["operations"] = json!(["read", "search", "graph_read"]);
        replace["grant"]["graphs"] = json!(["demo"]);
        let (status, body) = rest
            .action(&quote, "replace-credentials", "replace", replace)
            .await;
        assert_eq!(status, StatusCode::OK, "{}", body["error"]);
        assert!(rest.snapshot().live_grant(old_id, now()).is_none());
        let id = id_of(body["token"].as_str().unwrap());
        let (status, _) = rest
            .action(
                &body["operation"],
                "acknowledge-delivery",
                "ack",
                json!({"delivery_generation":2,"credential_id":id}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(d.ops.delivered(op).unwrap().credential_id, id);
        assert_eq!(
            seed::custody::delivery::pending_validator(&d, &intent)
                .unwrap()
                .validator,
            id
        );
    }

    fn installer_share(p: &mut Value, child: &str, account: &str, share: &str, nfs: bool) {
        let volume = &mut p["resources"][0]["body"]["properties"]["template"]["volumes"][0];
        volume["storageName"] = json!(child);
        volume["storageType"] = json!(if nfs { "NfsAzureFile" } else { "AzureFile" });
        let storage = &mut p["resources"][1];
        storage["id"] = json!(format!("{}/{}", STORAGE.rsplit_once('/').unwrap().0, child));
        storage["body"]["properties"] = if nfs {
            json!({"nfsAzureFile": {
                "server": format!("{account}.file.core.windows.net"),
                "shareName": format!("/{account}/{share}"), "accessMode":"ReadWrite"
            }})
        } else {
            json!({"azureFile": {"accountName":account, "shareName":share, "accessMode":"ReadWrite"}})
        };
    }

    #[test]
    fn installer_storage_is_exclusive_across_tenant_names_and_mapping_aliases() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let submit = |key: &str, child: &str, account: &str, share: &str, nfs| {
            let mut input = request_for(CLI_ACTOR, key, |p| {
                bound_installer(p, &Operations::operation_id(CLI_ACTOR, key));
                installer_share(p, child, account, share, nfs);
            });
            input["request"]["name"] = json!(key);
            input["request"]["archive_target"]["prefix"] = json!(format!("tenants/{key}/"));
            input["request"]["archive_target"]["control_projection"]["prefix"] =
                json!(format!("tenants/{key}/control/"));
            accept(
                &d,
                CLI_ACTOR,
                Kind::Create,
                None,
                serde_json::from_value(input).unwrap(),
                NOW,
            )
        };
        let first = || submit("contoso", "tenant-a", "files", "vectors", true);
        let original = first().unwrap().intent;
        let before = memory.names();
        for (key, child, share, nfs) in [
            ("alias", "tenant-b", "vectors", true),
            ("protocol", "tenant-b", "vectors", false),
            ("remapped", "TENANT-A", "unrelated", true),
        ] {
            let err = submit(key, child, "files", share, nfs).unwrap_err();
            assert_eq!(
                (err.status, err.code),
                (StatusCode::CONFLICT, "writer_storage_conflict")
            );
            assert_eq!(memory.names(), before);
            assert!(!key_path(dir.path(), key).exists());
        }
        assert_eq!(first().unwrap().intent, original);
        let other = submit("fabrikam", "tenant-b", "files", "vectors-b", true).unwrap();
        assert_ne!(original.tenant_id, other.intent.tenant_id);
        submit("adatum", "tenant-c", "otherfiles", "vectors", false).unwrap();
    }

    #[test]
    fn installer_storage_refuses_ambiguous_or_incomplete_smb_before_persistence() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        for (field, value) in [
            ("accountName", Value::Null),
            ("AccountName", json!("other")),
            ("shareName", json!("a--b")),
            ("shareName", json!("Tenant-data")),
            ("accessMode", json!("ReadOnly")),
        ] {
            let input = request_with("contoso", |p| {
                bound_installer(p, &op);
                p["resources"][1]["body"]["properties"]["azureFile"][field] = value;
            });
            let error = accept(&d, CLI_ACTOR, Kind::Create, None, input, NOW).unwrap_err();
            assert_eq!(error.code, "operation_request_invalid");
            assert!(memory.names().is_empty());
            assert!(!key_path(dir.path(), "contoso").exists());
        }
    }

    #[test]
    fn installer_storage_race_has_one_owner_even_if_both_checks_pass() {
        use crate::server::cloud_backup::fake::Op;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = Arc::new(open(&memory, dir.path()));
        let submit = |d: &Deployments, key: &str| {
            let input = request_with(key, |p| {
                bound_installer(p, &Operations::operation_id(CLI_ACTOR, key));
                installer_share(p, key, "account", "same-share", false);
            });
            accept(d, CLI_ACTOR, Kind::Create, None, input, NOW)
        };
        let other = d.clone();
        memory.hook(Op::Put, "/writer-storage/shares/", move || {
            submit(&other, "winner").unwrap();
        });
        assert_eq!(
            submit(&d, "loser").unwrap_err().code,
            "writer_storage_conflict"
        );
        let winner = submit(&d, "winner").unwrap();
        assert!(winner.duplicate);
        assert_eq!(
            view(&d, "winner").unwrap()["tenant_id"],
            winner.intent.tenant_id
        );
        assert_eq!(
            view(&d, "loser").unwrap_err().code,
            "writer_storage_conflict"
        );
        assert_eq!(
            submit(&d, "loser").unwrap_err().code,
            "writer_storage_conflict"
        );
        assert_eq!(
            seed_writer(&d, None, CLI_ACTOR, "loser", None)
                .unwrap_err()
                .code,
            "writer_storage_conflict"
        );
        assert!(!dir.path().join("tenant-seeds").exists());
    }

    #[test]
    fn installer_storage_loss_while_publishing_never_confirms_the_seed() {
        use crate::server::cloud_backup::fake::Op;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        reserved_with(&d, "contoso", |p| bound_installer(p, &op));
        let store = memory.clone();
        let receipt = d.ops.name(&op, "writer-storage.json");
        memory.hook(Op::Put, "/manifest.json", move || store.remove(&receipt));
        let publish = || seed_writer(&d, None, CLI_ACTOR, "contoso", None);
        assert_eq!(publish().unwrap_err().code, "seed_handoff_indeterminate");
        assert!(seed::published(&d.ops, d.handoff().unwrap(), &op).is_ok());
        assert_eq!(publish().unwrap_err().code, "writer_storage_conflict");
    }

    #[test]
    fn installer_storage_reconciles_lost_writes_under_the_original_key() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let submit = || {
            let input = request_with("contoso", |p| bound_installer(p, &op));
            accept(&d, CLI_ACTOR, Kind::Create, None, input, NOW)
        };
        memory.fault(Op::Put, "/writer-storage/shares/", Fault::After, 0, 1);
        memory.fault(Op::Put, "/writer-storage/mappings/", Fault::Before, 0, 1);
        assert_eq!(submit().unwrap_err().code, "operation_indeterminate");
        let original = fs::read(key_path(dir.path(), "contoso")).unwrap();
        assert_eq!(
            view(&d, "contoso").unwrap_err().code,
            "writer_storage_conflict"
        );
        assert!(submit().unwrap().duplicate);
        assert_eq!(view(&d, "contoso").unwrap()["operation_id"], op);
        assert_eq!(fs::read(key_path(dir.path(), "contoso")).unwrap(), original);
        let mapping = memory
            .names()
            .into_iter()
            .find(|n| n.contains("/writer-storage/mappings/"))
            .unwrap();
        memory.remove(&mapping);
        assert_eq!(submit().unwrap_err().code, "writer_storage_conflict");
        assert!(memory.raw(&mapping).is_none());
    }

    #[test]
    fn paired_create_returns_only_the_installer_public_bundle_under_seed_custody() {
        let dir = seed_tests::private_dir();
        let mut served = fixture_with(false, Some(TOKEN));
        let mut d = open(&served.memory, dir.path());
        let admin = dir.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .on_thread_start(move || model_overlay(&admin))
            .enable_all()
            .build()
            .unwrap();
        let key = "paired";
        let op = Operations::operation_id("admin_token", key);
        let input = request_for("admin_token", key, |p| bound_installer(p, &op));
        let path = "/v1/admin/tenant-deployments?reader_trust=true";
        served.app = crate::server::configured_routes(
            served.service.clone().with_tenant_deployments(Arc::new(d)),
        );
        let (status, _) = runtime.block_on(served.call("POST", path, Some(input.clone())));
        assert_eq!(status, StatusCode::CONFLICT);
        served.app = Router::new();
        d = open(&served.memory, dir.path());
        d.auto_seed_installer = true;
        let d = Arc::new(d);
        assert!(d.ops.load(&op).is_err());
        served.app = crate::server::configured_routes(
            served.service.clone().with_tenant_deployments(d.clone()),
        );
        let before = served.memory.names();
        let control = served.memory.raw(CONTROL);
        let tenants = || {
            served
                .service
                .admin
                .tenants
                .as_ref()
                .unwrap()
                .snapshot()
                .unwrap()
        };
        let count = tenants().len();
        for query in ["reader_trust=yes", "reader_trust=true&reader_trust=false"] {
            let path = format!("/v1/admin/tenant-deployments?{query}");
            let (status, reply) = runtime.block_on(served.call("POST", &path, Some(input.clone())));
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(reply["error"]["code"], "invalid_query");
            assert_eq!(served.memory.names(), before);
        }
        let mut unlinked = input.clone();
        unlinked["request"]["archive_target"]
            .as_object_mut()
            .unwrap()
            .remove("control_projection");
        for unsupported in [request_for("admin_token", "key-only", |_| {}), unlinked] {
            let (status, reply) = runtime.block_on(served.call("POST", path, Some(unsupported)));
            assert_eq!(status, StatusCode::CONFLICT, "{reply}");
            assert_eq!(reply["error"]["code"], "reader_trust_unavailable");
            assert_eq!(served.memory.names(), before);
            assert_eq!(served.memory.raw(CONTROL), control);
            assert_eq!(tenants().len(), count);
        }
        let (first, retry) = runtime.block_on(async {
            tokio::join!(
                served.call("POST", path, Some(input.clone())),
                served.call("POST", path, Some(input.clone()))
            )
        });
        assert_eq!(first.0, StatusCode::ACCEPTED, "{}", first.1);
        assert_eq!(retry.0, StatusCode::ACCEPTED, "{}", retry.1);
        assert_ne!(first.1["duplicate"], retry.1["duplicate"]);
        assert_eq!(first.1["reader_trust"], retry.1["reader_trust"]);
        let tenant = first.1["operation"]["tenant_id"].as_str().unwrap();
        let mut expected: Value = serde_json::from_slice(
            &fs::read(dir.path().join("tenant-gateway-public.json")).unwrap(),
        )
        .unwrap();
        let validator = d.custody().unwrap().validator(&d.ops, tenant).unwrap();
        expected["keys"]
            .as_array_mut()
            .unwrap()
            .push(validator.public);
        assert_eq!(first.1["reader_trust"], expected);
        assert!(d.ops.delivery(&op).unwrap().is_none());
        assert_eq!(d.ops.journal(&op).unwrap().steps.len(), 1);
        let signing = dir.path().join(format!("tenant-validator-{tenant}.key"));
        fs::rename(&signing, dir.path().join("withheld.key")).unwrap();
        let (status, reply) = runtime.block_on(served.call("POST", path, Some(input)));
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(reply.get("reader_trust").is_none());
        assert!(!signing.exists());
    }

    /// [`request_for`]'s generated installer for deployment `key`, on its
    /// own storage, naming the archive and control prefixes.
    fn installer_at(actor: &str, key: &str, archive: &str, control: &str) -> Value {
        let op = Operations::operation_id(actor, key);
        let share = format!("s{}", &op[..12]);
        let mut input = request_for(actor, key, |p| {
            bound_installer(p, &op);
            installer_share(p, &share, "account", &share, false);
        });
        input["request"]["name"] = json!(key);
        let target = &mut input["request"]["archive_target"];
        target["prefix"] = json!(archive);
        target["control_projection"]["prefix"] = json!(control);
        input
    }

    /// ITEM-010: a fresh linked generated installer may name `tenants/`
    /// storage only inside its own `tenants/<deployment_id>/`. Another
    /// deployment's namespace, a sibling lookalike or a case alias is
    /// refused before any content, intent, link, storage claim or key.
    #[test]
    fn generated_installer_refuses_another_deployments_namespace_before_retention() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let submit = |input: &Value| {
            let input = serde_json::from_value(input.clone()).unwrap();
            accept(&d, CLI_ACTOR, Kind::Create, None, input, NOW)
        };
        let at = |key, archive, control| installer_at(CLI_ACTOR, key, archive, control);
        submit(&at(
            "tenant-a",
            "tenants/tenant-a/",
            "tenants/tenant-a/control/",
        ))
        .unwrap();
        let before = memory.names();
        for (key, archive, control) in [
            ("tenant-d", "tenants/tenant-a/", "tenants/tenant-d/"),
            ("tenant-e", "tenants/tenant-e/", "tenants/tenant-a/control/"),
            (
                "tenant-d",
                "tenants/tenant-a/tenant-d/",
                "tenants/tenant-d/",
            ),
            ("tenant-d", "tenants/tenant-dx/", "tenants/tenant-d/"),
            ("tenant-d", "tenants/tenant-d-evil/", "tenants/tenant-d/"),
            ("tenant-d", "tenants/tenant-d/", "tenants/tenant/control/"),
            ("tenant-d", "tenants/", "tenants/tenant-d/control/"),
            ("tenant-d", "backups/tenant-d/", "tenants/tenant-a/control/"),
            ("Tenant-A", "tenants/tenant-a/", "tenants/tenant-a/control/"),
        ] {
            let error = submit(&at(key, archive, control)).unwrap_err();
            assert_eq!(
                (error.status, error.code),
                (StatusCode::CONFLICT, "archive_target_namespace_mismatch"),
                "{key} {archive} {control}"
            );
            assert_eq!(memory.names(), before, "{key} {archive} {control}");
            assert!(!key_path(dir.path(), key).exists());
        }
        // Its own namespace with nested suffixes, across storage accounts.
        let mut own = at(
            "tenant-d",
            "tenants/tenant-d/archive/v1/",
            "tenants/tenant-d/control/",
        );
        own["request"]["archive_target"]["control_projection"]["account"] = json!("tenantcontrol");
        let accepted = submit(&own).unwrap();
        assert!(!accepted.duplicate);
        assert!(key_path(dir.path(), "tenant-d").exists());
        let after = memory.names();
        let replay = submit(&own).unwrap();
        assert!(replay.duplicate);
        assert_eq!(replay.intent, accepted.intent);
        assert_eq!(memory.names(), after);
        // Compatibility: a static non-tenant layout, a key-only create and
        // an unlinked installer keep their existing admission.
        submit(&at("legacy", "backups/legacy/", "static/control/")).unwrap();
        let mut key_only = request_for(CLI_ACTOR, "key-only", |_| {});
        key_only["request"]["archive_target"]["prefix"] = json!("tenants/tenant-a/");
        submit(&key_only).unwrap();
        let mut unlinked = at("unlinked", "tenants/tenant-a/", "tenants/tenant-a/control/");
        let target = unlinked["request"]["archive_target"]
            .as_object_mut()
            .unwrap();
        target.remove("deployment_id");
        target.remove("control_projection");
        submit(&unlinked).unwrap();
    }

    #[test]
    fn static_installer_prefixes_cannot_overlap_another_tenants_blob_storage() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let submit = |input: Value| {
            accept(
                &d,
                CLI_ACTOR,
                Kind::Create,
                None,
                serde_json::from_value(input).unwrap(),
                NOW,
            )
        };
        let first = || installer_at(CLI_ACTOR, "one", "backups/one/", "static/one/");
        let original = submit(first()).unwrap().intent;
        let before = memory.names();
        for (archive, control, container, coordination) in [
            ("backups/one/", "static/two/", "sets", "another"),
            (
                "backups/one/data/",
                "static/two/",
                "another",
                "coordination",
            ),
            ("backups/", "static/two/", "coordination", "another"),
            ("backups/two/", "static/one/", "sets", "coordination"),
            ("backups/two/", "static/", "sets", "coordination"),
            (
                "static/one/",
                "other/two/",
                "control-coordination",
                "another",
            ),
        ] {
            let mut input = installer_at(CLI_ACTOR, "two", archive, control);
            let target = &mut input["request"]["archive_target"];
            target["container"] = json!(container);
            target["coordination_container"] = json!(coordination);
            if container == "control-coordination" {
                target["control_projection"]["account"] = json!("elsewhere");
            }
            let err = submit(input).unwrap_err();
            assert_eq!(
                (err.status, err.code),
                (StatusCode::CONFLICT, "archive_target_conflict")
            );
            assert_eq!(memory.names(), before);
            assert!(!key_path(dir.path(), "two").exists());
        }
        let mut other = installer_at(CLI_ACTOR, "two", "backups/one/", "static/one/");
        other["request"]["archive_target"]["account"] = json!("elsewhere");
        other["request"]["archive_target"]["control_projection"]["account"] = json!("elsewhere");
        submit(other).unwrap();
        submit(installer_at(
            CLI_ACTOR,
            "three",
            "backups/one-more/",
            "static/one-more/",
        ))
        .unwrap();
        assert_eq!(submit(first()).unwrap().intent, original);
    }

    #[test]
    fn a_racing_static_installer_cannot_seed_or_replay_past_the_winning_binding() {
        use crate::server::cloud_backup::fake::Op;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = Arc::new(open(&memory, dir.path()));
        let submit = |d: &Deployments, key, archive| {
            let input = installer_at(CLI_ACTOR, key, archive, &format!("static/{key}/"));
            accept(
                d,
                CLI_ACTOR,
                Kind::Create,
                None,
                serde_json::from_value(input).unwrap(),
                NOW,
            )
        };
        let other = d.clone();
        memory.hook(Op::Put, "/intent.json", move || {
            submit(&other, "winner", "archive/first/").unwrap();
        });
        for _ in 0..2 {
            assert_eq!(
                submit(&d, "loser", "archive/").unwrap_err().code,
                "archive_target_conflict"
            );
            assert!(submit(&d, "winner", "archive/first/").unwrap().duplicate);
        }
        assert_eq!(
            view(&d, "loser").unwrap_err().code,
            "writer_storage_conflict"
        );
        assert_eq!(
            seed_writer(&d, None, CLI_ACTOR, "loser", None)
                .unwrap_err()
                .code,
            "writer_storage_conflict"
        );
        assert!(view(&d, "winner").is_ok());
        assert!(!dir.path().join("tenant-seeds").exists());
    }

    #[test]
    fn static_installer_checks_the_original_intent_even_if_the_binding_was_lost() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let submit = |key| {
            let input = installer_at(CLI_ACTOR, key, "backups/data/", "static/control/");
            accept(
                &d,
                CLI_ACTOR,
                Kind::Create,
                None,
                serde_json::from_value(input).unwrap(),
                NOW,
            )
        };
        let first = submit("one").unwrap().intent;
        let binding = format!("{PREFIX}/archive-targets/{}/g1.json", first.tenant_id);
        let original = memory.raw(&binding).unwrap();
        memory.remove(&binding);
        let before = memory.names();
        assert_eq!(submit("two").unwrap_err().code, "archive_target_conflict");
        assert_eq!(memory.names(), before);
        assert!(!key_path(dir.path(), "two").exists());
        let path = d.ops.name(&first.operation_id, "intent.json");
        let mut damaged = first.clone();
        let Payload::Create { archive_target, .. } = &mut damaged.payload else {
            unreachable!();
        };
        *archive_target = None;
        memory.set_raw(&path, &serde_json::to_vec(&damaged).unwrap());
        assert_eq!(submit("two").unwrap_err().code, "operation_state_invalid");
        memory.set_raw(&path, &serde_json::to_vec(&first).unwrap());
        assert_eq!(submit("one").unwrap().intent, first);
        assert_eq!(memory.raw(&binding).unwrap(), original);
        memory.fault(Op::List, "/operations/", Fault::Refuse, 0, 1);
        assert_eq!(
            submit("two").unwrap_err().code,
            "operation_store_unavailable"
        );
        memory.remove(&path);
        assert_eq!(submit("two").unwrap_err().code, "archive_target_mismatch");
        assert!(!key_path(dir.path(), "two").exists());
    }

    #[test]
    fn static_installer_rechecks_incomplete_storage_but_not_a_receipted_replay() {
        use crate::server::cloud_backup::fake::{Fault, Op};
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let submit = || {
            let input = installer_at(CLI_ACTOR, "one", "backups/data/", "static/control/");
            accept(
                &d,
                CLI_ACTOR,
                Kind::Create,
                None,
                serde_json::from_value(input).unwrap(),
                NOW,
            )
        };
        memory.fault(Op::List, "/operations/", Fault::Refuse, 1, 2);
        for _ in 0..2 {
            assert_eq!(submit().unwrap_err().code, "operation_store_unavailable");
            assert_eq!(view(&d, "one").unwrap_err().code, "writer_storage_conflict");
        }
        let original = fs::read(key_path(dir.path(), "one")).unwrap();
        memory.fault(Op::Put, "/writer-storage.json", Fault::After, 0, 1);
        assert!(submit().unwrap().duplicate);
        memory.fault(Op::List, "/operations/", Fault::Refuse, 0, 1);
        assert!(submit().unwrap().duplicate);
        assert!(view(&d, "one").is_ok());
        assert_eq!(fs::read(key_path(dir.path(), "one")).unwrap(), original);
    }

    /// ITEM-010: paired trust, like the paired onboarding helper, needs both
    /// prefixes inside exactly `tenants/<deployment_id>/`. Nothing is
    /// retained on refusal, and a create accepted without trust cannot opt
    /// in from a layout that the paired path refuses.
    #[test]
    fn paired_trust_requires_both_prefixes_in_the_deployment_namespace() {
        let dir = seed_tests::private_dir();
        let mut served = fixture_with(false, Some(TOKEN));
        let mut d = open(&served.memory, dir.path());
        d.auto_seed_installer = true;
        let d = Arc::new(d);
        served.app = crate::server::configured_routes(
            served.service.clone().with_tenant_deployments(d.clone()),
        );
        let admin = dir.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .on_thread_start(move || model_overlay(&admin))
            .enable_all()
            .build()
            .unwrap();
        let post = |path: &str, input: &Value| {
            runtime.block_on(served.call("POST", path, Some(input.clone())))
        };
        let at = |key, archive, control| installer_at("admin_token", key, archive, control);
        let seed_key = |key: &str| {
            let op = Operations::operation_id("admin_token", key);
            dir.path().join(format!("tenant-seed-{op}.key"))
        };
        let tenants = || {
            let store = served.service.admin.tenants.as_ref().unwrap();
            store.snapshot().unwrap().len()
        };
        let trusted = "/v1/admin/tenant-deployments?reader_trust=true";
        let legacy = at("legacy", "backups/legacy/", "static/control/");
        let (status, reply) = post("/v1/admin/tenant-deployments", &legacy);
        assert_eq!(status, StatusCode::ACCEPTED, "{reply}");
        assert!(reply.get("reader_trust").is_none());
        let before = served.memory.names();
        let control = served.memory.raw(CONTROL);
        let count = tenants();
        for (key, archive, projection) in [
            ("legacy", "backups/legacy/", "static/control/"),
            ("tenant-d", "tenants/tenant-a/", "tenants/tenant-d/control/"),
            ("tenant-e", "tenants/tenant-e/", "tenants/tenant-a/control/"),
            ("tenant-d", "backups/tenant-d/", "tenants/tenant-d/control/"),
            ("tenant-d", "tenants/tenant-d/", "static/control/"),
            (
                "tenant-d",
                "tenants/tenant-dx/",
                "tenants/tenant-d/control/",
            ),
            (
                "tenant-d",
                "tenants/tenant-d/",
                "tenants/tenant-d-b/control/",
            ),
        ] {
            let (status, reply) = post(trusted, &at(key, archive, projection));
            assert_eq!(status, StatusCode::CONFLICT, "{key} {archive} {reply}");
            assert_eq!(reply["error"]["code"], "archive_target_namespace_mismatch");
            assert!(reply.get("reader_trust").is_none());
            assert_eq!(served.memory.names(), before, "{key} {archive}");
            assert_eq!(served.memory.raw(CONTROL), control);
            assert_eq!(tenants(), count);
            assert_eq!(seed_key(key).exists(), key == "legacy");
        }
        let mut own = at("tenant-d", "tenants/tenant-d/", "tenants/tenant-d/control/");
        own["request"]["archive_target"]["control_projection"]["account"] = json!("tenantcontrol");
        let (status, first) = post(trusted, &own);
        assert_eq!(status, StatusCode::ACCEPTED, "{first}");
        assert_eq!(first["duplicate"], false);
        assert!(
            first["reader_trust"]["keys"]
                .as_array()
                .is_some_and(|keys| !keys.is_empty())
        );
        let (status, replay) = post(trusted, &own);
        assert_eq!(status, StatusCode::ACCEPTED, "{replay}");
        assert_eq!(replay["duplicate"], true);
        assert_eq!(replay["operation"], first["operation"]);
        assert_eq!(replay["reader_trust"], first["reader_trust"]);
    }

    mod first_writer;

    #[test]
    fn cancelling_a_seed_blocks_stale_bootstrap_before_the_control_write() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let create = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let fence = seed_fence(&d.ops, &op).unwrap();
        let action = Action {
            resource: "seed-bootstrap".into(),
            operation: "seed-bootstrap".into(),
            request_digest: sha256_hex(b"first writer"),
            destructive: false,
        };
        let stale = d.ops.clone();
        let id = op.clone();
        let before = memory.raw(CONTROL).unwrap();
        memory.fault(
            Op::Put,
            &d.ops.name(&op, "journal.json"),
            Fault::After,
            0,
            1,
        );
        assert!(request_cancel(&d.ops, &d.objects, &create, NOW).is_err());
        assert_eq!(memory.raw(CONTROL).unwrap(), before);
        assert!(d.ops.record_fenced(&op, &fence, &action).is_err());
        memory.fault(Op::Put, CONTROL, Fault::Before, 0, 1);
        assert!(request_cancel(&d.ops, &d.objects, &create, NOW).is_err());
        assert_eq!(memory.raw(CONTROL).unwrap(), before);
        assert!(d.ops.record_fenced(&op, &fence, &action).is_err());
        memory.hook(Op::Put, CONTROL, move || {
            assert!(stale.record_fenced(&id, &fence, &action).is_err());
        });
        request_cancel(&d.ops, &d.objects, &create, NOW).unwrap();
        request_cancel(&d.ops, &d.objects, &create, NOW).unwrap();
        assert_eq!(d.ops.journal(&op).unwrap().steps.len(), 1);
        let current = d.objects.read().unwrap().0;
        assert_eq!(
            d.ops.seal(&create, &current, NOW).unwrap().outcome(),
            &TerminalOutcome::Cancelled
        );
    }

    #[test]
    fn a_disposable_seed_reservation_cannot_also_authorize_a_legacy_install_or_release() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let create = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
        seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
        let manifest = seed::published(&d.ops, d.handoff().unwrap(), &op).unwrap();
        let fence = seed_fence(&d.ops, &op).unwrap();
        let action = Action {
            resource: "seed-bootstrap".into(),
            operation: "seed-bootstrap".into(),
            request_digest: sha256_hex(b"first writer"),
            destructive: false,
        };
        assert_eq!(
            d.ops.record_fenced(&op, &fence, &action).unwrap(),
            Decision::Dispatch(2)
        );
        let witness = sha256_hex(b"published");
        assert!(d.ops.settle(&op, &fence.attempt, 2, &witness).is_err());
        assert!(d.ops.settle_fenced(&op, &fence, 2, "published").is_err());
        d.ops.settle_fenced(&op, &fence, 2, &witness).unwrap();
        let journal = d.ops.journal(&op).unwrap();
        let app = aca::Profile::resolve(&d.ops.load(&op).unwrap()).unwrap();
        let writer = app
            .resources()
            .iter()
            .find(|r| r.app && r.ownership == aca::Ownership::Owned)
            .unwrap();
        assert_eq!(
            seed::install::authorize(&d.ops, &fence, &op, &writer.resource, &manifest.receipt)
                .unwrap_err()
                .code,
            "seed_install_unauthorized"
        );
        assert_eq!(
            request_cancel(&d.ops, &d.objects, &create, NOW)
                .unwrap_err()
                .code,
            "cleanup_pending"
        );
        // A cancellation recorded by an older controller must not release.
        let state = d
            .objects
            .read()
            .unwrap()
            .0
            .request_cancel_readers(&create.tenant_id, &op, NOW, None, false)
            .unwrap();
        assert_eq!(
            d.ops.seal(&create, &state, NOW).unwrap_err().code,
            "cleanup_pending"
        );
        assert_eq!(d.ops.journal(&op).unwrap(), journal);
        assert!(d.ops.terminal(&op).unwrap().is_none());
    }

    #[test]
    fn authenticated_installer_submission_can_seed_once_without_an_arm_call() {
        let dir = seed_tests::private_dir();
        let mut served = fixture_with(false, Some(TOKEN));
        let d = open(&served.memory, dir.path());
        let admin = dir.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .on_thread_start(move || model_overlay(&admin))
            .enable_all()
            .build()
            .unwrap();
        let key = "contoso";
        let op = Operations::operation_id("admin_token", key);
        let input = request_for("admin_token", key, |p| bound_installer(p, &op));
        let path = "/v1/admin/tenant-deployments";
        assert!(!d.auto_seed_installer);
        let disabled = Arc::new(d);
        served.app = crate::server::configured_routes(
            served
                .service
                .clone()
                .with_tenant_deployments(disabled.clone()),
        );
        let off = Operations::operation_id("admin_token", "disabled");
        let mut other = request_for("admin_token", "disabled", |p| {
            bound_installer(p, &off);
            installer_share(p, "disabled", "account", "disabled", false);
        });
        other["request"]["name"] = json!("disabled");
        let (status, body) = runtime.block_on(served.call("POST", path, Some(other)));
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert!(disabled.ops.journal(&off).unwrap().attempt.is_none());
        served.app = Router::new();
        drop(disabled);
        let mut d = open(&served.memory, dir.path());
        d.auto_seed_installer = true;
        let d = Arc::new(d);
        served.app = crate::server::configured_routes(
            served.service.clone().with_tenant_deployments(d.clone()),
        );
        let (first, second) = runtime.block_on(async {
            tokio::join!(
                served.call("POST", path, Some(input.clone())),
                served.call("POST", path, Some(input.clone()))
            )
        });
        for (status, body) in [first, second] {
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            assert_eq!(body["operation"]["operation_id"], op);
            assert!(body.get("reader_trust").is_none());
            assert_eq!(
                body["operation"]["request_digest"],
                d.ops.load(&op).unwrap().intent.request_digest
            );
        }
        let call = || runtime.block_on(served.call("POST", path, Some(input.clone())));
        let published = || seed::published(&d.ops, d.handoff().unwrap(), &op).unwrap();
        let first = published();
        let journal = d.ops.journal(&op).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some(SEED_ATTEMPT));
        assert_eq!(journal.steps.len(), 1);
        assert!(d.ops.delivery(&op).unwrap().is_none());
        let (status, body) = call();
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["duplicate"], true);
        assert_eq!(body["operation"]["observed"]["routed"], false);
        assert_eq!(published(), first);
        assert_eq!(d.ops.journal(&op).unwrap(), journal);
        let original = dir.path().join(format!("tenant-seed-{op}.key"));
        fs::rename(&original, dir.path().join("withheld.key")).unwrap();
        let (status, _) = call();
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(!original.exists());
        assert_eq!(published(), first);
        let mut key_only = request_for("admin_token", "key-only", |_| {});
        key_only["request"]["name"] = json!("key-only");
        let (status, body) = runtime.block_on(served.call("POST", path, Some(key_only)));
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert!(
            d.ops
                .journal(body["operation"]["operation_id"].as_str().unwrap())
                .unwrap()
                .attempt
                .is_none()
        );
    }

    #[test]
    fn pending_runtime_joins_an_in_flight_control_read_on_service_close() {
        join_controller_read(false);
    }

    #[test]
    fn publication_alone_starts_and_joins_under_the_service_lock() {
        join_controller_read(true);
    }

    fn join_controller_read(publication: bool) {
        use std::sync::mpsc;
        use std::time::Duration;
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let mut deployments = open(&memory, dir.path());
        let intent = reserved(&deployments, "contoso").intent;
        if publication {
            let mut request = renewal_request(
                "11111111-2222-4333-8444-555555555555",
                &intent.request_digest,
            );
            request["step"] = json!({"kind":"publish"});
            deployments =
                first_writer::with_publication(deployments, &intent.operation_id, &request);
        } else {
            deployments.pending_refresh = Some(control_state::PollThread::default());
        }
        let deployments = Arc::new(deployments);
        let service = Service::new(
            crate::Database::create_in_memory(1, crate::CreateOptions::default()).unwrap(),
        )
        .with_tenant_deployments(deployments.clone());
        let (started, reading) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let (exited, read) = mpsc::channel();
        memory.hook(Op::Get, CONTROL, move || {
            started.send(()).unwrap();
            blocked.recv_timeout(Duration::from_secs(10)).unwrap();
            exited.send(()).unwrap();
        });
        let (configured, router) =
            crate::server::admin::configured_service(service.clone(), Default::default(), None)
                .unwrap();
        reading.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            deployments.start_pending(None).unwrap_err().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        drop(router);
        let (done, closed) = mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(service.close())
                    .unwrap();
                done.send(()).unwrap();
            });
            assert_eq!(
                closed.recv_timeout(Duration::from_millis(150)),
                Err(mpsc::RecvTimeoutError::Timeout)
            );
            release.send(()).unwrap();
            closed.recv_timeout(Duration::from_secs(5)).unwrap();
            read.try_recv().unwrap();
        });
        let deployed = configured.tenant_deployments.as_ref().unwrap();
        let worker = if publication {
            &deployed.writer_publications.as_ref().unwrap().worker
        } else {
            deployed.pending_refresh.as_ref().unwrap()
        };
        assert!(worker.begin_stop().is_none());
    }

    #[test]
    fn seed_lock_waiters_share_only_their_operation() {
        let d = Deployments::new(Arc::new(Memory::default()), CONTROL, PREFIX);
        let first = d.seed_lock("first").unwrap();
        let guard = first.lock().unwrap();
        let waiting = d.seed_lock("first").unwrap();
        assert!(waiting.try_lock().is_err());
        assert!(d.seed_lock("second").unwrap().try_lock().is_ok());
        drop(guard);
        drop(first);
        let _guard = waiting.lock().unwrap();
        assert!(d.seed_lock("first").unwrap().try_lock().is_err());
    }

    #[test]
    fn cancellation_while_waiting_to_seed_prevents_a_new_claim() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
        let lock = d.seed_lock(&op).unwrap();
        std::thread::scope(|scope| {
            let guard = lock.lock().unwrap();
            let waiting = scope.spawn(|| {
                model_overlay(dir.path());
                seed_reserved_installer(&d, None, CLI_ACTOR, &intent)
            });
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while Arc::strong_count(&lock) == 1 {
                assert!(!waiting.is_finished() && std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap();
            drop(guard);
            assert_eq!(
                waiting.join().unwrap().unwrap_err().code,
                "operation_not_provisionable"
            );
        });
        assert!(d.ops.journal(&op).unwrap().attempt.is_none());
        assert!(!dir.path().join("tenant-seeds").exists());
    }

    #[test]
    fn auto_seed_resumes_an_interrupted_manifest_without_replacing_the_database() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
        let run = || seed_reserved_installer(&d, None, CLI_ACTOR, &intent);
        memory.fault(Op::Put, "/manifest.json", Fault::Refuse, 0, 1);
        assert!(run().is_err());
        let before = d.ops.journal(&op).unwrap();
        let receipt = recorded_seed(&before).unwrap();
        let database = memory
            .names()
            .into_iter()
            .find(|s| s.contains(&format!("/{op}/database-")))
            .unwrap();
        let digest = sha256_hex(&memory.raw(&database).unwrap());
        assert_eq!(receipt.digest, digest);
        assert!(seed::published(&d.ops, d.handoff().unwrap(), &op).is_err());
        run().unwrap();
        let manifest = seed::published(&d.ops, d.handoff().unwrap(), &op).unwrap();
        assert_eq!(manifest.receipt.database_digest, digest);
        assert_eq!(d.ops.journal(&op).unwrap(), before);
        assert!(d.ops.delivery(&op).unwrap().is_none());
    }

    #[test]
    fn auto_seed_respects_cancellation_and_foreign_claims() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let d = open(&memory, dir.path());
        let op = Operations::operation_id(CLI_ACTOR, "contoso");
        let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
        d.ops.claim(&op, "another", None).unwrap();
        let run = || seed_reserved_installer(&d, None, CLI_ACTOR, &intent);
        assert_eq!(run().unwrap_err().code, "actuator_fence_unproven");
        request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap();
        run().unwrap();
        let journal = d.ops.journal(&op).unwrap();
        assert_eq!(journal.attempt.as_deref(), Some("another"));
        assert!(journal.steps.is_empty());
        assert!(!dir.path().join("tenant-seeds").exists());
    }

    /// The serving process runs `seed-writer` and `deliver-writer-key`
    /// in process under the admin directory it holds locked: no CLI (which
    /// stays `admin_dir_busy`), no second lock, no restart. The deployment
    /// must link the path's operation, and the authenticated administrator,
    /// not the CLI, is audited.
    #[test]
    fn the_running_runtime_stages_its_writer_in_process_under_its_own_lock() {
        let dir = seed_tests::private_dir();
        let memory = Arc::new(Memory::default());
        let mut d = open(&memory, dir.path());
        let id = reserved(&d, "contoso").intent.operation_id;
        let root = tempfile::tempdir().unwrap();
        let (config, value) = runtime_files(root.path());
        d.control = Some(TenantDeploymentsConfig::read(&config).unwrap().source);
        let d = Arc::new(d);
        let mut served = fixture_with(false, Some(TOKEN));
        served.app = crate::server::configured_routes(
            served.service.clone().with_tenant_deployments(d.clone()),
        );
        // The filesystem seam is thread-local; writer_stage uses spawn_blocking.
        let admin = dir.path().to_owned();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .on_thread_start(move || model_overlay(&admin))
            .enable_all()
            .build()
            .unwrap();
        let path = |operation: &str, stage: &str| {
            format!("/v1/admin/tenant-deployment-operations/{operation}/{stage}")
        };
        let input = json!({"deployment_id": "contoso"});
        let names = memory.names();
        let (status, body) = runtime.block_on(served.call_as(
            None,
            "POST",
            &path(&id, "seed-writer"),
            Some(input.clone()),
        ));
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
        let other = "0".repeat(id.len());
        for stage in ["seed-writer", "deliver-writer-key"] {
            let (status, body) =
                runtime.block_on(served.call("POST", &path(&other, stage), Some(input.clone())));
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["error"]["code"], "deployment_operation_mismatch");
        }
        // Unseeded, delivery refuses before any token or request; the
        // seeded case below reaches the isolation-bound transport.
        let (status, body) = runtime.block_on(served.call(
            "POST",
            &path(&id, "deliver-writer-key"),
            Some(input.clone()),
        ));
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "seed_install_unauthorized");
        assert_eq!(memory.names(), names);

        let (status, body) =
            runtime.block_on(served.call("POST", &path(&id, "seed-writer"), Some(input.clone())));
        assert_eq!(status, StatusCode::OK, "{body}");
        let manifest = seed::published(&d.ops, d.handoff().unwrap(), &id).unwrap();
        // Seeded, under the claim that seeded it: without a declared
        // isolation boundary the transport still refuses before any request.
        let seeded = memory.names();
        let (status, refused) = runtime.block_on(served.call(
            "POST",
            &path(&id, "deliver-writer-key"),
            Some(input.clone()),
        ));
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(refused["error"]["code"], "create_primitive_unproven");
        assert_eq!(memory.names(), seeded);

        assert_eq!(body["writer_seed"]["operation_id"], json!(id));
        assert_eq!(
            body["writer_seed"]["seed_digest"],
            json!(manifest.receipt.database_digest)
        );
        assert!(
            body["writer_seed"]["install"]
                .as_str()
                .unwrap()
                .starts_with("refused")
        );
        let (status, again) =
            runtime.block_on(served.call("POST", &path(&id, "seed-writer"), Some(input)));
        assert_eq!((status, &again), (StatusCode::OK, &body));

        let audited = fs::read_to_string(served.directory.path().join("audit.jsonl")).unwrap();
        let published: Vec<Value> = audited
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|event| event["event"] == "tenant_writer_seed_published")
            .collect();
        // Each call is audited; the replay republishes the same seed.
        assert_eq!(published.len(), 2, "{audited}");
        for event in &published {
            assert_eq!(event["actor"], "admin_token");
            assert_ne!(event["actor"], CLI_ACTOR);
            assert_eq!(event["seed_digest"], body["writer_seed"]["seed_digest"]);
        }

        // The runtime still holds the directory: the CLI verbs stay refused.
        for verb in ["seed-writer", "deliver-writer-key"] {
            let args: Vec<OsString> = [
                verb,
                "--deployment",
                "contoso",
                "--target-file",
                value["target_file"].as_str().unwrap(),
                "--object",
                "control/state.json",
                "--admin-dir",
                dir.path().to_str().unwrap(),
            ]
            .iter()
            .map(OsString::from)
            .collect();
            let error = command_line(&args).unwrap_err();
            assert!(error.starts_with("admin_dir_busy"), "{error}");
        }
    }

    mod delivery {
        use super::*;
        use crate::server::tenant_provisioning::reader_inputs::Identity;
        use crate::server::tenant_provisioning::seed::custody::delivery::{
            Delivery, Recording, Reply, Transport, deliver,
        };
        use std::cell::RefCell;
        use std::collections::VecDeque;

        const WRITER: &str = "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/writer";
        const DELIVERY: &str = "writer-key-delivery.json";

        /// Method, URL, content type and body of one recorded request.
        type Sent = (String, String, Option<String>, Option<Vec<u8>>);

        /// Records every request in memory; answers from a script and
        /// fails, without answering, any request beyond it. Records each
        /// identity association asked (sending nothing) and refuses it when
        /// `unassociated`.
        #[derive(Default)]
        pub(super) struct Arm {
            replies: RefCell<VecDeque<Result<Reply, ApiError>>>,
            sent: RefCell<Vec<Sent>>,
            associated: RefCell<Vec<(String, Identity)>>,
            pub(super) unassociated: bool,
            storage: Option<Value>,
        }

        impl Recording for Arm {}

        impl Transport for Arm {
            fn storage(&self, id: &str) -> Result<Option<Value>, String> {
                let child = self.storage.as_ref().expect("unexpected storage GET");
                assert_eq!(child["id"], id);
                Ok(Some(child.clone()))
            }

            fn send(
                &self,
                request: reqwest::blocking::Request,
                confirm: Option<&dyn Fn() -> Result<(), ApiError>>,
            ) -> Result<Reply, ApiError> {
                if let Some(confirm) = confirm {
                    confirm()?;
                }
                self.sent.borrow_mut().push((
                    request.method().to_string(),
                    request.url().to_string(),
                    request
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .map(|v| v.to_str().unwrap().to_owned()),
                    request.body().map(|b| b.as_bytes().unwrap().to_vec()),
                ));
                self.replies
                    .borrow_mut()
                    .pop_front()
                    .unwrap_or_else(|| Err(conflict("unscripted", "unscripted request")))
            }

            fn associate(&self, url: &reqwest::Url, identity: &Identity) -> Result<(), ApiError> {
                self.associated
                    .borrow_mut()
                    .push((url.to_string(), identity.clone()));
                if self.unassociated {
                    return Err(conflict("identity_association_unproven", "unassociated"));
                }
                Ok(())
            }
        }

        pub(super) fn arm(replies: impl IntoIterator<Item = Result<Reply, ApiError>>) -> Arm {
            Arm {
                replies: RefCell::new(replies.into_iter().collect()),
                ..Arm::default()
            }
        }

        pub(super) fn status(status: u16) -> Result<Reply, ApiError> {
            Ok(Reply {
                status,
                bytes: Vec::new(),
            })
        }

        pub(super) fn found(app: &Value) -> Result<Reply, ApiError> {
            Ok(Reply {
                status: 200,
                bytes: app.to_string().into_bytes(),
            })
        }

        pub(super) fn methods(arm: &Arm) -> Vec<String> {
            arm.sent.borrow().iter().map(|s| s.0.clone()).collect()
        }

        /// The claim that seeded the create, as admin delivery takes it.
        fn fence(d: &Deployments) -> Fence {
            let (loaded, _, _) = crate::server::tenant_provisioning::archive_target::linked_writer(
                &d.ops, "contoso",
            )
            .unwrap();
            let journal = d.ops.journal(&loaded.intent.operation_id).unwrap();
            Fence {
                attempt: "admin-seed".to_owned(),
                epoch: journal.fence,
            }
        }

        fn run(d: &Deployments, arm: &dyn Transport) -> Result<Delivery, ApiError> {
            run_with_approval(d, arm, None)
        }

        fn run_with_approval(
            d: &Deployments,
            arm: &dyn Transport,
            approved: Option<&ApprovedInstaller>,
        ) -> Result<Delivery, ApiError> {
            deliver(d, "contoso", &fence(d), arm, None, approved, |target| {
                let expected = linked(1);
                let control = expected.control_projection.as_ref().unwrap();
                assert_eq!(target.account, expected.account);
                if target.container == control.container {
                    assert_eq!(
                        target.coordination_container,
                        control.coordination_container
                    );
                } else {
                    assert_eq!(target.container, expected.container);
                    assert_eq!(
                        target.coordination_container,
                        expected.coordination_container
                    );
                }
                assert!(target.client_id.is_none());
                assert_eq!(target.prefix, expected.prefix);
                assert!(target.endpoint.is_none());
                assert!(matches!(
                    target.auth,
                    cloud_backup::AuthMode::ManagedIdentity
                ));
                Ok(cloud_backup::Sets::new(
                    d.ops.store.clone(),
                    d.ops.store.clone(),
                    true,
                    target.prefix.clone(),
                ))
            })
        }

        /// The accepted create, seeded and published for its writer.
        fn staged(d: &Deployments) -> Accepted {
            let accepted = reserved(d, "contoso");
            seed_writer(d, None, CLI_ACTOR, "contoso", None).unwrap();
            accepted
        }

        /// What a later read of the delivered app would show: ARM lists
        /// secret names, never values.
        fn live(sent: &Value) -> Value {
            let mut app = sent.clone();
            app["id"] = json!(WRITER);
            app["type"] = json!("Microsoft.App/containerApps");
            for secret in app["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
            {
                secret.as_object_mut().unwrap().remove("value");
            }
            app
        }

        fn no_key_stored(memory: &Memory, key: &[u8]) {
            let encoded = hex(key);
            for name in memory.names() {
                let stored = memory.raw(&name).unwrap();
                assert!(!stored.windows(32).any(|s| s == key));
                assert!(!String::from_utf8_lossy(&stored).contains(&encoded));
            }
        }

        /// Delivers once successfully and returns the PUT body.
        fn delivered(d: &Deployments) -> Value {
            staged(d);
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(d, &arm).unwrap(), Delivery::Dispatched);
            serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap()
        }

        #[test]
        fn creates_the_absent_writer_once_with_the_sole_retained_key_on_the_pinned_launch() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let accepted = staged(&d);
            let id = &accepted.intent.operation_id;
            let key = fs::read(key_path(dir.path(), "contoso")).unwrap()[32..].to_vec();
            let encoded = hex(&key);
            let binding = view(&d, "contoso").unwrap()["writer_key"].clone();
            let name = binding["reference"]
                .as_str()
                .unwrap()
                .split('@')
                .next()
                .unwrap()
                .to_owned();

            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            let url = format!("https://management.azure.com{WRITER}?api-version=2026-07-01");
            let sent = arm.sent.borrow();
            assert_eq!(sent.len(), 2);
            assert_eq!(
                (sent[0].0.as_str(), sent[0].1.as_str(), &sent[0].3),
                ("GET", url.as_str(), &None)
            );
            assert_eq!(
                (sent[1].0.as_str(), sent[1].1.as_str()),
                ("PUT", url.as_str())
            );
            assert_eq!(sent[1].2.as_deref(), Some("application/json"));
            let body: Value = serde_json::from_slice(sent[1].3.as_ref().unwrap()).unwrap();

            // Exactly the retained body, its owner, and one {name, value}.
            let loaded = d.ops.load(id).unwrap();
            let profile = aca::Profile::resolve(&loaded).unwrap();
            let mut expected = profile.bodies().get(WRITER).unwrap().clone();
            expected["tags"] =
                json!({"vlite-tenant": format!("vlite-tenant:{}", loaded.intent.tenant_id)});
            expected["properties"]["configuration"]["secrets"] =
                json!([{"name": name, "value": encoded}]);
            assert!(body == expected, "value-bearing writer body differs");
            assert_eq!(binding["projected_sha256"], sha(&encoded));
            let container = &body["properties"]["template"]["containers"][0];
            assert!(container["image"].as_str().unwrap().contains("@sha256:"));
            assert_eq!(container["command"], json!(["/usr/local/bin/vlite-server"]));
            assert_eq!(
                container["env"],
                json!([{"name": "VLITE_ENCRYPTION_KEY_HEX", "secretRef": name}])
            );

            // The journal is value-free and names the bound target.
            let intent: Value =
                serde_json::from_slice(&memory.raw(&d.ops.name(id, DELIVERY)).unwrap()).unwrap();
            assert_eq!(intent["writer"], WRITER);
            assert_eq!(intent["secret_name"], name);
            assert_eq!(intent["projected_sha256"], sha(&encoded));
            // ...and the exact seed published for this writer before it.
            let manifest = seed::published(&d.ops, d.handoff().unwrap(), id).unwrap();
            assert_eq!(intent["seed_lineage"], json!(manifest.receipt.lineage));
            assert_eq!(
                intent["seed_digest"],
                json!(manifest.receipt.database_digest)
            );
            assert_eq!(
                intent["handoff_destination_digest"],
                json!(manifest.destination_digest)
            );
            assert_eq!(intent["schema"], "vlite.writer-key-delivery/3");
            assert_eq!(intent["bundle_name"], Value::Null);
            assert_eq!(intent["bundle_digest"], Value::Null);
            no_key_stored(&memory, &key);
        }

        /// The value-bearing create is the writer's first effect only after
        /// its exact seed is published: an unseeded create, or a published
        /// seed that no longer verifies, sends nothing and journals nothing.
        #[test]
        fn an_unseeded_or_unverified_seed_handoff_sends_nothing() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = reserved(&d, "contoso").intent.operation_id;
            let before = memory.names();
            let arm = arm([]);
            assert_eq!(
                run(&d, &arm).unwrap_err().code,
                "writer_key_delivery_seed_unstaged"
            );
            assert!(arm.sent.borrow().is_empty());
            assert_eq!(memory.names(), before);

            let published = seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
            let digest = published["writer_seed"]["seed_digest"].as_str().unwrap();
            let database = memory
                .names()
                .into_iter()
                .find(|name| name.ends_with(&format!("{id}/database-{digest}.vlite")))
                .unwrap();
            let bytes = memory.raw(&database).unwrap();
            let mut tampered = bytes.clone();
            let last = tampered.len() - 1;
            tampered[last] ^= 1;
            memory.set_raw(&database, &tampered);
            let arm = self::arm([]);
            assert_eq!(run(&d, &arm).unwrap_err().code, "seed_handoff_unverified");
            assert!(arm.sent.borrow().is_empty());
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_none());
            memory.set_raw(&database, &bytes);
            let arm = self::arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
        }

        #[test]
        fn readiness_provenance_binds_the_delivered_key_to_its_published_seed_and_live_app() {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let handoff = d.handoff().unwrap();
            let code = |r: Result<_, ApiError>| r.map(|_: Option<_>| ()).unwrap_err().code;
            // Published but not yet delivered: no key provenance.
            assert_eq!(
                code(provenance(&d.ops, handoff, &id, WRITER)),
                "seed_key_provenance_unproven"
            );
            let sent = {
                let arm = arm([status(404), status(201)]);
                assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
                serde_json::from_slice::<Value>(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap()
            };
            let seed = seed::published(&d.ops, handoff, &id)
                .unwrap()
                .receipt
                .seed();
            let p = provenance(&d.ops, handoff, &id, WRITER).unwrap().unwrap();
            assert!(p.binds(&id, &WRITER.to_uppercase(), &seed));
            assert!(!p.binds(&"0".repeat(32), WRITER, &seed));
            assert!(!p.binds(&id, &format!("{WRITER}-other"), &seed));
            let mut other = seed.clone();
            other.lineage += 1;
            assert!(!p.binds(&id, WRITER, &other));
            // Another writer is not this delivery's.
            assert_eq!(
                code(provenance(&d.ops, handoff, &id, &format!("{WRITER}-other"))),
                "seed_key_provenance_unproven"
            );

            // The live app must still be the delivered launch naming only
            // the key secret; ARM never shows the value.
            assert!(p.observed(&live(&sent)));
            let mut renamed = live(&sent);
            renamed["properties"]["configuration"]["secrets"] = json!([{"name": "other"}]);
            let mut second = live(&sent);
            second["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "extra"}));
            let mut unowned = live(&sent);
            unowned["tags"]["vlite-tenant"] = json!("vlite-tenant:other");
            let mut mounted = live(&sent);
            mounted["properties"]["template"]["volumes"] =
                json!([{"name": "extra", "storageType": "Secret"}]);
            let mut image = live(&sent);
            image["properties"]["template"]["containers"][0]["image"] = json!(format!(
                "example.azurecr.io/vlite@sha256:{}",
                "1".repeat(64)
            ));
            for app in [renamed, second, unowned, mounted, image] {
                assert!(!p.observed(&app), "{app}");
            }

            // A tampered intent or published seed is never provenance.
            let intent = d.ops.name(&id, DELIVERY);
            let recorded = memory.raw(&intent).unwrap();
            let mut edited: Value = serde_json::from_slice(&recorded).unwrap();
            edited["seed_digest"] = json!("0".repeat(64));
            memory.set_raw(&intent, edited.to_string().as_bytes());
            assert_eq!(
                code(provenance(&d.ops, handoff, &id, WRITER)),
                "seed_key_provenance_unproven"
            );
            memory.set_raw(&intent, &recorded);
            let digest = seed::published(&d.ops, handoff, &id)
                .unwrap()
                .receipt
                .database_digest;
            let database = memory
                .names()
                .into_iter()
                .find(|name| name.ends_with(&format!("{id}/database-{digest}.vlite")))
                .unwrap();
            let bytes = memory.raw(&database).unwrap();
            let mut tampered = bytes.clone();
            let last = tampered.len() - 1;
            tampered[last] ^= 1;
            memory.set_raw(&database, &tampered);
            assert_eq!(
                code(provenance(&d.ops, handoff, &id, WRITER)),
                "seed_handoff_unverified"
            );
            memory.set_raw(&database, &bytes);
            assert!(provenance(&d.ops, handoff, &id, WRITER).unwrap().is_some());
        }

        /// Readiness itself refuses an encrypted create without the key
        /// provenance of its own bound writer, before publishing anything.
        #[test]
        fn ready_refuses_an_encrypted_create_without_its_own_key_provenance() {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let accepted = staged(&d);
            let intent = &accepted.intent;
            let id = &intent.operation_id;
            let bound = format!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{}",
                aca::bound_app_name(id, "writer").unwrap()
            );
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            let elsewhere = provenance(&d.ops, d.handoff().unwrap(), id, WRITER)
                .unwrap()
                .unwrap();
            let publisher = crate::server::tenant_provisioning::projection::Publisher::new(
                crate::server::control_state::Objects::new(memory.clone(), CONTROL),
                memory.clone(),
                "control/projection-ready.json",
                10_000,
            )
            .unwrap();
            let authority =
                crate::server::authority::AuthorityStore::new(memory.clone(), "a/".into());
            for given in [None, Some(&elsewhere)] {
                let before = memory.names();
                let error = crate::server::tenant_provisioning::ready_create(
                    &d.ops,
                    &authority,
                    intent,
                    &publisher,
                    "backend-t",
                    "abcdefgh2345",
                    || NOW,
                    &bound,
                    |_| panic!("no app is read"),
                    |_| panic!("no writer is asked"),
                    |_, _| panic!("no writer is observed"),
                    |_| panic!("no archive is read"),
                    None,
                    None,
                    |_, _| panic!("no envelope is presented"),
                    given,
                    |_, _| panic!("no install is observed"),
                )
                .unwrap_err();
                assert_eq!(error.code, "seed_key_provenance_unproven");
                assert_eq!(memory.names(), before);
            }
        }

        /// The encrypted create's own operation-bound writer, delivered its
        /// key for its own published seed, composes through `ready_create`:
        /// provenance binds, the live launch is observed and the causal
        /// proof names the writer-only route, which activation still refuses
        /// (`serving_freshness_unproven`). A live launch or secret changed
        /// since delivery is `seed_key_provenance_unproven`, with no route.
        #[test]
        fn ready_create_serves_an_encrypted_create_only_on_its_delivered_bound_writer() {
            use crate::server::authority::{AuthorityStore, HeadRef};
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            use crate::server::tenant_provisioning::{
                CandidateGrant, Guards, aca, activate_create, establish_authority,
                publish_candidate, ready_create,
            };
            const TARGET: &str = "target/";
            const DOMAIN: &str = "blue-1.westus2.azurecontainerapps.io";
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let name = aca::bound_app_name(&op, "writer").unwrap();
            let bound = format!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{name}"
            );
            let accepted = reserved_with(&d, "contoso", |profile| {
                profile["resources"][0]["id"] = json!(bound);
            });
            let intent = &accepted.intent;
            assert_eq!(intent.operation_id, op);
            seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            assert!(arm.sent.borrow()[1].1.contains(&name));
            let sent: Value =
                serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap();

            // A serving authority at the seeded lineage, and this
            // operation's published validator candidate.
            let store = AuthorityStore::new(memory.clone(), TARGET.into());
            let guards = Guards::new(memory.clone(), TARGET);
            let prepared = establish_authority(
                &d.ops,
                &d.objects,
                &cloud_backup::Sets::new(memory.clone(), memory.clone(), true, TARGET.into()),
                &fence(&d),
                intent,
                "install-1",
                "scope-1",
            )
            .unwrap();
            let (claim, observed) = store.claim(&prepared, NOW).unwrap();
            let manifest = "1".repeat(64);
            store
                .advance_head(
                    &claim,
                    &observed,
                    HeadRef {
                        epoch: claim.epoch,
                        set_id: "20240101T000000Z-0123456789abcdef".into(),
                        manifest_sha256: manifest.clone(),
                        index_sha256: None,
                        sequence: 1,
                        chain_sha256: "2".repeat(64),
                    },
                )
                .unwrap();
            let grant = CandidateGrant {
                name: "initial".into(),
                operations: vec!["read".into()],
                graphs: None,
                expires_unix_ms: NOW + 1_000_000,
            };
            publish_candidate(&d.ops, &d.objects, intent, &grant, NOW).unwrap();
            let validator = d.ops.delivery(&op).unwrap().unwrap().credential_id;
            let handoff = d.handoff().unwrap();
            let p = provenance(&d.ops, handoff, &op, &bound).unwrap().unwrap();

            let fqdn = format!("{name}.internal.{DOMAIN}");
            let mut app = live(&sent);
            app["id"] = json!(bound);
            let ingress = &mut app["properties"]["configuration"]["ingress"];
            if ingress.is_null() {
                *ingress = json!({"external": false, "allowInsecure": false});
            }
            ingress["fqdn"] = json!(fqdn);
            assert!(p.observed(&app));
            let profile = aca::Profile::resolve(&d.ops.load(&op).unwrap()).unwrap();
            let digest = &profile.resources()[0].config_digest;
            let writer = aca::Observed {
                owner: Some(format!("{}:{}", aca::OWNER_TAG, intent.tenant_id)),
                config_digest: digest.clone(),
                succeeded: true,
                revisions: aca::Revisions::Complete(vec![aca::Revision {
                    name: "r0".into(),
                    active: true,
                    config_digest: digest.clone(),
                }]),
                mounts: false,
            };
            let publisher = crate::server::tenant_provisioning::projection::Publisher::new(
                crate::server::control_state::Objects::new(memory.clone(), CONTROL),
                memory.clone(),
                "control/projection-ready.json",
                10_000,
            )
            .unwrap();
            let routed = || {
                d.objects
                    .read()
                    .unwrap()
                    .0
                    .record_for(&intent.tenant_id)
                    .is_some()
            };
            let ready = |live: Value, inventory: &aca::Observed| {
                let generation = std::cell::Cell::new(0);
                ready_create(
                    &d.ops,
                    &store,
                    intent,
                    &publisher,
                    "backend-t",
                    &validator,
                    || NOW,
                    &bound,
                    |asked| {
                        assert_eq!(asked, bound);
                        generation.set(d.objects.read().unwrap().0.generation());
                        Ok(Some(live.clone()))
                    },
                    |url| {
                        assert_eq!(url.host_str(), Some(fqdn.as_str()));
                        let g = generation.get();
                        Ok(
                            json!({"status": "ready", "mode": "writer", "epoch": claim.epoch,
                            "generation": g, "minimum_generation": g,
                            "admission": "pending", "operation_id": op}),
                        )
                    },
                    |asked, served_fqdn| {
                        assert_eq!(asked, bound);
                        assert_eq!(served_fqdn, fqdn);
                        Ok(Some(inventory.clone()))
                    },
                    |record| {
                        assert_eq!(record.head.as_ref().unwrap().manifest_sha256, manifest);
                        Ok(manifest.clone())
                    },
                    None,
                    None,
                    |_, _| panic!("an unsigned readiness presents no envelope"),
                    Some(&p),
                    |_, _| panic!("a create without an installer observes no install"),
                )
            };

            // A launch or secret changed since delivery proves nothing.
            let mut renamed = app.clone();
            renamed["properties"]["configuration"]["secrets"] = json!([{"name": "other"}]);
            let mut extra = app.clone();
            extra["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": "extra"}));
            let mut image = app.clone();
            image["properties"]["template"]["containers"][0]["image"] = json!(format!(
                "example.azurecr.io/vlite@sha256:{}",
                "1".repeat(64)
            ));
            let mut args = app.clone();
            args["properties"]["template"]["containers"][0]["args"] = json!(["--unbound"]);
            for changed in [renamed, extra, image, args] {
                let error = ready(changed.clone(), &writer).unwrap_err();
                assert_eq!(error.code, "seed_key_provenance_unproven", "{changed}");
                assert!(!routed());
            }

            // The first app GET was exact, but the later app or running revision changed.
            let mut revision = writer.clone();
            let aca::Revisions::Complete(active) = &mut revision.revisions else {
                unreachable!()
            };
            active[0].config_digest = "d".repeat(64);
            let mut changed = writer.clone();
            changed.config_digest = "e".repeat(64);
            let mut drift = writer.clone();
            drift.mounts = true;
            for inventory in [revision, changed, drift] {
                let error = ready(app.clone(), &inventory).unwrap_err();
                assert_eq!(error.code, "readiness_unproven");
                assert!(!routed());
            }

            let (proof, route) = ready(app, &writer).unwrap();
            assert_eq!(route.writer, format!("https://{fqdn}"));
            assert_eq!(route.tenant, intent.tenant_id);
            assert_eq!(route.read_routing, control_state::ReadRouting::WriterOnly);
            assert!(route.reader.is_none());
            assert_eq!(proof.operation_id, op);
            assert_eq!(proof.route_digest, control_state::route_digest(&route));
            assert!(!proof.clocked);
            assert!(!routed());

            d.ops.acknowledge_delivery(&op, 1, &validator).unwrap();
            let delivered = d.ops.delivered(&op).unwrap();
            let error = activate_create(
                &d.ops,
                &d.objects,
                &guards,
                intent,
                &route,
                &proof,
                &delivered,
                NOW,
                || Ok(NOW),
            )
            .unwrap_err();
            assert_eq!(error.code, "serving_freshness_unproven");
            assert!(!routed());
        }

        #[test]
        fn restart_only_reads_back_and_never_resends_or_takes_names_as_proof() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let sent = delivered(&d);
            drop(d);
            let d = open(&memory, dir.path());

            let bound = arm([found(&live(&sent))]);
            assert_eq!(run(&d, &bound).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&bound), ["GET"]);

            let mut foreign = live(&sent);
            foreign["properties"]["template"]["containers"][0]["image"] = json!(format!(
                "example.azurecr.io/vlite@sha256:{}",
                "1".repeat(64)
            ));
            let mut unnamed = live(&sent);
            unnamed["properties"]["configuration"]["secrets"] = json!([]);
            let mut moved = live(&sent);
            moved["properties"]["environmentId"] = json!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/managedEnvironments/other"
            );
            let mut unowned = live(&sent);
            unowned["tags"]["vlite-tenant"] = json!("vlite-tenant:other");
            let mut other_id = live(&sent);
            other_id["id"] = json!(format!("{WRITER}-other"));
            let mut extra = live(&sent);
            extra["properties"]["template"]["initContainers"] = json!([{"name":"unbound"}]);
            for app in [foreign, unnamed, moved, unowned, other_id, extra] {
                let arm = arm([found(&app)]);
                assert_eq!(
                    run(&d, &arm).unwrap_err().code,
                    "writer_key_delivery_target_unproven"
                );
                assert_eq!(methods(&arm), ["GET"]);
            }
            for reply in [status(404), status(500), Err(conflict("lost", "lost"))] {
                let arm = arm([reply]);
                assert_eq!(
                    run(&d, &arm).unwrap_err().code,
                    "writer_key_delivery_unconfirmed"
                );
                assert_eq!(methods(&arm), ["GET"]);
            }
        }

        #[test]
        fn lost_or_failed_create_is_unconfirmed_and_never_retried() {
            for failure in [status(500), Err(conflict("lost", "lost"))] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                staged(&d);
                let first = arm([status(404), failure]);
                assert_eq!(
                    run(&d, &first).unwrap_err().code,
                    "writer_key_delivery_unconfirmed"
                );
                assert_eq!(methods(&first), ["GET", "PUT"]);
                drop(d);
                let d = open(&memory, dir.path());
                let again = arm([status(404)]);
                assert_eq!(
                    run(&d, &again).unwrap_err().code,
                    "writer_key_delivery_unconfirmed"
                );
                assert_eq!(methods(&again), ["GET"]);
            }
        }

        #[test]
        fn ambiguous_intent_create_sends_nothing_and_then_only_reconciles() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            memory.fault(Op::Put, DELIVERY, Fault::After, 0, 1);
            // The landed-but-unacknowledged intent may have been anyone's:
            // read the app back, never send.
            let first = arm([status(404), status(404)]);
            assert_eq!(
                run(&d, &first).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert_eq!(methods(&first), ["GET", "GET"]);
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_some());
            let again = arm([status(404)]);
            assert_eq!(
                run(&d, &again).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert_eq!(methods(&again), ["GET"]);
        }

        #[test]
        fn existing_or_unreadable_target_is_never_written_or_journaled() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let before = memory.names();
            for reply in [
                found(&json!({"properties": {}})),
                status(403),
                status(200),
                Err(conflict("lost", "lost")),
            ] {
                let arm = arm([reply]);
                assert_eq!(
                    run(&d, &arm).unwrap_err().code,
                    "writer_key_delivery_target_unproven"
                );
                assert_eq!(methods(&arm), ["GET"]);
            }
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_none());
            assert_eq!(memory.names(), before);
        }

        #[test]
        fn tampered_original_commitment_intent_or_link_sends_nothing() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            delivered(&d);
            let id = Operations::operation_id(CLI_ACTOR, "contoso");
            let silent = |d: &Deployments, deployment: &str| {
                let arm = arm([]);
                let code = deliver(d, deployment, &fence(d), &arm, None, None, |_| {
                    panic!("a refused delivery must not connect to the archive")
                })
                .unwrap_err()
                .code;
                assert!(arm.sent.borrow().is_empty());
                code
            };

            let intent = d.ops.name(&id, DELIVERY);
            let recorded = memory.raw(&intent).unwrap();
            let mut changed: Value = serde_json::from_slice(&recorded).unwrap();
            changed["projected_sha256"] = json!(sha("rotated"));
            memory.set_raw(&intent, changed.to_string().as_bytes());
            assert_eq!(silent(&d, "contoso"), "writer_key_delivery_intent_mismatch");
            memory.set_raw(&intent, &recorded);

            let p = key_path(dir.path(), "contoso");
            let bytes = fs::read(&p).unwrap();
            let mut tampered = bytes.clone();
            tampered[40] ^= 1;
            fs::write(&p, &tampered).unwrap();
            assert_eq!(silent(&d, "contoso"), "seed_key_custody_unproven");
            fs::write(&p, &bytes).unwrap();

            let record = d.ops.name(&id, "seed-key-custody.json");
            let commitment = memory.raw(&record).unwrap();
            memory.set_raw(&record, b"{}");
            assert_eq!(silent(&d, "contoso"), "seed_key_custody_unproven");
            memory.set_raw(&record, &commitment);

            // No admin custody, or no linked create: nothing to deliver.
            let unlocked = Deployments::new(memory.clone(), CONTROL, PREFIX);
            assert_eq!(silent(&unlocked, "contoso"), "seed_key_custody_unproven");
            assert_eq!(silent(&d, "fabrikam"), "deployment_link_unbound");
            assert_eq!(memory.raw(&intent).unwrap(), recorded);
            no_key_stored(&memory, &bytes[32..]);
        }

        /// Opt-in only: an absolute path naming a directory that does not
        /// yet exist. When set, the installer test below exports the
        /// product-generated install fixture there (Linux only) after all its
        /// assertions pass; unset, nothing is written outside temporary
        /// directories. See the PRD's candidate-C fixture section.
        const FIXTURE_DIR: &str = "VLITE_TEST_SEED_INSTALL_FIXTURE_DIR";

        /// Creates `dir` fresh (never an existing name, link or directory)
        /// owner-only, and each file in it create-only, unfollowed, 0600.
        fn export_install_fixture(dir: &Path, files: &[(&str, &[u8])]) -> std::io::Result<()> {
            use std::io::Write;
            use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
            if !dir.is_absolute() {
                return Err(std::io::ErrorKind::InvalidInput.into());
            }
            fs::DirBuilder::new().mode(0o700).create(dir)?;
            let meta = fs::symlink_metadata(dir)?;
            // SAFETY: `geteuid` has no preconditions and cannot fail.
            if !meta.is_dir()
                || meta.mode() & 0o077 != 0
                || meta.uid() != unsafe { libc::geteuid() }
            {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            for (name, bytes) in files {
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                    .open(dir.join(name))?;
                file.write_all(bytes)?;
                file.sync_all()?;
            }
            fs::File::open(dir)?.sync_all()
        }

        #[test]
        fn the_install_fixture_export_takes_only_a_fresh_private_directory() {
            use std::os::unix::fs::MetadataExt;
            let root = seed_tests::private_dir();
            let fresh = root.path().join("fixture");
            export_install_fixture(&fresh, &[("a", b"1"), ("b", b"2")]).unwrap();
            assert_eq!(fs::metadata(&fresh).unwrap().mode() & 0o777, 0o700);
            for name in ["a", "b"] {
                assert_eq!(
                    fs::metadata(fresh.join(name)).unwrap().mode() & 0o777,
                    0o600
                );
            }
            // An existing directory, file or link (even dangling) is refused
            // and left as it was; so is a relative path.
            let existing = root.path().join("existing");
            fs::create_dir(&existing).unwrap();
            fs::set_permissions(&existing, fs::Permissions::from_mode(0o700)).unwrap();
            let link = root.path().join("link");
            std::os::unix::fs::symlink(root.path().join("absent"), &link).unwrap();
            for refused in [&existing, &fresh.join("a"), &link] {
                assert_eq!(
                    export_install_fixture(refused, &[("a", b"x")])
                        .unwrap_err()
                        .kind(),
                    std::io::ErrorKind::AlreadyExists
                );
            }
            assert!(fs::read_dir(&existing).unwrap().next().is_none());
            assert_eq!(fs::read(fresh.join("a")).unwrap(), b"1");
            assert!(!root.path().join("absent").exists());
            assert_eq!(
                export_install_fixture(Path::new("relative"), &[])
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::InvalidInput
            );
            // A repeated file name never overwrites the one just written.
            let twice = root.path().join("twice");
            assert_eq!(
                export_install_fixture(&twice, &[("a", b"1"), ("a", b"2")])
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::AlreadyExists
            );
            assert_eq!(fs::read(twice.join("a")).unwrap(), b"1");
        }

        /// Candidate C: a create declaring its own generated seed installer
        /// receives, in its one create, the key, then exactly its bundle,
        /// then its writer's freshly minted startup token (W-AUTH); the
        /// journal binds the bundle digest (never the token) and readiness
        /// provenance requires the live app to still name exactly those
        /// eight secrets on the retained launch.
        #[test]
        fn an_installer_create_sends_the_key_then_its_exact_bundle_once() {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let id = stage_installer(&d).operation_id;
            assert_eq!(id, op);
            let key = fs::read(key_path(dir.path(), "contoso")).unwrap()[32..].to_vec();
            let name = view(&d, "contoso").unwrap()["writer_key"]["reference"]
                .as_str()
                .unwrap()
                .split('@')
                .next()
                .unwrap()
                .to_owned();
            let handoff = d.handoff().unwrap();
            let bundle_name = aca::seed_bundle_name(&id).unwrap();
            // No bundle exists before its install is a journaled step.
            assert_eq!(
                seed::install::bundle(&d.ops, handoff, &id)
                    .unwrap_err()
                    .code,
                "seed_install_unauthorized"
            );

            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            let bundle = seed::install::bundle(&d.ops, handoff, &id).unwrap();
            let authorized: Value = serde_json::from_slice(&bundle).unwrap();
            let journal = d.ops.journal(&id).unwrap();
            let step = journal
                .steps
                .iter()
                .find(|s| s.action.operation == "seed-install")
                .unwrap();
            assert_eq!(
                (
                    &authorized["authorization"]["attempt"],
                    &authorized["authorization"]["step"],
                    &authorized["authorization"]["request_digest"],
                    &authorized["authorization"]["writer"],
                ),
                (
                    &json!("admin-seed"),
                    &json!(step.sequence),
                    &json!(step.action.request_digest),
                    &json!(WRITER.to_ascii_lowercase()),
                )
            );
            // Authorized but unsettled, readiness provenance already names
            // the exact completion the live writer must report: settlement
            // is not a precondition of observing the install.
            let receipt = seed::published(&d.ops, handoff, &id).unwrap().receipt;
            let expected = seed::install::expected_completion(
                &d.ops.journal(&id).unwrap(),
                &id,
                WRITER,
                &receipt,
                &bundle,
            )
            .unwrap();
            let unsettled = provenance(&d.ops, handoff, &id, WRITER).unwrap().unwrap();
            assert_eq!(
                unsettled.completion(),
                Some((expected.as_slice(), receipt.lineage))
            );
            let body: Value =
                serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let secrets = body["properties"]["configuration"]["secrets"]
                .as_array()
                .unwrap();
            assert_eq!(
                secrets[..2],
                [
                    json!({"name": name, "value": hex(&key)}),
                    json!({"name": bundle_name, "value": String::from_utf8(bundle.clone()).unwrap()})
                ]
            );
            // Third, the writer's own startup token: generated for this one
            // create, inert 64 lowercase hex, never the key, never stored.
            let token_name = aca::seed_token_name(&id).unwrap();
            assert_eq!(secrets.len(), 8);
            for (secret, (path, name)) in
                secrets[3..].iter().zip(seed::custody::runtime::layout(&id))
            {
                assert_eq!(secret["name"], name);
                let file: Value = serde_json::from_str(secret["value"].as_str().unwrap()).unwrap();
                assert!(file.is_object(), "{path}");
                assert!(
                    !body["properties"]["template"]["initContainers"]
                        .to_string()
                        .contains(&name)
                );
            }
            assert_eq!(secrets[2].as_object().unwrap().len(), 2);
            assert_eq!(secrets[2]["name"], json!(token_name));
            let token = secrets[2]["value"].as_str().unwrap().to_owned();
            assert!(
                token.len() == 64
                    && token
                        .bytes()
                        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    && token != hex(&key)
            );
            let main = &body["properties"]["template"]["containers"][0];
            assert_eq!(main["args"], aca::seed_launch_args(true));
            assert!(
                !body["properties"]["template"]["initContainers"]
                    .to_string()
                    .contains(&token_name)
            );
            for stored in memory.names() {
                let stored = memory.raw(&stored).unwrap();
                assert!(!String::from_utf8_lossy(&stored).contains(&token));
            }
            assert_eq!(
                aca::seed_install_operation(&body).as_deref(),
                Some(id.as_str())
            );
            let intent: Value =
                serde_json::from_slice(&memory.raw(&d.ops.name(&id, DELIVERY)).unwrap()).unwrap();
            assert_eq!(intent["schema"], "vlite.writer-key-delivery/3");
            assert_eq!(intent["bundle_name"], json!(bundle_name));
            assert_eq!(intent["bundle_digest"], json!(sha256_hex(&bundle)));
            no_key_stored(&memory, &key);

            // The installer of this bundle writes exactly that completion.
            #[cfg(target_os = "linux")]
            let (_install_dirs, observation) = {
                let source = seed_tests::private_dir();
                let path = source.path().join("bundle.json");
                fs::write(&path, &bundle).unwrap();
                let data = seed_tests::private_dir();
                let target = data.path().join("vectors.vlite");
                seed::install::install(&path, data.path(), &target, &id, &hex(&key)).unwrap();
                let completed = fs::read(seed::install::completion_path(&target).unwrap()).unwrap();
                assert_eq!(completed, expected);
                // What the writer serving that database reports.
                let observation =
                    seed::install::seed_install_report(&target, Some(receipt.lineage), true)
                        .unwrap();
                assert_eq!(
                    observation,
                    json!({
                        "completion_base64": BASE64_STANDARD.encode(&expected),
                        "database_lineage": receipt.lineage,
                    })
                );
                ((source, data), observation)
            };

            // The writer's bound readback settles the step to this bundle
            // (delivery evidence); the expected completion is unchanged.
            fs::remove_file(dir.path().join("tenant-gateway-public.json")).unwrap();
            let readback = self::arm([found(&live(&body))]);
            assert_eq!(
                deliver(
                    &d,
                    "contoso",
                    &fence(&d),
                    &readback,
                    None,
                    None,
                    |_| panic!("a stored dispatch must not reconnect to the archive")
                )
                .unwrap(),
                Delivery::NamesPresent
            );
            assert_eq!(methods(&readback), ["GET"]);
            assert!(seed::install::settled(
                &d.ops.journal(&id).unwrap(),
                &id,
                WRITER,
                &receipt,
                &bundle,
            ));
            let p = provenance(&d.ops, handoff, &id, WRITER).unwrap().unwrap();
            assert_eq!(p.completion(), Some((expected.as_slice(), receipt.lineage)));
            // Another writer's install has no authorized completion.
            assert!(
                seed::install::expected_completion(
                    &d.ops.journal(&id).unwrap(),
                    &id,
                    &format!("{WRITER}2"),
                    &receipt,
                    &bundle,
                )
                .is_none()
            );
            assert!(p.observed(&live(&body)));
            let mut missing_config = live(&body);
            missing_config["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .pop();
            assert!(!p.observed(&missing_config));
            let mut tokenless = live(&body);
            tokenless["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .remove(2);
            let mut key_only = tokenless.clone();
            key_only["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .truncate(1);
            let mut swapped = live(&body);
            swapped["properties"]["configuration"]["secrets"]
                .as_array_mut()
                .unwrap()
                .swap(1, 2);
            let mut unprojected = live(&body);
            unprojected["properties"]["template"]["volumes"]
                .as_array_mut()
                .unwrap()
                .pop();
            let mut uninstalled = live(&body);
            uninstalled["properties"]["template"]
                .as_object_mut()
                .unwrap()
                .remove("initContainers");
            assert!(!p.observed(&tokenless));
            assert!(!p.observed(&key_only));
            assert!(!p.observed(&swapped));
            assert!(!p.observed(&unprojected));
            assert!(!p.observed(&uninstalled));

            // A journal whose bundle digest differs is never provenance.
            let path = d.ops.name(&id, DELIVERY);
            let recorded = memory.raw(&path).unwrap();
            let mut edited: Value = serde_json::from_slice(&recorded).unwrap();
            edited["bundle_digest"] = json!("0".repeat(64));
            memory.set_raw(&path, edited.to_string().as_bytes());
            assert_eq!(
                provenance(&d.ops, handoff, &id, WRITER)
                    .map(|_| ())
                    .unwrap_err()
                    .code,
                "seed_key_provenance_unproven"
            );
            memory.set_raw(&path, &recorded);

            // The one create is never resent.
            let again = self::arm([]);
            assert_ne!(run(&d, &again).ok(), Some(Delivery::Dispatched));
            assert!(methods(&again).iter().all(|m| m != "PUT"));

            // Only after every assertion: the opt-in fixture export. The key
            // is written only to its private file, never printed.
            if let Some(out) = std::env::var_os(FIXTURE_DIR) {
                let manifest = json!({
                    "schema": "vlite.test-seed-install-fixture/1",
                    "operation_id": id,
                    "writer": WRITER.to_ascii_lowercase(),
                    "database_lineage": receipt.lineage,
                    "bundle_sha256": sha256_hex(&bundle),
                    "completion_sha256": sha256_hex(&expected),
                    "files": {
                        "bundle": "bundle.json",
                        "encryption_key_hex": "encryption-key.hex",
                        "operation_id": "operation-id",
                        "expected_completion": "expected-completion.json",
                        "expected_observation": "expected-observation.json",
                    },
                });
                let operation = id.clone();
                let key_hex = hex(&key);
                let observation = observation.to_string();
                let manifest = manifest.to_string();
                export_install_fixture(
                    Path::new(&out),
                    &[
                        ("bundle.json", &bundle),
                        ("encryption-key.hex", key_hex.as_bytes()),
                        ("operation-id", operation.as_bytes()),
                        ("expected-completion.json", &expected),
                        ("expected-observation.json", observation.as_bytes()),
                        ("manifest.json", manifest.as_bytes()),
                    ],
                )
                .unwrap_or_else(|e| panic!("{FIXTURE_DIR}: export refused: {:?}", e.kind()));
            }
        }

        /// Opt-in only, like [`FIXTURE_DIR`]: an absolute path naming a
        /// directory that does not yet exist. When set, the validator
        /// readiness test below exports there the install fixture together
        /// with the operation's own validator, its automatic signer and the
        /// pending control projection its readiness published.
        const VALIDATOR_FIXTURE_DIR: &str = "VLITE_TEST_SEED_INSTALL_VALIDATOR_FIXTURE_DIR";

        /// Opt-in only: a validator fixture directory exported above, and an
        /// absolute path that does not yet exist for a fresh envelope of its
        /// captured principal (see the re-sign test).
        const ENVELOPE_FIXTURE_DIR: &str = "VLITE_TEST_VALIDATOR_ENVELOPE_FIXTURE_DIR";
        const ENVELOPE_OUT: &str = "VLITE_TEST_VALIDATOR_ENVELOPE_OUT";
        const VALIDATOR_FIXTURE_SCHEMA: &str = "vlite.test-seed-install-validator-fixture/1";
        const AUDIENCE: &str = "backend-t";
        /// The longest witness budget a trust file admits: the exported
        /// pending projection admits the validator for at most this long
        /// after a writer first reads it.
        const FIXTURE_S_CTL_MS: u64 = 3_600_000;

        fn wall_ms() -> u64 {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
        }

        /// The claims of `token`, after `verifier` accepts it at `now`.
        fn verified_claims(
            verifier: &crate::server::principal_envelope::Verifier,
            token: &str,
            now: u64,
        ) -> (
            Arc<credentials::Grant>,
            crate::server::principal_envelope::Claims,
        ) {
            let grant = verifier.verify(token, now).unwrap();
            let payload = token.split('.').nth(2).unwrap();
            let claims = serde_json::from_slice(
                &base64::Engine::decode(&base64::prelude::BASE64_URL_SAFE_NO_PAD, payload).unwrap(),
            )
            .unwrap();
            (grant, claims)
        }

        #[test]
        fn installer_bootstrap_refuses_a_foreign_authority_without_creating_the_writer() {
            use crate::server::authority::AuthorityStore;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            stage_installer(&d);
            let store = AuthorityStore::new(memory, linked(1).prefix);
            let before = store
                .create("fedcba9876543210", "foreign", "0000000000000012")
                .unwrap();
            let arm = arm([status(404), status(201)]);
            assert_eq!(
                run(&d, &arm).unwrap_err().code,
                "authority_identity_mismatch"
            );
            assert_eq!(methods(&arm), ["GET"]);
            assert_eq!(store.read().unwrap().etag, before.etag);
            assert!(d.ops.get(&d.ops.name(&op, DELIVERY)).unwrap().is_none());
        }

        fn issue_validator(d: &Deployments, intent: &Intent) -> CandidateGrant {
            let t = wall_ms();
            let grant = CandidateGrant {
                name: "initial".into(),
                operations: vec!["read".into()],
                graphs: None,
                expires_unix_ms: t + 30 * 24 * 3_600_000,
            };
            publish_candidate(&d.ops, &d.objects, intent, &grant, t).unwrap();
            grant
        }

        fn stage_installer(d: &Deployments) -> Intent {
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let accepted =
                reserved_with(d, "contoso", |p| seed_tests::create::installer_for(p, &op));
            seed_writer(d, None, CLI_ACTOR, "contoso", None).unwrap();
            issue_validator(d, &accepted.intent);
            accepted.intent
        }

        #[test]
        fn installer_storage_loss_after_seeding_blocks_delivery_and_cannot_be_repaired_by_create() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let op = &intent.operation_id;
            let before = d.ops.journal(op).unwrap();
            let claims: Vec<_> = memory
                .names()
                .into_iter()
                .filter(|n| n.contains("/writer-storage/") || n.ends_with("/writer-storage.json"))
                .collect();
            assert_eq!(claims.len(), 3);
            let arm = arm([]);
            for name in claims {
                let bytes = memory.raw(&name).unwrap();
                let mut foreign: Value = serde_json::from_slice(&bytes).unwrap();
                foreign["operation_id"] = json!("b".repeat(32));
                for change in [Some(foreign.to_string()), Some("{}".into()), None] {
                    match &change {
                        Some(value) => memory.set_raw(&name, value.as_bytes()),
                        None => memory.remove(&name),
                    }
                    assert_eq!(run(&d, &arm).unwrap_err().code, "writer_storage_conflict");
                    let input =
                        request_with("contoso", |p| seed_tests::create::installer_for(p, op));
                    let err = accept(&d, CLI_ACTOR, Kind::Create, None, input, NOW).unwrap_err();
                    assert_eq!(err.code, "writer_storage_conflict");
                    assert_eq!(memory.raw(&name), change.map(String::into_bytes));
                }
                memory.set_raw(&name, &bytes);
            }
            assert!(methods(&arm).is_empty());
            assert!(arm.associated.borrow().is_empty());
            assert_eq!(d.ops.journal(op).unwrap(), before);
            assert!(d.ops.get(&d.ops.name(op, DELIVERY)).unwrap().is_none());
        }

        #[test]
        fn installer_storage_lost_during_delivery_intent_never_sends_or_retries_the_put() {
            use crate::server::cloud_backup::fake::Op;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let share = memory
                .names()
                .into_iter()
                .find(|n| n.contains("/writer-storage/shares/"))
                .unwrap();
            let store = memory.clone();
            memory.hook(Op::Put, DELIVERY, move || store.remove(&share));
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap_err().code, "writer_storage_conflict");
            assert_eq!(methods(&first), ["GET"]);
            assert!(
                d.ops
                    .get(&d.ops.name(&intent.operation_id, DELIVERY))
                    .unwrap()
                    .is_some()
            );
            let retry = arm([status(404)]);
            assert_eq!(
                run(&d, &retry).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert_eq!(methods(&retry), ["GET"]);
        }

        #[test]
        fn installer_needs_its_published_validator_before_dispatch() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            reserved_with(&d, "contoso", |p| seed_tests::create::installer_for(p, &op));
            seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap_err().code, "validator_unbound");
            assert!(methods(&arm).is_empty());
            assert_eq!(unresolved(&d, &op), 0);
            assert!(d.ops.get(&d.ops.name(&op, DELIVERY)).unwrap().is_none());
        }

        /// ITEM-010: the generated installer's writer identity is proven
        /// once, before any journal step, intent, file or request; an
        /// unproven one records and sends nothing.
        #[test]
        fn installer_proves_its_writer_identity_before_recording_or_sending() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let journal = d.ops.journal(&intent.operation_id).unwrap().steps.len();
            let arm = Arm {
                unassociated: true,
                ..arm([status(404), status(201)])
            };
            assert_eq!(
                run(&d, &arm).unwrap_err().code,
                "identity_association_unproven"
            );
            assert!(methods(&arm).is_empty());
            assert_eq!(
                *arm.associated.borrow(),
                [(
                    format!("https://management.azure.com{WRITER}?api-version=2026-07-01"),
                    linked(1).writer_identities[0].clone()
                )]
            );
            assert_eq!(unresolved(&d, &intent.operation_id), 0);
            assert_eq!(
                d.ops.journal(&intent.operation_id).unwrap().steps.len(),
                journal
            );
            assert!(
                memory
                    .raw(&d.ops.name(&intent.operation_id, DELIVERY))
                    .is_none()
            );
        }

        #[test]
        fn installer_projection_is_pending_for_the_bound_writer_and_validator() {
            use crate::server::tenant_provisioning::projection;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let arm = arm([status(404), status(201)]);
            let archive = Arc::new(Memory::default());
            let control = Arc::new(Memory::default());
            let expected = linked(1);
            let destination = expected.control_projection.as_ref().unwrap();
            let result = deliver(&d, "contoso", &fence(&d), &arm, None, None, |target| {
                let store = if target.container == destination.container {
                    assert_eq!(
                        target.coordination_container,
                        destination.coordination_container
                    );
                    &control
                } else {
                    assert_eq!(target.container, expected.container);
                    assert_eq!(
                        target.coordination_container,
                        expected.coordination_container
                    );
                    &archive
                };
                Ok(cloud_backup::Sets::new(
                    store.clone(),
                    store.clone(),
                    true,
                    target.prefix.clone(),
                ))
            })
            .unwrap();
            assert_eq!(result, Delivery::Dispatched);
            assert_eq!(
                *arm.associated.borrow(),
                [(
                    arm.sent.borrow()[0].1.clone(),
                    linked(1).writer_identities[0].clone()
                )]
            );
            assert_eq!(
                AuthorityStore::new(archive.clone(), expected.prefix)
                    .read()
                    .unwrap()
                    .record
                    .scope_id,
                intent.tenant_id
            );
            let body: Value =
                serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let trust: Value = serde_json::from_str(
                body["properties"]["configuration"]["secrets"][3]["value"]
                    .as_str()
                    .unwrap(),
            )
            .unwrap();
            let object = trust["control_projection"]["store"]["object"]
                .as_str()
                .unwrap();
            let path = format!("{}{object}", destination.prefix);
            assert!(memory.raw(&path).is_none() && archive.raw(&path).is_none());
            let reader = projection::Reader::new(
                control,
                path,
                &intent.tenant_id,
                trust["s_ctl_ms"].as_u64().unwrap(),
                None,
            )
            .unwrap();
            reader.poll().unwrap();
            let projection = reader.current().unwrap();
            let lineage = recorded_seed(&d.ops.journal(&intent.operation_id).unwrap())
                .unwrap()
                .lineage;
            assert!(projection.serves(
                Some(&intent.tenant_id),
                trust["audience"].as_str().unwrap(),
                Some(lineage)
            ));
            let validator = d
                .ops
                .delivery(&intent.operation_id)
                .unwrap()
                .unwrap()
                .credential_id;
            projection
                .admit_grant(
                    &d.objects
                        .read()
                        .unwrap()
                        .0
                        .live_grant(&validator, wall_ms())
                        .unwrap(),
                )
                .unwrap();
            assert_eq!(
                projection.pending_operation(),
                Some(intent.operation_id.as_str())
            );
            assert_eq!(
                projection.source_generation(),
                d.objects.read().unwrap().0.generation()
            );
            assert!(
                d.objects
                    .read()
                    .unwrap()
                    .0
                    .record_for(&intent.tenant_id)
                    .is_none()
            );
        }

        #[test]
        fn pending_cursor_advances_past_a_failed_candidate_and_wraps() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            d.legacy_refresh = true;
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            let first = arm([status(404), status(201)]);
            run(&d, &first).unwrap();
            d.refresh_next(&mut String::new(), |_, _| panic!("not acknowledged"))
                .unwrap();
            let candidate = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, candidate.generation, &candidate.credential_id)
                .unwrap();
            let other = staged_other(&d);
            let mut cursor = op.clone();
            memory.fault(
                Op::Get,
                &d.ops.name(&other, "delivery.json"),
                Fault::Before,
                0,
                1,
            );
            let mut calls = 0;
            for attempt in 0..2 {
                let result = d.refresh_next(&mut cursor, |_, selected| {
                    assert_eq!(selected, &intent);
                    calls += 1;
                    Ok(())
                });
                assert_eq!(result.is_err(), attempt == 0);
                assert_eq!(cursor, op);
                assert_eq!(calls, attempt + 1);
            }
        }

        #[test]
        fn writer_renewal_never_authorizes_legacy_refresh_or_a_pending_installer() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            run(&d, &arm([status(404), status(201)])).unwrap();
            let candidate = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, candidate.generation, &candidate.credential_id)
                .unwrap();
            let other = staged_other(&d);
            let renewal = |digest: &str| {
                bootstrap_writer::Renewal::new(
                    serde_json::from_value(renewal_request(
                        "11111111-2222-4333-8444-555555555555",
                        digest,
                    ))
                    .unwrap(),
                )
                .unwrap()
            };
            // Renewal-only configuration: an approved installer and a
            // recorded delivery are never refreshed by the legacy path.
            d.legacy_refresh = false;
            d.installer_delivery_approvals
                .insert(op.clone(), intent.request_digest.clone());
            let renewals = BTreeMap::from([(other.clone(), renewal(&"0".repeat(64)))]);
            d.writer_renewals = Some(("controller".into(), renewals));
            let mut renewed = Vec::new();
            let refuse = |_: &Deployments, _: &Intent| -> Result<(), ApiError> {
                panic!("no legacy refresh")
            };
            // A listed operation whose slot is still a pending installer,
            // not a disposable writer, or whose digest is stale, is refused.
            let result = d.refresh_next_with(&mut String::new(), refuse, |_, op, _| {
                renewed.push(op.to_owned());
                Ok(())
            });
            assert_eq!(result.unwrap_err().code, state_invalid().code);
            let renewals = BTreeMap::from([(op.clone(), renewal(&intent.request_digest))]);
            d.writer_renewals = Some(("controller".into(), renewals));
            let result = d.refresh_next_with(&mut String::new(), refuse, |_, op, _| {
                renewed.push(op.to_owned());
                Ok(())
            });
            assert_eq!(result.unwrap_err().code, state_invalid().code);
            assert!(renewed.is_empty());
            // Legacy behaviour is unchanged when enabled.
            d.legacy_refresh = true;
            d.writer_renewals = None;
            let mut refreshed = Vec::new();
            d.refresh_next_with(
                &mut String::new(),
                |_, next| {
                    refreshed.push(next.operation_id.clone());
                    Ok(())
                },
                |_, _, _| panic!("no renewal configured"),
            )
            .unwrap();
            assert!(refreshed.contains(&op));
        }

        fn staged_other(d: &Deployments) -> String {
            let other = reserved(d, "fabrikam").intent;
            seed_writer(d, None, CLI_ACTOR, "fabrikam", None).unwrap();
            issue_validator(d, &other);
            let id = other.operation_id;
            let delivery = d.ops.delivery(&id).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&id, delivery.generation, &delivery.credential_id)
                .unwrap();
            id
        }

        #[test]
        fn pending_batches_rotate_without_repeating_or_skipping_installers() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            d.legacy_refresh = true;
            for index in 0..=PENDING_BATCH {
                let key = format!("tenant-{index}");
                let op = Operations::operation_id(CLI_ACTOR, &key);
                let intent = reserved_with(&d, &key, |p| {
                    bound_installer(p, &op);
                    installer_share(p, &key, "account", &key, false);
                })
                .intent;
                seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
                issue_validator(&d, &intent);
                let delivery = d.ops.delivery(&op).unwrap().unwrap();
                d.ops
                    .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                    .unwrap();
                d.installer_delivery_approvals
                    .insert(op, intent.request_digest);
            }
            let mut cursor = String::new();
            let mut selected = Vec::new();
            for tick in 1..=2 {
                d.refresh_next(&mut cursor, |_, next| {
                    selected.push(next.operation_id.clone());
                    Ok(())
                })
                .unwrap();
                assert_eq!(selected.len(), tick * PENDING_BATCH);
                assert_eq!(selected.last(), Some(&cursor));
            }
            let expected: Vec<_> = d
                .installer_delivery_approvals
                .keys()
                .cycle()
                .take(selected.len())
                .cloned()
                .collect();
            assert_eq!(selected, expected);
        }

        #[test]
        fn automatic_install_requires_exact_operator_approval_and_proofs_before_arm() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            d.legacy_refresh = true;
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            let arm = arm([status(404), status(201)]);
            let proofs = worker::installer_test_proofs();
            let dispatch = |d: &Deployments, proofs: &worker::Proofs| {
                d.deliver_approved(&intent, proofs, |_, approval| {
                    run_with_approval(d, &arm, Some(approval)).map(drop)
                })
            };
            d.installer_delivery_approvals
                .insert(op.clone(), intent.request_digest.clone());
            assert_eq!(
                dispatch(&d, &proofs).unwrap_err().code,
                "credential_delivery_unacknowledged"
            );
            let delivery = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                .unwrap();
            d.installer_delivery_approvals.clear();
            d.refresh_next(&mut String::new(), |_, _| panic!("no operator approval"))
                .unwrap();
            d.installer_delivery_approvals
                .insert(op.clone(), "0".repeat(64));
            assert!(dispatch(&d, &proofs).is_err());
            d.installer_delivery_approvals
                .insert(op.clone(), intent.request_digest.clone());
            assert_eq!(
                dispatch(&d, &worker::Proofs::production(dir.path(), None, NOW))
                    .unwrap_err()
                    .code,
                "qualification_missing"
            );
            let record = dir.path().join(aca::preflight_evidence::RECORD);
            fs::create_dir_all(record.parent().unwrap()).unwrap();
            fs::write(record, json!({
                "schema": "vlite.tenant-preflight/1",
                "environment": STORAGE.split("/storages/").next().unwrap(),
                "qualification": {"images": [format!("registry/image@sha256:{}", "a".repeat(64))],
                    "evidence_sha256": "b".repeat(64), "qualified_by": "fixture", "expires_unix_ms": NOW + 1}
            }).to_string()).unwrap();
            assert_eq!(
                dispatch(&d, &worker::Proofs::production(dir.path(), None, NOW))
                    .unwrap_err()
                    .code,
                "storage_unqualified"
            );
            assert!(methods(&arm).is_empty());
            assert_eq!(unresolved(&d, &op), 0);
            d.refresh_next(&mut String::new(), |d, selected| {
                assert_eq!(selected, &intent);
                dispatch(d, &proofs)
            })
            .unwrap();
            assert_eq!(methods(&arm), ["GET", "PUT"]);
            assert_eq!(unresolved(&d, &op), 1);
            assert!(dispatch(&d, &proofs).is_err());
            assert_eq!(methods(&arm), ["GET", "PUT"]);
            assert!(
                d.objects
                    .read()
                    .unwrap()
                    .0
                    .record_for(&intent.tenant_id)
                    .is_none()
            );
        }

        #[test]
        fn automatic_install_resumes_only_its_exact_unconsumed_authorization() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            let record = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, record.generation, &record.credential_id)
                .unwrap();
            d.installer_delivery_approvals
                .insert(op.clone(), intent.request_digest.clone());
            let proofs = worker::installer_test_proofs();
            let attempt = |transport: &Arm| {
                d.deliver_approved(&intent, &proofs, |_, approval| {
                    run_with_approval(&d, transport, Some(approval)).map(drop)
                })
            };
            memory.fault(Op::Put, DELIVERY, Fault::Refuse, 0, 1);
            let interrupted = arm([status(404)]);
            assert!(attempt(&interrupted).is_err());
            assert_eq!(methods(&interrupted), ["GET"]);
            assert!(!seed::custody::delivery::recorded(&d.ops, &op).unwrap());
            let name = d.ops.name(&op, "journal.json");
            let journal = d.ops.journal(&op).unwrap();
            assert_eq!(journal.steps.len(), 2);
            let mut changed = journal.clone();
            changed.steps[1].attempt = "other".into();
            let mut wrong = journal.clone();
            wrong.steps[1].action.request_digest = "0".repeat(64);
            let mut settled = journal.clone();
            settled.steps[1].outcome = StepOutcome::Settled {
                observed: "created".into(),
            };
            let mut misnumbered = journal.clone();
            misnumbered.steps[1].sequence = 1;
            let mut duplicate = journal.clone();
            duplicate.steps.push(journal.steps[1].clone());
            let mut handle = journal.clone();
            handle.steps[1].arm_operation = Some("unexpected".into());
            let mut bad_seed = journal.clone();
            bad_seed.steps[0].action.destructive = true;
            for invalid in [
                changed,
                wrong,
                settled,
                misnumbered,
                duplicate,
                handle,
                bad_seed,
            ] {
                memory.set_raw(&name, &serde_json::to_vec(&invalid).unwrap());
                d.deliver_approved(&intent, &proofs, |_, _| panic!("foreign or settled action"))
                    .unwrap_err();
            }
            memory.set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            let path = format!(
                "{}{}",
                linked(1).prefix,
                seed::custody::runtime::CONTROL_OBJECT
            );
            let publisher = projection::Publisher::new(
                d.objects.clone(),
                memory.clone(),
                &path,
                seed::custody::runtime::S_CTL_MS,
            )
            .unwrap();
            publisher.publish(&intent.tenant_id, None, wall_ms).unwrap();
            let withdrawn = memory.raw(&path).unwrap();
            let retry = arm([status(404)]);
            assert_eq!(
                attempt(&retry).unwrap_err().code,
                "projection_pending_changed"
            );
            assert_eq!(methods(&retry), ["GET"]);
            assert_eq!(memory.raw(&path).unwrap(), withdrawn);
            assert!(!seed::custody::delivery::recorded(&d.ops, &op).unwrap());
            let validator = seed::custody::delivery::pending_validator(&d, &intent).unwrap();
            publisher
                .publish(&intent.tenant_id, Some(&validator), wall_ms)
                .unwrap();
            let mut stale = ApprovedInstaller {
                fence: fence(&d),
                validator,
            };
            stale.fence.epoch += 1;
            let recovered = arm([status(404), status(201)]);
            assert!(run_with_approval(&d, &recovered, Some(&stale)).is_err());
            assert!(methods(&recovered).is_empty());
            attempt(&recovered).unwrap();
            assert_eq!(methods(&recovered), ["GET", "PUT"]);
            assert_eq!(d.ops.journal(&op).unwrap(), journal);
            assert!(attempt(&recovered).is_err());
            assert_eq!(methods(&recovered), ["GET", "PUT"]);
        }

        #[test]
        fn cancellation_during_writer_get_cannot_settle_or_refresh_the_pending_install() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            let record = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, record.generation, &record.credential_id)
                .unwrap();
            let first = arm([status(404), status(201)]);
            run(&d, &first).unwrap();
            let path = format!(
                "{}{}",
                linked(1).prefix,
                seed::custody::runtime::CONTROL_OBJECT
            );
            let before = memory.raw(&path).unwrap();
            let sent = first.sent.borrow();
            let mut app = live(&serde_json::from_slice(sent[1].3.as_ref().unwrap()).unwrap());
            app["id"] = json!(reqwest::Url::parse(&sent[1].1).unwrap().path());
            let readback = arm([found(&app)]);
            let result = seed::custody::delivery::refresh_pending(
                &d,
                &intent,
                None,
                |target| {
                    Ok(cloud_backup::Sets::new(
                        memory.clone(),
                        memory.clone(),
                        true,
                        target.prefix.clone(),
                    ))
                },
                |evidence| {
                    evidence.read_writer(&readback)?;
                    request_cancel(&d.ops, &d.objects, &intent, NOW)?;
                    Ok(())
                },
            );
            assert_eq!(methods(&readback), ["GET"]);
            assert!(result.is_err());
            assert_eq!(before, memory.raw(&path).unwrap());
            assert_eq!(unresolved(&d, &op), 1);
        }

        #[test]
        fn renewal_requires_acknowledged_settled_delivery_and_current_custody() {
            use crate::server::tenant_provisioning::seed::custody::runtime;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let mut d = open(&memory, dir.path());
            d.legacy_refresh = true;
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            issue_validator(&d, &intent);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap(), Delivery::Dispatched);
            let path = format!("{}{}", linked(1).prefix, runtime::CONTROL_OBJECT);
            let before = memory.raw(&path).unwrap();
            let renew = |readback: &Arm| {
                seed::custody::delivery::refresh_pending(
                    &d,
                    &intent,
                    None,
                    |target| {
                        assert!(target.client_id.is_none());
                        assert_eq!(
                            target.container,
                            linked(1).control_projection.unwrap().container
                        );
                        Ok(cloud_backup::Sets::new(
                            memory.clone(),
                            memory.clone(),
                            true,
                            target.prefix.clone(),
                        ))
                    },
                    |evidence| evidence.read_writer(readback),
                )
            };
            let absent = arm([status(404)]);
            assert_eq!(
                renew(&absent).unwrap_err().code,
                "credential_delivery_unacknowledged"
            );
            assert!(methods(&absent).is_empty());
            let delivery = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                .unwrap();
            assert_eq!(
                renew(&absent).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert_eq!(methods(&absent), ["GET"]);
            assert_eq!(memory.raw(&path).unwrap(), before);
            let sent: Value =
                serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let mut app = live(&sent);
            app["id"] = json!(
                reqwest::Url::parse(&first.sent.borrow()[1].1)
                    .unwrap()
                    .path()
            );
            let mut drift = app.clone();
            drift["properties"]["template"]["containers"][0]["image"] = json!("other");
            let readback = arm([found(&drift), found(&app)]);
            assert_eq!(
                renew(&readback).unwrap_err().code,
                "writer_key_delivery_target_unproven"
            );
            assert_eq!(unresolved(&d, &op), 1);
            assert_eq!(memory.raw(&path).unwrap(), before);
            d.refresh_next(&mut String::new(), |_, current| {
                assert_eq!(current, &intent);
                renew(&readback)
            })
            .unwrap();
            assert_eq!(unresolved(&d, &op), 0);
            let settled = d.ops.journal(&op).unwrap();
            renew(&readback).unwrap();
            assert_eq!(methods(&readback), ["GET", "GET"]);
            let refreshed = memory.raw(&path).unwrap();
            assert_ne!(refreshed, before);
            assert_eq!(d.ops.journal(&op).unwrap(), settled);
            assert!(
                d.objects
                    .read()
                    .unwrap()
                    .0
                    .record_for(&intent.tenant_id)
                    .is_none()
            );
            let original = key_path(dir.path(), "contoso");
            let withheld = dir.path().join("withheld");
            fs::rename(&original, &withheld).unwrap();
            assert!(renew(&readback).is_err());
            fs::rename(&withheld, &original).unwrap();
            let name = d.ops.name(&op, DELIVERY);
            let original = memory.raw(&name).unwrap();
            let mut changed: Value = serde_json::from_slice(&original).unwrap();
            changed["projected_sha256"] = json!("a".repeat(64));
            memory.set_raw(&name, &serde_json::to_vec(&changed).unwrap());
            assert!(renew(&readback).is_err());
            assert!(seed_reserved_installer(&d, None, CLI_ACTOR, &intent).is_err());
            memory.set_raw(&name, &original);
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            assert_eq!(d.ops.journal(&op).unwrap(), settled);
            request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap();
            assert!(renew(&readback).is_err());
            d.refresh_next(&mut String::new(), |_, _| panic!("cancelled"))
                .unwrap();
            assert_eq!(memory.raw(&path).unwrap(), refreshed);
        }

        /// `ready` under `"ready":"installed"` for `writer` and `validator`,
        /// with a store connector that must never be reached: the refusal
        /// code, after asserting nothing was written.
        fn installed_refused(
            d: &Deployments,
            memory: &Memory,
            writer: &str,
            validator: &str,
        ) -> String {
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let before = memory.names();
            let error = crate::server::tenant_provisioning::ready::installed(
                d,
                &op,
                writer,
                validator,
                Some("controller-mi".into()),
                |_| panic!("no store is contacted"),
            )
            .unwrap_err();
            assert_eq!(memory.names(), before);
            error.code.to_owned()
        }

        /// `"ready":"installed"` takes no operator target or trust file: it
        /// contacts exactly the archive and control projection the
        /// generated installer's retained binding names, as the controller's
        /// identity, and only after the exact delivered writer, its
        /// acknowledged live read-only validator, the original seed and
        /// claim and the recorded installer key delivery are all proven.
        /// Loss of the reservation, claim or delivery stops the next connection.
        #[test]
        fn installed_ready_reaches_only_the_installer_bound_stores_once_proven() {
            use crate::server::tenant_provisioning::seed::custody::runtime;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let writer = format!(
                "{}/{}",
                WRITER.rsplit_once('/').unwrap().0,
                aca::bound_app_name(&op, "writer").unwrap()
            );
            let refused =
                |writer: &str, validator: &str| installed_refused(&d, &memory, writer, validator);
            let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
            // Not yet seeded under the admin claim.
            assert_eq!(
                refused(&writer, "abcdefgh2345"),
                "seed_install_unauthorized"
            );
            seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
            assert_eq!(
                refused(&writer, "abcdefgh2345"),
                "credential_delivery_unacknowledged"
            );
            issue_validator(&d, &intent);
            let validator = d.ops.delivery(&op).unwrap().unwrap().credential_id;
            assert_eq!(
                refused(&writer, &validator),
                "credential_delivery_unacknowledged"
            );
            // Delivered, but the validator is not yet acknowledged.
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap(), Delivery::Dispatched);
            assert!(
                first.sent.borrow()[1]
                    .1
                    .contains(writer.rsplit('/').next().unwrap())
            );
            assert_eq!(
                refused(&writer, &validator),
                "credential_delivery_unacknowledged"
            );
            let delivery = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                .unwrap();
            // A successful PUT alone does not establish delivery to the
            // expected app. Reconcile by a single, value-free GET.
            assert_eq!(refused(&writer, &validator), "seed_install_unproven");
            let sent: Value =
                serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let mut app = live(&sent);
            app["id"] = json!(writer);
            let readback = arm([found(&app)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            // Another well-formed validator, or any app but the delivered one.
            assert_eq!(refused(&writer, "abcdefgh2345"), "validator_unbound");
            let foreign = format!(
                "{}/{}",
                WRITER.rsplit_once('/').unwrap().0,
                aca::bound_app_name(&"f".repeat(32), "writer").unwrap()
            );
            for app in [WRITER, foreign.as_str()] {
                assert_eq!(
                    refused(app, &validator),
                    "seed_key_provenance_unproven",
                    "{app}"
                );
            }
            // A tampered delivery intent proves nothing.
            let name = d.ops.name(&op, DELIVERY);
            let original = memory.raw(&name).unwrap();
            let mut changed: Value = serde_json::from_slice(&original).unwrap();
            changed["projected_sha256"] = json!("a".repeat(64));
            memory.set_raw(&name, &serde_json::to_vec(&changed).unwrap());
            assert_eq!(refused(&writer, &validator), "seed_key_provenance_unproven");
            memory.set_raw(&name, &original);

            // Readiness observes the original signer; it must not finish
            // provisioning a missing commitment, even with the key on disk.
            let commitment = format!("{}/validators/{}.json", d.ops.prefix, intent.tenant_id);
            let committed = memory.raw(&commitment).unwrap();
            memory.remove(&commitment);
            assert_eq!(
                refused(&writer, &validator),
                "validator_signer_custody_unproven"
            );
            assert!(memory.raw(&commitment).is_none());
            memory.set_raw(&commitment, &committed);

            // Proven: the record-bound archive, then the control projection,
            // as the controller's managed identity on the public endpoint.
            // The second connection fails here, so nothing is published.
            let expected = linked(1);
            let control = expected.control_projection.clone().unwrap();
            let projection = format!("{}{}", control.prefix, runtime::CONTROL_OBJECT);
            let published = memory.raw(&projection).unwrap();
            let names = memory.names();
            let seen = RefCell::new(Vec::new());
            let error = crate::server::tenant_provisioning::ready::installed(
                &d,
                &op,
                &writer,
                &validator,
                Some("controller-mi".into()),
                |target| {
                    seen.borrow_mut().push(target.clone());
                    if seen.borrow().len() > 1 {
                        return Err(conflict("store_unreachable", "stopped before ARM"));
                    }
                    Ok(cloud_backup::Sets::new(
                        memory.clone(),
                        memory.clone(),
                        true,
                        target.prefix.clone(),
                    ))
                },
            )
            .unwrap_err();
            assert_eq!(error.code, "store_unreachable");
            assert_eq!(memory.names(), names);
            assert_eq!(memory.raw(&projection).unwrap(), published);
            let seen = seen.into_inner();
            assert_eq!(seen.len(), 2);
            let at = |t: &cloud_backup::Target| {
                (
                    t.account.clone(),
                    t.container.clone(),
                    t.coordination_container.clone(),
                    t.prefix.clone(),
                )
            };
            assert_eq!(
                at(&seen[0]),
                (
                    expected.account.clone(),
                    expected.container.clone(),
                    expected.coordination_container.clone(),
                    expected.prefix.clone()
                )
            );
            assert_eq!(
                at(&seen[1]),
                (
                    control.account,
                    control.container,
                    control.coordination_container,
                    control.prefix
                )
            );
            for target in &seen {
                assert_eq!(target.client_id.as_deref(), Some("controller-mi"));
                assert!(target.endpoint.is_none());
                assert!(matches!(
                    target.auth,
                    cloud_backup::AuthMode::ManagedIdentity
                ));
            }

            let journal = d.ops.name(&op, "journal.json");
            let acknowledgement = d.ops.name(&op, "delivery.json");
            for (path, code) in [
                (
                    acknowledgement.as_str(),
                    "credential_delivery_unacknowledged",
                ),
                (name.as_str(), "seed_key_provenance_unproven"),
                (CONTROL, "readiness_unproven"),
                (journal.as_str(), "actuator_fence_stale"),
            ] {
                let prior = memory.raw(path).unwrap();
                let error = crate::server::tenant_provisioning::ready::installed(
                    &d,
                    &op,
                    &writer,
                    &validator,
                    None,
                    |target| {
                        assert_eq!(target.container, expected.container);
                        if path == journal {
                            let held = fence(&d);
                            let stopped = crate::server::tenant_provisioning::ActuatorStopped::proven_for_test(
                                &held.attempt, held.epoch,
                            );
                            d.ops.claim(&op, "other", Some(&stopped)).unwrap();
                        } else if path == CONTROL {
                            request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap();
                        } else {
                            memory.remove(path);
                        }
                        Ok(cloud_backup::Sets::new(
                            memory.clone(), memory.clone(), true, target.prefix.clone(),
                        ))
                    },
                )
                .unwrap_err();
                assert_eq!(error.code, code);
                assert_eq!(memory.raw(&projection).unwrap(), published);
                if path == CONTROL {
                    assert_eq!(refused(&writer, &validator), "operation_not_provisionable");
                }
                if path != journal {
                    memory.set_raw(path, &prior);
                }
            }
        }

        /// An acknowledged validator without a delivered installer, and a
        /// key-only encrypted create even once delivered, derive no store.
        #[test]
        fn installed_ready_refuses_an_undelivered_installer_or_a_key_only_create() {
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let writer = format!(
                "{}/{}",
                WRITER.rsplit_once('/').unwrap().0,
                aca::bound_app_name(&op, "writer").unwrap()
            );
            {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = reserved_with(&d, "contoso", |p| bound_installer(p, &op)).intent;
                seed_reserved_installer(&d, None, CLI_ACTOR, &intent).unwrap();
                issue_validator(&d, &intent);
                let delivery = d.ops.delivery(&op).unwrap().unwrap();
                d.ops
                    .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                    .unwrap();
                assert_eq!(
                    installed_refused(&d, &memory, &writer, &delivery.credential_id),
                    "seed_key_provenance_unproven"
                );
            }
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = staged(&d).intent;
            assert_eq!(
                run(&d, &arm([status(404), status(201)])).unwrap(),
                Delivery::Dispatched
            );
            issue_validator(&d, &intent);
            let delivery = d.ops.delivery(&op).unwrap().unwrap();
            d.ops
                .acknowledge_delivery(&op, delivery.generation, &delivery.credential_id)
                .unwrap();
            assert_eq!(
                installed_refused(&d, &memory, WRITER, &delivery.credential_id),
                "ready_installer_unbound"
            );
        }

        #[test]
        fn installer_cannot_adopt_a_bound_initial_authority() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let op = &intent.operation_id;
            let installation = sha256_hex(
                format!("vlite.seed-installation/1\0{op}\0{}", intent.request_digest).as_bytes(),
            );
            let lineage = recorded_seed(&d.ops.journal(op).unwrap()).unwrap().lineage;
            let sets =
                cloud_backup::Sets::new(memory.clone(), memory.clone(), true, linked(1).prefix);
            let store = AuthorityStore::new(memory, linked(1).prefix);
            Guards::of(&store)
                .hold_bound(&intent.tenant_id, op, None)
                .unwrap();
            sets.ensure_owner(&installation[..16], NOW).unwrap();
            let before = store
                .create_bound(
                    &installation[..16],
                    &intent.tenant_id,
                    &format!("{lineage:016x}"),
                    None,
                    Some(&"a".repeat(32)),
                )
                .unwrap();
            let arm = arm([status(404), status(201)]);
            assert_eq!(
                run(&d, &arm).unwrap_err().code,
                "authority_identity_mismatch"
            );
            assert_eq!(methods(&arm), ["GET"]);
            assert_eq!(store.read().unwrap().etag, before.etag);
            assert!(d.ops.get(&d.ops.name(op, DELIVERY)).unwrap().is_none());
        }

        #[test]
        fn installer_rejects_expired_or_unsuitable_candidates_before_authorization() {
            for (operations, now, code) in [
                (vec!["read"], NOW, "validator_unbound"),
                (
                    vec!["read", "write"],
                    wall_ms(),
                    "pending_validation_read_only",
                ),
                (vec!["search"], wall_ms(), "pending_validation_read_only"),
            ] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let op = Operations::operation_id(CLI_ACTOR, "contoso");
                let accepted =
                    reserved_with(&d, "contoso", |p| seed_tests::create::installer_for(p, &op));
                seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
                let grant = CandidateGrant {
                    name: "initial".into(),
                    operations: operations.into_iter().map(String::from).collect(),
                    graphs: None,
                    expires_unix_ms: now + 86_400_000,
                };
                publish_candidate(&d.ops, &d.objects, &accepted.intent, &grant, now).unwrap();
                let arm = arm([]);
                assert_eq!(run(&d, &arm).unwrap_err().code, code);
                assert!(methods(&arm).is_empty());
                assert_eq!(unresolved(&d, &op), 0);
                assert!(!seed::custody::delivery::recorded(&d.ops, &op).unwrap());
            }
        }

        #[test]
        fn paired_gateway_rotation_refuses_replay_and_writer_dispatch() {
            use crate::server::principal_envelope::tests::{public_bundle, signer};
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let original = installer_reader_trust(&d, &intent).unwrap();
            let path = dir.path().join("tenant-gateway-public.json");
            fs::write(&path, public_bundle(&[&signer("gateway", 9)], 1)).unwrap();
            let arm = Arm::default();
            assert_eq!(
                installer_reader_trust(&d, &intent).unwrap_err().code,
                "reader_trust_mismatch"
            );
            assert_eq!(run(&d, &arm).unwrap_err().code, "reader_trust_mismatch");
            assert!(methods(&arm).is_empty());
            assert_eq!(unresolved(&d, &intent.operation_id), 0);
            assert!(
                d.ops
                    .get(&d.ops.name(&intent.operation_id, DELIVERY))
                    .unwrap()
                    .is_none()
            );
            fs::write(&path, public_bundle(&[&signer("gateway", 8)], 1)).unwrap();
            assert_eq!(installer_reader_trust(&d, &intent).unwrap(), original);
        }

        #[test]
        fn installer_requires_operator_trust_before_recording_or_sending() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            let path = dir.path().join("tenant-gateway-public.json");
            fs::remove_file(&path).unwrap();
            for mode in [None, Some(0o644), Some(0o600)] {
                if let Some(mode) = mode {
                    fs::write(&path, b"{}").unwrap();
                    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
                }
                let arm = Arm::default();
                assert_eq!(
                    run(&d, &arm).unwrap_err().code,
                    "seed_runtime_config_unproven"
                );
                assert!(methods(&arm).is_empty());
                assert_eq!(unresolved(&d, &intent.operation_id), 0);
                assert!(
                    memory
                        .raw(&d.ops.name(&intent.operation_id, DELIVERY))
                        .is_none()
                );
            }
        }

        pub(super) mod installer_process;

        fn dashboard_plans() -> Vec<Value> {
            let executable = std::env::var("VLITE_INSTALLER_SERVER").unwrap();
            let output = std::process::Command::new("pwsh")
                .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/azure-container-apps/ha"))
                .args(["-NoProfile", "-NonInteractive", "-Command", r#"
                    . ./tenant-installer-profile.test.ps1 *> $null
                    . ./tenant-installer-profile.ps1
                    $params.ServerPath = $env:VLITE_INSTALLER_SERVER
                    $params.DeploymentId = 'contoso'
                    $params.ArchivePrefix = 'tenants/contoso/'
                    $params.ControlPrefix = 'tenants/contoso/control/'
                    foreach ($principal in $user, 'admin_token') {
                        $params.Principal = $principal
                        foreach ($storage in 'AzureFile', 'NfsAzureFile') {
                            $params.WriterStorageType = $storage
                            $pull = if ($storage -eq 'NfsAzureFile') { @{ ImageRegistryServer = 'example.azurecr.io'; ArchiveBeforeAck = $true } } else { @{} }
                            $plan = New-VLiteHaTenantInstallerProfile @params @pull
                            if ($storage -eq 'NfsAzureFile') {
                                $slot.Writer = $params + $pull
                                $plan.Dedicated = New-VLiteHaDedicatedTenantProfile @slot
                            }
                            $plan | ConvertTo-Json -Depth 32 -Compress
                        }
                    }
                "#])
                .env("VLITE_INSTALLER_SERVER", executable)
                .output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let plans = String::from_utf8(output.stdout).unwrap();
            assert_eq!(plans.lines().count(), 4);
            plans
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect()
        }

        fn nfs_mapping(plan: &Value) -> Value {
            json!({
                "id": plan["Submission"]["request"]["resources"][1],
                "type": "Microsoft.App/managedenvironments/storages",
                "name": "tenant-a-data",
                "properties": {"nfsAzureFile": {
                    "accessMode": "ReadWrite",
                    "server": "tenantsmb.file.core.windows.net",
                    "shareName": "/tenantsmb/tenant-a-share"
                }}
            })
        }

        fn seed_dashboard(d: &Deployments, plan: &Value) -> Intent {
            let empty = tempfile::tempdir().unwrap();
            let credentials = credentials::Store::load(empty.path()).unwrap();
            let store = tenants::Store::load(empty.path()).unwrap();
            d.objects
                .create(Snapshot::import(&credentials, Some(&store)).unwrap(), NOW)
                .unwrap();
            let actor = plan["Principal"].as_str().unwrap();
            let submission = serde_json::from_value(plan["Submission"].clone()).unwrap();
            let intent = accept(d, actor, Kind::Create, None, submission, NOW)
                .unwrap()
                .intent;
            assert_eq!(intent.operation_id, plan["OperationId"]);
            let tenant = tenants::Tenant::for_test(&intent.tenant_id, None);
            reserve_for(d, &intent, Some(&tenant), NOW).unwrap();
            seed_reserved_installer(d, None, actor, &intent).unwrap();
            issue_validator(d, &intent);
            intent
        }

        #[test]
        #[ignore = "requires Linux pwsh and VLITE_INSTALLER_SERVER pointing at the built vlite-server"]
        fn generated_dashboard_profiles_reach_installer_delivery() {
            for plan in dashboard_plans() {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = seed_dashboard(&d, &plan);
                let mut arm = arm([status(404), status(201)]);
                let profile: Value =
                    serde_json::from_str(plan["Dashboard"]["writer"].as_str().unwrap()).unwrap();
                if profile["resources"][1]["body"]["properties"]
                    .get("nfsAzureFile")
                    .is_some()
                {
                    let slot = &plan["Dedicated"];
                    assert_eq!(slot["writer"], plan["Submission"]);
                    let config = tempfile::tempdir().unwrap();
                    let catalog =
                        dedicated_config(config.path(), json!([slot]), json!({})).unwrap();
                    assert!(
                        catalog
                            .dedicated_aca_profiles
                            .contains_key(&intent.operation_id)
                    );
                    let before = d.ops.journal(&intent.operation_id).unwrap();
                    let mut moved = nfs_mapping(&plan);
                    moved["properties"]["nfsAzureFile"]["shareName"] = json!("/tenantsmb/other");
                    arm.storage = Some(moved);
                    let error = deliver(&d, "contoso", &fence(&d), &arm, None, None, |_| {
                        panic!("bootstrap before checking the mapping")
                    })
                    .unwrap_err();
                    assert_eq!(error.code, "seed_destination_mismatch");
                    assert!(methods(&arm).is_empty());
                    assert_eq!(d.ops.journal(&intent.operation_id).unwrap(), before);
                    assert!(
                        !seed::custody::delivery::recorded(&d.ops, &intent.operation_id).unwrap()
                    );
                    arm.storage = Some(nfs_mapping(&plan));
                    // A successful management read can outlive the reservation.
                    let cancelled_dir = seed_tests::private_dir();
                    let cancelled = open(&Arc::new(Memory::default()), cancelled_dir.path());
                    let create = seed_dashboard(&cancelled, &plan);
                    let trust = cancelled
                        .ops
                        .name(&create.operation_id, "reader-trust.json");
                    assert!(cancelled.ops.get(&trust).unwrap().is_none());
                    let racing = Racing {
                        arm: Arm {
                            storage: arm.storage.clone(),
                            ..Arm::default()
                        },
                        at: 0,
                        race: RefCell::new(Some(Box::new(|| {
                            request_cancel(&cancelled.ops, &cancelled.objects, &create, NOW)
                                .unwrap()
                        }))),
                    };
                    let error = deliver(
                        &cancelled,
                        "contoso",
                        &fence(&cancelled),
                        &racing,
                        None,
                        None,
                        |_| panic!("bootstrap after cancellation"),
                    )
                    .unwrap_err();
                    assert_eq!(error.code, "operation_not_provisionable");
                    assert!(racing.arm.sent.borrow().is_empty());
                    assert_eq!(unresolved(&cancelled, &create.operation_id), 0);
                    assert!(cancelled.ops.get(&trust).unwrap().is_none());
                }
                let result = deliver(&d, "contoso", &fence(&d), &arm, None, None, |target| {
                    Ok(cloud_backup::Sets::new(
                        memory.clone(),
                        memory.clone(),
                        true,
                        target.prefix.clone(),
                    ))
                })
                .unwrap();
                assert_eq!(result, Delivery::Dispatched);
                assert_eq!(methods(&arm), ["GET", "PUT"]);
                let body: Value =
                    serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
                let secrets = body["properties"]["configuration"]["secrets"]
                    .as_array()
                    .unwrap();
                assert_eq!(secrets.len(), 8);
                let trust: Value =
                    serde_json::from_str(secrets[3]["value"].as_str().unwrap()).unwrap();
                assert_eq!(trust["control_projection"]["tenant"], intent.tenant_id);
                assert!(
                    d.objects
                        .read()
                        .unwrap()
                        .0
                        .record_for(&intent.tenant_id)
                        .is_none()
                );
            }
        }

        #[test]
        fn installer_reconciles_a_lost_authority_create_before_dispatch() {
            use crate::server::cloud_backup::fake::{Fault, Op};
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            memory.fault(Op::Put, "authority.json", Fault::After, 0, 1);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap(), Delivery::Dispatched);
            assert_eq!(methods(&first), ["GET", "PUT"]);
            let store = AuthorityStore::new(memory, linked(1).prefix);
            let observed = store.read().unwrap();
            assert_eq!(observed.record.scope_id, intent.tenant_id);
            let absent = arm([status(404)]);
            assert!(run(&d, &absent).is_err());
            assert_eq!(methods(&absent), ["GET"]);
            assert_eq!(store.read().unwrap().etag, observed.etag);
        }

        #[test]
        fn installer_bootstrap_resumes_a_lost_hold_creation_or_enable_without_a_second_put() {
            use crate::server::cloud_backup::fake::{Fault, Op};
            for (object, skip, fault) in [
                (guard::OBJECT, 0, Fault::After),
                ("authority.json", 0, Fault::Refuse),
                (guard::OBJECT, 1, Fault::After),
                ("control/projection.json", 0, Fault::Refuse),
                ("control/projection.json", 0, Fault::After),
                (DELIVERY, 0, Fault::Refuse),
            ] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = stage_installer(&d);
                let op = &intent.operation_id;
                let store = AuthorityStore::new(memory.clone(), linked(1).prefix);
                memory.fault(Op::Put, object, fault, skip, 1);
                let first = arm([status(404)]);
                let error = run(&d, &first).unwrap_err();
                if object == "control/projection.json" {
                    assert!(matches!(
                        error.code,
                        "projection_indeterminate" | "projection_unavailable"
                    ));
                }
                assert_eq!(methods(&first), ["GET"]);
                assert!(d.ops.get(&d.ops.name(op, DELIVERY)).unwrap().is_none());
                let before = store.read().ok();
                let second = arm([status(404), status(201)]);
                assert_eq!(run(&d, &second).unwrap(), Delivery::Dispatched);
                assert_eq!(methods(&second), ["GET", "PUT"]);
                if let Some(before) = before {
                    assert_eq!(store.read().unwrap().record, before.record);
                }
                let observed = store.read().unwrap();
                assert_eq!(observed.record.scope_id, intent.tenant_id);
                let absent = arm([status(404)]);
                assert!(run(&d, &absent).is_err());
                assert_eq!(methods(&absent), ["GET"]);
                assert_eq!(store.read().unwrap().etag, observed.etag);
            }
        }

        #[test]
        fn installer_rechecks_ownership_and_candidate_after_connecting() {
            use crate::server::tenant_provisioning::{
                ActuatorStopped, replace_published_candidate,
            };
            for change in ["cancel", "replace", "takeover"] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = stage_installer(&d);
                let op = &intent.operation_id;
                let held = fence(&d);
                let arm = arm([status(404), status(201)]);
                let result = deliver(&d, "contoso", &held, &arm, None, None, |target| {
                    if target.container == "control-projection" {
                        match change {
                            "cancel" => request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap(),
                            "replace" => {
                                let now = wall_ms();
                                let grant = CandidateGrant {
                                    name: "replacement".into(),
                                    operations: vec!["read".into()],
                                    graphs: None,
                                    expires_unix_ms: now + 86_400_000,
                                };
                                replace_published_candidate(
                                    &d.ops, &d.objects, &intent, 1, &grant, now,
                                )
                                .unwrap();
                            }
                            _ => {
                                let proof =
                                    ActuatorStopped::proven_for_test(&held.attempt, held.epoch);
                                d.ops.claim(op, "other", Some(&proof)).unwrap();
                            }
                        }
                    }
                    Ok(cloud_backup::Sets::new(
                        memory.clone(),
                        memory.clone(),
                        true,
                        target.prefix.clone(),
                    ))
                });
                assert_eq!(
                    result.unwrap_err().code,
                    match change {
                        "cancel" => "operation_not_provisionable",
                        "replace" => "validator_unbound",
                        _ => "actuator_fence_stale",
                    }
                );
                assert_eq!(methods(&arm), ["GET"]);
                assert!(d.ops.get(&d.ops.name(op, DELIVERY)).unwrap().is_none());
                assert!(
                    memory
                        .raw("tenants/contoso/control/projection.json")
                        .is_none()
                );
                assert!(memory.raw("tenants/contoso/authority.json").is_none());
            }
        }

        #[test]
        fn installer_rechecks_the_candidate_across_projection_and_intent_writes() {
            use crate::server::cloud_backup::fake::Op;
            use crate::server::tenant_provisioning::replace_published_candidate;

            for object in ["control/projection.json", DELIVERY] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = stage_installer(&d);
                let other = Deployments::new(memory.clone(), CONTROL, PREFIX);
                let op = intent.operation_id.clone();
                memory.hook(Op::Put, object, move || {
                    let now = wall_ms();
                    let grant = CandidateGrant {
                        name: "replacement".into(),
                        operations: vec!["search".into()],
                        graphs: None,
                        expires_unix_ms: now + 86_400_000,
                    };
                    replace_published_candidate(
                        &other.ops,
                        &other.objects,
                        &intent,
                        1,
                        &grant,
                        now,
                    )
                    .unwrap();
                });
                let first = arm([status(404), status(201)]);
                assert!(run(&d, &first).is_err(), "{object}");
                assert_eq!(methods(&first), ["GET"]);
                assert_eq!(
                    d.ops.get(&d.ops.name(&op, DELIVERY)).unwrap().is_some(),
                    object == DELIVERY
                );
                let retry = arm([status(404)]);
                let error = run(&d, &retry).unwrap_err();
                if object == DELIVERY {
                    assert_eq!(error.code, "writer_key_delivery_unconfirmed");
                    assert_eq!(methods(&retry), ["GET"]);
                } else {
                    assert_eq!(error.code, "pending_validation_read_only");
                    assert!(methods(&retry).is_empty());
                }
            }
        }

        #[test]
        fn installer_bootstrap_never_reuses_a_claim_or_reopens_a_released_guard() {
            use crate::server::cloud_backup::fake::{Fault, Op};
            for claimed in [true, false] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let intent = stage_installer(&d);
                let op = &intent.operation_id;
                let store = AuthorityStore::new(memory.clone(), linked(1).prefix);
                memory.fault(Op::Put, DELIVERY, Fault::Refuse, 0, 1);
                assert!(run(&d, &arm([status(404)])).is_err());
                let guards = Guards::of(&store);
                if claimed {
                    store.claim(&store.read().unwrap(), NOW).unwrap();
                } else {
                    guards.release(&intent.tenant_id, op).unwrap();
                }
                let before = store.read().unwrap();
                let guard = guards.version().unwrap();
                let retry = arm([status(404)]);
                assert!(run(&d, &retry).is_err());
                assert_eq!(methods(&retry), ["GET"]);
                assert_eq!(store.read().unwrap().etag, before.etag);
                assert_eq!(guards.version().unwrap(), guard);
                assert!(d.ops.get(&d.ops.name(op, DELIVERY)).unwrap().is_none());
            }
        }

        #[test]
        fn installer_bootstrap_does_not_begin_after_cancellation() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let intent = stage_installer(&d);
            request_cancel(&d.ops, &d.objects, &intent, NOW).unwrap();
            let attempt = arm([status(404)]);
            assert_eq!(
                run(&d, &attempt).unwrap_err().code,
                "operation_not_provisionable"
            );
            assert!(attempt.sent.borrow().is_empty());
            assert_eq!(unresolved(&d, &intent.operation_id), 0);
            assert!(
                Guards::new(memory, &linked(1).prefix)
                    .current()
                    .unwrap()
                    .is_none()
            );
            assert_eq!(
                cancel(&d, &intent.operation_id).unwrap(),
                TerminalOutcome::Cancelled
            );
        }

        /// Candidate C's original readiness: the encrypted create's own bound
        /// writer, installed from exactly its delivered bundle, proves ready
        /// only through the operation's published validator, signed by the
        /// tenant's automatic validator key under the pending projection
        /// `ready_create` itself publishes, and only once that writer's
        /// listing reports the exact authorized completion. The proof stays
        /// causal: activation still refuses `serving_freshness_unproven`.
        /// Opt-in ([`VALIDATOR_FIXTURE_DIR`]), it exports that validator,
        /// signer and projection with the install fixture, at real wall time
        /// so a live writer can authenticate the same principal.
        #[test]
        fn an_installer_create_proves_ready_only_through_its_own_validator() {
            use crate::server::authority::{AuthorityStore, HeadRef};
            use crate::server::principal_envelope::{Policy, Verifier};
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            use crate::server::tenant_provisioning::{
                Guards, activate_create, projection, ready, ready_create,
            };
            const DOMAIN: &str = "blue-1.westus2.azurecontainerapps.io";
            const PROJECTION: &str = "control/projection-ready.json";
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let name = aca::bound_app_name(&op, "writer").unwrap();
            let bound = format!(
                "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.App/containerApps/{name}"
            );
            let accepted = reserved_with(&d, "contoso", |p| {
                seed_tests::create::installer_for(p, &op);
                p["resources"][0]["id"] = json!(bound);
            });
            let intent = &accepted.intent;
            let tenant = intent.tenant_id.clone();
            assert_eq!(intent.operation_id, op);
            seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
            let candidate = issue_validator(&d, intent);
            let key = fs::read(key_path(dir.path(), "contoso")).unwrap()[32..].to_vec();
            let handoff = d.handoff().unwrap();
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            assert!(arm.sent.borrow()[1].1.contains(&name));
            let sent: Value =
                serde_json::from_slice(arm.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let bundle = seed::install::bundle(&d.ops, handoff, &op).unwrap();
            let authorized: Value = serde_json::from_slice(&bundle).unwrap();
            assert_eq!(
                authorized["authorization"]["writer"],
                json!(bound.to_ascii_lowercase())
            );
            let receipt = seed::published(&d.ops, handoff, &op).unwrap().receipt;
            let expected = seed::install::expected_completion(
                &d.ops.journal(&op).unwrap(),
                &op,
                &bound,
                &receipt,
                &bundle,
            )
            .unwrap();

            // The generated installer of that bundle, and what the writer
            // serving the installed database reports.
            let source = seed_tests::private_dir();
            let path = source.path().join("bundle.json");
            fs::write(&path, &bundle).unwrap();
            let data = seed_tests::private_dir();
            let target = data.path().join("vectors.vlite");
            seed::install::install(&path, data.path(), &target, &op, &hex(&key)).unwrap();
            let observation =
                seed::install::seed_install_report(&target, Some(receipt.lineage), true).unwrap();

            // A serving authority at the seeded lineage and this operation's
            // validator candidate, published at real wall time so the
            // exported principal is live on a real writer.
            let t = wall_ms();
            let store = AuthorityStore::new(memory.clone(), linked(1).prefix);
            let guards = Guards::of(&store);
            let prepared = store.read().unwrap();
            assert_eq!(prepared.record.installation_id.len(), 16);
            assert_eq!(prepared.record.scope_id, tenant);
            assert_eq!(prepared.record.lineage, format!("{:016x}", receipt.lineage));
            assert_eq!(prepared.record.epoch, 1);
            assert!(prepared.record.writer_id.is_none());
            guards.check_write_enable().unwrap();
            assert!(d.objects.read().unwrap().0.record_for(&tenant).is_none());
            let (claim, observed) = store.claim(&prepared, NOW).unwrap();
            let manifest = "1".repeat(64);
            store
                .advance_head(
                    &claim,
                    &observed,
                    HeadRef {
                        epoch: claim.epoch,
                        set_id: "20240101T000000Z-0123456789abcdef".into(),
                        manifest_sha256: manifest.clone(),
                        index_sha256: None,
                        sequence: 1,
                        chain_sha256: "2".repeat(64),
                    },
                )
                .unwrap();
            let validator = d.ops.delivery(&op).unwrap().unwrap().credential_id;
            let p = provenance(&d.ops, handoff, &op, &bound).unwrap().unwrap();
            assert_eq!(p.completion(), Some((expected.as_slice(), receipt.lineage)));
            let auto = d.custody().unwrap().validator(&d.ops, &tenant).unwrap();
            let public = serde_json::to_vec(&json!({
                "schema_version": 1, "delivery_generation": 1, "keys": [auto.public],
            }))
            .unwrap();
            let verifier = || {
                Verifier::from_bundle(
                    &public,
                    Policy {
                        audience: AUDIENCE.into(),
                        tenant: Some(tenant.clone()),
                        skew_ms: 1_000,
                        max_lifetime_ms: 60_000,
                        minimum_generation: 1,
                    },
                )
                .unwrap()
            };

            let fqdn = format!("{name}.internal.{DOMAIN}");
            let mut app = live(&sent);
            app["id"] = json!(bound);
            let ingress = &mut app["properties"]["configuration"]["ingress"];
            if ingress.is_null() {
                *ingress = json!({"external": false, "allowInsecure": false});
            }
            ingress["fqdn"] = json!(fqdn);
            assert!(p.observed(&app));
            use crate::server::tenant_provisioning::arm::record_writer_inventory;
            let mut wrong_names = app.clone();
            wrong_names["properties"]["configuration"]["secrets"] = json!([]);
            assert!(record_writer_inventory(&op, &p, &fqdn, &wrong_names, &[], None).is_err());
            let mut moved = app.clone();
            moved["properties"]["configuration"]["ingress"]["fqdn"] =
                json!(format!("{name}.internal.other.example.org"));
            assert!(p.observed(&moved));
            assert!(record_writer_inventory(&op, &p, &fqdn, &moved, &[], None).is_err());
            // A field absent from the approved template is invisible to the subset digest.
            let mut changed = app.clone();
            changed["properties"]["template"]["initContainers"][0]["workingDir"] = json!("/other");
            assert_eq!(
                crate::server::tenant_provisioning::digest::observed_digest(p.body(), &changed),
                crate::server::tenant_provisioning::digest::config_digest(p.body())
            );
            let old = &changed["properties"]["template"];
            for revision in [(true, 0, old), (false, 1, old)] {
                let observed = record_writer_inventory(&op, &p, &fqdn, &app, &[revision], None)
                    .unwrap()
                    .unwrap();
                assert_eq!(observed.revisions, aca::Revisions::Incomplete);
            }
            let publisher = projection::Publisher::new(
                crate::server::control_state::Objects::new(memory.clone(), CONTROL),
                memory.clone(),
                PROJECTION,
                FIXTURE_S_CTL_MS,
            )
            .unwrap();
            let routed = || d.objects.read().unwrap().0.record_for(&tenant).is_some();
            let captured = RefCell::new(None::<String>);
            let rewrite = std::cell::Cell::new(None::<&str>);
            let during_manifest = std::cell::Cell::new(None);
            let ready = |validation: Option<&ValidatorSigner>, listing: (u16, Value)| {
                let generation = std::cell::Cell::new(0);
                ready_create(
                    &d.ops,
                    &store,
                    intent,
                    &publisher,
                    AUDIENCE,
                    &validator,
                    || t,
                    &bound,
                    |_| {
                        generation.set(d.objects.read().unwrap().0.generation());
                        Ok(Some(app.clone()))
                    },
                    |url| {
                        assert_eq!(url.host_str(), Some(fqdn.as_str()));
                        let g = generation.get();
                        Ok(
                            json!({"status": "ready", "mode": "writer", "epoch": claim.epoch,
                            "generation": g, "minimum_generation": g,
                            "admission": "pending", "operation_id": op}),
                        )
                    },
                    |id, served_fqdn| {
                        assert_eq!(id, bound);
                        record_writer_inventory(
                            &op,
                            &p,
                            served_fqdn,
                            &app,
                            &[(false, 0, old), (true, 1, &app["properties"]["template"])],
                            None,
                        )
                        .map_err(|_| aca::unknown())
                    },
                    |_| {
                        match during_manifest.take() {
                            Some("cancel") => {
                                request_cancel(&d.ops, &d.objects, intent, t).unwrap()
                            }
                            Some("rewrite") => {
                                memory.set_raw(CONTROL, &memory.raw(CONTROL).unwrap())
                            }
                            Some("withdraw") => {
                                publisher.publish(&tenant, None, || t).unwrap();
                            }
                            Some("renew") => {
                                publisher
                                    .renew_pending(
                                        &tenant,
                                        &projection::Pending {
                                            operation_id: op.clone(),
                                            audience: AUDIENCE.into(),
                                            lineage: receipt.lineage,
                                            validator: validator.clone(),
                                        },
                                        || t,
                                        |_| Ok(()),
                                    )
                                    .unwrap();
                            }
                            Some(_) => unreachable!(),
                            None => {}
                        }
                        if let Some(name) = rewrite.take() {
                            let key = format!("{}{name}", store.prefix());
                            memory.set_raw(&key, &memory.raw(&key).unwrap());
                        }
                        Ok(manifest.clone())
                    },
                    None,
                    validation,
                    |url, token| {
                        assert_eq!(url.as_str(), format!("https://{fqdn}/v1/collections"));
                        verifier().verify(token, t).unwrap();
                        Ok(200)
                    },
                    Some(&p),
                    |url, token| {
                        assert_eq!(url.as_str(), format!("https://{fqdn}/v1/collections"));
                        *captured.borrow_mut() = Some(token.to_owned());
                        Ok(listing)
                    },
                )
            };
            let listing = |report: Option<Value>| {
                let mut body = json!({"items": [], "format_version": 1});
                if let Some(report) = report {
                    body["seed_install"] = report;
                }
                (200, body)
            };

            // A matching epoch, head and database lineage do not establish which
            // installation owns the prefix. Refuse before any signed request.
            let authority_key = format!("{}authority.json", store.prefix());
            let owner_key = format!("{}owner.json", store.prefix());
            for (key, field, value) in [
                (&authority_key, "scope_id", "other-install"),
                (&authority_key, "installation_id", "other-install"),
                (&authority_key, "writer_profile", "disposable-v1"),
                (&owner_key, "installation_id", "other-install"),
            ] {
                let original = memory.raw(key).unwrap();
                let mut wrong: Value = serde_json::from_slice(&original).unwrap();
                wrong[field] = json!(value);
                memory.set_raw(key, &serde_json::to_vec(&wrong).unwrap());
                let result = ready(Some(&auto.signer), listing(Some(observation.clone())));
                memory.set_raw(key, &original);
                assert_eq!(
                    result.unwrap_err().code,
                    "readiness_unproven",
                    "{key} {field}"
                );
                assert!(captured.borrow().is_none() && !routed());
            }
            let owner = memory.raw(&owner_key).unwrap();
            memory.remove(&owner_key);
            let missing = ready(Some(&auto.signer), listing(Some(observation.clone())));
            assert_eq!(missing.unwrap_err().code, "readiness_unproven");
            assert!(memory.raw(&owner_key).is_none() && captured.borrow().is_none() && !routed());
            memory.set_raw(&owner_key, &owner);

            // Without a validator signer, or with another key, the install is
            // never observed; nor is a listing without this exact completion.
            assert_eq!(
                ready(None, listing(Some(observation.clone())))
                    .unwrap_err()
                    .code,
                "seed_install_unobserved"
            );
            let other = crate::server::principal_envelope::tests::signer("gateway-1", 7);
            let unscoped = ValidatorSigner {
                signer: other,
                lifetime_ms: 60_000,
                required: false,
            };
            assert_eq!(
                ready(Some(&unscoped), listing(Some(observation.clone())))
                    .unwrap_err()
                    .code,
                "validator_signer_unscoped"
            );
            assert!(captured.borrow().is_none());
            let mut mismatched = observation.clone();
            mismatched["database_lineage"] = json!(receipt.lineage + 1);
            let mut foreign = observation.clone();
            foreign["completion_base64"] = json!(BASE64_STANDARD.encode(b"{}"));
            for (listed, why) in [
                (listing(None), "unreported"),
                (listing(Some(mismatched)), "mismatched"),
                (listing(Some(foreign)), "mismatched"),
                ((403, Value::Null), "http_403"),
            ] {
                let error = ready(Some(&auto.signer), listed).unwrap_err();
                assert_eq!(error.code, "seed_install_unobserved");
                assert!(error.message.contains(why), "{}", error.message);
                assert!(!routed());
            }

            for name in ["owner.json", "authority.json"] {
                rewrite.set(Some(name));
                let result = ready(Some(&auto.signer), listing(Some(observation.clone())));
                assert!(rewrite.get().is_none());
                assert_eq!(result.unwrap_err().code, "readiness_unproven", "{name}");
                assert!(!routed());
            }

            for change in ["cancel", "rewrite", "withdraw"] {
                let original = memory.raw(CONTROL).unwrap();
                during_manifest.set(Some(change));
                let late = ready(Some(&auto.signer), listing(Some(observation.clone())));
                assert!(during_manifest.get().is_none() && !routed());
                assert_eq!(late.unwrap_err().code, "readiness_unproven", "{change}");
                memory.set_raw(CONTROL, &original);
            }
            during_manifest.set(Some("renew"));
            let (proof, route) =
                ready(Some(&auto.signer), listing(Some(observation.clone()))).unwrap();
            assert!(during_manifest.get().is_none());
            assert_eq!(route.writer, format!("https://{fqdn}"));
            assert_eq!(route.lineage, receipt.lineage);
            assert_eq!(proof.operation_id, op);
            assert!(!proof.clocked);
            assert!(!routed());

            // The observed envelope is the tenant's automatic validator key
            // asserting exactly the operation's validator credential.
            let token = captured.borrow().clone().unwrap();
            let (grant, claims) = verified_claims(&verifier(), &token, t);
            assert_eq!(grant.id, validator);
            assert!(grant.api_credential);
            assert_eq!(grant.lineage, receipt.lineage);
            assert_eq!(claims.principal, credentials::Principal::of(&grant));
            assert_eq!(claims.principal.tenant_id(), Some(tenant.as_str()));
            assert_eq!(claims.aud, AUDIENCE);
            assert_eq!((claims.iat, claims.exp), (t, t + 60_000));

            // The published projection admits that validator, read-only and
            // pending for this operation, and nothing else.
            let projected = memory.raw(PROJECTION).unwrap();
            let witness: projection::Projection = serde_json::from_slice(&projected).unwrap();
            assert_eq!(witness.pending_operation(), Some(op.as_str()));
            assert!(witness.serves(Some(&tenant), AUDIENCE, Some(receipt.lineage)));
            assert!(!witness.serves(Some(&tenant), AUDIENCE, Some(receipt.lineage + 1)));
            assert!(claims.generation >= witness.source_generation());
            witness.admit_grant(&grant).unwrap();
            let user = credentials::Grant::for_user(
                validator.clone(),
                "session".into(),
                Some(tenant.clone()),
                &[credentials::Op::Read],
                receipt.lineage,
                u64::MAX / 2,
            );
            assert!(witness.admit_grant(&user).is_err());

            // A writer's production trust file naming exactly that projection
            // and the validator public keys starts causally (no clock proof,
            // OD-005) on it; one deciding another tenant does not.
            let trust_dir = seed_tests::private_dir();
            let keys = trust_dir.path().join("validator-public-keys.json");
            fs::write(&keys, &public).unwrap();
            let start = |for_tenant: &str| {
                let file = json!({
                    "audience": AUDIENCE, "public_key_bundle_file": keys,
                    "control_projection": {"store": {
                        "target_file": trust_dir.path().join("target.json"), "object": PROJECTION,
                    }, "tenant": for_tenant},
                    "s_ctl_ms": FIXTURE_S_CTL_MS, "poll_interval_ms": 1_000, "skew_ms": 1_000,
                    "max_lifetime_ms": 60_000, "readiness_propagation_ms": 0,
                });
                let path = trust_dir.path().join("trust.json");
                fs::write(&path, file.to_string()).unwrap();
                let config = crate::server::gateway_trust::GatewayTrustConfig::read(&path).unwrap();
                crate::server::gateway_trust::GatewayTrust::start_projection_on(
                    config,
                    memory.clone(),
                    None,
                )
            };
            start(&tenant).unwrap().stop();
            let Err(other) = start(&"f".repeat(32)) else {
                panic!("a projection backend of another tenant started");
            };
            assert!(other.starts_with("projection_invalid: "), "{other}");

            d.ops.acknowledge_delivery(&op, 1, &validator).unwrap();
            let delivered = d.ops.delivered(&op).unwrap();
            let error = activate_create(
                &d.ops,
                &d.objects,
                &guards,
                intent,
                &route,
                &proof,
                &delivered,
                t,
                || Ok(t),
            )
            .unwrap_err();
            assert_eq!(error.code, "serving_freshness_unproven");
            assert!(!routed());

            // Only after every assertion: the opt-in export. Secrets go only
            // to private files, never to output.
            let Some(out) = std::env::var_os(VALIDATOR_FIXTURE_DIR) else {
                return;
            };
            let out = Path::new(&out);
            let validator_key = fs::read(dir.path().join(format!("tenant-validator-{tenant}.key")))
                .unwrap()[32..]
                .to_vec();
            let seed_text =
                base64::Engine::encode(&base64::prelude::BASE64_URL_SAFE_NO_PAD, &validator_key);
            let signer_file = |root: &Path| {
                json!({
                    "public_key_bundle_file": root.join("validator-public-keys.json"),
                    "active_kid": ValidatorSigner::kid_for(&tenant),
                    "signing_key_file": root.join("validator-signing-key"),
                    "lifetime_ms": 60_000,
                })
                .to_string()
            };
            // The exported key is the automatic signer's: the product loader
            // reads it and its envelope verifies under the public bundle.
            let check = seed_tests::private_dir();
            let check_root = check.path().join("signer");
            export_install_fixture(
                &check_root,
                &[
                    ("validator-public-keys.json", &public),
                    ("validator-signing-key", seed_text.as_bytes()),
                    ("validator-signer.json", signer_file(&check_root).as_bytes()),
                ],
            )
            .unwrap();
            let loaded =
                ready::load_validator_signer(&check_root.join("validator-signer.json")).unwrap();
            let resigned = loaded.signer.sign(&claims).unwrap();
            assert_eq!(verified_claims(&verifier(), &resigned, t).1, claims);

            let principal = serde_json::to_vec(&claims.principal).unwrap();
            let manifest = json!({
                "schema": VALIDATOR_FIXTURE_SCHEMA,
                "operation_id": op,
                "tenant_id": tenant,
                "writer": bound.to_ascii_lowercase(),
                "database_lineage": receipt.lineage,
                "bundle_sha256": sha256_hex(&bundle),
                "completion_sha256": sha256_hex(&expected),
                "validator": {
                    "credential_id": validator,
                    "active_kid": ValidatorSigner::kid_for(&tenant),
                    "audience": AUDIENCE,
                    "envelope_generation": claims.generation,
                    "envelope_lifetime_ms": 60_000,
                    "credential_expires_unix_ms": candidate.expires_unix_ms,
                },
                "control_projection": {
                    "object": PROJECTION,
                    "tenant": tenant,
                    "source_generation": witness.source_generation(),
                    "s_ctl_ms": FIXTURE_S_CTL_MS,
                    "sha256": sha256_hex(&projected),
                },
                "files": {
                    "bundle": "bundle.json",
                    "encryption_key_hex": "encryption-key.hex",
                    "operation_id": "operation-id",
                    "expected_completion": "expected-completion.json",
                    "expected_observation": "expected-observation.json",
                    "validator_public_keys": "validator-public-keys.json",
                    "validator_signing_key": "validator-signing-key",
                    "validator_signer": "validator-signer.json",
                    "validator_principal": "validator-principal.json",
                    "validator_envelope": "validator-envelope",
                    "control_projection": "control-projection.json",
                },
            });
            let operation = op.clone();
            let key_hex = hex(&key);
            let observation = observation.to_string();
            let manifest = manifest.to_string();
            let signer = signer_file(out);
            export_install_fixture(
                out,
                &[
                    ("bundle.json", &bundle),
                    ("encryption-key.hex", key_hex.as_bytes()),
                    ("operation-id", operation.as_bytes()),
                    ("expected-completion.json", &expected),
                    ("expected-observation.json", observation.as_bytes()),
                    ("validator-public-keys.json", &public),
                    ("validator-signing-key", seed_text.as_bytes()),
                    ("validator-signer.json", signer.as_bytes()),
                    ("validator-principal.json", &principal),
                    ("validator-envelope", token.as_bytes()),
                    ("control-projection.json", &projected),
                    ("manifest.json", manifest.as_bytes()),
                ],
            )
            .unwrap_or_else(|e| panic!("{VALIDATOR_FIXTURE_DIR}: export refused: {:?}", e.kind()));
        }

        /// Opt-in only ([`ENVELOPE_FIXTURE_DIR`], [`ENVELOPE_OUT`]): a fresh
        /// envelope, by the exported automatic validator signer through the
        /// product loader, for exactly the exported principal at its
        /// audience and generation; the captured one lives only 60 s. It is
        /// the same key asserting the same captured principal, not a new
        /// one: the principal must round-trip byte for byte. Unset, nothing
        /// is read or written.
        #[test]
        fn a_validator_fixture_envelope_is_resigned_only_for_its_captured_principal() {
            use crate::server::principal_envelope::{Claims, Policy, Verifier};
            use crate::server::tenant_provisioning::ready;
            let (Some(root), Some(out)) = (
                std::env::var_os(ENVELOPE_FIXTURE_DIR),
                std::env::var_os(ENVELOPE_OUT),
            ) else {
                return;
            };
            let root = Path::new(&root);
            let out = Path::new(&out);
            let manifest: Value =
                serde_json::from_slice(&fs::read(root.join("manifest.json")).unwrap()).unwrap();
            assert_eq!(manifest["schema"], VALIDATOR_FIXTURE_SCHEMA);
            let v = &manifest["validator"];
            let principal_bytes = fs::read(root.join("validator-principal.json")).unwrap();
            let principal: credentials::Principal =
                serde_json::from_slice(&principal_bytes).unwrap();
            assert_eq!(serde_json::to_vec(&principal).unwrap(), principal_bytes);
            assert_eq!(
                principal.tenant_id(),
                manifest["tenant_id"].as_str(),
                "the principal is not the fixture tenant's"
            );
            let signer = ready::load_validator_signer(&root.join("validator-signer.json")).unwrap();
            assert_eq!(signer.signer.metadata().active_kid, v["active_kid"]);
            let now = wall_ms();
            let claims = Claims {
                aud: v["audience"].as_str().unwrap().to_owned(),
                iat: now,
                exp: now + signer.lifetime_ms,
                generation: v["envelope_generation"].as_u64().unwrap(),
                principal,
            };
            let token = signer.signer.sign(&claims).unwrap();
            let verifier = Verifier::from_bundle(
                &fs::read(root.join("validator-public-keys.json")).unwrap(),
                Policy {
                    audience: claims.aud.clone(),
                    tenant: claims.principal.tenant_id().map(str::to_owned),
                    skew_ms: 1_000,
                    max_lifetime_ms: signer.lifetime_ms,
                    minimum_generation: 1,
                },
            )
            .unwrap();
            let grant = verifier.verify(&token, now).unwrap();
            assert_eq!(grant.id, v["credential_id"].as_str().unwrap());
            let parent = out.parent().unwrap();
            let name = out.file_name().unwrap().to_str().unwrap();
            assert!(out.is_absolute() && parent.is_dir());
            write_private(parent, name, token.as_bytes())
                .unwrap_or_else(|e| panic!("{ENVELOPE_OUT}: refused: {:?}", e.kind()));
        }

        /// One create-only, unfollowed, owner-only file `name` in `dir`.
        fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
                .open(dir.join(name))?;
            file.write_all(bytes)?;
            file.sync_all()
        }

        /// Delivery acts only under the claim that seeded the create: another
        /// attempt's fence, or a superseded generation of it, writes nothing
        /// (no journal step, intent or bundle) and sends nothing.
        #[test]
        fn delivery_under_any_other_or_stale_claim_sends_and_records_nothing() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            stage_installer(&d);
            let held = fence(&d);
            let before = memory.names();
            let snapshot: Vec<_> = before.iter().map(|n| memory.raw(n)).collect();
            for (other, code) in [
                (
                    Fence {
                        attempt: "worker-a".to_owned(),
                        epoch: held.epoch,
                    },
                    "actuator_not_owner",
                ),
                (
                    Fence {
                        attempt: held.attempt.clone(),
                        epoch: held.epoch + 1,
                    },
                    "actuator_fence_stale",
                ),
            ] {
                let arm = arm([]);
                let error = deliver(&d, "contoso", &other, &arm, None, None, |_| {
                    panic!("a stale claim must not connect to the archive")
                })
                .unwrap_err();
                assert_eq!(error.code, code, "{}", error.message);
                assert!(arm.sent.borrow().is_empty());
                assert_eq!(memory.names(), before);
                let now: Vec<_> = before.iter().map(|n| memory.raw(n)).collect();
                assert!(now == snapshot, "a refused delivery changed state");
            }
            assert_eq!(
                seed::install::bundle(&d.ops, d.handoff().unwrap(), &op)
                    .unwrap_err()
                    .code,
                "seed_install_unauthorized"
            );
            // Under the held claim the install is one step: a replay
            // reconciles that step and never resends the create.
            let arm = arm([status(404), status(201)]);
            assert_eq!(run(&d, &arm).unwrap(), Delivery::Dispatched);
            let again = self::arm([status(404)]);
            assert_eq!(
                run(&d, &again).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert!(methods(&again).iter().all(|m| m != "PUT"));
            let steps = d.ops.journal(&op).unwrap().steps;
            assert_eq!(
                steps
                    .iter()
                    .filter(|s| s.action.operation == "seed-install")
                    .count(),
                1
            );
        }

        #[test]
        fn a_launch_with_any_other_secret_input_or_environment_is_not_delivered() {
            let auth = |profile: &mut Value| {
                profile["resources"][0]["body"]["properties"]["template"]["containers"][0]["env"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"name": "VLITE_AUTH_TOKEN", "secretRef": "auth-token"}));
            };
            let environments = |profile: &mut Value| {
                let body = &mut profile["resources"][0]["body"]["properties"];
                body["managedEnvironmentId"] = body["environmentId"].clone();
            };
            let all_secrets_volume = |profile: &mut Value| {
                profile["resources"][0]["body"]["properties"]["template"]["volumes"] =
                    json!([{"name": "material", "storageType": "Secret"}]);
            };
            for edit in [
                &auth as &dyn Fn(&mut Value),
                &environments,
                &all_secrets_volume,
            ] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                accept(
                    &d,
                    CLI_ACTOR,
                    Kind::Create,
                    None,
                    request_with("contoso", edit),
                    NOW,
                )
                .unwrap();
                let before = memory.names();
                let arm = arm([]);
                assert_eq!(
                    run(&d, &arm).unwrap_err().code,
                    "writer_key_delivery_launch_unbound"
                );
                assert!(arm.sent.borrow().is_empty());
                assert_eq!(memory.names(), before);
            }
        }

        /// [`Arm`], running `race` once just before request `at` is sent.
        struct Racing<'a> {
            arm: Arm,
            at: usize,
            race: RefCell<Option<Box<dyn FnOnce() + 'a>>>,
        }

        impl Recording for Racing<'_> {}

        impl Transport for Racing<'_> {
            fn storage(&self, id: &str) -> Result<Option<Value>, String> {
                let child = self.arm.storage(id)?;
                if self.at == 0
                    && let Some(race) = self.race.borrow_mut().take()
                {
                    race();
                }
                Ok(child)
            }

            fn send(
                &self,
                request: reqwest::blocking::Request,
                confirm: Option<&dyn Fn() -> Result<(), ApiError>>,
            ) -> Result<Reply, ApiError> {
                let race = (self.arm.sent.borrow().len() == self.at)
                    .then(|| self.race.borrow_mut().take())
                    .flatten();
                if let Some(race) = race {
                    race();
                }
                self.arm.send(request, confirm)
            }

            fn associate(&self, url: &reqwest::Url, identity: &Identity) -> Result<(), ApiError> {
                self.arm.associate(url, identity)
            }
        }

        /// The CLI `cancel` verb: requested unless a terminal is sealed, then
        /// released (a sealed terminal replays).
        fn cancel(d: &Deployments, id: &str) -> Result<TerminalOutcome, ApiError> {
            let intent = d.ops.load(id)?.intent;
            if d.ops.terminal(id)?.is_none() {
                crate::server::tenant_provisioning::request_cancel(
                    &d.ops, &d.objects, &intent, NOW,
                )?;
            }
            Ok(d.ops.release(&d.objects, &intent, NOW)?.outcome().clone())
        }

        fn slot(d: &Deployments, id: &str) -> Slot {
            let tenant = d.ops.load(id).unwrap().intent.tenant_id;
            let (snapshot, _) = d.objects.read().unwrap();
            snapshot.lifecycle(&tenant).unwrap().slot.clone()
        }

        /// A cancel refused `cleanup_pending`: nothing sealed, the journal
        /// open and the reservation still held, its cancellation requested.
        fn pending(d: &Deployments, id: &str, error: ApiError) {
            assert_eq!(error.code, "cleanup_pending", "{}", error.message);
            assert!(d.ops.terminal(id).unwrap().is_none());
            assert!(!d.ops.journal(id).unwrap().closed);
            assert!(matches!(
                slot(d, id),
                Slot::Reserved { operation_id, cancellation_requested: true, .. }
                    if operation_id == id
            ));
        }

        /// Sealed `Cancelled`, the journal closed and the slot released.
        fn released(d: &Deployments, id: &str) {
            assert_eq!(
                d.ops.terminal(id).unwrap().map(|t| t.outcome),
                Some(TerminalOutcome::Cancelled)
            );
            assert!(d.ops.journal(id).unwrap().closed);
            assert!(matches!(
                slot(d, id),
                Slot::Released { operation_id, .. } if operation_id == id
            ));
        }

        fn unresolved(d: &Deployments, id: &str) -> usize {
            d.ops
                .journal(id)
                .unwrap()
                .steps
                .iter()
                .filter(|s| s.outcome == StepOutcome::Uncertain {})
                .count()
        }

        /// EPIC-004 ITEM-011: a key-only delivery may have created a live
        /// writer no action of this operation can delete, so a cancel never
        /// seals `Cancelled` over it nor releases its reservation: neither
        /// once the create is sent nor once a bound readback settles it.
        #[test]
        fn a_delivered_key_only_writer_keeps_a_cancel_cleanup_pending() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = Operations::operation_id(CLI_ACTOR, "contoso");
            let sent = delivered(&d);
            pending(&d, &id, cancel(&d, &id).unwrap_err());
            let readback = arm([found(&live(&sent))]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            assert_eq!(unresolved(&d, &id), 0);
            pending(&d, &id, cancel(&d, &id).unwrap_err());
        }

        fn activated_installer(d: &Deployments, memory: &Memory) -> (Intent, Route, Vec<u8>) {
            use crate::server::tenant_provisioning::{activate, seed::custody::runtime};
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let name = aca::bound_app_name(&op, "writer").unwrap();
            let writer = format!("{}/{name}", WRITER.rsplit_once('/').unwrap().0);
            let accepted = reserved_with(d, "contoso", |p| {
                seed_tests::create::installer_for(p, &op);
                p["resources"][0]["id"] = json!(writer);
            });
            let intent = &accepted.intent;
            let tenant = &intent.tenant_id;
            seed_writer(d, None, CLI_ACTOR, "contoso", None).unwrap();
            issue_validator(d, intent);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(d, &first).unwrap(), Delivery::Dispatched);
            let sent: Value =
                serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            let mut app = live(&sent);
            app["id"] = json!(writer);
            let unresolved = memory.raw(&d.ops.name(&op, "journal.json")).unwrap();
            let readback = arm([found(&app)]);
            assert_eq!(run(d, &readback).unwrap(), Delivery::NamesPresent);
            let lineage = seed::published(&d.ops, d.handoff().unwrap(), &op)
                .unwrap()
                .receipt
                .lineage;
            let route = Route {
                tenant: tenant.clone(),
                kind: control_state::Kind::Dedicated,
                writer: format!("https://{name}.internal.blue-1.westus2.azurecontainerapps.io"),
                reader: None,
                audience: runtime::audience(tenant),
                lineage,
                epoch: Some(1),
                authority_mode: None,
                binding_generation: 0,
                read_routing: control_state::ReadRouting::WriterOnly,
            };
            // Model only the prior sealed activation; production still needs a clock proof.
            let now = wall_ms();
            activate(&d.ops, &d.objects, intent, &route, &"a".repeat(64), now).unwrap();
            d.ops.release(&d.objects, intent, now).unwrap();
            (accepted.intent, route, unresolved)
        }

        #[test]
        fn encrypted_reader_scales_only_from_its_settled_creation() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (_, route, _) = activated_installer(&d, &memory);
            crate::server::tenant_provisioning::worker::exercise_installed_reader(
                &d.ops, &d.objects, &memory, route,
            );
        }

        #[test]
        fn first_reader_plan_recognizes_only_the_settled_installed_writer() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (intent, _, unresolved) = activated_installer(&d, &memory);
            let tenant = &intent.tenant_id;
            let op = intent.operation_id;
            let name = aca::bound_app_name(&op, "writer").unwrap();
            let writer = format!("{}/{name}", WRITER.rsplit_once('/').unwrap().0);
            let now = wall_ms();
            let inputs = vec![b"reader profile".to_vec(), b"scale".to_vec()];
            let change = Payload::SetReaders {
                tenant_id: tenant.clone(),
                fleet: Fleet::Present {
                    min_replicas: 1,
                    max_replicas: 2,
                    reader_profile: sha256_hex(&inputs[0]),
                    scaling_rule: sha256_hex(&inputs[1]),
                    read_routing: control_state::ReadRouting::WriterOnly,
                },
            };
            let reader = d
                .ops
                .accept(CLI_ACTOR, "reader", &change, &inputs, now)
                .unwrap()
                .intent;
            let plan =
                || aca::reader_apps(&d.ops, &d.objects, &reader, Some("https://reader.internal"));
            let names = memory.names();
            let planned = plan().unwrap();
            assert!(!planned.plan.contains(&writer));
            assert_eq!(planned.writers, std::slice::from_ref(&writer));
            assert!(planned.readers.is_empty());
            assert_eq!(memory.names(), names);
            let key = d.ops.name(&op, DELIVERY);
            let delivery = memory.raw(&key).unwrap();
            for field in [
                "operation_id",
                "writer",
                "bundle_digest",
                "seed_digest",
                "deployment_id",
            ] {
                let mut bad: Value = serde_json::from_slice(&delivery).unwrap();
                bad[field] = json!("elsewhere");
                memory.set_raw(&key, &serde_json::to_vec(&bad).unwrap());
                assert!(plan().is_err(), "{field}");
            }
            memory.remove(&key);
            assert!(plan().is_err());
            memory.set_raw(&key, &delivery);
            let manifest = memory
                .names()
                .into_iter()
                .find(|path| path.ends_with(&format!("/{op}/manifest.json")))
                .unwrap();
            let published = memory.raw(&manifest).unwrap();
            memory.remove(&manifest);
            assert!(plan().is_err());
            memory.set_raw(&manifest, &published);
            let journal = d.ops.name(&op, "journal.json");
            let sealed = memory.raw(&journal).unwrap();
            let mut bad = d.ops.journal(&op).unwrap();
            let installed = bad
                .steps
                .iter_mut()
                .find(|s| s.action.operation == "seed-install")
                .unwrap();
            installed.outcome = StepOutcome::Settled {
                observed: seed::install::observed(b"foreign"),
            };
            memory.set_raw(&journal, &serde_json::to_vec(&bad).unwrap());
            assert!(plan().is_err());
            memory.set_raw(&d.ops.name(&op, "journal.json"), &unresolved);
            assert!(plan().is_err());
            memory.set_raw(&journal, &sealed);

            let port = Port::default();
            let driver =
                |intent| aca::Driver::new(&d.ops, &port, intent, "reader-check", None, 1).unwrap();
            let first = driver(&reader);
            let reserve = || {
                first.reserve_readers_checked(
                    &d.objects,
                    Some("https://reader.internal"),
                    &planned,
                    now,
                )
            };
            let mut altered: Value = serde_json::from_slice(&delivery).unwrap();
            altered["projected_sha256"] = json!("f".repeat(64));
            memory.set_raw(&key, &serde_json::to_vec(&altered).unwrap());
            assert_eq!(reserve().unwrap_err().code, "reader_anchor_changed");
            assert!(matches!(slot(&d, &op), Slot::Released { .. }));
            memory.set_raw(&key, &delivery);
            reserve().unwrap();
            assert_eq!(plan().unwrap().writers, planned.writers);
            assert_eq!(
                cancel(&d, &reader.operation_id).unwrap(),
                TerminalOutcome::Cancelled
            );

            // A cancellation hop and a successful no-op removal must not
            // turn the supplementary writer into a stoppable app.
            let absent = Payload::SetReaders {
                tenant_id: tenant.clone(),
                fleet: Fleet::Absent {},
            };
            let remove = d
                .ops
                .accept(CLI_ACTOR, "remove", &absent, &[], now)
                .unwrap()
                .intent;
            let removal = driver(&remove);
            removal.reserve_readers(&d.objects, None, now).unwrap();
            assert!(aca::removal_stop_ids(&d.ops, &remove).unwrap().is_empty());
            let outcome = removal
                .set_readers(&d.objects, None, None, None, now)
                .unwrap();
            let TerminalOutcome::Succeeded { receipt } = outcome.outcome() else {
                panic!("expected removal")
            };
            let later = d
                .ops
                .accept(CLI_ACTOR, "later", &change, &inputs, now)
                .unwrap()
                .intent;
            let again =
                aca::reader_apps(&d.ops, &d.objects, &later, Some("https://reader.internal"))
                    .unwrap();
            assert_eq!(again.writers, [writer]);
            let retire = Payload::Retire {
                tenant_id: tenant.clone(),
                expected_receipt: receipt_digest(receipt),
                reason: "test".into(),
                data_disposition: crate::server::tenant_provisioning::DataDisposition::Retain,
            };
            let stop = d
                .ops
                .accept(CLI_ACTOR, "retire", &retire, &[], now)
                .unwrap()
                .intent;
            driver(&stop).reserve_retirement(&d.objects, now).unwrap();
            let retirement = d.ops.journal(&stop.operation_id).unwrap();
            let StepOutcome::Settled { observed } = &retirement.steps[0].outcome else {
                panic!("unsettled retirement")
            };
            assert_eq!(observed.split(' ').count(), 2);
            assert_eq!(port.0.get(), 0);
        }

        /// The same for a generated installer's create: its install step,
        /// settled to the bundle by the bound readback, resolves only the
        /// install, never the delivered writer.
        #[test]
        fn a_delivered_installer_writer_keeps_a_cancel_cleanup_pending_once_settled() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            stage_installer(&d);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap(), Delivery::Dispatched);
            let body: Value =
                serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            pending(&d, &op, cancel(&d, &op).unwrap_err());
            let readback = arm([found(&live(&body))]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            assert_eq!(unresolved(&d, &op), 0);
            pending(&d, &op, cancel(&d, &op).unwrap_err());
        }

        /// A create whose answer was lost may have landed: reading the
        /// writer absent later proves nothing (ARM may still be creating
        /// it), so the cancel stays pending and nothing is resent.
        #[test]
        fn a_lost_writer_create_keeps_a_cancel_cleanup_pending_even_when_read_absent() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let first = arm([status(404), Err(conflict("lost", "lost"))]);
            assert_eq!(
                run(&d, &first).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            pending(&d, &id, cancel(&d, &id).unwrap_err());
            let absent = arm([status(404)]);
            assert_eq!(
                run(&d, &absent).unwrap_err().code,
                "writer_key_delivery_unconfirmed"
            );
            assert_eq!(methods(&absent), ["GET"]);
            pending(&d, &id, cancel(&d, &id).unwrap_err());
        }

        /// An intent recorded before its create was a journal step (an
        /// earlier binary's) still holds a cancel. Its readback is read-only:
        /// no step is recorded or settled for it, and nothing is sent.
        #[test]
        fn a_legacy_delivery_intent_without_its_step_keeps_a_cancel_cleanup_pending() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = Operations::operation_id(CLI_ACTOR, "contoso");
            let sent = delivered(&d);
            let name = d.ops.name(&id, "journal.json");
            let mut journal: Value = serde_json::from_slice(&memory.raw(&name).unwrap()).unwrap();
            journal["steps"]
                .as_array_mut()
                .unwrap()
                .retain(|s| s["action"]["operation"] != "writer-key-delivery");
            memory.set_raw(&name, &serde_json::to_vec(&journal).unwrap());
            let legacy = d.ops.journal(&id).unwrap();
            assert_eq!(unresolved(&d, &id), 0);
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_some());

            let readback = arm([found(&live(&sent))]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            assert_eq!(d.ops.journal(&id).unwrap(), legacy);
            pending(&d, &id, cancel(&d, &id).unwrap_err());
        }

        /// A cancel sealed while a first delivery is in flight, before its
        /// create is recorded, ends it: nothing is recorded or sent after
        /// the seal, and the sealed cancel replays.
        #[test]
        fn a_cancel_sealed_before_the_create_is_recorded_stops_the_delivery() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let cancelled = RefCell::new(None);
            let racing = Racing {
                arm: arm([status(404), status(201)]),
                at: 0,
                race: RefCell::new(Some(Box::new(|| {
                    *cancelled.borrow_mut() = Some(cancel(&d, &id));
                }))),
            };
            let result = run(&d, &racing);
            assert_eq!(
                cancelled.borrow_mut().take().unwrap().unwrap(),
                TerminalOutcome::Cancelled
            );
            released(&d, &id);
            assert_eq!(methods(&racing.arm), ["GET"]);
            assert_eq!(result.unwrap_err().code, "operation_terminal");
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_none());
            assert_eq!(cancel(&d, &id).unwrap(), TerminalOutcome::Cancelled);
            released(&d, &id);
        }

        /// The create's step and the cancel's closing journal CAS are one
        /// order, not a pre-read: a seal committing between the step's read
        /// and its write wins, and the retried record finds the journal
        /// closed. No intent is created and the key is never sent.
        #[test]
        fn a_cancel_seal_winning_the_journal_cas_over_the_create_step_stops_the_delivery() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let (tx, rx) = std::sync::mpsc::channel();
            let (shared, op) = (memory.clone(), id.clone());
            memory.hook(Op::Put, "journal.json", move || {
                let other = Deployments::new(shared, CONTROL, PREFIX);
                tx.send(cancel(&other, &op).map_err(|e| e.code)).unwrap();
            });
            let arm = arm([status(404), status(201)]);
            let result = run(&d, &arm);
            assert_eq!(
                rx.try_recv().expect("no seal raced the create's step"),
                Ok(TerminalOutcome::Cancelled)
            );
            released(&d, &id);
            assert_eq!(methods(&arm), ["GET"]);
            assert_eq!(result.unwrap_err().code, "operation_terminal");
            assert!(memory.raw(&d.ops.name(&id, DELIVERY)).is_none());
        }

        /// A cancel racing a recorded create (its step landed first) sees
        /// that step and stays pending while the create is sent.
        #[test]
        fn a_cancel_racing_a_recorded_writer_create_stays_cleanup_pending() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let cancelled = RefCell::new(None);
            let racing = Racing {
                arm: arm([status(404), status(201)]),
                at: 1,
                race: RefCell::new(Some(Box::new(|| {
                    *cancelled.borrow_mut() = Some(cancel(&d, &id));
                }))),
            };
            assert_eq!(run(&d, &racing).unwrap(), Delivery::Dispatched);
            assert_eq!(methods(&racing.arm), ["GET", "PUT"]);
            pending(&d, &id, cancelled.borrow_mut().take().unwrap().unwrap_err());
        }

        /// Only a possible delivery holds a cancel: a seeded create whose
        /// delivery recorded nothing (a found target refuses before any
        /// record) still seals `Cancelled` and releases, and that sealed
        /// terminal replays whatever is written later.
        #[test]
        fn a_seeded_create_without_a_delivery_still_cancels_and_replays() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = staged(&d).intent.operation_id;
            let occupied = arm([found(&json!({"properties": {}}))]);
            assert_eq!(
                run(&d, &occupied).unwrap_err().code,
                "writer_key_delivery_target_unproven"
            );
            assert_eq!(methods(&occupied), ["GET"]);
            assert_eq!(cancel(&d, &id).unwrap(), TerminalOutcome::Cancelled);
            released(&d, &id);
            memory.set_raw(&d.ops.name(&id, DELIVERY), b"{}");
            assert_eq!(cancel(&d, &id).unwrap(), TerminalOutcome::Cancelled);
            released(&d, &id);
        }

        /// A generated installer's create whose writer states `resources`
        /// (the init copies them), delivered once: its operation and the
        /// sent body.
        fn installed(d: &Deployments, resources: Value) -> (String, Value) {
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let accepted = reserved_with(d, "contoso", |p| {
                p["resources"][0]["body"]["properties"]["template"]["containers"][0]["resources"] =
                    resources;
                seed_tests::create::installer_for(p, &op);
            });
            seed_writer(d, None, CLI_ACTOR, "contoso", None).unwrap();
            issue_validator(d, &accepted.intent);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(d, &first).unwrap(), Delivery::Dispatched);
            let body = serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
            (op, body)
        }

        /// `app` as ACA reads it back reporting `main`'s and the init's
        /// `resources.ephemeralStorage` (`None`: not reported).
        fn ephemeral(app: &Value, main: Option<&str>, init: Option<&str>) -> Value {
            let mut app = app.clone();
            let template = &mut app["properties"]["template"];
            if let Some(size) = main {
                template["containers"][0]["resources"]["ephemeralStorage"] = json!(size);
            }
            if let Some(size) = init {
                template["initContainers"][0]["resources"]["ephemeralStorage"] = json!(size);
            }
            app
        }

        /// A readback of `app` that is not the bound launch: refused
        /// unproven after only its read, settling nothing, and not the
        /// delivered writer's provenance either.
        fn unproven(d: &Deployments, op: &str, app: &Value, case: &str) {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            let readback = arm([found(app)]);
            let error = run(d, &readback).unwrap_err();
            assert_eq!(error.code, "writer_key_delivery_target_unproven", "{case}");
            assert_eq!(methods(&readback), ["GET"], "{case}");
            assert_eq!(unresolved(d, op), 1, "{case}");
            let provenance = provenance(&d.ops, d.handoff().unwrap(), op, WRITER)
                .unwrap()
                .unwrap();
            assert!(!provenance.observed(app), "{case}");
        }

        #[test]
        fn installer_without_a_registry_refuses_an_added_pull_binding() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (op, body) = installed(&d, json!({"cpu": 0.5, "memory": "1Gi"}));
            let mut app = live(&body);
            app["properties"]["configuration"]["registries"] =
                json!([{"server":"example.azurecr.io","identity":"system"}]);
            unproven(&d, &op, &app, "unexpected registry");
            app["properties"]["configuration"]["registries"] = json!([]);
            let readback = arm([found(&app)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
        }

        #[test]
        fn installer_registry_readback_allows_only_empty_aca_credential_defaults() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let op = Operations::operation_id(CLI_ACTOR, "contoso");
            let accepted = reserved_with(&d, "contoso", |p| {
                seed_tests::create::installer_for(p, &op);
                p["resources"][0]["body"]["properties"]["configuration"]["registries"] = json!([{
                    "server": "example.azurecr.io",
                    "identity": linked(1).writer_identities[0].resource_id
                }]);
            });
            seed_writer(&d, None, CLI_ACTOR, "contoso", None).unwrap();
            issue_validator(&d, &accepted.intent);
            let first = arm([status(404), status(201)]);
            assert_eq!(run(&d, &first).unwrap(), Delivery::Dispatched);
            let mut app =
                live(&serde_json::from_slice(first.sent.borrow()[1].3.as_ref().unwrap()).unwrap());
            let registry = &mut app["properties"]["configuration"]["registries"][0];
            registry["username"] = json!("");
            registry["passwordSecretRef"] = json!("");
            for (field, value) in [
                ("username", "other"),
                ("passwordSecretRef", "other"),
                ("Identity", "system"),
            ] {
                let mut changed = app.clone();
                changed["properties"]["configuration"]["registries"][0][field] = json!(value);
                unproven(&d, &op, &changed, field);
            }
            let mut extra = app.clone();
            extra["identity"]["userAssignedIdentities"]["other"] = json!({});
            unproven(&d, &op, &extra, "additional identity");
            let readback = arm([found(&app)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
        }

        /// ITEM-010: ACA adds its default `resources.ephemeralStorage` to a
        /// container that omits it (live: an installer init stated at 0.25
        /// vCPU and 0.5Gi read back with "1Gi"). An installer launch whose
        /// live main and init both report exactly the documented default
        /// for their stated cpu (0.25: 1Gi, 0.5: 2Gi, 1: 4Gi, more: 8Gi) is
        /// still the bound launch: its provenance holds and its readback
        /// settles the install without resending. A cpu with no documented
        /// size (0.75) is never assumed one.
        #[test]
        fn an_installer_read_back_with_the_documented_ephemeral_storage_default_is_bound() {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            for (resources, size) in [
                (json!({"cpu": 0.25, "memory": "0.5Gi"}), "1Gi"),
                (json!({"cpu": 0.5, "memory": "1Gi"}), "2Gi"),
                (json!({"cpu": 1, "memory": "2Gi"}), "4Gi"),
                (json!({"cpu": 2, "memory": "4Gi"}), "8Gi"),
            ] {
                let dir = seed_tests::private_dir();
                let memory = Arc::new(Memory::default());
                let d = open(&memory, dir.path());
                let (op, body) = installed(&d, resources);
                let app = ephemeral(&live(&body), Some(size), Some(size));
                let provenance = provenance(&d.ops, d.handoff().unwrap(), &op, WRITER)
                    .unwrap()
                    .unwrap();
                assert!(provenance.observed(&app), "{size}");
                let readback = arm([found(&app)]);
                assert_eq!(
                    run(&d, &readback).unwrap(),
                    Delivery::NamesPresent,
                    "{size}"
                );
                assert_eq!(methods(&readback), ["GET"]);
                assert_eq!(unresolved(&d, &op), 0, "{size}");
            }
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (op, body) = installed(&d, json!({"cpu": 0.75, "memory": "1.5Gi"}));
            for size in ["2Gi", "4Gi"] {
                let app = ephemeral(&live(&body), Some(size), Some(size));
                unproven(&d, &op, &app, size);
            }
        }

        /// Only that provider addition, exactly: a size missing on the main,
        /// another or misspelled size on either, one not the stated cpu's
        /// default, or an init whose stated cpu, memory or any other field
        /// differs, or that gains any unknown field, is not the bound
        /// launch. The defaulted launch still settles afterwards.
        #[test]
        fn an_installer_read_back_with_any_other_ephemeral_storage_or_init_change_is_unproven() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (op, body) = installed(&d, json!({"cpu": 0.5, "memory": "1Gi"}));
            let app = live(&body);
            let defaulted = ephemeral(&app, Some("2Gi"), Some("2Gi"));
            let changed = |edit: &dyn Fn(&mut Value)| {
                let mut app = defaulted.clone();
                edit(&mut app["properties"]["template"]["initContainers"][0]);
                app
            };
            let mut second = defaulted.clone();
            let init = second["properties"]["template"]["initContainers"][0].clone();
            second["properties"]["template"]["initContainers"]
                .as_array_mut()
                .unwrap()
                .push(init);
            for (case, app) in [
                (
                    "only the init reports it",
                    ephemeral(&app, None, Some("2Gi")),
                ),
                (
                    "the init another size",
                    ephemeral(&app, Some("2Gi"), Some("1Gi")),
                ),
                (
                    "the main another size",
                    ephemeral(&app, Some("4Gi"), Some("2Gi")),
                ),
                (
                    "neither the cpu's size",
                    ephemeral(&app, Some("4Gi"), Some("4Gi")),
                ),
                (
                    "spelled otherwise",
                    ephemeral(&app, Some("2Gi"), Some("2.0Gi")),
                ),
                (
                    "a numeric size",
                    changed(&|i| i["resources"]["ephemeralStorage"] = json!(2)),
                ),
                (
                    "the key in another case",
                    changed(&|i| {
                        let resources = i["resources"].as_object_mut().unwrap();
                        resources.remove("ephemeralStorage");
                        resources.insert("EphemeralStorage".into(), json!("2Gi"));
                    }),
                ),
                (
                    "the init's cpu",
                    changed(&|i| i["resources"]["cpu"] = json!(0.25)),
                ),
                (
                    "the init resized with its size",
                    changed(&|i| {
                        i["resources"] =
                            json!({"cpu": 0.25, "memory": "0.5Gi", "ephemeralStorage": "1Gi"})
                    }),
                ),
                (
                    "the init's memory",
                    changed(&|i| i["resources"]["memory"] = json!("2Gi")),
                ),
                (
                    "an unknown resource",
                    changed(&|i| i["resources"]["gpu"] = json!(1)),
                ),
                (
                    "an unknown init field",
                    changed(&|i| i["probes"] = json!([])),
                ),
                (
                    "the init's args",
                    changed(&|i| i["args"][3] = json!("0".repeat(32))),
                ),
                (
                    "the init's mounts",
                    changed(&|i| i["volumeMounts"][1]["mountPath"] = json!("/x")),
                ),
                ("a second init", second),
            ] {
                unproven(&d, &op, &app, case);
            }
            let readback = arm([found(&defaulted)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(unresolved(&d, &op), 0);
        }

        /// A stated ephemeral storage is never relaxed: an installer stating
        /// "1Gi" at 0.5 vCPU read back with the default "2Gi" instead is
        /// unproven; read back as stated, it is bound.
        #[test]
        fn a_stated_installer_ephemeral_storage_still_compares_exactly() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (op, body) = installed(
                &d,
                json!({"cpu": 0.5, "memory": "1Gi", "ephemeralStorage": "1Gi"}),
            );
            let defaulted = ephemeral(&live(&body), Some("2Gi"), Some("2Gi"));
            unproven(&d, &op, &defaulted, "a stated size replaced by the default");
            let readback = arm([found(&live(&body))]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(unresolved(&d, &op), 0);
        }

        /// A generated installer whose main and init state no ephemeral
        /// storage is bound only with neither reporting one or both
        /// reporting exactly the documented default: a live main reporting
        /// it alone (the default, another size or type, or null), or
        /// otherwise beside the init's default, is not the bound launch.
        /// The exact pair, and the readback as sent, still are.
        #[test]
        fn an_installer_main_reporting_ephemeral_storage_without_its_init_is_unproven() {
            use crate::server::tenant_provisioning::seed::custody::delivery::provenance;
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let (op, body) = installed(&d, json!({"cpu": 0.5, "memory": "1Gi"}));
            let app = live(&body);
            let main = |size: Value, init: Option<&str>| {
                let mut app = ephemeral(&app, None, init);
                app["properties"]["template"]["containers"][0]["resources"]["ephemeralStorage"] =
                    size;
                app
            };
            for (case, app) in [
                ("the main's default alone", main(json!("2Gi"), None)),
                ("the main's numeric size alone", main(json!(2), None)),
                ("the main's other size alone", main(json!("4Gi"), None)),
                ("the main's null alone", main(Value::Null, None)),
                ("the main's numeric size", main(json!(2), Some("2Gi"))),
                ("the main's null", main(Value::Null, Some("2Gi"))),
            ] {
                unproven(&d, &op, &app, case);
            }
            let pair = ephemeral(&app, Some("2Gi"), Some("2Gi"));
            let provenance = provenance(&d.ops, d.handoff().unwrap(), &op, WRITER)
                .unwrap()
                .unwrap();
            assert!(provenance.observed(&app));
            assert!(provenance.observed(&pair));
            let readback = arm([found(&pair)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            assert_eq!(unresolved(&d, &op), 0);
        }

        /// A key-only launch has no generated init to pair with, so the
        /// installer's pairing leaves its readback as it was: a main
        /// reporting ACA's storage alone is still its bound writer.
        #[test]
        fn a_key_only_read_back_is_unaffected_by_the_installer_storage_pairing() {
            let dir = seed_tests::private_dir();
            let memory = Arc::new(Memory::default());
            let d = open(&memory, dir.path());
            let id = Operations::operation_id(CLI_ACTOR, "contoso");
            let sent = delivered(&d);
            assert!(
                sent.pointer("/properties/template/initContainers")
                    .is_none()
            );
            let mut app = live(&sent);
            app["properties"]["template"]["containers"][0]["resources"]["ephemeralStorage"] =
                json!("2Gi");
            let readback = arm([found(&app)]);
            assert_eq!(run(&d, &readback).unwrap(), Delivery::NamesPresent);
            assert_eq!(methods(&readback), ["GET"]);
            assert_eq!(unresolved(&d, &id), 0);
        }
    }
}
