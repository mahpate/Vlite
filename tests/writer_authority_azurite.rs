//! Local TEST-007/014 evidence, not ACA or production fencing qualification.
#![cfg(feature = "server")]

use base64::Engine as _;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use vlite::{Database, FormatVersion};

const ACCOUNT: &str = "devstoreaccount1";
// Published emulator development key, not a production credential.
const DEVELOPMENT_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
const RECHECK_MS: u64 = 500;

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}

fn http_date() -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let days = (seconds / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let time = seconds % 86_400;
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize],
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

struct Containers {
    endpoint: String,
    key: Vec<u8>,
    names: Vec<String>,
}

impl Containers {
    fn provision(endpoint: &str, key: &str, purpose: &str) -> Self {
        let id = fixture_id();
        let names = ["data", "coord"].map(|role| format!("vlite-{purpose}-{id}-{role}"));
        Self::create(endpoint, key, names).expect("expected 201 creating Azurite containers")
    }

    fn create(endpoint: &str, key: &str, names: [String; 2]) -> Result<Self, u16> {
        let mut containers = Self {
            endpoint: endpoint.trim_end_matches('/').into(),
            key: base64::engine::general_purpose::STANDARD
                .decode(key.trim())
                .unwrap(),
            names: Vec::new(),
        };
        for name in names {
            let status = containers.request(reqwest::Method::PUT, &name);
            if status != 201 {
                return Err(status);
            }
            // Drop must never delete a container whose creation failed or was uncertain.
            containers.names.push(name);
        }
        Ok(containers)
    }

    fn request(&self, method: reqwest::Method, name: &str) -> u16 {
        let date = http_date();
        let version = "2021-08-06";
        let path = format!("/{ACCOUNT}/{name}");
        let canonical = format!(
            "{method}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{version}\n/{ACCOUNT}{path}\nrestype:container"
        );
        let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &self.key);
        let signature = base64::engine::general_purpose::STANDARD
            .encode(ring::hmac::sign(&key, canonical.as_bytes()).as_ref());
        client()
            .request(
                method,
                format!("{}/{name}?restype=container", self.endpoint),
            )
            .header("x-ms-date", date)
            .header("x-ms-version", version)
            .header("Authorization", format!("SharedKey {ACCOUNT}:{signature}"))
            .send()
            .unwrap()
            .status()
            .as_u16()
    }
}

fn fixture_id() -> String {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).unwrap();
    format!("{:032x}", u128::from_le_bytes(nonce))
}

impl Drop for Containers {
    fn drop(&mut self) {
        for name in &self.names {
            match std::panic::catch_unwind(|| self.request(reqwest::Method::DELETE, name)) {
                Ok(202 | 404) => {}
                Ok(status) => eprintln!("Azurite container cleanup returned {status}"),
                Err(_) => eprintln!("Azurite container cleanup failed"),
            }
        }
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn conflicting_fixture_releases_only_its_own_partial_acquisition() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
    let key = std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
    let owner = Containers::provision(&endpoint, &key, "owner");
    let partial = format!("vlite-partial-{}", fixture_id());
    let names = [partial.clone(), owner.names[1].clone()];
    assert!(matches!(
        Containers::create(&endpoint, &key, names),
        Err(409)
    ));
    assert_eq!(owner.request(reqwest::Method::HEAD, &partial), 404);
    assert_eq!(owner.request(reqwest::Method::HEAD, &owner.names[1]), 200);
}

fn command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    for name in [
        "VLITE_AUTH_TOKEN",
        "VLITE_AUTH_TOKEN_FILE",
        "VLITE_READ_ONLY_TOKEN",
        "VLITE_READ_ONLY_TOKEN_FILE",
        "VLITE_ADMIN_DIR",
        "VLITE_SERVE_MODE",
        "VLITE_PROVIDERS_FILE",
        "VLITE_MEMORY_BINDINGS_FILE",
        "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE",
    ] {
        command.env_remove(name);
    }
    command
}

fn operator(verb: &[&str], target: &Path, key: &Path, extra: &[&str]) -> Value {
    let output = command()
        .args(verb)
        .arg("--target-file")
        .arg(target)
        .arg("--shared-key-file")
        .arg(key)
        .args(extra)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn writer_command(database: &Path, target: &Path, key: &Path) -> Command {
    writer_command_at(database, target, key, "127.0.0.1:0")
}

fn writer_command_at(database: &Path, target: &Path, key: &Path, bind: &str) -> Command {
    let mut command = command();
    command
        .arg(database)
        .args([
            "--serve-mode",
            "writer",
            "--insecure-local",
            "--durability",
            "full",
        ])
        .args(["--bind", bind, "--authority-recheck-ms", "500"])
        .arg("--authority-target-file")
        .arg(target)
        .arg("--authority-shared-key-file")
        .arg(key);
    command
}

struct Server {
    child: Child,
    url: String,
}

impl Server {
    fn start(database: &Path, target: &Path, key: &Path) -> Self {
        Self::spawn(writer_command(database, target, key))
    }

    fn spawn(mut command: Command) -> Self {
        let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            let _ = sender.send(line);
        });
        let mut server = Self {
            child,
            url: String::new(),
        };
        let line = receiver
            .recv_timeout(Duration::from_secs(30))
            .expect("writer startup timed out");
        server.url = line
            .trim()
            .strip_prefix("LISTENING ")
            .unwrap_or_else(|| panic!("writer startup failed: {line}"))
            .to_owned();
        server
    }

    fn write(&self, epoch: u64) {
        let response = client()
            .put(format!("{}/v1/vectors/{epoch}", self.url))
            .json(&json!({"vector":[1.0, 2.0]}))
            .send()
            .unwrap();
        assert!(response.status().is_success(), "{response:?}");
        assert_eq!(
            response.headers()["x-vlite-epoch"].to_str().unwrap(),
            epoch.to_string()
        );
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn runtime_archive_advances_authority_and_failover_restores_the_base() {
    let Ok(endpoint) = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT") else {
        eprintln!("skipping: VLITE_AZURITE_BLOB_ENDPOINT is unset");
        return;
    };
    for existing in [false, true] {
        let endpoint = endpoint.trim_end_matches('/').to_owned();
        let key_text =
            std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
        let containers = Containers::provision(&endpoint, &key_text, "runtime");
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("writer.vlite");
        let db = Database::create_with_format(&database, 2, FormatVersion::V4).unwrap();
        let lineage = format!("{:016x}", db.lineage().unwrap());
        db.close().unwrap();
        let target_value = json!({
            "account":ACCOUNT, "container":containers.names[0],
            "coordination_container":containers.names[1], "prefix":"e2e/runtime/",
            "endpoint":endpoint, "auth":"emulator_shared_key"
        });
        let target = directory.path().join("target.json");
        std::fs::write(&target, target_value.to_string()).unwrap();
        let key = directory.path().join("emulator.key");
        std::fs::write(&key, key_text.trim()).unwrap();
        let admin = directory.path().join("admin");
        let mut initial = command();
        initial
            .arg(&database)
            .args(["--insecure-local", "--bind", "127.0.0.1:0"])
            .env("VLITE_ADMIN_DIR", &admin)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key);
        let initial = Server::spawn(initial);
        let configured = client()
            .put(format!("{}/v1/admin/cloud-backup", initial.url))
            .json(
                &json!({"target":target_value,"enabled":true,"interval_secs":604800,
            "drill_every":0,"archive":{"enabled":true,"interval_secs":60}}),
            )
            .send()
            .unwrap();
        assert!(configured.status().is_success(), "{configured:?}");
        let configured: Value = configured.json().unwrap();
        let installation = configured["installation_id"].as_str().unwrap();
        drop(initial);
        operator(
            &["authority", "init"],
            &target,
            &key,
            &[
                "--installation-id",
                installation,
                "--scope-id",
                "runtime",
                "--lineage",
                &lineage,
            ],
        );
        let mut start = writer_command(&database, &target, &key);
        start
            .env("VLITE_ADMIN_DIR", &admin)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key);
        let replacement_path = directory.path().join("replacement.vlite");
        if existing {
            std::fs::copy(&database, &replacement_path).unwrap();
        }
        let mut writer = Server::spawn(start);
        let inserted = client()
            .put(format!("{}/v1/vectors/2", writer.url))
            .json(&json!({"vector":[2.0, 3.0]}))
            .send()
            .unwrap();
        assert!(inserted.status().is_success(), "{inserted:?}");
        let published = client()
            .post(format!("{}/v1/admin/cloud-backup/run", writer.url))
            .send()
            .unwrap();
        assert_eq!(published.status().as_u16(), 201, "{published:?}");
        let published: Value = published.json().unwrap();
        let shown = operator(&["authority", "show"], &target, &key, &[]);
        assert_eq!(shown["head"]["set_id"], published["set_id"]);
        assert_eq!(shown["head"]["epoch"], 1);
        let baseline_sequence = shown["head"]["sequence"].as_u64().unwrap();
        let report = operator(&["failover", "report"], &target, &key, &[]);
        assert_eq!(report["report"]["archived"], shown["head"]);
        writer.write(1);
        let deadline = Instant::now() + Duration::from_secs(100);
        loop {
            let status: Value = client()
                .get(format!("{}/v1/admin/cloud-backup", writer.url))
                .send()
                .unwrap()
                .json()
                .unwrap();
            if status["status"]["archive"]["last_checkpoint_sequence"]
                .as_u64()
                .is_some_and(|sequence| sequence > baseline_sequence)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "archive did not advance: {status}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
        let shown = operator(&["authority", "show"], &target, &key, &[]);
        assert!(shown["head"]["sequence"].as_u64().unwrap() > baseline_sequence);
        assert_eq!(shown["head"]["index_sha256"].as_str().unwrap().len(), 64);
        let report = operator(&["failover", "report"], &target, &key, &[]);
        assert_eq!(report["report"]["archived"], shown["head"]);
        let report = &report["report"];
        let transfer = operator(
            &["failover", "execute"],
            &target,
            &key,
            &[
                "--ack-report-id",
                report["report_id"].as_str().unwrap(),
                "--expected-epoch",
                &report["epoch"].to_string(),
                "--expected-revision",
                report["revision"].as_str().unwrap(),
                "--old-replicas",
                "0",
            ],
        );
        assert_eq!(transfer["result"]["record"]["base"], shown["head"]);
        let deadline = Instant::now() + Duration::from_secs(6);
        loop {
            if let Some(status) = writer.child.try_wait().unwrap() {
                assert_eq!(status.code(), Some(1));
                break;
            }
            assert!(Instant::now() < deadline, "former writer did not stop");
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut start = writer_command(&replacement_path, &target, &key);
        start
            .env("VLITE_ADMIN_DIR", &admin)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key);
        let replacement = Server::spawn(start);
        assert_eq!(
            client()
                .get(format!("{}/ready", replacement.url))
                .send()
                .unwrap()
                .status()
                .as_u16(),
            200
        );
        for id in [1, 2] {
            assert_eq!(
                client()
                    .get(format!("{}/v1/vectors/{id}", replacement.url))
                    .send()
                    .unwrap()
                    .status()
                    .as_u16(),
                200
            );
        }
        assert_eq!(
            directory
                .path()
                .join("replacement.vlite.superseded-epoch1")
                .exists(),
            existing
        );
        let shown = operator(&["authority", "show"], &target, &key, &[]);
        assert_eq!(shown["epoch"], 2);
        assert_eq!(shown["writer_present"], true);
        let published = client()
            .post(format!("{}/v1/admin/cloud-backup/run", replacement.url))
            .send()
            .unwrap();
        assert_eq!(published.status().as_u16(), 201, "{published:?}");
        let published: Value = published.json().unwrap();
        let shown = operator(&["authority", "show"], &target, &key, &[]);
        assert_eq!(shown["head"]["epoch"], 2);
        assert_eq!(shown["head"]["set_id"], published["set_id"]);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
        }
        self.child.wait().unwrap();
    }
}

struct ArchiveWriter {
    _containers: Containers,
    directory: tempfile::TempDir,
    database: std::path::PathBuf,
    target: std::path::PathBuf,
    key: std::path::PathBuf,
    policy: std::path::PathBuf,
}

impl ArchiveWriter {
    fn new() -> Self {
        Self::with_options(
            vlite::CreateOptions {
                format: Some(FormatVersion::V4),
                ..Default::default()
            },
            None,
        )
    }

    fn with_options(options: vlite::CreateOptions, binding: Option<&str>) -> Self {
        let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
        let key_text =
            std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
        let containers = Containers::provision(&endpoint, &key_text, "policy");
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("writer.vlite");
        let db = Database::create_with_options(&database, 2, options).unwrap();
        let lineage = format!("{:016x}", db.lineage().unwrap());
        db.close().unwrap();
        let target_value = json!({
            "account":ACCOUNT,"container":containers.names[0],
            "coordination_container":containers.names[1],"prefix":"e2e/policy/",
            "endpoint":containers.endpoint,"auth":"emulator_shared_key"
        });
        let target = directory.path().join("target.json");
        let key = directory.path().join("emulator.key");
        let policy = directory.path().join("policy.json");
        std::fs::write(&target, target_value.to_string()).unwrap();
        std::fs::write(&key, key_text.trim()).unwrap();
        std::fs::write(
            &policy,
            json!({
                "target":target_value,"enabled":true,"interval_secs":604800,
                "drill_every":0,"archive":{"enabled":true,"interval_secs":60}
            })
            .to_string(),
        )
        .unwrap();
        let mut init = vec![
            "--installation-id",
            "0123456789abcdef",
            "--scope-id",
            "policy",
            "--lineage",
            &lineage,
        ];
        if let Some(binding) = binding {
            init.extend(["--authority-binding", binding]);
        }
        operator(&["authority", "init"], &target, &key, &init);
        Self {
            _containers: containers,
            directory,
            database,
            target,
            key,
            policy,
        }
    }

    fn start_command(&self) -> Command {
        self.start_command_for(&self.database)
    }

    fn start_command_for(&self, database: &Path) -> Command {
        let mut start = writer_command(database, &self.target, &self.key);
        start
            .arg("--archive-policy-file")
            .arg(&self.policy)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &self.key);
        start
    }

    fn state(&self) -> Value {
        serde_json::from_slice(
            &std::fs::read(
                self.directory
                    .path()
                    .join("writer.vlite.cloud-backup")
                    .join("state.json"),
            )
            .unwrap(),
        )
        .unwrap()
    }

    fn wait_head(&self, sequence: u64, epoch: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(100);
        loop {
            let shown = operator(&["authority", "show"], &self.target, &self.key, &[]);
            if shown["head"]["epoch"] == epoch
                && shown["head"]["sequence"]
                    .as_u64()
                    .is_some_and(|s| s > sequence)
            {
                return shown;
            }
            assert!(
                Instant::now() < deadline,
                "archive did not advance: {shown}; {}",
                self.state()
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// The local status once it counts at least `published` sets. The
    /// runtime records a publication only after committing it and moving
    /// the authority head to it, so the head can be seen first.
    fn wait_published(&self, published: u64) -> Value {
        let deadline = Instant::now() + Duration::from_secs(100);
        loop {
            let state = self.state();
            if state["status"]["published"]
                .as_u64()
                .is_some_and(|count| count >= published)
            {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "status.published did not reach {published}; last state.json: {state}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn startup_policy_publishes_initial_base_and_restart_uses_the_existing_runtime() {
    let env = ArchiveWriter::new();
    let writer = Server::spawn(env.start_command());
    let initial = operator(&["authority", "show"], &env.target, &env.key, &[]);
    let base_sequence = initial["head"]["sequence"].as_u64().expect("initial base");
    assert_eq!(env.state()["status"]["published"], 1);
    assert_eq!(
        std::fs::read_to_string(
            env.directory
                .path()
                .join("writer.vlite.cloud-backup")
                .join("installation-id")
        )
        .unwrap(),
        "0123456789abcdef"
    );
    for id in 1..=3 {
        let response = client()
            .put(format!("{}/v1/vectors/{id}", writer.url))
            .json(&json!({"vector":[1.0,2.0]}))
            .send()
            .unwrap();
        assert!(response.status().is_success(), "{response:?}");
    }
    env.wait_head(base_sequence, 1);
    drop(writer);
    let report = operator(&["failover", "report"], &env.target, &env.key, &[]);
    let report = &report["report"];
    operator(
        &["failover", "execute"],
        &env.target,
        &env.key,
        &[
            "--ack-report-id",
            report["report_id"].as_str().unwrap(),
            "--expected-epoch",
            &report["epoch"].to_string(),
            "--expected-revision",
            report["revision"].as_str().unwrap(),
            "--old-replicas",
            "0",
        ],
    );
    let replacement = Server::spawn(env.start_command());
    assert_eq!(
        env.state()["status"]["published"],
        1,
        "restart forced another initial base"
    );
    replacement.write(2);
    env.wait_head(base_sequence + 3, 2);
    // The epoch-2 base moves the head before state.json counts it; exactly
    // one, so an extra base still fails.
    assert_eq!(
        env.wait_published(2)["status"]["published"],
        2,
        "new epoch needs one scheduled base"
    );
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn planned_maintenance_monitors_the_configured_encrypted_archive_across_restart() {
    planned_encrypted_maintenance_restart(None);
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn bound_planned_maintenance_requires_matching_writer_to_resume() {
    planned_encrypted_maintenance_restart(Some("0123456789abcdef0123456789abcdef"));
}

fn planned_encrypted_maintenance_restart(binding: Option<&str>) {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    let env = ArchiveWriter::with_options(
        vlite::CreateOptions {
            encryption: Some(vlite::EncryptionKey::from_bytes(bytes)),
            ..Default::default()
        },
        binding,
    );
    let key_file = env.directory.path().join("database.key");
    std::fs::write(&key_file, bytes).unwrap();
    let start_command = |binding: Option<&str>| {
        let mut command = env.start_command();
        command
            .args(["--writer-profile", "legacy"])
            .arg("--encryption-key-file")
            .arg(&key_file);
        if let Some(binding) = binding {
            command.args(["--authority-binding", binding]);
        }
        command
    };
    let mut writer = Server::spawn(start_command(binding));
    // Supersede enough versions to reclaim space even after compaction overhead.
    for _ in 0..32 {
        writer.write(1);
    }
    let before = operator(&["authority", "show"], &env.target, &env.key, &[]);
    assert_eq!(before.get("binding").and_then(Value::as_str), binding);
    let op = "1234567890abcdef1234567890abcdef";
    let maintenance = |verb: &str, args: &[&str]| {
        let mut extra = vec!["--operation-id", op];
        extra.extend_from_slice(args);
        operator(&["maintenance", verb], &env.target, &env.key, &extra)
    };
    let frozen = maintenance(
        "freeze",
        &[
            "--expected-epoch",
            "1",
            "--expected-revision",
            before["revision"].as_str().unwrap(),
            "--planned-cut",
            "encrypted-v1",
        ],
    );
    let seal = &frozen["authority"]["planned"];
    assert_eq!(seal["state"], "sealed");
    assert_eq!(seal["cut"]["operation_id"], op);
    assert_eq!(seal["cut"]["head"], frozen["authority"]["base"]);
    assert_ne!(seal["cut"]["head"], before["head"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    while writer.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "sealed writer did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    let ready = maintenance(
        "run",
        &[
            "--database",
            env.database.to_str().unwrap(),
            "--writer-stopped",
            "confirmed",
            "--encryption-key-file",
            key_file.to_str().unwrap(),
        ],
    );
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");
    if let Some(binding) = binding {
        assert_eq!(ready["authority"]["binding"], binding);
        assert_eq!(ready["authority"]["maintenance"]["state"], "ready");
        let compacted = std::fs::read(&env.database).unwrap();
        for (presented, message) in [
            (None, "this writer has no --authority-binding"),
            (
                Some("fedcba9876543210fedcba9876543210"),
                "bound to another template",
            ),
        ] {
            let mut child = start_command(presented)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while child.try_wait().unwrap().is_none() {
                if Instant::now() >= deadline {
                    child.kill().unwrap();
                    child.wait().unwrap();
                    panic!("writer with binding {presented:?} did not refuse startup");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let output = child.wait_with_output().unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{stderr}");
            assert!(output.stdout.is_empty(), "{output:?}");
            let refusal: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
            assert_eq!(
                refusal["code"], "writer_authority_binding_mismatch",
                "{stderr}"
            );
            assert!(
                refusal["error"].as_str().unwrap().contains(message),
                "{stderr}"
            );
            assert_eq!(maintenance("status", &[]), ready, "Ready handoff changed");
            assert!(
                std::fs::read(&env.database).unwrap() == compacted,
                "compacted database changed"
            );
        }
    }
    let successor = Server::spawn(start_command(binding));
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        let status = maintenance("status", &[]);
        let authority = &status["authority"];
        if authority.get("planned").is_none() {
            assert_eq!(authority.get("maintenance"), Some(&Value::Null));
            assert_eq!(authority["head"]["epoch"], 2);
            assert_eq!(
                authority["head"]["chain_sha256"],
                ready["journal"]["candidate"]["sha256"]
            );
            break;
        }
        assert!(Instant::now() < deadline, "seal was not retired");
        std::thread::sleep(Duration::from_millis(250));
    }
    successor.write(2);
    let after = operator(&["authority", "show"], &env.target, &env.key, &[]);
    assert_eq!(after.get("binding").and_then(Value::as_str), binding);
}

/// A retained-admin writer (policy persisted through the admin API, not
/// --archive-policy-file) publishes the post-maintenance base at startup,
/// without anyone requesting a backup.
#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn maintenance_restart_publishes_a_fresh_base_from_retained_admin_policy() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
    let containers = Containers::provision(&endpoint, &key_text, "maint");
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("writer.vlite");
    let db = Database::create_with_format(&database, 2, FormatVersion::V5).unwrap();
    let lineage = format!("{:016x}", db.lineage().unwrap());
    db.close().unwrap();
    let target_value = json!({
        "account":ACCOUNT,"container":containers.names[0],
        "coordination_container":containers.names[1],"prefix":"e2e/maintenance/",
        "endpoint":containers.endpoint,"auth":"emulator_shared_key"
    });
    let target = directory.path().join("target.json");
    let key = directory.path().join("emulator.key");
    let admin = directory.path().join("admin");
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(&key, key_text.trim()).unwrap();
    let mut initial = command();
    initial
        .arg(&database)
        .args(["--insecure-local", "--bind", "127.0.0.1:0"])
        .env("VLITE_ADMIN_DIR", &admin)
        .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key);
    let initial = Server::spawn(initial);
    let configured = client()
        .put(format!("{}/v1/admin/cloud-backup", initial.url))
        .json(
            &json!({"target":target_value,"enabled":true,"interval_secs":604800,
            "drill_every":0,"archive":{"enabled":true,"interval_secs":3600}}),
        )
        .send()
        .unwrap();
    assert!(configured.status().is_success(), "{configured:?}");
    let configured: Value = configured.json().unwrap();
    drop(initial);
    operator(
        &["authority", "init"],
        &target,
        &key,
        &[
            "--installation-id",
            configured["installation_id"].as_str().unwrap(),
            "--scope-id",
            "maintenance",
            "--lineage",
            &lineage,
        ],
    );
    let start = || {
        let mut start = writer_command(&database, &target, &key);
        start
            .env("VLITE_ADMIN_DIR", &admin)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key);
        Server::spawn(start)
    };
    let wait_head = |epoch: u64| {
        let deadline = Instant::now() + Duration::from_secs(45);
        loop {
            let shown = operator(&["authority", "show"], &target, &key, &[]);
            if shown["head"]["epoch"] == epoch {
                return shown;
            }
            assert!(
                Instant::now() < deadline,
                "no epoch-{epoch} archive base was published: {shown}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    };
    let mut writer = start();
    // The first claim publishes the initial base on its own as well.
    let first = wait_head(1);
    writer.write(1);
    for id in 1..=20 {
        let response = client()
            .put(format!("{}/v1/vectors/{}", writer.url, id + 100))
            .json(&json!({"vector":[1.0, 2.0]}))
            .send()
            .unwrap();
        assert!(response.status().is_success(), "{response:?}");
    }
    for id in 102..=120 {
        let deleted = client()
            .delete(format!("{}/v1/vectors/{id}", writer.url))
            .send()
            .unwrap();
        assert!(deleted.status().is_success(), "{deleted:?}");
    }
    let before = operator(&["authority", "show"], &target, &key, &[]);
    assert_eq!(before["head"], first["head"], "no scheduled run is due");
    let operation = fixture_id();
    let frozen = operator(
        &["maintenance", "freeze"],
        &target,
        &key,
        &[
            "--operation-id",
            &operation,
            "--expected-epoch",
            &before["epoch"].to_string(),
            "--expected-revision",
            before["revision"].as_str().unwrap(),
        ],
    );
    assert_eq!(frozen["authority"]["epoch"], 2);
    let deadline = Instant::now() + Duration::from_secs(15);
    while writer.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "frozen writer did not stop");
        std::thread::sleep(Duration::from_millis(50));
    }
    let ready = operator(
        &["maintenance", "run"],
        &target,
        &key,
        &[
            "--operation-id",
            &operation,
            "--database",
            database.to_str().unwrap(),
            "--admin-dir",
            admin.to_str().unwrap(),
            "--writer-stopped",
            "confirmed",
        ],
    );
    assert_eq!(ready["journal"]["step"], "ready", "{ready}");
    writer = start();
    let after = wait_head(2);
    assert_ne!(after["head"]["set_id"], before["head"]["set_id"]);
    for (id, expected) in [(1, 200), (101, 200), (102, 404)] {
        let response = client()
            .get(format!("{}/v1/vectors/{id}", writer.url))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), expected, "vector {id}");
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn startup_policy_refuses_target_and_persisted_installation_mismatches() {
    let env = ArchiveWriter::new();
    let original = std::fs::read(&env.policy).unwrap();
    let mut policy: Value = serde_json::from_slice(&original).unwrap();
    policy["target"]["prefix"] = json!("wrong/");
    std::fs::write(&env.policy, policy.to_string()).unwrap();
    let output = env.start_command().output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("writer_authority_target_mismatch"));
    std::fs::write(&env.policy, original).unwrap();
    let runtime = env.directory.path().join("writer.vlite.cloud-backup");
    std::fs::create_dir(&runtime).unwrap();
    std::fs::write(runtime.join("installation-id"), "fedcba9876543210").unwrap();
    let output = env.start_command().output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("writer_authority_installation_mismatch")
    );
}

/// DD-009 S5 23(c), wired by S2: `authority seed-publish` against Blob
/// storage prints the facade's receipt, and `authority show` then reads the
/// new disposable-v1 authority claimed once at E=1 with the seed as its
/// head. A rerun prints the same receipt without a second claim.
#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn seed_publish_prints_its_receipt_and_a_rerun_reconstructs_it() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
    let containers = Containers::provision(&endpoint, &key_text, "seed");
    let directory = tempfile::tempdir().unwrap();
    let target_value = json!({
        "account":ACCOUNT,"container":containers.names[0],
        "coordination_container":containers.names[1],"prefix":"e2e/seed/",
        "endpoint":containers.endpoint,"auth":"emulator_shared_key"
    });
    let target = directory.path().join("target.json");
    let key = directory.path().join("emulator.key");
    let policy = directory.path().join("policy.json");
    let staging = directory.path().join("staging");
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(&key, key_text.trim()).unwrap();
    std::fs::write(
        &policy,
        json!({
            "target":target_value,"enabled":true,"drill_every":0,
            "archive":{"enabled":true,"interval_secs":60},
            "disposable_writer":{"max_unarchived_commits":8,"max_unarchived_bytes":1048576}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::create_dir(&staging).unwrap();
    let seed = "0123456789abcdef0123456789abcdef";
    let args = [
        "--installation-id",
        "0123456789abcdef",
        "--scope-id",
        "seed",
        "--archive-policy-file",
        policy.to_str().unwrap(),
        "--staging-dir",
        staging.to_str().unwrap(),
        "--seed-id",
        seed,
        "--dimensions",
        "3",
    ];
    let printed = operator(&["authority", "seed-publish"], &target, &key, &args);
    assert_eq!(printed["schema"], "vlite.tenant-seed-publish-receipt/1");
    assert_eq!(printed["epoch"], 1);
    let shown = operator(&["authority", "show"], &target, &key, &[]);
    assert_eq!(shown["writer_profile"], "disposable-v1");
    assert_eq!(shown["phase"], "serving");
    assert_eq!(shown["epoch"], 1);
    assert_eq!(shown["writer_present"], true);
    assert_eq!(shown["base"], Value::Null);
    assert_eq!(shown["head"], printed["head"]);
    let receipt = staging.join(format!("{seed}.seed-publish-receipt.json"));
    let on_disk: Value = serde_json::from_slice(&std::fs::read(receipt).unwrap()).unwrap();
    assert_eq!(on_disk, printed);
    assert_eq!(
        operator(&["authority", "seed-publish"], &target, &key, &args),
        printed
    );
    assert_eq!(operator(&["authority", "show"], &target, &key, &[]), shown);
}

#[test]
fn nonpersistent_authority_startup_refuses_before_target_access() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("never-created.vlite");
    let output = command()
        .arg(&database)
        .args([
            "--serve-mode",
            "writer",
            "--insecure-local",
            "--create-if-missing",
            "2",
            "--durability",
            "none",
            "--authority-target-file",
        ])
        .arg(directory.path().join("missing-target.json"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    let error: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .starts_with("writer_authority_base_unverified:"),
        "{stderr}"
    );
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn exclusive_startup_claim_and_idle_fenced_shutdown_across_failover() {
    let Ok(endpoint) = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT") else {
        eprintln!("skipping: VLITE_AZURITE_BLOB_ENDPOINT is unset");
        return;
    };
    let endpoint = endpoint.trim_end_matches('/').to_owned();
    assert!(endpoint.ends_with(&format!("/{ACCOUNT}")));
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
    let containers = Containers::provision(&endpoint, &key_text, "authority");
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("writer.vlite");
    let db = Database::create_with_format(&database, 2, FormatVersion::V4).unwrap();
    let lineage = format!("{:016x}", db.lineage().unwrap());
    db.close().unwrap();
    let rival = directory.path().join("rival.vlite");
    std::fs::copy(&database, &rival).unwrap();
    let target = directory.path().join("target.json");
    std::fs::write(
        &target,
        json!({
            "account":ACCOUNT, "container":containers.names[0],
            "coordination_container":containers.names[1], "prefix":"e2e/authority/",
            "endpoint":endpoint, "auth":"emulator_shared_key"
        })
        .to_string(),
    )
    .unwrap();
    let key = directory.path().join("emulator.key");
    std::fs::write(&key, key_text.trim()).unwrap();
    let initialized = operator(
        &["authority", "init"],
        &target,
        &key,
        &[
            "--installation-id",
            "test-installation",
            "--scope-id",
            "test-scope",
            "--lineage",
            &lineage,
        ],
    );
    assert_eq!(initialized["epoch"], 1);
    assert_eq!(initialized["writer_present"], false);
    let mut writer = Server::start(&database, &target, &key);
    writer.write(1);
    let claimed = operator(&["authority", "show"], &target, &key, &[]);
    assert_eq!(claimed["epoch"], 1);
    assert_eq!(claimed["writer_present"], true);
    assert!(claimed.get("writer_id").is_none());
    let second = writer_command(&rival, &target, &key).output().unwrap();
    assert!(!second.status.success());
    assert!(second.stdout.is_empty());
    assert!(
        String::from_utf8(second.stderr)
            .unwrap()
            .contains("writer_authority_claimed: ")
    );
    let report = operator(&["failover", "report"], &target, &key, &[]);
    let report = &report["report"];
    // Test-only simulated infrastructure acknowledgement; a real operator
    // must stop all old replicas before asserting zero.
    let bumped = operator(
        &["failover", "execute"],
        &target,
        &key,
        &[
            "--ack-report-id",
            report["report_id"].as_str().unwrap(),
            "--expected-epoch",
            &report["epoch"].to_string(),
            "--expected-revision",
            report["revision"].as_str().unwrap(),
            "--old-replicas",
            "0",
        ],
    );
    assert_eq!(bumped["result"]["record"]["epoch"], 2);
    let deadline = Instant::now() + Duration::from_millis(RECHECK_MS) + Duration::from_secs(5);
    loop {
        if let Some(status) = writer.child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(1));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "idle former writer did not self-stop"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let replacement = Server::start(&database, &target, &key);
    replacement.write(2);
}

// Acknowledgement evidence is the successful response carrying its epoch.
fn acknowledged(url: &str, id: u64, payload: &[u8], epoch: u64) {
    let response = client()
        .put(format!("{url}/v1/vectors/{id}"))
        .json(&json!({"vector":[id as f32, 1.0],
            "payload_base64":base64::engine::general_purpose::STANDARD.encode(payload)}))
        .send()
        .unwrap();
    let (status, header) = (
        response.status(),
        response.headers().get("x-vlite-epoch").cloned(),
    );
    let body = response.text().unwrap();
    assert!(status.is_success(), "{status}: {body}");
    assert_eq!(header.unwrap(), epoch.to_string().as_str(), "{body}");
}

fn refused_start(mut start: Command) -> String {
    let mut child = start
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("writer did not refuse startup");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(!output.status.success(), "{stderr}");
    assert!(output.stdout.is_empty(), "unexpected writer output");
    assert!(!stderr.contains("\"event\":\"server_start\""), "{stderr}");
    stderr
}

fn assert_wrong_key_refusal(start: Command) {
    let stderr = refused_start(start);
    let refusal: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    assert_eq!(
        refusal["code"], "writer_authority_base_mismatch",
        "{stderr}"
    );
    assert!(
        refusal["error"].as_str().is_some_and(|error| error
            .starts_with("writer_authority_base_mismatch: ")
            && error.contains("encryption key does not match this database")),
        "{stderr}"
    );
    assert!(
        !stderr.contains("writer_authority_base_restored"),
        "{stderr}"
    );
}

/// ITEM-035 TEST-007/008/MEAS-003, design-tenant-provisioning ITEM-010: an
/// encrypted legacy writer is hard-stopped (SIGKILL, reaped) after
/// acknowledging a commit newer than its archived checkpoint. Without an
/// observation the loss is unknown; with the stopped source's measured last
/// revision it is exactly one commit. After the transfer a replacement
/// with a wrong database key refuses before serving and changes nothing, and
/// the original key then restores exactly that checkpoint's ciphertext without
/// the lost commit and serves the new epoch.
#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn hard_stopped_encrypted_writer_loses_only_unarchived_commits_and_needs_its_key() {
    const INITIAL: &[u8] = b"ha-lost-initial-plaintext-marker";
    const ARCHIVED: &[u8] = b"ha-lost-archived-plaintext-marker";
    const LOST: &[u8] = b"ha-lost-unarchived-plaintext-marker";
    const AFTER: &[u8] = b"ha-lost-epoch2-plaintext-marker";
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    let original = vlite::EncryptionKey::from_bytes(bytes);
    let env = ArchiveWriter::with_options(
        vlite::CreateOptions {
            encryption: Some(original.clone()),
            ..Default::default()
        },
        None,
    );
    let mut db = Database::open_encrypted(&env.database, &original).unwrap();
    let lineage = db.lineage().unwrap();
    db.put(10, &[0.5, 1.5], INITIAL).unwrap();
    db.close().unwrap();
    let key_file = env.directory.path().join("database.key");
    std::fs::write(&key_file, bytes).unwrap();
    let mut wrong = bytes;
    wrong[0] ^= 1;
    let wrong_file = env.directory.path().join("wrong-database.key");
    std::fs::write(&wrong_file, wrong).unwrap();
    let encrypted = |mut command: Command, key: &Path| {
        command
            .args(["--writer-profile", "legacy"])
            .arg("--encryption-key-file")
            .arg(key);
        command
    };
    let show = || operator(&["authority", "show"], &env.target, &env.key, &[]);

    let mut writer = Server::spawn(encrypted(env.start_command(), &key_file));
    let initial = show();
    let base_sequence = initial["head"]["sequence"].as_u64().expect("initial base");
    acknowledged(&writer.url, 1, ARCHIVED, 1);
    let archived = env.wait_head(base_sequence, 1)["head"].clone();
    // The writer is idle at the archived checkpoint: these are the exact
    // encrypted bytes that position must restore to.
    let checkpoint = std::fs::read(&env.database).unwrap();
    acknowledged(&writer.url, 2, LOST, 1);
    writer.child.kill().unwrap();
    let status = writer.child.wait().unwrap();
    assert!(!status.success(), "{status:?}");
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9),
        "{status:?}"
    );

    let stopped = show();
    assert_eq!(stopped["head"], archived, "the lost commit was archived");
    assert_eq!(stopped["epoch"], 1);
    let archived_sequence = archived["sequence"].as_u64().unwrap();

    // Negative control: without an observation the loss is exactly unknown.
    let blind = operator(&["failover", "report"], &env.target, &env.key, &[]);
    assert_eq!(
        blind["report"]["loss"],
        json!({"kind": "unknown"}),
        "{blind}"
    );
    assert_eq!(blind["report"]["observation"], Value::Null, "{blind}");

    // Measure the stopped source itself: its last acknowledged commit and
    // the revision that commit holds.
    let source = Database::open_read_only_encrypted(&env.database, &original).unwrap();
    assert_eq!(
        &source.get(2).unwrap().expect("lost commit").payload[..],
        LOST
    );
    let observed = source.revision(2).unwrap().expect("lost commit revision");
    assert_eq!(observed, source.read_snapshot().unwrap().sequence());
    assert_eq!(observed, archived_sequence + 1);
    drop(source);
    let observed_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let (sequence, unix_ms) = (observed.to_string(), observed_unix_ms.to_string());
    let observation = [
        "--observed-sequence",
        &sequence,
        "--observed-unix-ms",
        &unix_ms,
    ];
    let report = operator(&["failover", "report"], &env.target, &env.key, &observation);
    let report = &report["report"];
    assert_eq!(report["archived"], archived, "{report}");
    assert_eq!(
        report["observation"],
        json!({"sequence": observed, "observed_unix_ms": observed_unix_ms}),
        "{report}"
    );
    assert_eq!(
        report["loss"],
        json!({"kind": "known", "commits": 1}),
        "{report}"
    );
    assert_eq!(report["epoch"], 1, "{report}");
    assert_eq!(report["revision"], stopped["revision"], "{report}");
    // Test-only acknowledgement, true here: the only writer was SIGKILLed
    // and reaped above. The same observation rebuilds the acknowledged report.
    let mut execute = observation.to_vec();
    let epoch = report["epoch"].to_string();
    execute.extend([
        "--ack-report-id",
        report["report_id"].as_str().unwrap(),
        "--expected-epoch",
        &epoch,
        "--expected-revision",
        report["revision"].as_str().unwrap(),
        "--old-replicas",
        "0",
    ]);
    let transfer = operator(&["failover", "execute"], &env.target, &env.key, &execute);
    assert_eq!(transfer["result"]["record"]["base"], archived, "{transfer}");
    let transferred = show();
    assert_eq!(transferred["epoch"], 2);
    assert_eq!(transferred["phase"], "recovering", "{transferred}");
    assert_eq!(transferred["base"], archived);
    assert_eq!(transferred["head"], Value::Null, "{transferred}");
    assert_eq!(transferred["writer_present"], false);

    let replacement = env.directory.path().join("replacement.vlite");
    let start = |key: &Path| {
        let mut command = writer_command(&replacement, &env.target, &env.key);
        command
            .arg("--archive-policy-file")
            .arg(&env.policy)
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &env.key);
        encrypted(command, key)
    };
    let listing = || {
        std::fs::read_dir(env.directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = listing();
    assert_wrong_key_refusal(start(&wrong_file));
    assert_eq!(show(), transferred, "a refused start changed the authority");
    assert_eq!(listing(), before, "a refused start left a candidate");

    let mut server = Server::spawn(start(&key_file));
    // Before any epoch-2 write: the restored file is the archived
    // checkpoint's exact ciphertext, and the authority serves from it.
    assert!(
        std::fs::read(&replacement).unwrap() == checkpoint,
        "the restored file is not the archived checkpoint's ciphertext"
    );
    let recovered = show();
    assert_eq!(recovered["epoch"], 2, "{recovered}");
    assert_eq!(recovered["phase"], "serving", "{recovered}");
    assert_eq!(recovered["writer_present"], true, "{recovered}");
    assert_eq!(recovered["base"], archived, "{recovered}");
    // The new epoch republishes its base at the archived position.
    assert_eq!(recovered["head"]["epoch"], 2, "{recovered}");
    assert_eq!(
        recovered["head"]["sequence"], archived["sequence"],
        "{recovered}"
    );
    for (id, expected) in [(10, 200), (1, 200), (2, 404)] {
        let response = client()
            .get(format!("{}/v1/vectors/{id}", server.url))
            .send()
            .unwrap();
        assert_eq!(response.status().as_u16(), expected, "vector {id}");
    }
    acknowledged(&server.url, 3, AFTER, 2);
    server.child.kill().unwrap();
    server.child.wait().unwrap();

    let restored = Database::open_read_only_encrypted(&replacement, &original).unwrap();
    assert_eq!(restored.lineage(), Some(lineage));
    for (id, payload) in [(10, INITIAL), (1, ARCHIVED), (3, AFTER)] {
        let record = restored.get(id).unwrap().expect("restored record");
        assert_eq!(&record.payload[..], payload, "vector {id}");
    }
    assert!(
        restored.get(2).unwrap().is_none(),
        "the lost commit returned"
    );
    drop(restored);
    assert!(
        Database::open_read_only_encrypted(&replacement, &vlite::EncryptionKey::from_bytes(wrong))
            .is_err()
    );
    let file = std::fs::read(&replacement).unwrap();
    for marker in [INITIAL, ARCHIVED, AFTER] {
        assert!(
            !file.windows(marker.len()).any(|window| window == marker),
            "the restored file holds plaintext"
        );
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn encrypted_ack_requires_a_published_snapshot_before_binding_the_listener() {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    let mut env = ArchiveWriter::with_options(
        vlite::CreateOptions {
            encryption: Some(vlite::EncryptionKey::from_bytes(bytes)),
            ..Default::default()
        },
        None,
    );
    let file = env.directory.path().join("writer.key");
    std::fs::write(&file, bytes).unwrap();
    // The authority is reachable, but the snapshot cannot be uploaded. A
    // competing listener makes premature binding a distinct refusal.
    let blobs = &mut env._containers;
    let data = blobs.names.remove(0);
    assert_eq!(blobs.request(reqwest::Method::DELETE, &data), 202);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut start = writer_command_at(
        &env.database,
        &env.target,
        &env.key,
        &listener.local_addr().unwrap().to_string(),
    );
    start
        .arg("--archive-policy-file")
        .arg(&env.policy)
        .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &env.key)
        .args(["--archive-before-ack", "--encryption-key-file"])
        .arg(file);
    let error = refused_start(start);
    assert!(error.contains("cloud_store_failed"), "{error}");
    let record = operator(&["authority", "show"], &env.target, &env.key, &[]);
    assert_eq!(record["writer_present"], true);
    assert!(record["head"].is_null());
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn encrypted_ack_survives_immediate_hard_stop_and_manual_transfer_without_source() {
    const FIRST: &[u8] = b"ha-ack-epoch-one-plaintext-marker";
    const SECOND: &[u8] = b"ha-ack-epoch-two-plaintext-marker";
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).unwrap();
    let key = vlite::EncryptionKey::from_bytes(bytes);
    let env = ArchiveWriter::with_options(
        vlite::CreateOptions {
            encryption: Some(key.clone()),
            ..Default::default()
        },
        None,
    );
    let key_file = env.directory.path().join("writer.key");
    std::fs::write(&key_file, bytes).unwrap();
    let start = |database: &Path, key: &Path, grouped: bool| {
        let mut cmd = env.start_command_for(database);
        cmd.args(["--archive-before-ack", "--encryption-key-file"])
            .arg(key);
        if grouped {
            cmd.arg("--group-commit");
        }
        cmd
    };
    let show = || operator(&["authority", "show"], &env.target, &env.key, &[]);
    let mut writer = Server::spawn(start(&env.database, &key_file, true));
    let initial = show()["head"]["sequence"].as_u64().unwrap();
    acknowledged(&writer.url, 1, FIRST, 1);
    // No polling, sleep, flush or graceful shutdown between success and SIGKILL.
    writer.child.kill().unwrap();
    let status = writer.child.wait().unwrap();
    assert!(!status.success());
    #[cfg(unix)]
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(9)
    );
    let head = show()["head"].clone();
    assert_eq!(head["sequence"], initial + 1);
    assert_eq!(head["epoch"], 1);
    let ciphertext = std::fs::read(&env.database).unwrap();
    assert!(!ciphertext.windows(FIRST.len()).any(|w| w == FIRST));
    let source = Database::open_read_only_encrypted(&env.database, &key).unwrap();
    let lineage = source.lineage().unwrap();
    let sequence = source.read_snapshot().unwrap().sequence();
    assert_eq!(source.revision(1).unwrap(), Some(sequence));
    assert_eq!(sequence, initial + 1);
    drop(source);
    let observed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis()
        .to_string();
    let sequence = sequence.to_string();
    let observation = [
        "--observed-sequence",
        &sequence,
        "--observed-unix-ms",
        &observed,
    ];
    std::fs::remove_file(&env.database).unwrap();

    let report = operator(&["failover", "report"], &env.target, &env.key, &observation);
    let report = &report["report"];
    assert_eq!(report["archived"], head);
    assert_eq!(report["loss"], json!({"kind": "known", "commits": 0}));
    let mut execute = observation.to_vec();
    execute.extend([
        "--ack-report-id",
        report["report_id"].as_str().unwrap(),
        "--expected-epoch",
        "1",
        "--expected-revision",
        report["revision"].as_str().unwrap(),
        "--old-replicas",
        "0",
    ]);
    let transfer = operator(&["failover", "execute"], &env.target, &env.key, &execute);
    assert_eq!(transfer["result"]["record"]["base"], head);
    let transferred = show();
    assert_eq!(transferred["phase"], "recovering");
    assert_eq!(transferred["epoch"], 2);
    assert_eq!(transferred["writer_present"], false);
    assert_eq!(transferred["base"], head);
    assert!(transferred["head"].is_null());
    #[cfg(target_os = "linux")]
    {
        let scratch = tempfile::tempdir().unwrap();
        let measured = operator(
            &["maintenance", "measure-image"],
            &env.target,
            &env.key,
            &[
                "--work-dir",
                scratch.path().to_str().unwrap(),
                "--scratch-bytes",
                "134217728",
                "--expected-epoch",
                "2",
                "--expected-revision",
                transferred["revision"].as_str().unwrap(),
                "--encryption-key-file",
                key_file.to_str().unwrap(),
            ],
        );
        assert_eq!(measured["source"], "base");
        assert_eq!(measured["qualified"], false);
        assert_eq!(measured["sequence"], initial + 1);
        assert_eq!(measured["manifest_sha256"], head["manifest_sha256"]);
        assert_eq!(measured["index_sha256"], head["index_sha256"]);
        assert!(measured["segment_bytes"].as_u64().unwrap() > 0);
        assert_eq!(measured["restored_bytes"], ciphertext.len() as u64);
        assert_eq!(measured["spool_bytes"], measured["restored_bytes"]);
        let phases = measured["resource_samples"].as_array().unwrap();
        assert_eq!(phases.len(), 6);
        assert_eq!(phases[1]["phase"], "fetched");
        assert_eq!(phases[2]["phase"], "replayed");
        assert!(phases[2]["elapsed_us"].as_u64().unwrap() > 0);
        assert_eq!(measured["samples"][2]["files"], 3);
        for (i, count) in [2, 3, 4].into_iter().enumerate() {
            assert_eq!(measured["samples"][i]["scratch_used_inodes"], count);
            assert_eq!(phases[i + 3]["phase"], measured["samples"][i]["phase"]);
            assert!(phases[i + 3]["rss_bytes"].as_u64().unwrap() > 0);
        }
        let retained = &measured["samples"][2];
        let used = retained["scratch_used_bytes"].as_u64().unwrap();
        assert!(used >= retained["allocated_bytes"].as_u64().unwrap());
        assert!(used <= measured["scratch_limit_bytes"].as_u64().unwrap());
        assert_eq!(std::fs::read_dir(scratch.path()).unwrap().count(), 0);
        assert_eq!(show(), transferred);
    }
    let wrong_file = env.directory.path().join("wrong.key");
    bytes[0] ^= 1;
    std::fs::write(&wrong_file, bytes).unwrap();
    let rejected = tempfile::tempdir().unwrap();
    let rejected_db = rejected.path().join("writer.vlite");
    assert_wrong_key_refusal(start(&rejected_db, &wrong_file, false));
    assert_eq!(show(), transferred);
    assert!(!rejected_db.try_exists().unwrap());
    // A new volume carries neither the original file nor its .cloud-backup state.
    let replacement = tempfile::tempdir().unwrap();
    let database = replacement.path().join("writer.vlite");
    let mut successor = Server::spawn(start(&database, &key_file, false));
    assert!(std::fs::read(&database).unwrap() == ciphertext);
    assert!(!env.database.try_exists().unwrap());
    let restored = show();
    assert_eq!(restored["base"], head);
    assert_eq!(restored["head"]["epoch"], 2);
    assert_eq!(restored["head"]["sequence"], initial + 1);
    let read = client()
        .get(format!("{}/v1/vectors/1", successor.url))
        .send()
        .unwrap();
    assert_eq!(read.status(), 200);
    assert_eq!(read.headers()["x-vlite-epoch"], "2");
    acknowledged(&successor.url, 2, SECOND, 2);
    successor.child.kill().unwrap();
    assert!(!successor.child.wait().unwrap().success());
    let head = show()["head"].clone();
    assert_eq!(head["sequence"], initial + 2);
    let recovered = Database::open_read_only_encrypted(&database, &key).unwrap();
    assert_eq!(recovered.lineage(), Some(lineage));
    assert_eq!(recovered.read_snapshot().unwrap().sequence(), initial + 2);
    for (id, payload) in [(1, FIRST), (2, SECOND)] {
        assert_eq!(recovered.get(id).unwrap().unwrap().payload, payload);
    }
    drop(recovered);
    let ciphertext = std::fs::read(&database).unwrap();
    replacement.close().unwrap();

    // No stopped-source observation is supplied on the second transfer.
    // Synchronous publication must not turn this into a claimed zero-loss RPO.
    let blind = operator(&["failover", "report"], &env.target, &env.key, &[]);
    let report = &blind["report"];
    assert_eq!(report["archived"], head);
    assert_eq!(report["loss"], json!({"kind":"unknown"}));
    let transfer = operator(
        &["failover", "execute"],
        &env.target,
        &env.key,
        &[
            "--ack-report-id",
            report["report_id"].as_str().unwrap(),
            "--expected-epoch",
            "2",
            "--expected-revision",
            report["revision"].as_str().unwrap(),
            "--old-replicas",
            "0",
        ],
    );
    assert_eq!(transfer["result"]["record"]["base"], head);
    let third = tempfile::tempdir().unwrap();
    let database = third.path().join("writer.vlite");
    let writer = Server::spawn(start(&database, &key_file, false));
    assert!(std::fs::read(&database).unwrap() == ciphertext);
    assert_eq!(show()["head"]["epoch"], 3);
    for id in [1, 2] {
        let read = client()
            .get(format!("{}/v1/vectors/{id}", writer.url))
            .send()
            .unwrap();
        assert_eq!(read.status(), 200);
        assert_eq!(read.headers()["x-vlite-epoch"], "3");
    }
}
