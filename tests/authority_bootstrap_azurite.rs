//! DD-009 S7 bootstrap on Azurite (fault-barrier builds only): `authority
//! prepare-transfer` from one `authority show` moves a published seed's E=1
//! authority to E=2, and a disposable-v1 writer then restores that seed and
//! claims E=2 (S7 R02's bootstrap, proved once here). Local emulator
//! evidence, not ACA or production qualification.
#![cfg(all(feature = "server", feature = "ha-fault-barriers"))]

use base64::Engine as _;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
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

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn prepare_transfer_from_one_show_bootstraps_a_disposable_writer_at_e2() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT").expect("Azurite endpoint");
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| DEVELOPMENT_KEY.into());
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let containers = Containers {
        endpoint: endpoint.trim_end_matches('/').into(),
        key: base64::engine::general_purpose::STANDARD
            .decode(key_text.trim())
            .unwrap(),
        names: [
            format!("vlite-boot-{unique:x}-data"),
            format!("vlite-boot-{unique:x}-coord"),
        ],
    };
    for name in &containers.names {
        assert_eq!(containers.request(reqwest::Method::PUT, name), 201);
    }
    let directory = tempfile::tempdir().unwrap();
    let target_value = json!({
        "account":ACCOUNT,"container":containers.names[0],
        "coordination_container":containers.names[1],"prefix":"e2e/boot/",
        "endpoint":containers.endpoint,"auth":"emulator_shared_key"
    });
    let target = directory.path().join("target.json");
    let key = directory.path().join("emulator.key");
    let policy = directory.path().join("policy.json");
    let staging = directory.path().join("staging");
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
    std::fs::create_dir(&staging).unwrap();
    let printed = operator(
        "seed-publish",
        &target,
        &key,
        &[
            "--installation-id",
            "0123456789abcdef",
            "--scope-id",
            "boot",
            "--archive-policy-file",
            policy.to_str().unwrap(),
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

    // One `show` gives the whole expectation.
    let shown = operator("show", &target, &key, &[]);
    assert_eq!(shown["epoch"], 1);
    assert_eq!(shown["phase"], "serving");
    assert_eq!(shown["head"], seed);
    let etag = shown["etag"].as_str().expect("show prints the ETag");
    let expected = [
        "--expected-epoch",
        "1",
        "--expected-revision",
        shown["revision"].as_str().unwrap(),
        "--expected-etag",
        etag,
    ];
    let output = authority("prepare-transfer", &target, &key, &expected);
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
    assert_eq!(record["base"], seed);
    assert_eq!(record["head"], Value::Null);
    assert_eq!(record["writer_id"], Value::Null);
    assert_eq!(record["writer_profile"], "disposable-v1");
    let transferred = operator("show", &target, &key, &[]);
    assert_eq!(transferred["epoch"], 2);
    assert_eq!(transferred["phase"], "recovering");
    assert_eq!(transferred["writer_present"], false);
    assert_eq!(transferred["base"], seed);
    assert_eq!(transferred["revision"], record["revision"]);
    assert_eq!(transferred["etag"], transfer["readback"]["etag"]);

    // The same expectation again is stale: refused, nothing written.
    let stale = authority("prepare-transfer", &target, &key, &expected);
    assert_eq!(stale.status.code(), Some(1), "{stale:?}");
    assert!(stale.stdout.is_empty(), "{stale:?}");
    let stderr = String::from_utf8(stale.stderr).unwrap();
    let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    let error = line["error"].as_str().unwrap();
    assert!(error.starts_with("authority_mismatch: "), "{error}");
    assert_eq!(operator("show", &target, &key, &[]), transferred);

    // A disposable-v1 writer at E=2 restores the seed and claims once.
    let mut child = command()
        .args(["--writer-profile", "disposable-v1", "--writer-image-root"])
        .arg(&root)
        .args([
            "--serve-mode",
            "writer",
            "--insecure-local",
            "--bind",
            "127.0.0.1:0",
            "--authority-target-file",
        ])
        .arg(&target)
        .arg("--authority-shared-key-file")
        .arg(&key)
        .arg("--archive-policy-file")
        .arg(&policy)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let writer = Writer(child);
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = sender.send(line);
    });
    let line = receiver
        .recv_timeout(Duration::from_secs(60))
        .expect("the disposable writer's startup timed out");
    assert!(
        line.starts_with("LISTENING "),
        "writer startup failed: {line}"
    );
    let claimed = operator("show", &target, &key, &[]);
    assert_eq!(claimed["epoch"], 2);
    assert_eq!(claimed["writer_present"], true);
    assert_eq!(claimed["base"], seed);
    // `recovering` until its first head, which moves it to `serving` at E=2.
    match claimed["phase"].as_str() {
        Some("recovering") => assert_eq!(claimed["head"], Value::Null),
        Some("serving") => assert_eq!(claimed["head"]["epoch"], 2),
        phase => panic!("unexpected phase {phase:?}"),
    }
    let found = attempts(&root, 2);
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
    drop(writer);
}
