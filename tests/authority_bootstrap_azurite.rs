//! DD-009 S7 bootstrap on Azurite (fault-barrier builds only): `authority
//! prepare-transfer` from one `authority show` moves a published seed's E=1
//! authority to E=2, and a disposable-v1 writer then restores that seed and
//! claims E=2 (S7 R02's bootstrap, proved once here). Its first head at E=2
//! is accounted for through its attempt's work port (slice C2d). Slice C2d's
//! LR6b runs on the same bootstrap: two real disposable starts at one image
//! volume's capacity boundary reserve its restore space exactly once. Local
//! emulator evidence, not ACA or production qualification.
#![cfg(all(feature = "server", feature = "ha-fault-barriers"))]

use base64::Engine as _;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ACCOUNT: &str = "devstoreaccount1";
// Published emulator development key, not a production credential.
const DEVELOPMENT_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";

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

/// This test's two fresh containers, deleted when it ends.
struct Containers {
    endpoint: String,
    key: Vec<u8>,
    names: [String; 2],
}

impl Containers {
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

/// One test's archive and files: two fresh containers, reached by the
/// processes at `endpoint` (Azurite itself or a proxy in front of it), the
/// target, key and policy files, and the writer image root.
struct Fixture {
    /// Kept for its drop, which deletes the containers.
    _containers: Containers,
    directory: tempfile::TempDir,
    target: PathBuf,
    key: PathBuf,
    policy: PathBuf,
    root: PathBuf,
}

impl Fixture {
    fn new(tag: &str, endpoint: Option<&str>) -> Self {
        let azurite = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
        let key_text =
            std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let containers = Containers {
            endpoint: azurite.trim_end_matches('/').into(),
            key: base64::engine::general_purpose::STANDARD
                .decode(key_text.trim())
                .unwrap(),
            names: [
                format!("vlite-{tag}-{unique:x}-data"),
                format!("vlite-{tag}-{unique:x}-coord"),
            ],
        };
        for name in &containers.names {
            assert_eq!(containers.request(reqwest::Method::PUT, name), 201);
        }
        let directory = tempfile::tempdir().unwrap();
        let target_value = json!({
            "account":ACCOUNT,"container":containers.names[0],
            "coordination_container":containers.names[1],"prefix":format!("e2e/{tag}/"),
            "endpoint":endpoint.unwrap_or(&containers.endpoint),"auth":"emulator_shared_key"
        });
        let target = directory.path().join("target.json");
        let key = directory.path().join("emulator.key");
        let policy = directory.path().join("policy.json");
        let root = directory.path().join("writer-images");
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
        Self {
            _containers: containers,
            directory,
            target,
            key,
            policy,
            root,
        }
    }

    /// `authority seed-publish` of a fresh seed at E=1: its head.
    fn seed(&self) -> Value {
        let staging = self.directory.path().join("staging");
        std::fs::create_dir(&staging).unwrap();
        let printed = operator(
            "seed-publish",
            &self.target,
            &self.key,
            &[
                "--installation-id",
                "0123456789abcdef",
                "--scope-id",
                "boot",
                "--archive-policy-file",
                self.policy.to_str().unwrap(),
                "--staging-dir",
                staging.to_str().unwrap(),
                "--seed-id",
                "0123456789abcdef0123456789abcdef",
                "--dimensions",
                "3",
            ],
        );
        let seed = printed["head"].clone();
        assert_eq!(seed["epoch"], 1);
        seed
    }

    /// One `show`, then `prepare-transfer` from exactly its expectation:
    /// the expectation's arguments and the printed transfer, E=2 recovering
    /// from `seed`.
    fn transfer(&self, seed: &Value) -> (Vec<String>, Value) {
        let shown = operator("show", &self.target, &self.key, &[]);
        assert_eq!(shown["epoch"], 1);
        assert_eq!(shown["phase"], "serving");
        assert_eq!(shown["head"], *seed);
        let etag = shown["etag"].as_str().expect("show prints the ETag");
        let expected: Vec<String> = [
            "--expected-epoch",
            "1",
            "--expected-revision",
            shown["revision"].as_str().unwrap(),
            "--expected-etag",
            etag,
        ]
        .map(str::to_owned)
        .into();
        let arguments: Vec<&str> = expected.iter().map(String::as_str).collect();
        let output = authority("prepare-transfer", &self.target, &self.key, &arguments);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "one JSON line: {stdout}");
        let transfer: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(transfer["cas"], transfer["readback"]);
        let record = &transfer["readback"]["record"];
        assert_eq!(record["epoch"], 2);
        assert_eq!(record["phase"], "recovering");
        assert_eq!(record["base"], *seed);
        assert_eq!(record["head"], Value::Null);
        assert_eq!(record["writer_id"], Value::Null);
        assert_eq!(record["writer_profile"], "disposable-v1");
        (expected, transfer)
    }

    /// Decision 24(d), slice C: the measured capacity profile a disposable
    /// start of this exact binary needs at the root, with `budget_bytes`. It
    /// is built as the S8 driver builds it: from the binary's own read-only
    /// `writer-image-probe` manifest (C2a), whose platform is what the
    /// start's `check_platform` observes. The other numbers are fixture
    /// numbers, far above a seed's restore; the restore envelope's constant
    /// peak is 256 MiB.
    fn capacity_file(&self, budget_bytes: u64) -> PathBuf {
        let probe = command()
            .args(["writer-image-probe", "--writer-image-root"])
            .arg(&self.root)
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "{}",
            String::from_utf8_lossy(&probe.stderr)
        );
        let manifest: Value = serde_json::from_slice(&probe.stdout).unwrap();
        assert_eq!(manifest["schema"], "vlite.writer-image-measurement/1");
        assert!(!self.root.exists(), "the probe creates nothing");
        let file = self.directory.path().join("capacity.json");
        std::fs::write(
            &file,
            json!({
                "schema": "vlite.writer-image-capacity/1",
                "writer_profile": "disposable-v1",
                "measurement_profile_id": "bootstrap-azurite.1",
                "measurement_sha256": "c".repeat(64),
                "platform": manifest["platform"],
                "budget_bytes": budget_bytes, "overhead_bytes": 1u64 << 20, "free_reserve_bytes": 0,
                "restore_envelope": {
                    "max_database_bytes": 64u64 << 20, "max_bundle_bytes": 64u64 << 20,
                    "max_replay_segment_bytes": 64u64 << 20, "max_restored_bytes": 128u64 << 20,
                    "additional_peak_bytes": 256u64 << 20, "additional_peak_inodes": 64
                }
            })
            .to_string(),
        )
        .unwrap();
        file
    }

    /// A disposable-v1 writer start on this fixture's root with `capacity`.
    /// Its archive runtime reads the emulator key from the same explicit
    /// file, so its first baseline reaches Azurite.
    fn writer(&self, capacity: &Path) -> Command {
        let mut command = command();
        command
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &self.key)
            .args(["--writer-profile", "disposable-v1", "--writer-image-root"])
            .arg(&self.root)
            .arg("--writer-image-capacity-file")
            .arg(capacity)
            .args([
                "--serve-mode",
                "writer",
                "--insecure-local",
                "--bind",
                "127.0.0.1:0",
                "--authority-target-file",
            ])
            .arg(&self.target)
            .arg("--authority-shared-key-file")
            .arg(&self.key)
            .arg("--archive-policy-file")
            .arg(&self.policy);
        command
    }

    /// Waits up to 60 s for the claimed writer's first head at E=2 (its
    /// first baseline, published by its post-bind worker); the record as
    /// `show` prints it.
    fn first_head(&self) -> Value {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let shown = operator("show", &self.target, &self.key, &[]);
            if shown["phase"] == "serving" && shown["head"]["epoch"] == 2 {
                return shown;
            }
            assert!(Instant::now() < deadline, "no first head at E=2: {shown}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Slice C2d: the entries of the attempt work journal at `dir`, in order, by
/// kind, with a settled spool's outcome and an upload settlement's head
/// (`spool_settled:materialized`, `uploads_settled:advanced`). Read from its
/// first segment's lines, `<json>\t<sha256>`.
fn journal_kinds(dir: &Path) -> Vec<String> {
    let segment = std::fs::read_to_string(dir.join("journal-00000000000000000001.log")).unwrap();
    segment
        .lines()
        .map(|line| {
            let (json, _) = line.rsplit_once('\t').expect("a checksummed line");
            let line: Value = serde_json::from_str(json).unwrap();
            let entry = &line["entry"];
            let kind = entry["kind"].as_str().unwrap();
            match (&entry["outcome"]["kind"], &entry["head"]["kind"]) {
                (Value::String(outcome), _) => format!("{kind}:{outcome}"),
                (_, Value::String(head)) => format!("{kind}:{head}"),
                _ => kind.to_owned(),
            }
        })
        .collect()
}

/// A TCP proxy in front of Azurite. Once armed, it holds the response to
/// every request for a set's payload object (`GET …/objects/…`), which a
/// disposable start sends only after its restore reservation and its
/// allocation. The request itself reaches Azurite at once, so the upstream
/// connection is never idle and closed under a held request, which the
/// client would retry. Everything else passes as it arrives.
struct Proxy {
    endpoint: String,
    gate: Arc<(Mutex<Gate>, Condvar)>,
}

#[derive(Default)]
struct Gate {
    armed: bool,
    held: usize,
}

impl Proxy {
    fn start(azurite: &str) -> Self {
        let rest = azurite
            .strip_prefix("http://")
            .expect("an http:// Azurite endpoint");
        let (upstream, path) = rest.split_once('/').unwrap_or((rest, ""));
        let upstream = upstream.to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint = format!(
            "http://{}/{}",
            listener.local_addr().unwrap(),
            path.trim_end_matches('/')
        );
        let gate = Arc::new((Mutex::new(Gate::default()), Condvar::new()));
        let shared = gate.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let (Ok(client), Ok(server)) = (client, TcpStream::connect(&upstream)) else {
                    continue;
                };
                let (back, reply) = (client.try_clone().unwrap(), server.try_clone().unwrap());
                let payload = Arc::new(AtomicBool::new(false));
                let (gate, answering) = (shared.clone(), payload.clone());
                std::thread::spawn(move || answer(reply, back, &answering, &gate));
                std::thread::spawn(move || forward(client, server, &payload));
            }
        });
        Self { endpoint, gate }
    }

    fn arm(&self) {
        self.gate.0.lock().unwrap().armed = true;
    }

    /// Waits up to `timeout` for a held payload response.
    fn held(&self, timeout: Duration) -> bool {
        let (lock, condvar) = &*self.gate;
        let (state, _) = condvar
            .wait_timeout_while(lock.lock().unwrap(), timeout, |state| state.held == 0)
            .unwrap();
        state.held > 0
    }

    fn held_count(&self) -> usize {
        self.gate.0.lock().unwrap().held
    }

    /// Lets every held and later response through.
    fn release(&self) {
        let (lock, condvar) = &*self.gate;
        lock.lock().unwrap().armed = false;
        condvar.notify_all();
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.release();
    }
}

/// Copies one connection's requests to Azurite as they arrive, marking the
/// connection when one is for a payload object. HTTP/1.1 without pipelining:
/// the next response on the connection is that request's.
fn forward(mut client: TcpStream, mut server: TcpStream, payload: &AtomicBool) {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = match client.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if payload_request(&buffer[..read]) {
            payload.store(true, Ordering::SeqCst);
        }
        if server.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
    let _ = server.shutdown(Shutdown::Write);
}

/// Copies one connection's responses back, holding a payload request's
/// response while the gate is armed. Whatever Azurite does meanwhile, the
/// client sees it only after that response.
fn answer(
    mut server: TcpStream,
    mut client: TcpStream,
    payload: &AtomicBool,
    gate: &(Mutex<Gate>, Condvar),
) {
    let mut buffer = vec![0; 64 * 1024];
    loop {
        let read = match server.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        if payload.swap(false, Ordering::SeqCst) {
            let (lock, condvar) = gate;
            let mut state = lock.lock().unwrap();
            if state.armed {
                state.held += 1;
                condvar.notify_all();
                drop(condvar.wait_while(state, |state| state.armed).unwrap());
            }
        }
        if client.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
    let _ = client.shutdown(Shutdown::Both);
}

/// Whether `chunk` holds the request line of a `GET` of a set's payload
/// object.
fn payload_request(chunk: &[u8]) -> bool {
    chunk.split(|&byte| byte == b'\n').any(|line| {
        line.starts_with(b"GET ") && line.windows(9).any(|window| window == b"/objects/")
    })
}

/// The server binary without any environment variable it reads.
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
        "VLITE_WRITER_PROFILE",
    ] {
        command.env_remove(name);
    }
    command
}

/// `vlite-server authority <verb>` against the target.
fn authority(verb: &str, target: &Path, key: &Path, extra: &[&str]) -> Output {
    command()
        .args(["authority", verb, "--target-file"])
        .arg(target)
        .arg("--shared-key-file")
        .arg(key)
        .args(extra)
        .output()
        .unwrap()
}

/// A successful `authority <verb>`'s JSON.
fn operator(verb: &str, target: &Path, key: &Path, extra: &[&str]) -> Value {
    let output = authority(verb, target, key, extra);
    assert!(
        output.status.success(),
        "{verb}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// A child process killed and reaped when dropped.
struct Writer(Child);

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Every `a-<nonce>` attempt directory under `<root>/<fp>/e-<epoch>/`.
fn attempts(root: &Path, epoch: u64) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return found;
    };
    for entry in entries {
        let dir = entry.unwrap().path().join(format!("e-{epoch:020}"));
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                if path.is_dir() && name.starts_with("a-") {
                    found.push(path);
                }
            }
        }
    }
    found
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// Every attempt intent under `<root>/<fp>/e-<epoch>/intents/`.
fn intents(root: &Path, epoch: u64) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return found;
    };
    for entry in entries {
        let dir = entry
            .unwrap()
            .path()
            .join(format!("e-{epoch:020}"))
            .join("intents");
        if let Ok(entries) = std::fs::read_dir(&dir) {
            found.extend(entries.map(|entry| entry.unwrap().path()));
        }
    }
    found
}

/// Spawns a writer start; the receiver gets its first stdout line.
fn spawn_writer(mut command: Command) -> (Writer, mpsc::Receiver<String>) {
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    (Writer(child), receiver)
}

/// Waits for a started writer's `LISTENING` line.
fn wait_listening(receiver: &mpsc::Receiver<String>) {
    let line = receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the disposable writer's startup timed out");
    assert!(
        line.starts_with("LISTENING "),
        "writer startup failed: {line}"
    );
}

/// Waits up to `timeout` for a start that must stop, then its output.
fn stopped(mut child: Child, timeout: Duration) -> Output {
    let deadline = Instant::now() + timeout;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the start did not stop within {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn prepare_transfer_from_one_show_bootstraps_a_disposable_writer_at_e2() {
    let fixture = Fixture::new("boot", None);
    let (target, key, root) = (&fixture.target, &fixture.key, &fixture.root);
    let seed = fixture.seed();

    // One `show` gives the whole expectation.
    let (expected, transfer) = fixture.transfer(&seed);
    let expected: Vec<&str> = expected.iter().map(String::as_str).collect();
    let record = &transfer["readback"]["record"];
    let transferred = operator("show", target, key, &[]);
    assert_eq!(transferred["epoch"], 2);
    assert_eq!(transferred["phase"], "recovering");
    assert_eq!(transferred["writer_present"], false);
    assert_eq!(transferred["base"], seed);
    assert_eq!(transferred["revision"], record["revision"]);
    assert_eq!(transferred["etag"], transfer["readback"]["etag"]);

    // The same expectation again is stale: refused, nothing written.
    let stale = authority("prepare-transfer", target, key, &expected);
    assert_eq!(stale.status.code(), Some(1), "{stale:?}");
    assert!(stale.stdout.is_empty(), "{stale:?}");
    let stderr = String::from_utf8(stale.stderr).unwrap();
    let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    let error = line["error"].as_str().unwrap();
    assert!(error.starts_with("authority_mismatch: "), "{error}");
    assert_eq!(operator("show", target, key, &[]), transferred);

    // A disposable-v1 writer at E=2 restores the seed and claims once. Its
    // capacity file is this exact binary's on the root's filesystem (slice
    // C, decision 24(d)).
    let capacity = fixture.capacity_file(1 << 30);
    let (writer, listening) = spawn_writer(fixture.writer(&capacity));
    wait_listening(&listening);
    let claimed = operator("show", target, key, &[]);
    assert_eq!(claimed["epoch"], 2);
    assert_eq!(claimed["writer_present"], true);
    assert_eq!(claimed["base"], seed);
    // `recovering` until its first head, which moves it to `serving` at E=2.
    match claimed["phase"].as_str() {
        Some("recovering") => assert_eq!(claimed["head"], Value::Null),
        Some("serving") => assert_eq!(claimed["head"]["epoch"], 2),
        phase => panic!("unexpected phase {phase:?}"),
    }
    let found = attempts(root, 2);
    assert_eq!(found.len(), 1, "{found:?}");
    let image = read_json(&found[0].join("image.json"));
    assert_eq!(image["stage"], "claimed");
    let receipt = read_json(&found[0].join("receipt.json"));
    assert_eq!(receipt["claim_epoch"], 2);
    // The attempt started from exactly the record the transfer wrote.
    let attempt = &receipt["attempt"];
    assert_eq!(attempt["epoch"], 2);
    assert_eq!(attempt["revision"], record["revision"]);
    assert_eq!(attempt["etag"], transfer["readback"]["etag"]);
    for field in ["set_id", "epoch", "sequence", "manifest_sha256"] {
        assert_eq!(attempt["base"][field], seed[field], "{field}");
    }
    assert!(!found[0].join("quarantine.json").exists());

    // Slice C2d: the binary installed the attempt's work port on its archive
    // runtime, so the first baseline's work is the attempt's. Its spool was
    // charged on the image volume's ledger and released, and the attempt's
    // journal holds the spool and the upload step, settled with the head
    // advanced.
    let served = fixture.first_head();
    assert_eq!(served["base"], seed);
    let ledger = read_json(&root.join("capacity-v1").join("ledger.json"));
    assert_eq!(ledger["reservations"], json!([]), "{ledger}");
    assert_eq!(
        journal_kinds(&found[0].join("work")),
        [
            "spool_reserved",
            "spool_settled:materialized",
            "uploads_registered",
            "uploads_settled:advanced"
        ]
    );
    drop(writer);
}

/// Slice C2d LR6b: two real disposable starts share one image root and one
/// capacity file whose budget holds the overhead and one restore peak, not
/// two. A proxy in front of Azurite holds the first start's payload download,
/// which it sends only after its restore reservation and its allocation, so
/// the second start meets that reservation at the boundary: it refuses 507
/// `writer_image_space_insufficient` before any intent, attempt directory,
/// download or ledger charge. Released, the first restores, releases its
/// whole reservation, claims E=2 and listens.
#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn two_starts_at_the_capacity_boundary_reserve_the_restore_once() {
    let azurite = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
    let proxy = Proxy::start(&azurite);
    let fixture = Fixture::new("lr6b", Some(&proxy.endpoint));
    let seed = fixture.seed();
    let (_, transfer) = fixture.transfer(&seed);
    // The restore envelope's constant peak is 256 MiB, the overhead 1 MiB:
    // one reservation fits in 385 MiB, and a second never does.
    let capacity = fixture.capacity_file((1 << 20) + (384 << 20));
    let ledger = fixture.root.join("capacity-v1").join("ledger.json");

    proxy.arm();
    let (first, listening) = spawn_writer(fixture.writer(&capacity));
    assert!(
        proxy.held(Duration::from_secs(60)),
        "the first start never requested its payload"
    );
    // Held in its download: reserved and allocated, nothing more.
    let found = attempts(&fixture.root, 2);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(intents(&fixture.root, 2).len(), 1);
    let name = found[0].file_name().unwrap().to_str().unwrap();
    let nonce = name.strip_prefix("a-").unwrap();
    let charged = read_json(&ledger);
    let reservations = charged["reservations"].as_array().unwrap();
    assert_eq!(reservations.len(), 1, "{charged}");
    assert_eq!(reservations[0]["owner"], nonce);
    assert_eq!(reservations[0]["work"], "restore");
    assert_eq!(reservations[0]["peak_bytes"], 256u64 << 20);

    // The second start meets that reservation.
    let second = fixture
        .writer(&capacity)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = stopped(second, Duration::from_secs(60));
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    let line: Value = serde_json::from_str(stderr.lines().last().unwrap())
        .unwrap_or_else(|_| panic!("no JSON error: {stderr}"));
    let error = line["error"].as_str().unwrap();
    assert!(
        error.starts_with("writer_image_space_insufficient: "),
        "{error}"
    );
    assert_eq!(attempts(&fixture.root, 2), found);
    assert_eq!(intents(&fixture.root, 2).len(), 1);
    assert_eq!(read_json(&ledger), charged);
    assert_eq!(proxy.held_count(), 1, "the second start downloaded nothing");

    // Released, the first restores, releases its reservation and claims;
    // its first baseline's spool is charged and released in turn.
    proxy.release();
    wait_listening(&listening);
    let claimed = operator("show", &fixture.target, &fixture.key, &[]);
    assert_eq!(claimed["epoch"], 2);
    assert_eq!(claimed["writer_present"], true);
    let receipt = read_json(&found[0].join("receipt.json"));
    assert_eq!(receipt["claim_epoch"], 2);
    assert_eq!(receipt["attempt"]["etag"], transfer["readback"]["etag"]);
    fixture.first_head();
    let released = read_json(&ledger);
    assert_eq!(released["reservations"], json!([]), "{released}");
    assert!(!found[0].join("quarantine.json").exists());
    drop(first);
}
