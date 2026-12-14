#![cfg(feature = "server")]

use std::{path::Path, process::Command};

fn refused(served: &Path, config: &Path, options: &[&str], message: &str) {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(served)
        .arg("--reader-apply-file")
        .arg(config)
        .args(["--insecure-local", "--bind", "127.0.0.1:0"])
        .args(options)
        .env_remove("VLITE_SERVE_MODE")
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env_remove("VLITE_READ_ONLY_TOKEN")
        .env_remove("VLITE_READ_ONLY_TOKEN_FILE")
        .env_remove("VLITE_ENCRYPTION_KEY")
        .env_remove("VLITE_ENCRYPTION_KEY_HEX")
        .env_remove("VLITE_ADMIN_DIR")
        .env_remove("VLITE_PROVIDERS_FILE")
        .env_remove("VLITE_MEMORY_BINDINGS_FILE")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(message), "{stderr}");
    assert!(!served.exists());
}

#[test]
fn reader_apply_requires_reader_mode() {
    let dir = tempfile::tempdir().unwrap();
    refused(
        &dir.path().join("database"),
        &dir.path().join("missing.json"),
        &[],
        "--reader-apply-file needs --serve-mode reader",
    );
}

#[test]
fn reader_apply_refuses_invalid_configuration_before_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("reader.json");
    std::fs::write(
        &config,
        br#"{"target_file":"must-not-be-opened","secret":"never-echo"}"#,
    )
    .unwrap();
    refused(
        &dir.path().join("database"),
        &config,
        &["--serve-mode", "reader"],
        "reader_apply_invalid:",
    );
}

#[test]
fn reader_apply_refuses_wrong_served_path_before_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("reader.json");
    std::fs::write(
        &config,
        serde_json::json!({
            "target_file":"must-not-be-opened", "follower_dir":dir.path(),
            "capacity_bytes":1073741824u64, "staleness_bound_ms":30000, "poll_interval_ms":1000
        })
        .to_string(),
    )
    .unwrap();
    refused(
        &dir.path().join("database"),
        &config,
        &["--serve-mode", "reader"],
        "reader_apply_invalid: served path must be slot A",
    );
}

struct StrictFixture {
    dir: tempfile::TempDir,
    config: serde_json::Value,
}

impl StrictFixture {
    fn new() -> Self {
        use sha2::{Digest, Sha256};

        let dir = tempfile::tempdir().unwrap();
        let target = serde_json::json!({
            "account": "devstoreaccount1",
            "container": "backups",
            "prefix": "strict-cli/",
            "endpoint": "http://127.0.0.1:9/devstoreaccount1",
            "auth": "emulator_shared_key"
        })
        .to_string();
        let target_file = dir.path().join("target.json");
        std::fs::write(&target_file, &target).unwrap();
        let follower = dir.path().join("follower");
        for slot in ["reader-a", "reader-b"] {
            let slot_dir = follower.join(slot);
            std::fs::create_dir_all(&slot_dir).unwrap();
            std::fs::write(slot_dir.join("database.vlite"), slot.as_bytes()).unwrap();
        }
        let set = "20260101T000000Z-0123456789abcdef";
        let manifest = "a".repeat(64);
        let config = serde_json::json!({
            "target_file": target_file,
            "shared_key_file": dir.path().join("missing-key"),
            "follower_dir": follower,
            "capacity_bytes": 1073741824u64,
            "staleness_bound_ms": 30000,
            "poll_interval_ms": 1000,
            "enrollment_target": {
                "schema": "vlite.reader-enrollment/2",
                "archive_target_sha256": format!("{:x}", Sha256::digest(target.as_bytes())),
                "authority_prefix": "strict-cli/",
                "installation_id": "installation",
                "scope_id": "scope",
                "lineage": "0123456789abcdef",
                "epoch": 2,
                "writer_id": "1".repeat(32),
                "claim_revision": "2".repeat(32),
                "startup_attempt_nonce": "3".repeat(32),
                "receipt_sha256": "4".repeat(64),
                "receipt_etag": "\"claim-etag\"",
                "first_head_sha256": "7".repeat(64),
                "first_head_etag": "\"first-head-etag\"",
                "source_revision": "5".repeat(32),
                "source_etag": "\"publication-etag\"",
                "baseline_set_id": set,
                "baseline_manifest_sha256": manifest,
                "selected_head": {
                    "epoch": 2,
                    "set_id": set,
                    "manifest_sha256": manifest,
                    "index_sha256": null,
                    "sequence": 0,
                    "chain_sha256": "6".repeat(64)
                },
                "memory_binding_generation": 0
            }
        });
        Self { dir, config }
    }

    fn run(&self, options: &[&str]) -> std::process::Output {
        self.run_with_env(options, &[], "127.0.0.1:0")
    }

    fn run_with_env(
        &self,
        options: &[&str],
        env: &[(&str, &Path)],
        bind: &str,
    ) -> std::process::Output {
        let config = self.dir.path().join("reader.json");
        std::fs::write(&config, self.config.to_string()).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .arg(
                self.dir
                    .path()
                    .join("follower")
                    .join("reader-a")
                    .join("database.vlite"),
            )
            .arg("--reader-apply-file")
            .arg(config)
            .args(["--serve-mode", "reader", "--insecure-local", "--bind", bind])
            .args(options);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("VLITE_") {
                command.env_remove(name);
            }
        }
        command.envs(env.iter().copied());
        command.output().unwrap()
    }

    fn assert_failure(&self, output: &std::process::Output, message: &str) {
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stderr}");
        assert!(stderr.contains(message), "expected {message:?}: {stderr}");
        assert!(!stderr.contains("strict-private-never-echo"), "{stderr}");
        assert!(
            !String::from_utf8_lossy(&output.stdout).contains("LISTENING"),
            "refused enrollment announced a listener"
        );
    }

    fn assert_refused(&self, output: &std::process::Output, message: &str) {
        self.assert_failure(output, message);
        for slot in ["reader-a", "reader-b"] {
            assert_eq!(
                std::fs::read(
                    self.dir
                        .path()
                        .join("follower")
                        .join(slot)
                        .join("database.vlite")
                )
                .unwrap(),
                slot.as_bytes(),
                "refused enrollment changed {slot}"
            );
        }
    }

    fn refused(&self, message: &str) {
        self.refused_with(&[], message);
    }

    fn refused_with(&self, options: &[&str], message: &str) {
        self.assert_refused(&self.run(options), message);
    }
}

#[test]
fn reader_apply_accepts_explicit_versioned_strict_config_before_enrollment() {
    let fixture = StrictFixture::new();
    // A missing explicit key stops enrollment locally, after config validation.
    fixture.refused("invalid_shared_key:");
}

#[test]
fn reader_apply_preserves_legacy_config_absence_behavior() {
    let mut fixture = StrictFixture::new();
    fixture
        .config
        .as_object_mut()
        .unwrap()
        .remove("enrollment_target");
    fixture.refused("invalid_shared_key:");
}

#[test]
fn reader_apply_strict_refuses_unknown_versions() {
    for schema in [
        "vlite.reader-enrollment/0",
        "vlite.reader-enrollment/1",
        "strict-private-never-echo",
    ] {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"]["schema"] = schema.into();
        fixture.refused("reader_apply_invalid: unsupported strict enrollment target");
    }
}

#[test]
fn reader_apply_strict_refuses_malformed_objects() {
    for malformed in [
        serde_json::json!("strict-private-never-echo"),
        serde_json::json!([]),
        serde_json::json!({}),
        serde_json::json!(true),
    ] {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"] = malformed;
        fixture.refused("reader_apply_invalid: configuration fields are invalid");
    }
}

#[test]
fn reader_apply_strict_refuses_missing_required_fields() {
    let complete = StrictFixture::new().config["enrollment_target"].clone();
    for field in complete.as_object().unwrap().keys() {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        fixture.refused("reader_apply_invalid: configuration fields are invalid");
    }
    for field in [
        "epoch",
        "set_id",
        "manifest_sha256",
        "sequence",
        "chain_sha256",
    ] {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"]["selected_head"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        fixture.refused("reader_apply_invalid: configuration fields are invalid");
    }
}

#[test]
fn reader_apply_strict_refuses_unknown_fields_at_each_level() {
    for pointer in ["", "/enrollment_target", "/enrollment_target/selected_head"] {
        let mut fixture = StrictFixture::new();
        fixture.config.pointer_mut(pointer).unwrap()["strict-private-never-echo"] =
            serde_json::json!("strict-private-never-echo");
        fixture.refused("reader_apply_invalid: configuration fields are invalid");
    }
}

#[test]
fn reader_apply_strict_refuses_invalid_identity_before_enrollment() {
    for (field, value) in [
        ("epoch", serde_json::json!(0)),
        ("lineage", serde_json::json!("strict-private-never-echo")),
        ("writer_id", serde_json::json!("strict-private-never-echo")),
        (
            "claim_revision",
            serde_json::json!("strict-private-never-echo"),
        ),
        ("startup_attempt_nonce", serde_json::json!("0".repeat(64))),
        (
            "receipt_sha256",
            serde_json::json!("strict-private-never-echo"),
        ),
        ("source_etag", serde_json::json!("")),
        ("receipt_etag", serde_json::json!("")),
        ("first_head_etag", serde_json::json!("control\n")),
        ("first_head_sha256", serde_json::json!("A".repeat(64))),
        ("memory_binding_generation", serde_json::json!(1u64 << 53)),
    ] {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"][field] = value;
        fixture.refused("reader_apply_invalid: invalid strict enrollment target");
    }
}

#[test]
fn reader_apply_strict_refuses_incoherent_selected_head() {
    for (field, value) in [
        ("epoch", serde_json::json!(3)),
        (
            "set_id",
            serde_json::json!("20260101T000000Z-fedcba9876543210"),
        ),
        ("manifest_sha256", serde_json::json!("b".repeat(64))),
        (
            "index_sha256",
            serde_json::json!("strict-private-never-echo"),
        ),
        (
            "chain_sha256",
            serde_json::json!("strict-private-never-echo"),
        ),
    ] {
        let mut fixture = StrictFixture::new();
        fixture.config["enrollment_target"]["selected_head"][field] = value;
        fixture.refused("reader_apply_invalid: invalid strict enrollment target");
    }
}

#[test]
fn reader_apply_strict_binds_archive_target_bytes_and_authority_locator() {
    let mut fixture = StrictFixture::new();
    fixture.config["enrollment_target"]["archive_target_sha256"] =
        serde_json::json!("0".repeat(64));
    fixture.refused("reader_apply_invalid: invalid strict enrollment target");

    let mut fixture = StrictFixture::new();
    fixture.config["enrollment_target"]["authority_prefix"] =
        serde_json::json!("another-valid-prefix/");
    fixture.refused("reader_apply_invalid: invalid strict enrollment target");
}

#[test]
fn reader_apply_takes_the_database_key_into_enrollment() {
    let fixture = StrictFixture::new();
    let key = fixture.dir.path().join("database.key");
    std::fs::write(&key, [7u8; 32]).unwrap();
    let key = key.to_str().unwrap();
    // The key is accepted; enrollment then stops at the missing store key.
    fixture.refused_with(&["--encryption-key-file", key], "invalid_shared_key:");
    let hex = Path::new("0707070707070707070707070707070707070707070707070707070707070707");
    fixture.assert_refused(
        &fixture.run_with_env(
            &["--encryption-key-file", key],
            &[("VLITE_ENCRYPTION_KEY_HEX", hex)],
            "127.0.0.1:0",
        ),
        "select only one encryption key source",
    );
    fixture.assert_refused(&fixture.run(&["--encryption-key-file", "missing-key"]), "");
}

#[test]
fn reader_apply_strict_missing_authority_never_lists_or_touches_slots() {
    authority_refusal(StrictFixture::new(), None, "reader_apply_reseed_required:");
}

#[test]
fn reader_apply_legacy_config_on_marked_authority_refuses() {
    let mut fixture = StrictFixture::new();
    let target = fixture
        .config
        .as_object_mut()
        .unwrap()
        .remove("enrollment_target")
        .unwrap();
    let authority = serde_json::json!({
        "schema": "vlite.writer-authority/1",
        "installation_id": target["installation_id"],
        "scope_id": target["scope_id"],
        "lineage": target["lineage"],
        "writer_id": target["writer_id"],
        "epoch": target["epoch"],
        "revision": "8".repeat(32),
        "phase": "serving",
        "base": null,
        "head": target["selected_head"],
        "claimed_unix_ms": 1000,
        "writer_profile": "disposable-v1"
    });
    authority_refusal(fixture, Some(authority), "reader_enrollment_required:");
}

fn authority_refusal(fixture: StrictFixture, authority: Option<serde_json::Value>, message: &str) {
    linkage_refusal(fixture, authority, None, message, None);
}

#[derive(serde::Serialize, serde::Deserialize)]
struct ReceiptHead {
    epoch: u64,
    set_id: String,
    manifest_sha256: String,
    index_sha256: Option<String>,
    sequence: u64,
    chain_sha256: String,
}

#[derive(serde::Serialize)]
struct FirstHeadReceipt {
    schema: &'static str,
    epoch: u64,
    writer_id: String,
    attempt_nonce: String,
    claim_receipt_sha256: String,
    head: ReceiptHead,
    head_revision: String,
    head_etag: String,
    memory_binding_generation: u64,
}

#[test]
fn reader_apply_strict_v2_authenticates_real_claim_and_first_head_bytes() {
    for case in [
        "authentic",
        "missing-claim",
        "missing-first",
        "nonce",
        "chain",
        "sequence",
    ] {
        let fixture = StrictFixture::new();
        let target = &fixture.config["enrollment_target"];
        let authority = serde_json::json!({
            "schema": "vlite.writer-authority/1",
            "installation_id": target["installation_id"],
            "scope_id": target["scope_id"], "lineage": target["lineage"],
            "writer_id": target["writer_id"], "epoch": 2, "revision": "8".repeat(32),
            "phase":"serving", "base": {
                "epoch":1, "set_id":"20251231T000000Z-0123456789abcdef",
                "manifest_sha256":"a".repeat(64), "index_sha256":null,
                "sequence":0, "chain_sha256":"6".repeat(64)
            },
            "head":target["selected_head"], "claimed_unix_ms":1000,
            "writer_profile":"disposable-v1"
        });
        linkage_refusal(
            fixture,
            Some(authority),
            Some(case),
            "reader_apply_reseed_required:",
            None,
        );
    }
}

struct MemoryBindings {
    via_env: bool,
    strict: bool,
}

#[test]
fn strict_reader_refuses_memory_bindings_before_any_effect() {
    for via_env in [false, true] {
        memory_bindings_refusal(via_env, true);
    }
}

#[test]
fn legacy_reader_with_memory_bindings_is_unchanged() {
    for via_env in [false, true] {
        memory_bindings_refusal(via_env, false);
    }
}

fn memory_bindings_refusal(via_env: bool, strict: bool) {
    let fixture = StrictFixture::new();
    let target = &fixture.config["enrollment_target"];
    let authority = serde_json::json!({
        "schema": "vlite.writer-authority/1",
        "installation_id": target["installation_id"],
        "scope_id": target["scope_id"], "lineage": target["lineage"],
        "writer_id": target["writer_id"], "epoch": 2, "revision": "8".repeat(32),
        "phase": "serving", "base": {
            "epoch": 1, "set_id": "20251231T000000Z-0123456789abcdef",
            "manifest_sha256": "a".repeat(64), "index_sha256": null,
            "sequence": 0, "chain_sha256": "6".repeat(64)
        },
        "head": target["selected_head"], "claimed_unix_ms": 1000,
        "writer_profile": "disposable-v1"
    });
    linkage_refusal(
        fixture,
        Some(authority),
        Some("authentic"),
        if strict {
            "reader_memory_bindings_unsupported:"
        } else {
            "reader_enrollment_required:"
        },
        Some(MemoryBindings { via_env, strict }),
    );
}

fn linkage_refusal(
    mut fixture: StrictFixture,
    authority: Option<serde_json::Value>,
    linkage: Option<&str>,
    message: &str,
    memory_bindings: Option<MemoryBindings>,
) {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    use sha2::{Digest, Sha256};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let target_file = fixture.dir.path().join("target.json");
    let mut target: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&target_file).unwrap()).unwrap();
    target["endpoint"] =
        format!("http://{}/devstoreaccount1", listener.local_addr().unwrap()).into();
    let bytes = target.to_string();
    std::fs::write(&target_file, &bytes).unwrap();
    if let Some(target) = fixture.config.get_mut("enrollment_target") {
        target["archive_target_sha256"] = format!("{:x}", Sha256::digest(bytes.as_bytes())).into();
    }
    let mut objects = std::collections::BTreeMap::new();
    let mut expected =
        vec!["GET /devstoreaccount1/backups/strict-cli/authority.json HTTP/1.1".to_owned()];
    if let Some(case) = linkage {
        let authority = authority.as_ref().unwrap();
        let target = &mut fixture.config["enrollment_target"];
        let base = &authority["base"];
        let claim = serde_json::to_vec(&serde_json::json!({
            "schema":"vlite.writer-image-receipt/1",
            "attempt": {
                "installation_id":target["installation_id"], "scope_id":target["scope_id"],
                "lineage":target["lineage"], "target":serde_json::from_str::<serde_json::Value>(&bytes).unwrap(),
                "epoch":2, "nonce":target["startup_attempt_nonce"],
                "revision":target["source_revision"], "etag":target["source_etag"],
                "base":{"set_id":base["set_id"], "epoch":1, "sequence":0, "manifest_sha256":base["manifest_sha256"]}
            },
            "writer_id":target["writer_id"], "claim_epoch":2,
            "claim_revision":target["claim_revision"], "claimed_unix_ms":1000
        })).unwrap();
        let claim_sha = format!("{:x}", Sha256::digest(&claim));
        let mut first = FirstHeadReceipt {
            schema: "vlite.writer-first-head/1",
            epoch: 2,
            writer_id: target["writer_id"].as_str().unwrap().into(),
            attempt_nonce: target["startup_attempt_nonce"].as_str().unwrap().into(),
            claim_receipt_sha256: claim_sha.clone(),
            head: serde_json::from_value(target["selected_head"].clone()).unwrap(),
            head_revision: "8".repeat(32),
            head_etag: "\"head-etag\"".into(),
            memory_binding_generation: 0,
        };
        match case {
            "nonce" => first.attempt_nonce = "f".repeat(32),
            "chain" => first.claim_receipt_sha256 = "f".repeat(64),
            "sequence" => first.head.sequence = 1,
            _ => {}
        }
        let first = serde_json::to_vec(&first).unwrap();
        target["receipt_sha256"] = claim_sha.into();
        target["first_head_sha256"] = format!("{:x}", Sha256::digest(&first)).into();
        let root = "/devstoreaccount1/backups/strict-cli/writer-attempts/v1/e-00000000000000000002";
        expected.push(format!("GET {root}/claim.json HTTP/1.1"));
        if case != "missing-claim" {
            objects.insert(format!("{root}/claim.json"), (claim, "\"claim-etag\""));
            expected.push(format!("GET {root}/first-head.json HTTP/1.1"));
        }
        if case != "missing-first" {
            objects.insert(
                format!("{root}/first-head.json"),
                (first, "\"first-head-etag\""),
            );
        }
        if case == "authentic" {
            expected.push(format!(
                "GET /devstoreaccount1/backups/strict-cli/sets/{}/record.json HTTP/1.1",
                target["baseline_set_id"].as_str().unwrap()
            ));
        }
    }
    std::fs::write(fixture.dir.path().join("missing-key"), "AQID").unwrap();
    let bindings_file = fixture.dir.path().join("bindings.json");
    if let Some(bindings) = &memory_bindings {
        std::fs::write(&bindings_file, r#"{"version":1,"bindings":[]}"#).unwrap();
        std::fs::remove_dir_all(fixture.dir.path().join("follower")).unwrap();
        expected = if bindings.strict {
            Vec::new()
        } else {
            fixture
                .config
                .as_object_mut()
                .unwrap()
                .remove("enrollment_target");
            vec!["GET /devstoreaccount1/backups/strict-cli/authority.json HTTP/1.1".into()]
        };
    }

    let stopped = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&stopped);
    // A loopback HTTP fixture, not Azure/Azurite.
    let fake = std::thread::spawn(move || {
        let mut requests = Vec::new();
        while !stop.load(Ordering::SeqCst) {
            let (mut stream, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => panic!("loopback accept failed: {error}"),
            };
            // Windows accepts inherit the listener's nonblocking mode, and a nonblocking
            // read_line fails WouldBlock whenever it runs ahead of the client's request.
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            stream
                .set_write_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            requests.push(request.trim_end().to_owned());
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                    break;
                }
            }
            let path = request.split_whitespace().nth(1).unwrap();
            let response = match objects.get(path) {
                Some((body, etag)) => format!(
                    "HTTP/1.1 200 OK\r\nETag: {etag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    std::str::from_utf8(body).unwrap()
                ),
                None if !path.ends_with("/authority.json") => {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .into()
                }
                None => match &authority {
                    Some(record) => {
                        let body = record.to_string();
                        format!(
                            "HTTP/1.1 200 OK\r\nETag: \"authority-etag\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    }
                    None => {
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .into()
                    }
                },
            };
            stream.write_all(response.as_bytes()).unwrap();
        }
        requests
    });
    let output = match &memory_bindings {
        Some(bindings) if bindings.via_env => fixture.run_with_env(
            &[],
            &[("VLITE_MEMORY_BINDINGS_FILE", &bindings_file)],
            "127.0.0.1:0",
        ),
        Some(_) => fixture.run(&["--memory-bindings-file", bindings_file.to_str().unwrap()]),
        None => fixture.run(&[]),
    };
    if let Some(bindings) = &memory_bindings
        && bindings.strict
    {
        fixture.assert_failure(&output, message);
        let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let bind = occupied.local_addr().unwrap().to_string();
        let blocked = if bindings.via_env {
            fixture.run_with_env(
                &[],
                &[("VLITE_MEMORY_BINDINGS_FILE", &bindings_file)],
                &bind,
            )
        } else {
            fixture.run_with_env(
                &["--memory-bindings-file", bindings_file.to_str().unwrap()],
                &[],
                &bind,
            )
        };
        fixture.assert_failure(&blocked, message);
    }
    stopped.store(true, Ordering::SeqCst);
    let requests = fake.join().unwrap();
    if memory_bindings.is_some() {
        fixture.assert_failure(&output, message);
        assert!(
            !fixture.dir.path().join("follower").exists(),
            "refused startup created follower slots"
        );
    } else {
        fixture.assert_refused(&output, message);
    }
    assert_eq!(
        requests, expected,
        "refused enrollment must not list Published sets or mutate pins"
    );
}
