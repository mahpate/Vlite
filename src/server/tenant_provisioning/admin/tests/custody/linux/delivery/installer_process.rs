//! Encrypted installation and reader delivery, recording ARM and loopback Blob storage.
use super::*;
use crate::server::cloud_backup::{AuthMode, Target, azure};
use crate::server::tenant_provisioning::{
    Served, activate, archive_target, projection, reader_inputs, validator_bound,
};
use crate::server::{ReaderApply, ReaderApplyConfig};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Container {
    id: String,
    attached: Option<std::process::Child>,
}

impl Container {
    fn create(command: &mut Command) -> Self {
        let created = command.output().unwrap();
        assert!(created.status.success());
        let id = String::from_utf8(created.stdout).unwrap().trim().to_owned();
        assert!(is_hex(&id, 64));
        Self { id, attached: None }
    }

    fn start(&mut self) -> String {
        let mut child = Command::new("docker")
            .args(["start", "-a", &self.id])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        self.attached = Some(child);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(BufReader::new(stdout).lines().next());
        });
        let line = rx
            .recv_timeout(Duration::from_secs(45))
            .unwrap()
            .expect("server did not start")
            .unwrap();
        let base = line.strip_prefix("LISTENING ").unwrap();
        assert!(base.starts_with("http://127.0.0.1:"));
        base.to_owned()
    }

    fn expect_unproven(&self) {
        let output = Command::new("timeout")
            .args(["45", "docker", "start", "-a", &self.id])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("projection_freshness_unproven"));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("LISTENING"));
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let removed = Command::new("docker")
            .args(["rm", "-f", &self.id])
            .output()
            .is_ok_and(|output| output.status.success());
        if let Some(child) = &mut self.attached {
            if !removed {
                let _ = child.kill();
            }
            if let Err(error) = child.wait() {
                eprintln!("Failed to reap docker attach: {error}");
                assert!(std::thread::panicking());
            }
        }
        if !removed {
            eprintln!("Failed to remove installer test container {}", self.id);
            assert!(std::thread::panicking());
        }
    }
}

// Keep both container pairs and prefixes from the accepted profile. Only
// transport and the account change for the disposable loopback instance.
fn local(mut target: Target) -> Target {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap();
    let url = reqwest::Url::parse(&endpoint).unwrap();
    assert_eq!(url.scheme(), "http");
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    assert_eq!(url.path(), "/devstoreaccount1");
    assert_eq!(target.auth, AuthMode::ManagedIdentity);
    assert!(target.endpoint.is_none());
    target.endpoint = Some(endpoint);
    target.account = "devstoreaccount1".into();
    target.auth = AuthMode::EmulatorSharedKey;
    target.client_id = None;
    target
}

#[test]
#[ignore = "requires Linux pwsh, Docker, VLITE_INSTALLER_SERVER, VLITE_INSTALLER_RUNTIME, CONTAINER_APP_REPLICA_NAME and a fresh four-container Azurite"]
fn dashboard_installer_starts_a_pending_encrypted_writer() {
    let dir = seed_tests::private_dir();
    let memory = Arc::new(Memory::default());
    let mut d = open(&memory, dir.path());
    let plans = dashboard_plans();
    let plan = &plans[1];
    assert!(plan["Principal"].as_str().unwrap().starts_with("user:"));
    let intent = seed_dashboard(&d, plan);
    let op = &intent.operation_id;
    let tenant = &intent.tenant_id;
    let trust_bundle = installer_reader_trust(&d, &intent).unwrap();
    let reader_intent = reader_submission(&d, &intent, &trust_bundle.to_string());
    assert!(pending_create(&d.objects.read().unwrap().0, &intent));
    let key = std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap();
    let connect = |target: &Target| {
        azure::connect_with(
            &local(target.clone()),
            Some(base64::prelude::BASE64_STANDARD.decode(&key).unwrap()),
            azure::IdentitySource::Imds,
        )
    };
    let transport = arm([status(404), status(201)]);
    let delivery = d.ops.delivery(op).unwrap().unwrap();
    d.ops
        .acknowledge_delivery(op, delivery.generation, &delivery.credential_id)
        .unwrap();
    d.installer_delivery_approvals
        .insert(op.clone(), intent.request_digest.clone());
    d.refresh_next(&mut String::new(), |d, i| {
        d.deliver_approved(
            i,
            &worker::installer_test_proofs(),
            |deployment, approval| {
                let result = deliver(
                    d,
                    deployment,
                    &fence(d),
                    &transport,
                    None,
                    Some(approval),
                    connect,
                )?;
                assert_eq!(result, Delivery::Dispatched);
                Ok(())
            },
        )
    })
    .unwrap();
    assert_eq!(methods(&transport), ["GET", "PUT"]);
    let url = reqwest::Url::parse(&transport.sent.borrow()[1].1).unwrap();
    let app_id = url.path();
    let sent: Value =
        serde_json::from_slice(transport.sent.borrow()[1].3.as_ref().unwrap()).unwrap();
    let writer_identity =
        &plan["Submission"]["request"]["archive_target"]["writer_identities"][0]["resource_id"];
    assert_eq!(
        sent["properties"]["configuration"]["registries"],
        json!([{"server":"example.azurecr.io","identity":writer_identity}])
    );
    let secrets = sent["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap();
    assert_eq!(secrets.len(), 8);
    let value = |i: usize| secrets[i]["value"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(value(4)).unwrap(),
        trust_bundle
    );
    assert_eq!(
        installer_reader_trust(&d, &intent).unwrap_err().code,
        "reader_trust_unavailable"
    );
    let data = seed_tests::private_dir();
    let bundle = seed_tests::private_dir();
    let token = seed_tests::private_dir();
    let files = seed_tests::private_dir();
    let root = files.path();
    write_private(bundle.path(), "bundle.json", value(1).as_bytes()).unwrap();
    write_private(token.path(), "backend.token", value(2).as_bytes()).unwrap();
    write_private(root, "emulator.key", key.as_bytes()).unwrap();
    write_private(root, "public-keys.json", value(4).as_bytes()).unwrap();
    // The report compares the live descriptor with /data/vectors.vlite.
    // Keep that path, the projected mounts and both generated commands intact.
    // The build may have a private umask. Change only a disposable copy.
    let bin = seed_tests::private_dir();
    let server = bin.path().join("vlite-server");
    fs::copy(std::env::var_os("VLITE_INSTALLER_SERVER").unwrap(), &server).unwrap();
    fs::set_permissions(&server, fs::Permissions::from_mode(0o555)).unwrap();
    let image = std::env::var("VLITE_INSTALLER_RUNTIME").unwrap();
    assert!(
        image
            .strip_prefix("sha256:")
            .is_some_and(|id| is_hex(id, 64))
    );
    let owner = data.path().metadata().unwrap();
    let (uid, gid) = if owner.uid() == 0 {
        (10001, 10001)
    } else {
        (owner.uid(), owner.gid())
    };
    let prepare_mount = |path: &Path| {
        if owner.uid() == 0 {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                assert!(entry.file_type().unwrap().is_file());
                std::os::unix::fs::chown(entry.path(), Some(uid), Some(gid)).unwrap();
            }
            std::os::unix::fs::chown(path, Some(uid), Some(gid)).unwrap();
        }
    };
    prepare_mount(data.path());
    prepare_mount(bundle.path());
    let container = |action: &str, role: &Value, mounts: &[(&str, &Path)], database_key: &str| {
        let mut cmd = Command::new("docker");
        let executable = "/usr/local/bin/vlite-server";
        cmd.args([
            action,
            "--pull=never",
            "--read-only",
            "--cap-drop=ALL",
            "--user",
        ])
        .arg(format!("{uid}:{gid}"))
        .args(["--tmpfs", "/tmp"]);
        if let Some(command) = role.get("command") {
            assert_eq!(command, &json!([executable]));
            cmd.args(["--entrypoint", executable]);
        }
        cmd.arg("--mount")
            .arg(format!(
                "type=bind,src={},dst={executable},readonly",
                server.display()
            ))
            .args(["--env", "VLITE_ENCRYPTION_KEY_HEX"])
            .env("VLITE_ENCRYPTION_KEY_HEX", database_key);
        for mount in role["volumeMounts"].as_array().unwrap() {
            let volume = mount["volumeName"].as_str().unwrap();
            let (_, source) = mounts.iter().find(|(name, _)| *name == volume).unwrap();
            let mode = if volume == "vlite-data" {
                ""
            } else {
                ",readonly"
            };
            let dest = mount["mountPath"].as_str().unwrap();
            cmd.arg("--mount").arg(format!(
                "type=bind,src={},dst={dest}{mode}",
                source.display()
            ));
        }
        cmd
    };
    let writer_mounts = [
        ("vlite-data", data.path()),
        ("seed-install", bundle.path()),
        ("vlite-token", token.path()),
        ("vlite-runtime", root),
    ];
    let template = &sent["properties"]["template"];
    assert_eq!(template["volumes"][0]["storageType"], "NfsAzureFile");
    let init = &template["initContainers"][0];
    let output = container("run", init, &writer_mounts, value(0))
        .args(["--rm", "--network=none", &image])
        .args(
            init["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap()),
        )
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(output.status.success());
    let placed: Value = serde_json::from_slice(&output.stdout).unwrap();
    let receipt = seed::published(&d.ops, d.handoff().unwrap(), op)
        .unwrap()
        .receipt;
    let lineage = receipt.lineage;
    assert_eq!(placed["placement"], "created");
    assert_eq!(placed["lineage"], lineage);
    assert_eq!(
        data.path().join("vectors.vlite").metadata().unwrap().uid(),
        uid
    );
    let expected = seed::install::expected_completion(
        &d.ops.journal(op).unwrap(),
        op,
        app_id,
        &receipt,
        value(1).as_bytes(),
    )
    .unwrap();
    let mut trust: Value = serde_json::from_str(value(3)).unwrap();
    let control: Target = serde_json::from_str(value(5)).unwrap();
    let archive: Target = serde_json::from_str(value(6)).unwrap();
    let mut policy: Value = serde_json::from_str(value(7)).unwrap();
    assert_eq!(policy["target"], serde_json::to_value(&archive).unwrap());
    policy["target"] = json!(local(archive.clone()));
    let emulator = "/run/vlite/emulator.key";
    trust["control_projection"]["store"]["shared_key_file"] = json!(emulator);
    for (name, doc) in [
        ("control-target.json", json!(local(control.clone()))),
        ("archive-target.json", policy["target"].clone()),
        ("archive-policy.json", policy),
        ("trust.json", trust.clone()),
    ] {
        write_private(root, name, &serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    prepare_mount(token.path());
    prepare_mount(root);
    let sets = connect(&archive).unwrap();
    let before = sets.read_authority().unwrap().unwrap().record;
    assert!(before.writer_id.is_none() && before.head.is_none());
    let main = &template["containers"][0];
    let mut command = container("create", main, &writer_mounts, value(0));
    command.args([
        "--network=host",
        "--env",
        "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE=/run/vlite/emulator.key",
        &image,
    ]);
    for arg in main["args"].as_array().unwrap() {
        match arg.as_str().unwrap() {
            "0.0.0.0:8080" => command.arg("127.0.0.1:0"),
            other => command.arg(other),
        };
    }
    let mut writer = Container::create(command.args(["--authority-shared-key-file", emulator]));
    let base = writer.start();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let ready = || client.get(format!("{base}/ready")).send().unwrap();
    let status: Value =
        serde_json::from_slice(&ready().error_for_status().unwrap().bytes().unwrap()).unwrap();
    let name = aca::bound_app_name(op, "writer").unwrap();
    let mut app = live(&sent);
    app["id"] = json!(app_id);
    app["properties"]["configuration"]["ingress"]["fqdn"] = json!(format!(
        "{name}.internal.blue-1.westus2.azurecontainerapps.io"
    ));
    let served = Served::observe(app_id, &app, &status).unwrap();
    assert_eq!(served.pending_operation.as_ref(), Some(op));
    assert_eq!(served.epoch, 1);
    let record = sets.read_authority().unwrap().unwrap().record;
    assert!(record.writer_id.is_some());
    assert_eq!(record.lineage, format!("{lineage:016x}"));
    let head = record.head.unwrap();
    assert_eq!(head.epoch, 1);
    let (state, _) = d.objects.read().unwrap();
    assert_eq!(served.generation, state.generation());
    assert!(state.record_for(tenant).is_none());
    let validator = d.ops.delivery(op).unwrap().unwrap().credential_id;
    let grant = validator_bound(&d.ops, &state, &intent, &validator, lineage, wall_ms()).unwrap();
    let signer = d
        .custody()
        .unwrap()
        .validator(&d.ops, tenant)
        .unwrap()
        .signer;
    served
        .observe_install(
            &signer,
            &grant,
            trust["audience"].as_str().unwrap(),
            served.generation,
            wall_ms(),
            &expected,
            lineage,
            |url, token| {
                let reply = client
                    .get(format!("{base}{}", url.path()))
                    .header(crate::server::principal_envelope::HEADER, token)
                    .send()
                    .unwrap();
                Ok((
                    reply.status().as_u16(),
                    serde_json::from_slice(&reply.bytes().unwrap()).unwrap(),
                ))
            },
        )
        .unwrap();

    let (store, prefix) = connect(&control).unwrap().coordination();
    let object = trust["control_projection"]["store"]["object"]
        .as_str()
        .unwrap();
    let publisher = projection::Publisher::new(
        d.objects.clone(),
        store.clone(),
        format!("{prefix}{object}"),
        trust["s_ctl_ms"].as_u64().unwrap(),
    )
    .unwrap();
    publisher.publish(tenant, None, wall_ms).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while ready().status() != 503 {
        assert!(
            Instant::now() < deadline,
            "withdrawal did not revoke readiness"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        writer
            .attached
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none()
    );
    assert!(d.objects.read().unwrap().0.record_for(tenant).is_none());

    // Only the delivery fixture needs a previous activation. Fork it from
    // the settled journal; leave the real pending source unrouted throughout.
    let readback = arm([found(&app)]);
    assert_eq!(
        deliver(&d, "contoso", &fence(&d), &readback, None, None, connect).unwrap(),
        Delivery::NamesPresent
    );
    let fork = Arc::new(Memory::default());
    for name in memory.names() {
        fork.set_raw(&name, &memory.raw(&name).unwrap());
    }
    let mut installed = Deployments {
        locked_admin: d.locked_admin.take(),
        ..Deployments::new(fork.clone(), CONTROL, PREFIX)
    };
    let route = Route {
        tenant: tenant.clone(),
        kind: control_state::Kind::Dedicated,
        writer: format!("https://{name}.internal.blue-1.westus2.azurecontainerapps.io"),
        reader: None,
        audience: trust["audience"].as_str().unwrap().into(),
        lineage,
        epoch: Some(1),
        authority_mode: None,
        binding_generation: 0,
        read_routing: control_state::ReadRouting::WriterOnly,
    };
    activate(
        &installed.ops,
        &installed.objects,
        &intent,
        &route,
        &"a".repeat(64),
        wall_ms(),
    )
    .unwrap();
    installed
        .ops
        .release(&installed.objects, &intent, wall_ms())
        .unwrap();
    let reader = reader_create(&installed, &intent, &fork, dir.path(), &reader_intent);
    let reader_identity = &reader["properties"]["configuration"]["registries"][0]["identity"];
    assert_ne!(writer_identity, reader_identity);
    let reader_op = &reader_intent.operation_id;
    d.locked_admin = installed.locked_admin.take();
    let delivered = &reader["properties"]["configuration"]["secrets"];
    assert_eq!(delivered.as_array().unwrap().len(), 7);
    for (index, (name, _)) in aca::READER_PROJECTIONS.iter().enumerate() {
        assert_eq!(delivered[index]["name"], format!("{name}-g1"));
    }
    let secret = |index: usize| delivered[index]["value"].as_str().unwrap();
    assert!(secret(6) == value(0));
    assert!(secret(5) != value(0) && secret(5) != value(2));
    assert_eq!(delivered[5]["name"], "backend-token-g1");
    assert_eq!(
        delivered[6]["name"],
        reader["properties"]["template"]["containers"][0]["env"][4]["secretRef"]
    );
    let scratch = seed_tests::private_dir();
    let target: Target = serde_json::from_str(secret(0)).unwrap();
    let config = |key| {
        let mut config: ReaderApplyConfig = serde_json::from_str(secret(3)).unwrap();
        assert!(config.isolated_pins && config.encryption_key.is_none());
        config.target_file = scratch.path().join("archive-target.json");
        config.shared_key_file = Some(root.join("emulator.key"));
        config.follower_dir = scratch.path().join("data");
        config.encryption_key = Some(key);
        config
    };
    write_private(
        scratch.path(),
        "archive-target.json",
        &serde_json::to_vec(&local(target)).unwrap(),
    )
    .unwrap();
    let slot = scratch.path().join("data/reader-a/database.vlite");
    let mut raw = [0; 32];
    assert!(is_hex(secret(6), 64));
    for (byte, pair) in raw.iter_mut().zip(secret(6).as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
    }
    no_key_stored(&memory, &raw);
    no_key_stored(&fork, &raw);
    let actual = crate::EncryptionKey::from_bytes(raw);
    raw[0] ^= 1;
    let wrong = crate::EncryptionKey::from_bytes(raw);
    crate::crypto::wipe(&mut raw);
    let error = ReaderApply::enroll(config(wrong)).err().unwrap();
    assert!(
        error.starts_with("cloud_set_corrupt: the encrypted database header failed verification")
    );
    assert!(!slot.exists());
    let follower = ReaderApply::enroll(config(actual.clone())).unwrap();
    let opened = crate::Database::open_read_only_encrypted(&slot, &actual).unwrap();
    assert_eq!(opened.lineage(), Some(lineage));
    assert_eq!(opened.sequence, head.sequence);
    assert!(crate::Database::open_read_only(&slot).is_err());
    drop(opened);
    follower.stop();
    assert_eq!(ready().status(), 503);
    assert_eq!(
        installed.objects.read().unwrap().0.record_for(tenant),
        Some(&route)
    );

    let runtime = seed_tests::private_dir();
    let startup = seed_tests::private_dir();
    let replica = seed_tests::private_dir();
    let emulator_file = "/run/vlite-token/emulator.key";
    write_private(startup.path(), "backend.token", secret(5).as_bytes()).unwrap();
    write_private(startup.path(), "emulator.key", key.as_bytes()).unwrap();
    let reader_template = &reader["properties"]["template"];
    let role = &reader_template["containers"][0];
    for (index, (_, name)) in aca::READER_PROJECTIONS.iter().enumerate() {
        let mount = &reader_template["volumes"][0]["secrets"][index];
        assert_eq!(mount["secretRef"], delivered[index]["name"]);
        assert_eq!(mount["path"], *name);
        let mut doc: Value = serde_json::from_str(secret(index)).unwrap();
        match *name {
            "archive-target.json" | "control-target.json" => {
                doc = json!(local(serde_json::from_value(doc).unwrap()));
            }
            "trust.json" => {
                doc["control_projection"]["store"]["shared_key_file"] = json!(emulator_file)
            }
            "reader.json" => doc["shared_key_file"] = json!(emulator_file),
            "public-keys.json" => {}
            _ => unreachable!(),
        }
        write_private(runtime.path(), name, &serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    assert_eq!(
        reader_template["volumes"][1]["secrets"][0]["secretRef"],
        delivered[5]["name"]
    );
    let mounts = [
        ("vlite-config", runtime.path()),
        ("vlite-token", startup.path()),
        ("vlite-data", replica.path()),
    ];
    for (_, path) in mounts {
        prepare_mount(path);
    }
    let mut cmd = container("create", role, &mounts, secret(6));
    for var in role["env"].as_array().unwrap() {
        if let Some(text) = var["value"].as_str() {
            let name = var["name"].as_str().unwrap();
            assert!(name.starts_with("VLITE_HA_PROJECTION_"));
            cmd.args(["--env", name]).env(name, text);
        }
    }
    cmd.args([
        "--network=host",
        "--env",
        "CONTAINER_APP_REPLICA_NAME=reader-local",
        &image,
    ]);
    for arg in role["args"].as_array().unwrap() {
        cmd.arg(match arg.as_str().unwrap() {
            "0.0.0.0:8080" => "127.0.0.1:0",
            other => other,
        });
    }
    let mut server = Container::create(&mut cmd);
    server.expect_unproven();
    assert!(!replica.path().join("reader-a").exists());
    assert_eq!(ready().status(), 503);

    d.pending_refresh = Some(control_state::PollThread::default());
    let d = Arc::new(d);
    let pending = seed::custody::delivery::pending_validator(&d, &intent).unwrap();
    let generation = publisher
        .publish_checked(tenant, Some(&pending), wall_ms, |state| {
            let grant = validator_bound(&d.ops, state, &intent, &validator, lineage, wall_ms())?;
            seed::custody::delivery::check_installer_grant(state, &intent, &grant)
        })
        .unwrap()
        .source_generation();
    let revision = || {
        let blob = store.get(&format!("{prefix}{object}"), 64 * 1024).unwrap();
        let witness: Value = serde_json::from_slice(&blob.bytes).unwrap();
        witness["witness_revision"].as_u64().unwrap()
    };
    let initial = revision();
    let journal = d.ops.journal(op).unwrap();
    let admin = dir.path().to_owned();
    d.start_pending_with(move |d, i| {
        model_overlay(&admin);
        seed::custody::delivery::refresh_pending(
            d,
            i,
            None,
            |target| {
                azure::connect_with(
                    &local(target.clone()),
                    Some(base64::prelude::BASE64_STANDARD.decode(&key).unwrap()),
                    azure::IdentitySource::Imds,
                )
            },
            |_| panic!("the reconciled writer should not need another ARM read"),
        )
    })
    .unwrap();
    assert_eq!(
        d.start_pending(None).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    let reader_base = server.start();
    let reader_ready = || client.get(format!("{reader_base}/ready")).send().unwrap();
    let status: Value =
        serde_json::from_slice(&reader_ready().error_for_status().unwrap().bytes().unwrap())
            .unwrap();
    assert_eq!(status["admission"], "pending");
    assert_eq!(status["operation_id"], *op);
    assert_eq!(status["generation"], generation);
    let witness = crate::server::secret_projection::SecretProjection::for_test(
        "contoso",
        &aca::bound_app_name(reader_op, "reader").unwrap(),
        "reader",
        "1",
        runtime.path(),
    )
    .unwrap()
    .report()
    .unwrap();
    assert_eq!(status["secret_projection"], witness);
    let (_, envelope) = served
        .envelope(
            &signer,
            &grant,
            &pending.audience,
            generation,
            wall_ms(),
            "/v1/collections",
        )
        .unwrap();
    let listing = || {
        client
            .get(format!("{reader_base}/v1/collections"))
            .header(crate::server::principal_envelope::HEADER, &envelope)
            .send()
            .unwrap()
    };
    assert_eq!(listing().status(), 200);
    let slot = replica.path().join("reader-a/database.vlite");
    let opened = crate::Database::open_read_only_encrypted(&slot, &actual).unwrap();
    assert_eq!(opened.lineage(), Some(lineage));
    assert_eq!(opened.sequence, head.sequence);
    drop(opened);
    let started = Instant::now();
    let duration = Duration::from_millis(2 * trust["s_ctl_ms"].as_u64().unwrap());
    loop {
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(ready().status(), 200);
        assert_eq!(reader_ready().status(), 200);
        assert_eq!(listing().status(), 200);
        if started.elapsed() > duration {
            break;
        }
    }
    assert!(revision() >= initial + 2);
    assert_eq!(d.ops.journal(op).unwrap(), journal);
    assert_eq!(d.ops.delivered(op).unwrap().credential_id, validator);
    // The worker is still running when withdrawal wins. Give it another
    // turn, then join it before checking neither backend was re-admitted.
    publisher.publish(tenant, None, wall_ms).unwrap();
    let withdrawn = revision();
    let deadline = Instant::now() + Duration::from_secs(5);
    while reader_ready().status() != 503 || ready().status() != 503 {
        assert!(
            Instant::now() < deadline,
            "pending admission was not withdrawn"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(2));
    d.stop_pending();
    assert_eq!(revision(), withdrawn);
    assert_eq!(ready().status(), 503);
    assert_eq!(reader_ready().status(), 503);
    assert_eq!(methods(&transport), ["GET", "PUT"]);
    assert_eq!(methods(&readback), ["GET"]);
    assert_eq!(listing().status(), 503);
    assert!(
        server
            .attached
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none()
    );
    assert!(d.objects.read().unwrap().0.record_for(tenant).is_none());
    drop(server);
    // The delivery fixture's active route must not admit even a restart
    // with a previously enrolled slot without a qualified clock.
    projection::Publisher::new(
        installed.objects.clone(),
        store,
        format!("{prefix}{object}"),
        trust["s_ctl_ms"].as_u64().unwrap(),
    )
    .unwrap()
    .publish(tenant, None, wall_ms)
    .unwrap();
    Container::create(&mut cmd).expect_unproven();
}

fn reader_submission(d: &Deployments, create: &Intent, bundle: &str) -> Intent {
    const REQUEST: &str = "abcdef01-2345-4678-8abc-0123456789ab";
    let tenant = &create.tenant_id;
    let actor = &create.principal;
    let output = Command::new("pwsh")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/azure-container-apps/ha"))
        .args(["-NoProfile", "-NonInteractive", "-Command", r#"
            $ErrorActionPreference = 'Stop'
            . ./tenant-installer-profile.test.ps1 *> $null
            . ./tenant-reader-profile.ps1
            $inputs = @{
                Principal = $env:TEST_ACTOR; RequestId = $env:TEST_REQUEST; TenantId = $env:TEST_TENANT
                EnvironmentId = $params.EnvironmentId; Location = $params.Location; Image = $params.Image
                ImageRegistryServer = 'example.azurecr.io'
                EnvironmentDefaultDomain = 'blue-1.westus2.azurecontainerapps.io'; ProjectionDeploymentId = 'contoso'
                Generation = 1; MinReplicas = 1; MaxReplicas = 2; Cpu = 0.5; Memory = '1Gi'
                CapacityBytes = 1073741824; StalenessBoundMs = 10000; ReaderPollIntervalMs = 1000
                Archive = @{account=$params.ArchiveAccount; container=$params.ArchiveContainer
                    coordination_container=$params.CoordinationContainer; prefix='tenants/contoso/'}
                ControlProjection = @{account=$params.ControlAccount; container=$params.ControlContainer
                    coordination_container=$params.ControlCoordinationContainer; prefix='tenants/contoso/control/'}
                ReaderIdentityResourceId = "$scope/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a"
                ReaderIdentityClientId = '11111111-2222-4333-8444-55555555abcd'
                WriterIdentities = @(@{resource_id=$params.WriterIdentityId; client_id=$params.WriterClientId})
                GatewayVerificationBundle = $env:TEST_PUBLIC | ConvertFrom-Json -AsHashtable
            }
            New-VLiteHaTenantReaderProfile @inputs -IncludeSubmission -ApprovalArchiveGeneration 1 |
                ConvertTo-Json -Depth 8 -Compress
        "#])
        .env("TEST_ACTOR", actor)
        .env("TEST_REQUEST", REQUEST)
        .env("TEST_TENANT", tenant)
        .env("TEST_PUBLIC", bundle)
        .stderr(Stdio::inherit())
        .output().unwrap();
    assert!(output.status.success());
    let plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    let content = ["ReaderProfile", "ScalingRule"]
        .map(|field| plan[field].as_str().unwrap().as_bytes().to_vec());
    let doc: Value = serde_json::from_slice(&content[0]).unwrap();
    let app = plan["ReaderAppId"].as_str().unwrap();
    assert_eq!(
        plan["Path"],
        format!("/v1/admin/tenant-deployments/{tenant}/readers")
    );
    let submission: Submission = serde_json::from_value(plan["Submission"].clone()).unwrap();
    assert_eq!(submission.idempotency_key, REQUEST);
    let intent = accept(
        d,
        actor,
        Kind::SetReaders,
        Some(tenant),
        submission,
        wall_ms(),
    )
    .unwrap()
    .intent;
    let op = &intent.operation_id;
    assert_eq!(*op, plan["OperationId"]);
    let name = aca::bound_app_name(op, "reader").unwrap();
    let endpoint = format!("https://{name}.internal.blue-1.westus2.azurecontainerapps.io");
    assert_eq!(doc["schema"], "vlite.reader-profile/1-aca-internal");
    assert_eq!(doc["endpoint"], endpoint);
    assert!(
        doc["resources"][1]["body"]["properties"]["configuration"]["ingress"]
            .get("fqdn")
            .is_none()
    );
    let approval = reader_inputs::Approval {
        reader_profile: sha256_hex(&content[0]),
        scaling_rule: sha256_hex(&content[1]),
        tenant_id: tenant.clone(),
        reader_app_id: app.into(),
        environment_id: doc["environment_id"].as_str().unwrap().into(),
        endpoint,
        audience: format!("backend-{tenant}"),
        token_secret_ref: "backend-token-g1".into(),
        key_secret_ref: Some(reader_inputs::key_reference(op, tenant, app).unwrap()),
        delivery: reader_inputs::approved_delivery_for_test(&doc),
        identity: reader_inputs::Identity {
            resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a".into(),
            client_id: "11111111-2222-4333-8444-55555555abcd".into(),
        },
    };
    assert_eq!(
        approval.key_secret_ref.as_deref(),
        plan["KeySecretRef"].as_str()
    );
    let draft: archive_target::ApprovalRequest =
        serde_json::from_value(plan["ApprovalDraft"].clone()).unwrap();
    assert_eq!(draft.deployment_id, "contoso");
    assert_eq!(draft.generation, 1);
    assert_eq!(draft.approval, approval);
    for duplicate in [false, true] {
        let (receipt, created) = archive_target::approve_readers(&d.ops, &draft).unwrap();
        assert_ne!(created, duplicate);
        assert_eq!(receipt["duplicate"], duplicate);
        assert_eq!(receipt["operation_id"], create.operation_id);
        assert_eq!(receipt["tenant_id"], *tenant);
    }
    intent
}

fn reader_create(
    d: &Deployments,
    create: &Intent,
    memory: &Memory,
    dir: &Path,
    intent: &Intent,
) -> Value {
    use crate::server::tenant_provisioning::arm::{ReaderRequest, record_reader_create};
    let tenant = &create.tenant_id;
    let op = &intent.operation_id;
    let loaded = d.ops.load(op).unwrap();
    assert_eq!(&loaded.intent, intent);
    let stored = archive_target::for_reader(&d.ops, intent).unwrap();
    let app = &stored.approval.as_ref().unwrap().reader_app_id;
    let class = reader_inputs::classify(&d.objects.read().unwrap().0, tenant);
    let (resolved, _) = reader_inputs::dispatch(class, &loaded, &stored, None, None).unwrap();
    let source = d.reader_source().unwrap();
    let probe = || {
        source(ReaderRequest {
            operation: op,
            app,
            tenant,
            body: resolved.profile.bodies().get(app).unwrap(),
            files: &resolved.secrets,
            key_ref: resolved.key_secret_ref.as_deref(),
        })
    };
    let record = d.ops.name(&create.operation_id, DELIVERY);
    let original = memory.raw(&record).unwrap();
    let mut changed: Value = serde_json::from_slice(&original).unwrap();
    changed["projected_sha256"] = json!("0".repeat(64));
    memory.set_raw(&record, &serde_json::to_vec(&changed).unwrap());
    assert_eq!(probe().err().unwrap().code, "seed_key_provenance_unproven");
    memory.set_raw(&record, &original);
    let trust = d.ops.name(&create.operation_id, "reader-trust.json");
    let original = memory.raw(&trust).unwrap();
    let mut changed: Value = serde_json::from_slice(&original).unwrap();
    changed["sha256"] = json!("0".repeat(64));
    memory.set_raw(&trust, &serde_json::to_vec(&changed).unwrap());
    assert_eq!(probe().err().unwrap().code, "reader_trust_mismatch");
    assert!(
        !dir.join(format!("tenant-reader-token-{tenant}.key"))
            .exists()
    );
    memory.set_raw(&trust, &original);
    let commitment = d.ops.name(&create.operation_id, "seed-key-custody.json");
    let original = memory.raw(&commitment).unwrap();
    let mut changed: Value = serde_json::from_slice(&original).unwrap();
    changed["original_sha256"] = json!("0".repeat(64));
    memory.set_raw(&commitment, &serde_json::to_vec(&changed).unwrap());
    assert_eq!(probe().err().unwrap().code, "seed_key_custody_unproven");
    memory.set_raw(&commitment, &original);
    let path = dir.join(format!("tenant-seed-{}.key", create.operation_id));
    let moved = dir.join("withheld.key");
    fs::rename(&path, &moved).unwrap();
    assert_eq!(probe().err().unwrap().code, "seed_key_custody_unproven");
    assert!(!path.exists());
    fs::rename(&moved, &path).unwrap();
    let request = record_reader_create(op, &resolved, source);
    assert_eq!(
        request["properties"]["configuration"]["registries"],
        json!([{"server":"example.azurecr.io","identity":resolved.identity.resource_id}])
    );
    for (index, file) in resolved.secrets.iter().enumerate() {
        let sent = &request["properties"]["configuration"]["secrets"][index];
        assert_eq!(sent["name"], file.name);
        assert_eq!(
            sha256_hex(sent["value"].as_str().unwrap().as_bytes()),
            file.sha256
        );
    }
    request
}
