//! Encrypted installation and reader delivery, recording ARM and loopback Blob storage.
use super::*;
use crate::server::authority::AuthorityStore;
use crate::server::cloud_backup::{AuthMode, Target, azure};
use crate::server::tenant_provisioning::aca::evidence::{
    self, Access, Binding, EffectiveAccess, Permission, PlatformFleet, Request, Subject,
    https::{self, Transport, fixture::Site},
    probe::ArchiveReads,
    tests::{FleetReads, Permissions, ServingReads, recorded},
};
use crate::server::tenant_provisioning::{
    Guards, Served, activate_create, archive_target, arm, guard, projection, reader_inputs,
    ready_create, validator_bound,
};
use crate::server::{ReaderApply, ReaderApplyConfig};
use std::cell::Cell;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};
use std::rc::Rc;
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

    #[track_caller]
    fn expect_refusal(&self, code: &str) {
        let output = Command::new("timeout")
            .args(["45", "docker", "start", "-a", &self.id])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(code),
            "expected {code}"
        );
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
pub(in super::super) fn local(mut target: Target) -> Target {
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

// Active diagnostics open the accepted binding's own archive; the loopback
// instance again changes only transport, account and authentication.
pub(in super::super) fn azurite(binding: &Binding) -> Result<ArchiveReads, ApiError> {
    let key = std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap();
    ArchiveReads::loopback(
        binding,
        &std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").unwrap(),
        base64::prelude::BASE64_STANDARD.decode(key).unwrap(),
    )
}

// Terminate TLS at the observed hostname and pass the writer's response
// through unchanged, including missing or duplicate proof headers.
fn writer_ingress(base: &str, host: &str) -> Site {
    let base = base.to_owned();
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let router = axum::Router::new().fallback(move |request: axum::extract::Request| {
        let http = http.clone();
        let base = base.clone();
        async move {
            use crate::server::principal_envelope::HEADER;
            assert_eq!(request.method(), "GET");
            let path = request.uri().path();
            let mut get = http.get(format!("{base}{path}"));
            match path {
                "/ready" => assert!(!request.headers().contains_key(HEADER)),
                "/v1/collections" => get = get.header(HEADER, request.headers()[HEADER].clone()),
                _ => panic!("unexpected writer request"),
            }
            let response = get.send().await.unwrap();
            let mut headers = response.headers().clone();
            headers.remove("transfer-encoding");
            (response.status(), headers, response.bytes().await.unwrap())
        }
    });
    Site::start(host, router)
}

pub(in super::super) struct Runtime {
    _bin: tempfile::TempDir,
    server: std::path::PathBuf,
    image: String,
    uid: u32,
    gid: u32,
}

impl Runtime {
    fn new(data: &Path) -> Self {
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
        let owner = data.metadata().unwrap();
        let (uid, gid) = if owner.uid() == 0 {
            (10001, 10001)
        } else {
            (owner.uid(), owner.gid())
        };
        Self {
            _bin: bin,
            server,
            image,
            uid,
            gid,
        }
    }

    fn prepare_mount(&self, path: &Path) {
        if path.metadata().unwrap().uid() == 0 {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                assert!(entry.file_type().unwrap().is_file());
                std::os::unix::fs::chown(entry.path(), Some(self.uid), Some(self.gid)).unwrap();
            }
            std::os::unix::fs::chown(path, Some(self.uid), Some(self.gid)).unwrap();
        }
    }

    fn command(
        &self,
        action: &str,
        role: &Value,
        mounts: &[(&str, &Path)],
        database_key: &str,
    ) -> Command {
        let mut cmd = Command::new("docker");
        let executable = "/usr/local/bin/vlite-server";
        cmd.args([
            action,
            "--pull=never",
            "--read-only",
            "--cap-drop=ALL",
            "--user",
        ])
        .arg(format!("{}:{}", self.uid, self.gid))
        .args(["--tmpfs", "/tmp"]);
        if let Some(command) = role.get("command") {
            assert_eq!(command, &json!([executable]));
        }
        cmd.args(["--entrypoint", executable]);
        cmd.arg("--mount")
            .arg(format!(
                "type=bind,src={},dst={executable},readonly",
                self.server.display()
            ))
            .args(["--env", "VLITE_ENCRYPTION_KEY_HEX"])
            .env("VLITE_ENCRYPTION_KEY_HEX", database_key);
        for mount in role["volumeMounts"].as_array().unwrap() {
            let volume = mount["volumeName"].as_str().unwrap();
            let (_, source) = mounts.iter().find(|(name, _)| *name == volume).unwrap();
            let mode = if matches!(volume, "vlite-data" | "data") {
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
    }

    fn reader_command(
        &self,
        role: &Value,
        mounts: &[(&str, &Path)],
        database_key: &str,
        name: &str,
        revision: &str,
    ) -> Command {
        let mut cmd = self.command("create", role, mounts, database_key);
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
            &format!("CONTAINER_APP_REPLICA_NAME={name}"),
            "--env",
            &format!("CONTAINER_APP_REVISION={revision}"),
            &self.image,
        ]);
        for arg in role["args"].as_array().unwrap() {
            cmd.arg(match arg.as_str().unwrap() {
                "0.0.0.0:8080" => "127.0.0.1:0",
                other => other,
            });
        }
        cmd
    }

    pub(in super::super) fn with_strict_reader(
        &self,
        spec: &reader_inputs::Spec,
        sets: &crate::server::cloud_backup::Sets,
        transferred: &crate::server::authority::Record,
        database_key: &str,
        check: impl FnOnce(&str, &Path),
    ) {
        use crate::server::reader_apply::enrollment;
        let generated = reader_inputs::generate(spec).unwrap();
        let profile: Value = serde_json::from_slice(&generated.profile).unwrap();
        let template = &profile["resources"][1]["body"]["properties"]["template"];
        let role = &template["containers"][0];
        let data = seed_tests::private_dir();
        let startup = seed_tests::private_dir();
        let runtime = seed_tests::private_dir();
        let mut bearer = [0; 32];
        getrandom::fill(&mut bearer).unwrap();
        write_private(
            startup.path(),
            "backend.token",
            sha256_hex(&bearer).as_bytes(),
        )
        .unwrap();
        write_private(
            startup.path(),
            "emulator.key",
            std::env::var("VLITE_AZURITE_ACCOUNT_KEY")
                .unwrap()
                .as_bytes(),
        )
        .unwrap();
        let file = |name: &str| {
            let path = format!("{}/{name}", aca::READER_SECRET_MOUNT);
            let entry = profile["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["path"] == path)
                .unwrap();
            local_reader_file(name, entry["content"].clone())
        };
        // Authenticate the ordinary writer's actual Azurite locator and both
        // receipts, not a digest patched into a managed enrollment.
        let archive = serde_json::to_vec(&file("archive-target.json")).unwrap();
        let verified = enrollment::verify(
            sets,
            &spec.archive.prefix,
            &archive,
            enrollment::Expect {
                lifecycle: Some(transferred.clone()),
                route_binding_generation: 0,
            },
        )
        .unwrap();
        for mount in template["volumes"][0]["secrets"].as_array().unwrap() {
            let name = mount["path"].as_str().unwrap();
            let mut doc = file(name);
            if name == "reader.json" {
                doc["enrollment_target"] = json!(verified.target());
            }
            write_private(runtime.path(), name, &serde_json::to_vec(&doc).unwrap()).unwrap();
        }
        let mounts = [
            ("vlite-config", runtime.path()),
            ("vlite-token", startup.path()),
            ("vlite-data", data.path()),
        ];
        for (_, path) in mounts {
            self.prepare_mount(path);
        }
        let name = spec.reader_app_id.rsplit('/').next().unwrap();
        let mut reader = Container::create(&mut self.reader_command(
            role,
            &mounts,
            database_key,
            "strict-reader",
            &format!("{name}--local"),
        ));
        check(
            &reader.start(),
            &data.path().join("reader-a/database.vlite"),
        );
    }
}

/// Mount the exact files sent to ARM, not the local emulator's rewritten inputs.
pub(in super::super) fn reader_projection(
    sent: &Value,
    dir: &Path,
) -> crate::server::secret_projection::SecretProjection {
    use crate::server::secret_projection::SecretProjection;
    let template = &sent["properties"]["template"];
    let env = template["containers"][0]["env"].as_array().unwrap();
    let (deployment, app, role, generation) = SecretProjection::declared(|name| {
        Some(
            env.iter().find(|v| v["name"] == name)?["value"]
                .as_str()?
                .into(),
        )
    })
    .unwrap()
    .unwrap();
    let secrets = sent["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap();
    let files = template["volumes"][0]["secrets"].as_array().unwrap();
    assert_eq!(files.len(), aca::READER_PROJECTIONS.len());
    for (file, (_, name)) in files.iter().zip(aca::READER_PROJECTIONS) {
        assert_eq!(file["path"], name);
        let secret = secrets
            .iter()
            .find(|s| s["name"] == file["secretRef"])
            .unwrap();
        write_private(dir, name, secret["value"].as_str().unwrap().as_bytes()).unwrap();
    }
    SecretProjection::for_test(&deployment, &app, role, &generation.to_string(), dir).unwrap()
}

fn local_reader_file(name: &str, mut doc: Value) -> Value {
    let emulator = "/run/vlite-token/emulator.key";
    match name {
        "archive-target.json" | "control-target.json" => {
            doc = json!(local(serde_json::from_value(doc).unwrap()));
        }
        "trust.json" => doc["control_projection"]["store"]["shared_key_file"] = json!(emulator),
        "reader.json" => doc["shared_key_file"] = json!(emulator),
        "public-keys.json" => {}
        _ => unreachable!(),
    }
    doc
}

// Use the dispatched argv and secrets. Only the loopback Blob transport,
// listen address and measured platform differ from the managed template.
pub(in super::super) fn with_successor(sent: &Value, check: impl FnOnce(&str, &Runtime)) {
    let template = &sent["properties"]["template"];
    let role = &template["containers"][0];
    let secrets = sent["properties"]["configuration"]["secrets"]
        .as_array()
        .unwrap();
    let secret = |name: &Value| {
        secrets.iter().find(|s| s["name"] == *name).unwrap()["value"]
            .as_str()
            .unwrap()
    };
    let data = seed_tests::private_dir();
    let token = seed_tests::private_dir();
    let runtime = seed_tests::private_dir();
    let docker = Runtime::new(data.path());
    docker.prepare_mount(data.path());
    let mounts = [
        ("data", data.path()),
        ("vlite-token", token.path()),
        ("vlite-runtime", runtime.path()),
    ];
    let key = secret(&role["env"][4]["secretRef"]);
    let probe = docker
        .command("run", role, &mounts, key)
        .args([
            "--rm",
            "--network=none",
            &docker.image,
            "writer-image-probe",
            "--writer-image-root",
            "/data/writer-images",
        ])
        .output()
        .unwrap();
    assert!(probe.status.success());
    let measurement: Value = serde_json::from_slice(&probe.stdout).unwrap();
    let emulator = "/run/vlite-token/emulator.key";
    write_private(
        token.path(),
        "emulator.key",
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY")
            .unwrap()
            .as_bytes(),
    )
    .unwrap();
    let bearer = &template["volumes"][1]["secrets"][0];
    write_private(
        token.path(),
        bearer["path"].as_str().unwrap(),
        secret(&bearer["secretRef"]).as_bytes(),
    )
    .unwrap();
    for file in template["volumes"][2]["secrets"].as_array().unwrap() {
        let path = file["path"].as_str().unwrap();
        let mut doc: Value = serde_json::from_str(secret(&file["secretRef"])).unwrap();
        match path {
            "control-target.json" | "archive-target.json" => {
                doc = json!(local(serde_json::from_value(doc).unwrap()))
            }
            "archive-policy.json" => {
                doc["target"] = json!(local(serde_json::from_value(doc["target"].take()).unwrap()))
            }
            "trust.json" => doc["control_projection"]["store"]["shared_key_file"] = json!(emulator),
            "writer-image-capacity.json" => {
                doc["platform"] = measurement["platform"].clone();
                doc["measurement_sha256"] = json!(sha256_hex(&probe.stdout));
            }
            "public-keys.json" => {}
            _ => unreachable!(),
        }
        write_private(runtime.path(), path, &serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    docker.prepare_mount(runtime.path());
    docker.prepare_mount(token.path());
    let launch = |override_env: Option<(&str, &str)>, synchronous: bool| {
        let mut cmd = docker.command("create", role, &mounts, key);
        for var in role["env"].as_array().unwrap() {
            if let Some(text) = var["value"].as_str() {
                let name = var["name"].as_str().unwrap();
                assert!(name.starts_with("VLITE_HA_PROJECTION_"));
                let value = override_env
                    .filter(|(key, _)| name == *key)
                    .map_or(text, |(_, value)| value);
                cmd.args(["--env", name]).env(name, value);
            }
        }
        cmd.args([
            "--network=host",
            "--env",
            "CONTAINER_APP_REPLICA_NAME=writer-local",
            &docker.image,
        ]);
        for arg in role["args"].as_array().unwrap() {
            match arg.as_str().unwrap() {
                "0.0.0.0:8080" => cmd.arg("127.0.0.1:0"),
                "--archive-before-ack" if !synchronous => continue,
                other => cmd.arg(other),
            };
        }
        Container::create(cmd.args(["--authority-shared-key-file", emulator]))
    };
    launch(None, false).expect_refusal("writer_authority_base_unverified");
    launch(Some(("VLITE_HA_PROJECTION_APP_NAME", "foreign")), true)
        .expect_refusal("writer_authority_base_mismatch");
    launch(Some(("VLITE_HA_PROJECTION_DEPLOYMENT_ID", "other")), true)
        .expect_refusal("writer_authority_base_mismatch");
    launch(Some(("VLITE_HA_PROJECTION_GENERATION", "2")), true)
        .expect_refusal("writer_authority_base_mismatch");
    let mut writer = launch(None, true);
    check(&writer.start(), &docker);
    launch(None, true).expect_refusal("writer_authority_claimed");
}

#[test]
#[ignore = "requires Linux pwsh, Docker, VLITE_INSTALLER_SERVER, VLITE_INSTALLER_RUNTIME, CONTAINER_APP_REPLICA_NAME and a fresh four-container Azurite"]
fn dashboard_installer_starts_a_pending_encrypted_writer() {
    let dir = seed_tests::private_dir();
    let plans = dashboard_plans();
    let plan = &plans[3];
    assert_eq!(plan["Principal"], "admin_token");
    // The authenticated admin routes allocate the tenant, its read-only
    // validator and the reader operation; nothing here fabricates them.
    let mut rest = fixture_with(false, Some(TOKEN));
    let memory = rest.memory.clone();
    let mut routed = open(&memory, dir.path());
    routed.auto_seed_installer = true;
    let routed = Arc::new(routed);
    rest.app = crate::server::configured_routes(
        rest.service.clone().with_tenant_deployments(routed.clone()),
    );
    let admin = dir.path().to_owned();
    let rt = tokio::runtime::Builder::new_current_thread()
        .on_thread_start(move || model_overlay(&admin))
        .enable_all()
        .build()
        .unwrap();
    let local_tenants = || {
        let store = rest.service.admin.tenants.as_ref().unwrap();
        serde_json::to_value(store.snapshot().unwrap()).unwrap()
    };
    let tenants_before = local_tenants();
    let unrelated = rest.snapshot().record_for(ROUTED).cloned();
    assert!(unrelated.is_some());
    let path = "/v1/admin/tenant-deployments?reader_trust=true";
    let input = &plan["Submission"];
    let (first, retry) = rt.block_on(async {
        tokio::join!(
            rest.call("POST", path, Some(input.clone())),
            rest.call("POST", path, Some(input.clone()))
        )
    });
    assert_eq!(first.0, StatusCode::ACCEPTED, "{}", first.1);
    assert_eq!(retry.0, StatusCode::ACCEPTED, "{}", retry.1);
    assert_ne!(first.1["duplicate"], retry.1["duplicate"]);
    assert_eq!(first.1["reader_trust"], retry.1["reader_trust"]);
    let created = &first.1["operation"];
    assert_eq!(
        created["operation_id"],
        retry.1["operation"]["operation_id"]
    );
    assert_eq!(created["operation_id"], plan["OperationId"]);
    let intent = routed
        .ops
        .load(created["operation_id"].as_str().unwrap())
        .unwrap()
        .intent;
    assert_eq!(intent.principal, "admin_token");
    assert_eq!(created["tenant_id"], intent.tenant_id);
    assert_eq!(created["request_digest"], intent.request_digest);
    let op = &intent.operation_id;
    let tenant = &intent.tenant_id;
    let seeded = routed.ops.journal(op).unwrap();
    assert_eq!(seeded.attempt.as_deref(), Some(SEED_ATTEMPT));
    assert_eq!(seeded.steps.len(), 1);
    assert!(routed.ops.delivery(op).unwrap().is_none());
    let (added, kept): (Vec<Value>, Vec<Value>) = local_tenants()
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .partition(|t| t["id"] == *tenant);
    assert_eq!(added.len(), 1);
    assert_eq!(Value::from(kept), tenants_before);
    let unrouted = || {
        let state = rest.snapshot();
        assert!(state.record_for(tenant).is_none());
        assert_eq!(state.record_for(ROUTED), unrelated.as_ref());
        assert!(state.lifecycle(ROUTED).is_none());
        assert_eq!(rt.block_on(rest.status(op))["observed"]["routed"], false);
    };
    unrouted();
    // Read-only, as the pending writer's validator; never format the reply.
    let grant = json!({"grant": {
        "name": "initial",
        "operations": ["read"],
        "expires_unix_ms": wall_ms() + 30 * DAY,
    }});
    let quoted = rt.block_on(rest.status(op));
    let issue = || {
        rt.block_on(rest.action(
            &quoted,
            "issue-credentials",
            "validator-issue",
            grant.clone(),
        ))
    };
    let issued = issue();
    assert_eq!(issued.0, StatusCode::OK, "{}", issued.1["error"]);
    let token = issued.1["token"].as_str().unwrap();
    let credential = id_of(token).to_owned();
    assert_eq!(
        issued.1["delivery"],
        json!({"generation": 1, "credential_id": credential, "acknowledged": false, "revoked": []})
    );
    rest.assert_nowhere(secret_of(token));
    for entry in fs::read_dir(dir.path()).unwrap() {
        if let Ok(bytes) = fs::read(entry.unwrap().path()) {
            assert!(!String::from_utf8_lossy(&bytes).contains(secret_of(token)));
        }
    }
    let replay = issue();
    assert_eq!(replay.0, StatusCode::OK, "{}", replay.1["error"]);
    assert!(replay.1.get("token").is_none());
    assert_eq!(replay.1["delivery"], issued.1["delivery"]);
    drop(issued);
    unrouted();
    let quoted = rt.block_on(rest.status(op));
    let delivery = json!({"delivery_generation": 1, "credential_id": credential});
    let acknowledge = || {
        rt.block_on(rest.action(
            &quoted,
            "acknowledge-delivery",
            "validator-ack",
            delivery.clone(),
        ))
    };
    let accepted = acknowledge();
    assert_eq!(accepted.0, StatusCode::OK, "{}", accepted.1);
    assert_eq!(acknowledge(), accepted);
    assert!(accepted.1.get("token").is_none());
    assert_eq!(accepted.1["delivery"]["acknowledged"], true);
    assert_eq!(accepted.1["operation"]["phase"], "reserved");
    assert_eq!(routed.ops.delivered(op).unwrap().credential_id, credential);
    unrouted();
    let trust_bundle = first.1["reader_trust"].clone();
    assert_eq!(
        installer_reader_trust(&routed, &intent).unwrap(),
        trust_bundle
    );
    let reader_intent = reader_submission(&rest, &rt, &routed, &intent, &trust_bundle.to_string());
    unrouted();
    assert!(pending_create(&routed.objects.read().unwrap().0, &intent));
    rest.app = Router::new();
    drop(rt);
    let mut d = Arc::try_unwrap(routed).ok().unwrap();
    d.legacy_refresh = true;
    let key = std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap();
    let connect = |target: &Target| {
        azure::connect_with(
            &local(target.clone()),
            Some(base64::prelude::BASE64_STANDARD.decode(&key).unwrap()),
            azure::IdentitySource::Imds,
        )
    };
    let mut transport = arm([status(404), status(201)]);
    let mapping = nfs_mapping(plan);
    transport.storage = Some(mapping.clone());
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
    let docker = Runtime::new(data.path());
    let uid = docker.uid;
    let image = docker.image.clone();
    let prepare_mount = |path: &Path| docker.prepare_mount(path);
    prepare_mount(data.path());
    prepare_mount(bundle.path());
    let writer_mounts = [
        ("vlite-data", data.path()),
        ("seed-install", bundle.path()),
        ("vlite-token", token.path()),
        ("vlite-runtime", root),
    ];
    let template = &sent["properties"]["template"];
    assert_eq!(template["volumes"][0]["storageType"], "NfsAzureFile");
    let init = &template["initContainers"][0];
    let output = docker
        .command("run", init, &writer_mounts, value(0))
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
    assert_eq!(
        main["args"].as_array().unwrap().last().unwrap(),
        "--archive-before-ack"
    );
    let mut command = docker.command("create", main, &writer_mounts, value(0));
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
    assert_eq!(validator, credential);
    let grant = validator_bound(&d.ops, &state, &intent, &validator, lineage, wall_ms()).unwrap();
    let readback = arm([found(&app)]);
    assert_eq!(
        deliver(&d, "contoso", &fence(&d), &readback, None, None, connect).unwrap(),
        Delivery::NamesPresent
    );
    let binding = seed::custody::delivery::ready_binding(&d, op, app_id, &validator, None).unwrap();
    let signer = d
        .custody()
        .unwrap()
        .recorded_validator(&d.ops, tenant)
        .unwrap()
        .signer;
    assert_eq!(binding.loaded.intent, intent);
    assert_eq!(
        binding.archive,
        Target {
            client_id: None,
            ..archive
        }
    );
    assert_eq!(
        binding.control,
        Target {
            client_id: None,
            ..control
        }
    );
    let sets = connect(&binding.archive).unwrap();
    let provenance = binding.provenance;
    assert!(!provenance.settled_install);
    assert!(provenance.completion() == Some((expected.as_slice(), lineage)));
    let (store, prefix) = connect(&binding.control).unwrap().coordination();
    let object = trust["control_projection"]["store"]["object"]
        .as_str()
        .unwrap();
    assert_eq!(object, seed::custody::runtime::CONTROL_OBJECT);
    assert_eq!(trust["s_ctl_ms"], seed::custody::runtime::S_CTL_MS);
    assert_eq!(trust["audience"], seed::custody::runtime::audience(tenant));
    let publisher = projection::Publisher::new(
        d.objects.clone(),
        store.clone(),
        format!("{prefix}{object}"),
        trust["s_ctl_ms"].as_u64().unwrap(),
    )
    .unwrap();
    let (coordination, archive_prefix) = sets.coordination();
    let authority = AuthorityStore::new(coordination, archive_prefix);
    let guards = Guards::of(&authority);
    let acknowledged = d.ops.delivered(op).unwrap();
    let ingress = writer_ingress(&base, &served.fqdn);
    let https = ingress
        .trust(https::builder(), &served.fqdn)
        .build()
        .unwrap();
    let signed_reads = Cell::new(0);
    let listing = |url: &reqwest::Url, token: &str| {
        signed_reads.set(signed_reads.get() + 1);
        assert_eq!(
            url.as_str(),
            format!("https://{}/v1/collections", served.fqdn)
        );
        https::writer_listing(&https, url, token)
    };
    let revisions = [(true, 1, &app["properties"]["template"])];
    let mut moved = mapping.clone();
    moved["properties"]["nfsAzureFile"]["shareName"] = json!("/tenantsmb/other");
    let inventory_calls = Cell::new(0);
    let reject_authentication = Cell::new(false);
    let origin_calls = Cell::new(0);
    let move_origin_at = Cell::new(None);
    let revision = || {
        let blob = store.get(&format!("{prefix}{object}"), 64 * 1024).unwrap();
        let witness: projection::Projection = serde_json::from_slice(&blob.bytes).unwrap();
        witness.witness_revision()
    };
    let prove_writer = |storage: &Value, clock: Option<&projection::ClockProof>| {
        origin_calls.set(0);
        signed_reads.set(0);
        let result = ready_create(
            &d.ops,
            &authority,
            &intent,
            &publisher,
            trust["audience"].as_str().unwrap(),
            &validator,
            wall_ms,
            app_id,
            |id| {
                assert_eq!(id, app_id);
                origin_calls.set(origin_calls.get() + 1);
                let mut current = app.clone();
                let domain = if Some(origin_calls.get()) == move_origin_at.get() {
                    // Even mutually consistent ARM answers cannot move an in-flight probe.
                    current["properties"]["configuration"]["ingress"]["fqdn"] = json!(format!(
                        "{name}.internal.blue-2.westus2.azurecontainerapps.io"
                    ));
                    "blue-2.westus2.azurecontainerapps.io"
                } else {
                    "blue-1.westus2.azurecontainerapps.io"
                };
                Ok(arm::record_writer_origin(
                    &intent,
                    provenance.body(),
                    &current,
                    domain,
                ))
            },
            |url| {
                assert_eq!(url.as_str(), format!("https://{}/ready", served.fqdn));
                Served::ready_get_with(&https, url)
            },
            |id, fqdn| {
                assert_eq!(id, app_id);
                let result = arm::record_writer_inventory(
                    op,
                    &provenance,
                    fqdn,
                    &app,
                    &revisions,
                    Some(storage),
                );
                inventory_calls.set(inventory_calls.get() + 1);
                result.map_err(|_| aca::unknown())
            },
            |record| sets.installed_manifest(record),
            clock,
            Some(&signer),
            |url, token| {
                if reject_authentication.take() {
                    return Ok(401);
                }
                listing(url, token).map(|r| r.0)
            },
            Some(&provenance),
            listing,
        );
        // Let the real poller see each renewal before another independent
        // case publishes. Skipping a revision invalidates in-flight reads.
        // Withdrawal refuses before the first origin check and never renews.
        if origin_calls.get() > 0 {
            let expected = revision();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let observed: Value =
                    serde_json::from_slice(&ready().error_for_status().unwrap().bytes().unwrap())
                        .unwrap();
                assert_eq!(observed["operation_id"], *op);
                if observed["witness_revision"] == expected {
                    break;
                }
                assert!(Instant::now() < deadline, "writer missed Pending renewal");
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        result
    };
    let guard_name = format!("{}{}", authority.prefix(), guard::OBJECT);
    let guard_before = authority.objects().get(&guard_name, 64 * 1024).unwrap();
    let journal_before = d.ops.journal(op).unwrap();
    let (_, control_etag) = d.objects.read().unwrap();
    for (at, sent) in [(2, 0), (3, 1), (4, 2)] {
        move_origin_at.set(Some(at));
        assert_eq!(
            prove_writer(&mapping, None).unwrap_err().code,
            "readiness_unproven"
        );
        assert_eq!(origin_calls.get(), at);
        assert_eq!(signed_reads.get(), sent);
        assert_eq!(inventory_calls.get(), usize::from(at == 4));
        assert_eq!(d.objects.read().unwrap().1, control_etag);
        assert!(d.ops.terminal(op).unwrap().is_none());
    }
    move_origin_at.set(None);
    inventory_calls.set(0);
    let refusal = prove_writer(&moved, None).unwrap_err();
    assert_eq!(
        (refusal.status, refusal.code, refusal.message.as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "cloud_outcome_unknown",
            "the cloud action's outcome is unknown; resume the operation to reconcile it",
        )
    );
    assert_eq!(inventory_calls.get(), 1);
    let (state, etag) = d.objects.read().unwrap();
    assert_eq!(etag, control_etag);
    assert!(pending_create(&state, &intent));
    assert!(d.ops.terminal(op).unwrap().is_none());
    assert_eq!(d.ops.journal(op).unwrap(), journal_before);
    let guard_after = authority.objects().get(&guard_name, 64 * 1024).unwrap();
    assert_eq!(guard_after.etag, guard_before.etag);
    assert_eq!(guard_after.bytes, guard_before.bytes);
    assert_eq!(guards.check_transfer(), Err(guard::Refusal::Reserved));
    // Readiness renews the existing Pending admission before inventory.
    let published = store.get(&format!("{prefix}{object}"), 64 * 1024).unwrap();
    let pending: projection::Projection = serde_json::from_slice(&published.bytes).unwrap();
    assert_eq!(pending.pending_operation(), Some(op.as_str()));
    assert_eq!(pending.source_generation(), state.generation());

    reject_authentication.set(true);
    assert_eq!(
        prove_writer(&mapping, None).unwrap_err().code,
        "validator_unauthenticated"
    );
    assert!(!reject_authentication.get());
    assert_eq!(inventory_calls.get(), 1);

    let (causal, route) = prove_writer(&mapping, None).unwrap();
    assert_eq!((origin_calls.get(), signed_reads.get()), (4, 2));
    assert!(causal.authenticated && !causal.clocked);
    assert_eq!(
        activate_create(
            &d.ops,
            &d.objects,
            &guards,
            &intent,
            &route,
            &causal,
            &acknowledged,
            wall_ms(),
            || Ok(wall_ms())
        )
        .unwrap_err()
        .code,
        "serving_freshness_unproven"
    );
    assert!(pending_create(&d.objects.read().unwrap().0, &intent));
    assert!(d.ops.terminal(op).unwrap().is_none());
    assert_eq!(guards.check_transfer(), Err(guard::Refusal::Reserved));
    let reader_op = &reader_intent.operation_id;
    let unclaimed = d.ops.journal(reader_op).unwrap();
    assert!(unclaimed.attempt.is_none() && unclaimed.steps.is_empty());
    // A real scope cannot be collected without a writer route. Even granting
    // the scope in this negative control must not bypass the lifecycle anchor.
    assert!(
        Binding::for_reader(&d.ops, &d.objects, &reader_intent, "installed-reader", None).is_err()
    );
    let early = reader_attempt(
        &d,
        reader_op,
        &worker::ReaderEvidence {
            coordination: None,
            scope: Some(std::rc::Rc::new(aca::PinScope::for_test())),
            observe: Some(Box::new(|_| {
                panic!("observed a reader before writer activation")
            })),
        },
        &|_, _| panic!("constructed ARM before writer activation"),
    );
    assert_eq!(early.outcome, worker::Outcome::Blocked);
    assert_eq!(early.error.unwrap().code, "readers_unanchored");
    assert_eq!(d.ops.journal(reader_op).unwrap(), unclaimed);
    assert!(pending_create(&d.objects.read().unwrap().0, &intent));
    assert!(
        !dir.path()
            .join(format!("tenant-reader-token-{tenant}.key"))
            .exists()
    );
    let (proof, clocked_route) =
        prove_writer(&mapping, Some(&projection::ClockProof::for_test(50))).unwrap();
    assert_eq!(route, clocked_route);
    assert_eq!(
        route.writer,
        format!("https://{name}.internal.blue-1.westus2.azurecontainerapps.io")
    );
    assert_eq!(route.lineage, lineage);
    assert_eq!(route.epoch, Some(head.epoch));
    assert_eq!(route.read_routing, control_state::ReadRouting::WriterOnly);
    assert!(route.reader.is_none());

    // Only the isolated copy may activate with the test clock. The real guard
    // lives beside the archive authority, not in the controller's memory store.
    let fork = Arc::new(Memory::default());
    for name in memory.names() {
        fork.set_raw(&name, &memory.raw(&name).unwrap());
    }
    let original_guard = authority.objects().get(&guard_name, 64 * 1024).unwrap();
    fork.set_raw(&guard_name, &original_guard.bytes);
    let copied_guards = Guards::new(fork.clone(), authority.prefix());
    let mut installed = Deployments {
        locked_admin: d.locked_admin.take(),
        ..Deployments::new(fork.clone(), CONTROL, PREFIX)
    };
    let sealed = activate_create(
        &installed.ops,
        &installed.objects,
        &copied_guards,
        &intent,
        &route,
        &proof,
        &acknowledged,
        wall_ms(),
        || Ok(wall_ms()),
    )
    .unwrap();
    assert!(
        matches!(sealed.outcome(), TerminalOutcome::Succeeded { receipt } if receipt.proof_digest == proof.digest)
    );
    copied_guards.check_transfer().unwrap();
    assert_eq!(guards.check_transfer(), Err(guard::Refusal::Reserved));
    assert_succeeded(&installed, &intent, &route);
    assert!(
        seed::custody::delivery::provenance(
            &installed.ops,
            installed.handoff().unwrap(),
            op,
            app_id
        )
        .unwrap()
        .unwrap()
        .settled_install
    );
    // The original reservation alone cannot resurrect a withdrawn projection.
    publisher.publish(tenant, None, wall_ms).unwrap();
    let path = format!("{prefix}{object}");
    let withdrawn = store.get(&path, 64 * 1024).unwrap();
    assert_eq!(
        prove_writer(&mapping, None).unwrap_err().code,
        "projection_pending_changed"
    );
    assert_eq!(store.get(&path, 64 * 1024).unwrap().etag, withdrawn.etag);
    assert_eq!(inventory_calls.get(), 3);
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

    let (reader, resolved) = reader_create(&installed, &intent, &fork, dir.path(), &reader_intent);
    assert!(installed.ops.terminal(reader_op).unwrap().is_none());
    assert_eq!(
        installed.objects.read().unwrap().0.record_for(tenant),
        Some(&route)
    );
    assert!(
        matches!(slot(&installed, reader_op), Slot::Reserved { operation_id, .. } if operation_id == *reader_op)
    );
    let reader_identity = &reader["properties"]["configuration"]["registries"][0]["identity"];
    assert_ne!(writer_identity, reader_identity);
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
    let revision_name = format!(
        "{}--local",
        aca::bound_app_name(reader_op, "reader").unwrap()
    );
    let enroll = |name, config| {
        ReaderApply::enroll_for_installer(sets.clone(), config, name, &revision_name).unwrap()
    };
    let follower = enroll("reader-local", config(actual.clone()));
    let opened = crate::Database::open_read_only_encrypted(&slot, &actual).unwrap();
    assert_eq!(opened.lineage(), Some(lineage));
    assert_eq!(opened.sequence, head.sequence);
    assert!(crate::Database::open_read_only(&slot).is_err());
    let binding = reader_binding(&installed, &reader_intent);
    let desired = resolved.profile.bodies()[binding.app()].clone();
    let mut applied = reader.clone();
    applied["properties"]["configuration"]["secrets"] = Value::Array(
        delivered
            .as_array()
            .unwrap()
            .iter()
            .map(|s| json!({"name":s["name"]}))
            .collect(),
    );
    let signer = Rc::new(signer);
    let active_route = Route {
        reader: Some(resolved.endpoint.clone()),
        ..route.clone()
    };
    // The activated copy, not the original Pending reservation, must supply
    // both sides of an observation for a post-activation reader change.
    {
        use crate::server::{
            GatewayTrust, GatewayTrustConfig, ServeMode, Service, reader_staleness,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tower::ServiceExt;
        let mut profile: Value = serde_json::from_str(secret(1)).unwrap();
        let file = scratch.path().join("trust.json");
        profile["public_key_bundle_file"] = json!(scratch.path().join("public-keys.json"));
        write_private(scratch.path(), "public-keys.json", secret(4).as_bytes()).unwrap();
        write_private(
            scratch.path(),
            "trust.json",
            &serde_json::to_vec(&profile).unwrap(),
        )
        .unwrap();
        let view = Arc::new(Memory::default());
        let active = projection::Publisher::new(
            installed.objects.clone(),
            view.clone(),
            object,
            profile["s_ctl_ms"].as_u64().unwrap(),
        )
        .unwrap()
        .publish(tenant, None, wall_ms)
        .unwrap();
        assert_eq!(active.pending_operation(), None);
        let trust = GatewayTrust::start_projection_on(
            GatewayTrustConfig::read(&file).unwrap(),
            view,
            Some(projection::ClockProof::for_test(50)),
        )
        .unwrap();
        let mut second = config(actual.clone());
        second.follower_dir = scratch.path().join("second");
        let other = enroll("reader-second", second);
        let second_db = crate::Database::open_read_only_encrypted(
            scratch.path().join("second/reader-a/database.vlite"),
            &actual,
        )
        .unwrap();
        let mounts = [seed_tests::private_dir(), seed_tests::private_dir()];
        let router = |database, apply, dir| {
            let service = Service::try_new_with_encryption_key(database, actual.clone())
                .unwrap()
                .with_serve_mode(ServeMode::Reader)
                .unwrap()
                .with_reader_apply(apply)
                .with_secret_projection(Some(reader_projection(&reader, dir)))
                .with_gateway_trust(&trust);
            crate::server::router(service)
        };
        let routers = [
            router(opened, &follower, mounts[0].path()),
            router(second_db, &other, mounts[1].path()),
        ];
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let read = |index: usize, path: &str, challenges: &[&str], signed: &str| {
            let mut request = axum::http::Request::builder()
                .uri(path)
                .header(crate::server::principal_envelope::HEADER, signed);
            for value in challenges {
                request = request.header(reader_staleness::CHALLENGE, *value);
            }
            let request = request.body(axum::body::Body::empty()).unwrap();
            runtime
                .block_on(routers[index].clone().oneshot(request))
                .unwrap()
        };
        // Neither the ordinary gateway nor a writer-readiness envelope is
        // authorization to answer an Active diagnostic.
        let gateway = crate::server::principal_envelope::tests::signer("gateway", 8);
        for key in [&gateway, &signer.signer] {
            let now = wall_ms();
            let signed = key
                .sign(&crate::server::principal_envelope::Claims {
                    aud: resolved.audience.clone(),
                    iat: now,
                    exp: now + 30_000,
                    generation: active.source_generation(),
                    principal: crate::server::credentials::Principal::of(&grant),
                })
                .unwrap();
            let reply = read(0, "/v1/collections", &[&"a".repeat(64)], &signed);
            assert_eq!(reply.status(), 200);
            assert!(!reply.headers().contains_key(reader_staleness::OBSERVATION));
        }
        let raw = "b".repeat(64);
        let source = installed.objects.read().unwrap().0;
        let context = projection::active_challenge(
            &raw,
            source.generation(),
            &projection::source_digest(&source),
            &route,
            &grant.id,
        );
        let claims = signer.claims(&grant, &route.audience, source.generation(), wall_ms());
        let signed = signer.signer.sign_reader_probe(&claims, &context).unwrap();
        for (index, mount) in mounts.iter().enumerate() {
            fs::remove_file(mount.path().join("reader.json")).unwrap();
            let missing = read(index, "/v1/collections", &[&raw], &signed);
            assert_eq!(missing.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert!(
                !missing
                    .headers()
                    .contains_key(reader_staleness::OBSERVATION)
            );
            write_private(mount.path(), "reader.json", secret(3).as_bytes()).unwrap();
        }
        let wrong = sha256_hex(raw.as_bytes());
        for (path, challenges) in [
            ("/v1/collections", vec![]),
            ("/v1/collections", vec![raw.as_str(), &raw]),
            ("/v1/collections", vec!["invalid"]),
            ("/v1/collections", vec![&wrong]),
            ("/v1/collections?extra=1", vec![&raw]),
            ("/v1/database", vec![&raw]),
        ] {
            let reply = read(0, path, &challenges, &signed);
            assert_eq!(reply.status(), 401);
            assert!(!reply.headers().contains_key(reader_staleness::OBSERVATION));
        }
        let mut future = claims.clone();
        future.generation += 1;
        for refused in [
            gateway.sign_reader_probe(&claims, &context).unwrap(),
            signer.signer.sign_reader_probe(&claims, &raw).unwrap(),
            signer.signer.sign_reader_probe(&future, &context).unwrap(),
        ] {
            assert_eq!(read(0, "/v1/collections", &[&raw], &refused).status(), 401);
        }
        drop(runtime);
        // One TLS origin; only the ingress fixture chooses which of the two
        // encrypted readers answers. The controller sees no selection hint.
        let observations = Arc::new(AtomicUsize::new(0));
        let second_at = Arc::new(AtomicUsize::new(1));
        let ingress = {
            let calls = observations.clone();
            let switch = second_at.clone();
            axum::Router::new().fallback(move |request: axum::extract::Request| {
                let n = calls.fetch_add(1, Ordering::SeqCst);
                let reader = routers[usize::from(n >= switch.load(Ordering::SeqCst))].clone();
                async move { reader.oneshot(request).await.unwrap() }
            })
        };
        let host = resolved
            .endpoint
            .strip_prefix("https://")
            .unwrap()
            .to_owned();
        let site = Site::start(&host, ingress);
        // Each race uses a private copy. Changing the source after the
        // last good reply is just as disqualifying as losing the claim.
        let fleet = arm::record_reader_fleet(
            &Request::new(&binding).unwrap(),
            &desired,
            &applied,
            &["reader-local", "reader-second"],
        )
        .unwrap()
        .value;
        // The same prefix in another account, data or coordination container,
        // or for another generation is refused before any ARM or reader read.
        for substituted in evidence::tests::archive_substitutions(&binding) {
            observations.store(0, Ordering::SeqCst);
            let refused = arm::record_reader_origins(&resolved, 0, false, None, |arm| {
                Request::new(&binding).unwrap().probe_active(
                    &fleet,
                    &azurite(&substituted).unwrap(),
                    &installed.ops,
                    &installed.objects,
                    &signer,
                    &Transport::loopback(arm, &site, &host),
                )
            });
            assert_eq!(refused.err().unwrap().code, "reader_evidence_unproven");
            assert_eq!(observations.load(Ordering::SeqCst), 0);
        }
        for (race, checks, expected_calls) in [
            ("route", 0, 0),
            ("cancelled", 0, 0),
            ("foreign-owner", 0, 0),
            ("origin", 1, 0),
            ("first-mount", 1, 1),
            ("during-origin", 1, 0),
            ("during-takeover", 1, 0),
            ("during-delivery", 1, 0),
            ("second-origin", 2, 1),
            ("cancel", 2, 1),
            ("second-mount", 2, 2),
            ("late-origin", 3, 2),
            ("owner-rewrite", 3, 2),
            ("rewrite", 3, 2),
            ("takeover", 3, 2),
            ("delivery", 3, 2),
        ] {
            let copy = Arc::new(Memory::default());
            for name in fork.names() {
                copy.set_raw(&name, &fork.raw(&name).unwrap());
            }
            let isolated = Deployments::new(copy.clone(), CONTROL, PREFIX);
            let objects = isolated.objects.clone();
            let ops = isolated.ops.clone();
            let tenant_id = tenant.clone();
            let reader_id = reader_op.clone();
            let create_id = op.clone();
            let cancel = move || {
                objects
                    .update(wall_ms(), |s| {
                        s.request_cancel(&tenant_id, &reader_id, wall_ms())
                    })
                    .unwrap();
            };
            if race == "route" {
                let mut state: Value = serde_json::from_slice(&copy.raw(CONTROL).unwrap()).unwrap();
                state["lifecycle"][0]["slot"]["expected_route"] = json!("f".repeat(64));
                copy.set_raw(CONTROL, &serde_json::to_vec(&state).unwrap());
                assert!(isolated.objects.read().is_ok());
            } else if race == "cancelled" {
                cancel();
            }
            let takeover_id = reader_op.clone();
            let owner_name = format!("{}owner.json", authority.prefix());
            let coordination = authority.objects();
            let original = coordination.get(&owner_name, 64 * 1024).unwrap();
            let restore = if race == "foreign-owner" {
                let mut wrong: Value = serde_json::from_slice(&original.bytes).unwrap();
                wrong["installation_id"] = json!("other-install");
                Some(
                    coordination
                        .put(
                            &owner_name,
                            &serde_json::to_vec(&wrong).unwrap(),
                            cloud_backup::Cond::Match(&original.etag),
                        )
                        .unwrap(),
                )
            } else {
                None
            };
            let owner_store = coordination.clone();
            let marker = owner_name.clone();
            let change = move || match race {
                "during-origin" | "cancel" => cancel(),
                "owner-rewrite" => {
                    let current = owner_store.get(&marker, 64 * 1024).unwrap();
                    owner_store
                        .put(
                            &marker,
                            &current.bytes,
                            cloud_backup::Cond::Match(&current.etag),
                        )
                        .unwrap();
                }
                "rewrite" => copy.set_raw(CONTROL, &copy.raw(CONTROL).unwrap()),
                "delivery" | "during-delivery" => {
                    copy.remove(&ops.name(&create_id, "delivery.json"));
                    assert!(ops.delivered(&create_id).is_err());
                }
                "takeover" | "during-takeover" => {
                    use crate::server::tenant_provisioning::ActuatorStopped;
                    let current = ops.journal(&takeover_id).unwrap();
                    let stopped =
                        ActuatorStopped::proven_for_test("installed-reader", current.fence);
                    ops.claim(&takeover_id, "next-reader", Some(&stopped))
                        .unwrap();
                }
                _ => {}
            };
            observations.store(0, Ordering::SeqCst);
            let changed = match race {
                "first-mount" => Some(mounts[0].path().join("reader.json")),
                "second-mount" => Some(mounts[1].path().join("reader.json")),
                _ => None,
            };
            if let Some(file) = &changed {
                fs::write(file, b"{}").unwrap();
            }
            let result = arm::record_reader_origins(
                &resolved,
                checks,
                matches!(race, "origin" | "second-origin" | "late-origin"),
                Some(Box::new(change)),
                |arm| {
                    Request::new(&binding).unwrap().probe_active(
                        &fleet,
                        &azurite(&binding).unwrap(),
                        &isolated.ops,
                        &isolated.objects,
                        &signer,
                        &Transport::loopback(arm, &site, &host),
                    )
                },
            );
            if let Some(file) = changed {
                fs::write(file, secret(3)).unwrap();
            }
            if let Some(etag) = restore {
                coordination
                    .put(
                        &owner_name,
                        &original.bytes,
                        cloud_backup::Cond::Match(&etag),
                    )
                    .unwrap();
            }
            assert!(result.is_err(), "{race}");
            assert_eq!(
                observations.load(Ordering::SeqCst),
                expected_calls,
                "{race}"
            );
            assert!(isolated.ops.terminal(reader_op).unwrap().is_none());
            assert_eq!(
                isolated.objects.read().unwrap().0.record_for(tenant),
                Some(&route)
            );
        }
        let listed = Rc::new(Cell::new("reader-other"));
        let origin_checks = Rc::new(Cell::new(1));
        observations.store(0, Ordering::SeqCst);
        second_at.store(usize::MAX, Ordering::SeqCst);
        let arm_inventory = {
            let inventory = listed.clone();
            let desired = desired.clone();
            let applied = applied.clone();
            FleetReads(move |request: &Request| {
                arm::record_reader_fleet(
                    request,
                    &desired,
                    &applied,
                    &["reader-second", inventory.get()],
                )
            })
        };
        let serving = {
            let ops = installed.ops.clone();
            let objects = installed.objects.clone();
            let signer = signer.clone();
            let resolved = resolved.clone();
            let checks = origin_checks.clone();
            ServingReads(move |request: &Request, fleet: &PlatformFleet| {
                let state =
                    arm::record_reader_origins(&resolved, checks.get(), false, None, |arm| {
                        request.probe_active(
                            fleet,
                            &azurite(&request.binding)?,
                            &ops,
                            &objects,
                            &signer,
                            &Transport::loopback(arm, &site, &host),
                        )
                    })?;
                Ok(recorded(request, state))
            })
        };
        let evidence = worker::ReaderEvidence::collect(
            &binding,
            &Permissions(reader_permissions),
            Box::new(arm_inventory),
            Box::new(serving),
            None,
        )
        .unwrap();
        let resume = |eligible| {
            arm::record_reader_attempt(
                reader_op,
                &resolved,
                arm::ReaderAttempt::Resume { eligible },
                |adapter| {
                    let result = reader_attempt(&installed, reader_op, &evidence, adapter);
                    if eligible {
                        assert_eq!(
                            result.outcome,
                            worker::Outcome::Applied,
                            "{:?}",
                            result.error.map(|e| e.code)
                        );
                    } else {
                        assert_eq!(result.outcome, worker::Outcome::Failed);
                        assert_eq!(result.error.unwrap().code, "reader_evidence_unproven");
                        assert!(installed.ops.terminal(reader_op).unwrap().is_none());
                        assert_eq!(
                            installed.objects.read().unwrap().0.record_for(tenant),
                            Some(&route)
                        );
                        assert!(
                            matches!(super::slot(&installed, reader_op), Slot::Reserved { operation_id, .. } if operation_id == *reader_op)
                        );
                    }
                },
            );
        };
        resume(false);
        assert_eq!(observations.load(Ordering::SeqCst), 1);
        listed.set("reader-local");
        origin_checks.set(2 * 6);
        resume(false);
        let after_repeats = observations.load(Ordering::SeqCst);
        assert_eq!(after_repeats, 1 + 2 * 6);
        origin_checks.set(4);
        second_at.store(after_repeats + 2, Ordering::SeqCst);
        resume(true);
        assert_eq!(observations.load(Ordering::SeqCst), after_repeats + 3);
        assert_succeeded(&installed, &reader_intent, &active_route);
        drop(evidence);
        trust.stop();
        other.stop();
    }
    follower.stop();
    assert!(sets.reader_pins().unwrap().is_empty());
    assert_eq!(ready().status(), 503);

    let runtime = seed_tests::private_dir();
    let startup = seed_tests::private_dir();
    let replica = seed_tests::private_dir();
    write_private(startup.path(), "backend.token", secret(5).as_bytes()).unwrap();
    write_private(startup.path(), "emulator.key", key.as_bytes()).unwrap();
    let reader_template = &reader["properties"]["template"];
    let role = &reader_template["containers"][0];
    for (index, (_, name)) in aca::READER_PROJECTIONS.iter().enumerate() {
        let mount = &reader_template["volumes"][0]["secrets"][index];
        assert_eq!(mount["secretRef"], delivered[index]["name"]);
        assert_eq!(mount["path"], *name);
        let doc = local_reader_file(name, serde_json::from_str(secret(index)).unwrap());
        write_private(runtime.path(), name, &serde_json::to_vec(&doc).unwrap()).unwrap();
    }
    assert_eq!(
        reader_template["volumes"][1]["secrets"][0]["secretRef"],
        delivered[5]["name"]
    );
    prepare_mount(runtime.path());
    prepare_mount(startup.path());
    let reader_command = |name: &str, data: &Path| {
        prepare_mount(data);
        let mounts = [
            ("vlite-config", runtime.path()),
            ("vlite-token", startup.path()),
            ("vlite-data", data),
        ];
        docker.reader_command(role, &mounts, secret(6), name, &revision_name)
    };
    let mut cmd = reader_command("reader-local", replica.path());
    let second_data = seed_tests::private_dir();
    let mut second = Container::create(&mut reader_command("reader-second", second_data.path()));
    let mut server = Container::create(&mut cmd);
    server.expect_refusal("projection_freshness_unproven");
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
    let second_base = second.start();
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
    use crate::server::reader_staleness::{CHALLENGE, OBSERVATION};
    assert!(!listing().headers().contains_key(OBSERVATION));
    let anonymous = client
        .get(format!("{reader_base}/v1/collections"))
        .header(CHALLENGE, "a".repeat(64))
        .send()
        .unwrap();
    assert!(!anonymous.status().is_success());
    assert!(!anonymous.headers().contains_key(OBSERVATION));
    for (path, challenges) in [
        ("/ready", vec!["a".repeat(64)]),
        ("/v1/collections?probe=true", vec!["a".repeat(64)]),
        ("/v1/collections", vec!["bad".into()]),
        ("/v1/collections", vec!["A".repeat(64)]),
        ("/v1/collections", vec!["a".repeat(64), "a".repeat(64)]),
    ] {
        let mut get = client
            .get(format!("{reader_base}{path}"))
            .header(crate::server::principal_envelope::HEADER, &envelope);
        for value in challenges {
            get = get.header(CHALLENGE, value);
        }
        let reply = get.send().unwrap();
        assert_eq!(reply.status(), 200);
        assert!(!reply.headers().contains_key(OBSERVATION));
    }
    let reader_url = format!("{reader_base}/v1/collections");
    let second_url = format!("{second_base}/v1/collections");
    // The real processes have no clock proof. Test Pending diagnostics
    // separately; their responses are never used to complete set_readers.
    let request = Request::new(&binding).unwrap();
    let fleet = arm::record_reader_fleet(
        &request,
        &desired,
        &applied,
        &["reader-second", "reader-local"],
    )
    .unwrap()
    .value;
    let mut attempts = 0;
    let (record, replicas) = request
        .probe_fleet(&fleet, &sets, |challenge| {
            attempts += 1;
            let url = if attempts <= 2 {
                &reader_url
            } else {
                &second_url
            };
            let reply = client
                .get(url)
                .header(crate::server::principal_envelope::HEADER, &envelope)
                .header(CHALLENGE, challenge)
                .send()
                .unwrap();
            assert_eq!(reply.status(), 200);
            assert!(reply.headers().contains_key(OBSERVATION));
            assert_eq!(reply.headers()["cache-control"], "no-store");
            Ok((reply.status(), reply.headers().clone()))
        })
        .unwrap();
    assert_eq!(attempts, 3);
    assert_eq!(record.head.as_ref(), Some(&head));
    assert_eq!(replicas.len(), 2);
    assert_eq!(replicas[0].replica, "reader-local");
    assert_eq!(replicas[1].replica, "reader-second");
    assert!(
        replicas
            .iter()
            .all(|r| r.revision == revision_name && r.applied_sequence == head.sequence)
    );
    assert_succeeded(&installed, &reader_intent, &active_route);
    assert!(pending_create(&d.objects.read().unwrap().0, &intent));
    assert_eq!(d.ops.journal(reader_op).unwrap(), unclaimed);
    assert_eq!(guards.check_transfer(), Err(guard::Refusal::Reserved));
    for data in [replica.path(), second_data.path()] {
        let slot = data.join("reader-a/database.vlite");
        let opened = crate::Database::open_read_only_encrypted(&slot, &actual).unwrap();
        assert_eq!(opened.lineage(), Some(lineage));
        assert_eq!(opened.sequence, head.sequence);
    }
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
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match publisher.publish(tenant, None, wall_ms) {
            Ok(_) => break,
            Err(e) if e.code == "projection_conflict" && Instant::now() < deadline => continue,
            Err(e) => panic!("failed to withdraw Pending admission: {}", e.code),
        }
    }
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
    for backend in [&reader_base, &second_base] {
        let reply = client
            .get(format!("{backend}/v1/collections"))
            .header(crate::server::principal_envelope::HEADER, &envelope)
            .header(CHALLENGE, "a".repeat(64))
            .send()
            .unwrap();
        assert_eq!(reply.status(), 503);
        assert!(!reply.headers().contains_key(OBSERVATION));
    }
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
    for objects in [&d.objects, &installed.objects] {
        let state = objects.read().unwrap().0;
        assert_eq!(state.record_for(ROUTED), unrelated.as_ref());
        assert!(state.lifecycle(ROUTED).is_none());
    }
    drop(second);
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
    Container::create(&mut cmd).expect_refusal("projection_freshness_unproven");
}

fn assert_succeeded(d: &Deployments, intent: &Intent, route: &Route) {
    let op = &intent.operation_id;
    let terminal = d
        .ops
        .terminal(op)
        .unwrap()
        .expect("missing lifecycle receipt");
    let TerminalOutcome::Succeeded { receipt } = terminal.outcome else {
        panic!("the operation did not succeed");
    };
    assert_eq!(receipt.operation_id, *op);
    assert_eq!(receipt.request_digest, intent.request_digest);
    assert_eq!(receipt.route_digest, control_state::route_digest(route));
    assert!(d.ops.journal(op).unwrap().closed);
    assert!(matches!(slot(d, op), Slot::Released { operation_id, .. } if operation_id == *op));
    assert_eq!(
        d.objects.read().unwrap().0.record_for(&intent.tenant_id),
        Some(route)
    );
}

fn reader_submission(
    rest: &Fixture,
    rt: &tokio::runtime::Runtime,
    d: &Deployments,
    create: &Intent,
    bundle: &str,
) -> Intent {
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
    let path = plan["Path"].as_str().unwrap();
    assert_eq!(
        path,
        format!("/v1/admin/tenant-deployments/{tenant}/readers")
    );
    let input = &plan["Submission"];
    assert_eq!(input["idempotency_key"], REQUEST);
    let (first, retry) = rt.block_on(async {
        tokio::join!(
            rest.call("POST", path, Some(input.clone())),
            rest.call("POST", path, Some(input.clone()))
        )
    });
    assert_eq!(first.0, StatusCode::ACCEPTED, "{}", first.1);
    assert_eq!(retry.0, StatusCode::ACCEPTED, "{}", retry.1);
    assert_ne!(first.1["duplicate"], retry.1["duplicate"]);
    let submitted = &first.1["operation"];
    assert_eq!(
        submitted["operation_id"],
        retry.1["operation"]["operation_id"]
    );
    assert_eq!(submitted["operation_id"], plan["OperationId"]);
    assert_eq!(submitted["observed"]["routed"], false);
    let intent = d
        .ops
        .load(submitted["operation_id"].as_str().unwrap())
        .unwrap()
        .intent;
    assert_eq!(intent.principal, *actor);
    assert_eq!(submitted["tenant_id"], *tenant);
    // Submission alone approves nothing: the reader stays independently gated.
    assert!(
        archive_target::for_reader(&d.ops, &intent)
            .unwrap()
            .approval
            .is_none()
    );
    let op = &intent.operation_id;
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

fn reader_binding(d: &Deployments, intent: &Intent) -> Binding {
    Binding::for_reader(&d.ops, &d.objects, intent, "installed-reader", None).unwrap()
}

// Independent test recording of the installed profile's effective rights.
// The observer's Reader assignment does not establish any of these grants.
fn reader_permissions(request: &Request) -> Result<evidence::Read<EffectiveAccess>, ApiError> {
    let mut permissions = Vec::new();
    let mut grant = |container: &str, path: &str, access| {
        permissions.push(Permission {
            account: "tenantarchive".into(),
            container: container.into(),
            path: path.into(),
            access,
        })
    };
    for container in ["archive", "coordination"] {
        grant(container, "tenants/contoso/", Access::Read);
        grant(container, "tenants/contoso/", Access::List);
    }
    grant(
        "control-coordination",
        "tenants/contoso/control/control/projection.json",
        Access::ReadObject,
    );
    for access in [Access::Write, Access::Add, Access::Delete] {
        grant("coordination", "tenants/contoso/reader-pins/", access);
    }
    Ok(recorded(request, EffectiveAccess {
        target_generation: 1,
        subject: Subject {
            identity: reader_inputs::Identity {
                resource_id: "/subscriptions/00000000-0000-0000-0000-000000000000/resourceGroups/rg-1/providers/Microsoft.ManagedIdentity/userAssignedIdentities/reader-a".into(),
                client_id: "11111111-2222-4333-8444-55555555abcd".into(),
            },
            directory_tenant: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into(),
            principal: "5f5f5f5f-6a6a-7b7b-8c8c-9d9d9d9d9d9d".into(),
        },
        permissions,
    }))
}

fn before_reader_start(
    d: &Deployments,
    intent: &Intent,
    observe: worker::ReaderObserver,
) -> worker::ReaderEvidence {
    let scope =
        evidence::collect_scope(&reader_binding(d, intent), &Permissions(reader_permissions))
            .unwrap();
    worker::ReaderEvidence {
        coordination: None,
        scope: Some(std::rc::Rc::new(scope)),
        observe: Some(observe),
    }
}

fn reader_attempt(
    d: &Deployments,
    operation: &str,
    evidence: &worker::ReaderEvidence,
    adapter: &worker::Adapter<'_>,
) -> worker::Attempt {
    worker::work_readers(
        &d.objects,
        &d.ops,
        &worker::installer_test_proofs(),
        evidence,
        adapter,
        operation,
        "installed-reader",
        wall_ms(),
    )
    .unwrap()
}

fn reader_create(
    d: &Deployments,
    create: &Intent,
    memory: &Memory,
    dir: &Path,
    intent: &Intent,
) -> (Value, reader_inputs::Resolved) {
    use crate::server::tenant_provisioning::arm::ReaderRequest;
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
            enrollment: None,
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
    let blocked = |d: &Deployments, attempt, expected| {
        let journal = d.ops.journal(op).unwrap();
        assert!(journal.attempt.is_none() && journal.steps.is_empty());
        let before = slot(d, op);
        arm::record_reader_attempt(op, &resolved, attempt, |adapter| {
            let refused = reader_attempt(
                d,
                op,
                &before_reader_start(d, intent, Box::new(|_| panic!("unexpected observation"))),
                adapter,
            );
            assert_eq!(refused.outcome, worker::Outcome::Blocked);
            assert_eq!(refused.error.unwrap().code, expected);
        });
        assert_eq!(d.ops.journal(op).unwrap(), journal);
        assert_eq!(slot(d, op), before);
        assert!(d.ops.terminal(op).unwrap().is_none());
        assert!(
            d.ops
                .get(&format!("{PREFIX}/reader-tokens/{tenant}.json"))
                .unwrap()
                .is_none()
        );
        assert!(
            !dir.join(format!("tenant-reader-token-{tenant}.key"))
                .exists()
        );
    };
    let control = memory.raw(CONTROL).unwrap();
    blocked(
        d,
        arm::ReaderAttempt::Refused,
        "identity_association_unproven",
    );
    assert!(memory.raw(CONTROL).unwrap() == control);
    // Withdraw on a separate copy while the identity GET is in flight.
    let copy = Arc::new(Memory::default());
    for name in memory.names() {
        copy.set_raw(&name, &memory.raw(&name).unwrap());
    }
    let cancelled = Deployments::new(copy.clone(), CONTROL, PREFIX);
    let withdrawing = intent.clone();
    blocked(
        &cancelled,
        arm::ReaderAttempt::Withdraw(Box::new(move || {
            let other = Deployments::new(copy, CONTROL, PREFIX);
            crate::server::tenant_provisioning::request_cancel(
                &other.ops,
                &other.objects,
                &withdrawing,
                wall_ms(),
            )
            .unwrap();
        })),
        "operation_not_provisionable",
    );
    fs::rename(&moved, &path).unwrap();
    let request = arm::record_reader_attempt(
        op,
        &resolved,
        arm::ReaderAttempt::Create(source),
        |adapter| {
            let waiting = reader_attempt(
                d,
                op,
                &before_reader_start(
                    d,
                    intent,
                    Box::new(|_| {
                        Err(ApiError::new(
                            StatusCode::SERVICE_UNAVAILABLE,
                            "reader_not_started",
                            "no installed reader yet",
                        ))
                    }),
                ),
                adapter,
            );
            assert_eq!(
                waiting.outcome,
                worker::Outcome::Failed,
                "{:?}",
                waiting.error.as_ref().map(|e| e.code)
            );
            assert_eq!(waiting.error.unwrap().code, "reader_not_started");
        },
    )
    .unwrap();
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
    (request, resolved)
}
