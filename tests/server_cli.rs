use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn start(path: &Path) -> Self {
        Self::start_with_source(path, false)
    }

    fn start_with_source(path: &Path, file: bool) -> Self {
        Self::start_with_options(path, file, &[])
    }

    fn start_with_options(path: &Path, file: bool, options: &[&str]) -> Self {
        Self::start_with_options_env(path, file, options, None)
    }

    fn start_with_options_env(
        path: &Path,
        file: bool,
        options: &[&str],
        file_env: Option<(&str, &Path)>,
    ) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .arg(path)
            .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
            .args(options)
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE");
        command.env_remove("VLITE_PROVIDERS_FILE");
        if let Some((variable, value)) = file_env {
            command.env(variable, value);
        }
        if file {
            let token = path.with_extension("token");
            std::fs::write(&token, format!("{TOKEN}\r\n")).unwrap();
            command.arg("--token-file").arg(token);
        } else {
            command.env("VLITE_AUTH_TOKEN", TOKEN);
        }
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
            address: String::new(),
        };
        let line = receiver
            .recv_timeout(Duration::from_secs(120))
            .expect("server startup timed out");
        server.address = line
            .trim()
            .strip_prefix("LISTENING http://")
            .expect("startup address")
            .to_owned();
        server
    }
}

#[test]
fn providers_environment_file_is_honored_and_flag_takes_precedence() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("providers-env.vlite");
    let config = directory.path().join("providers.json");
    let broken = directory.path().join("missing.json");
    std::fs::write(&config, r#"{"aliases":[],"bindings":[]}"#).unwrap();
    let server =
        Server::start_with_options_env(&path, false, &[], Some(("VLITE_PROVIDERS_FILE", &config)));
    assert_eq!(server.request("GET", "/ready", Value::Null).0, 200);
    drop(server);

    let server = Server::start_with_options_env(
        &path,
        false,
        &["--providers-file", config.to_str().unwrap()],
        Some(("VLITE_PROVIDERS_FILE", &broken)),
    );
    assert_eq!(server.request("GET", "/ready", Value::Null).0, 200);
}

#[test]
fn invalid_providers_environment_file_fails_before_database_creation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("providers-invalid-env.vlite");
    let config = directory.path().join("providers-invalid.json");
    std::fs::write(&config, r#"{"aliases":[],"bindings":[],"unexpected":true}"#).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(&path)
        .args([
            "--insecure-local",
            "--create-if-missing",
            "2",
            "--bind",
            "127.0.0.1:0",
        ])
        .env_remove("VLITE_PROVIDERS_FILE")
        .env("VLITE_PROVIDERS_FILE", &config)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let output = child.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("invalid provider configuration"));
    assert!(!path.exists());
}

#[test]
fn group_commit_configuration_is_validated_before_file_creation() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("group-invalid.vlite");
    for args in [
        vec!["--group-commit", "--group-commit-requests", "0"],
        vec!["--group-commit", "--group-commit-requests", "17"],
        vec!["--group-commit", "--group-commit-bytes", "268435457"],
        vec!["--group-commit", "--group-commit-delay-ms", "101"],
        vec!["--group-commit-bytes", "1024"],
    ] {
        let error = fails(&path, &args);
        assert!(error.contains("group commit"), "{error}");
        assert!(!path.exists());
    }
}

#[test]
fn lock_held_read_policy_is_explicit_and_rejects_duplicate_flags() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("locked-reads.vlite");
    let mut server = Server::start_with_options(&path, false, &["--lock-held-reads"]);
    server.child.kill().unwrap();
    server.child.wait().unwrap();
    let invalid = directory.path().join("duplicate.vlite");
    assert!(fails(&invalid, &["--lock-held-reads", "--lock-held-reads"]).contains("usage:"));
    assert!(!invalid.exists());
}

#[test]
fn providers_startup_is_explicit_strict_and_precedes_database_creation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("providers.vlite");
    let config = directory.path().join("providers.json");
    let config_arg = config.to_str().unwrap();
    assert!(
        fails(
            &path,
            &["--create-if-missing", "2", "--providers-file", config_arg]
        )
        .contains("provider configuration file unavailable")
    );
    assert!(!path.exists());
    std::fs::write(
        &config,
        r#"{"aliases":[],"bindings":[],"secret":"fake-secret-sentinel"}"#,
    )
    .unwrap();
    let error = fails(
        &path,
        &["--create-if-missing", "2", "--providers-file", config_arg],
    );
    assert!(error.contains("invalid provider configuration"));
    assert!(!error.contains("fake-secret-sentinel"));
    assert!(!path.exists());
    std::fs::write(&config, r#"{"aliases":[],"bindings":[]}"#).unwrap();
    assert!(
        fails(
            &path,
            &[
                "--providers-file",
                config_arg,
                "--providers-file",
                config_arg
            ]
        )
        .contains("usage:")
    );
    assert!(!path.exists());
    let server = Server::start_with_options(&path, false, &["--providers-file", config_arg]);
    assert_eq!(
        server
            .request("POST", "/v1/search", json!({"vector":[1,0],"k":1}))
            .0,
        200
    );
}

#[test]
fn grouped_acknowledged_writes_survive_abrupt_process_termination() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("group-crash.vlite");
    let server = Server::start_with_options(
        &path,
        false,
        &["--group-commit", "--group-commit-delay-ms", "5"],
    );
    std::thread::scope(|scope| {
        let mut threads = Vec::new();
        for id in 0..8 {
            let server = &server;
            threads.push(scope.spawn(move || {
                assert_eq!(
                    server
                        .request(
                            "PUT",
                            &format!("/v1/vectors/{id}"),
                            json!({"vector":[id,1]})
                        )
                        .0,
                    204
                );
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
    });
    drop(server); // Kill, not graceful shutdown: acknowledgements must already be durable.
    let server = Server::start(&path);
    for id in 0..8 {
        let (status, record) = server.request("GET", &format!("/v1/vectors/{id}"), Value::Null);
        assert_eq!(status, 200);
        assert_eq!(record["vector"], json!([id as f64, 1.0]));
    }
}

#[test]
fn periodic_durability_flags_are_validated_before_file_creation() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("durability-invalid.vlite");
    for (args, expected) in [
        (vec!["--durability", "lazy"], "periodic, full or none"),
        (
            vec!["--durability", "full", "--flush-interval-ms", "100"],
            "requires --durability periodic",
        ),
        (
            vec!["--durability", "periodic", "--flush-interval-ms", "0"],
            "flush interval",
        ),
        (
            vec!["--durability", "periodic", "--flush-interval-ms", "60001"],
            "flush interval",
        ),
        (
            vec!["--durability", "full", "--durability", "full"],
            "usage:",
        ),
        (
            vec!["--durability", "none"],
            "--durability none requires --create-if-missing",
        ),
        (
            vec![
                "--durability",
                "none",
                "--create-if-missing",
                "2",
                "--flush-interval-ms",
                "100",
            ],
            "requires --durability periodic",
        ),
        (
            vec![
                "--durability",
                "none",
                "--create-if-missing",
                "2",
                "--ann-snapshot",
            ],
            "cannot be used with --durability none",
        ),
    ] {
        let error = fails(&path, &args);
        assert!(error.contains(expected), "{args:?}: {error}");
        assert!(!path.exists());
    }
}

#[test]
fn periodic_acknowledged_writes_survive_abrupt_process_termination() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("periodic-crash.vlite");
    // A 60 s interval means no background sync happens before the kill: the
    // acknowledged frames survive a process crash from the OS page cache.
    let server = Server::start_with_options(
        &path,
        false,
        &["--durability", "periodic", "--flush-interval-ms", "60000"],
    );
    for id in 0..8 {
        let (status, _) = server.request(
            "PUT",
            &format!("/v1/vectors/{id}"),
            json!({"vector":[id,1]}),
        );
        assert_eq!(status, 204);
    }
    drop(server);
    let server = Server::start(&path);
    for id in 0..8 {
        let (status, record) = server.request("GET", &format!("/v1/vectors/{id}"), Value::Null);
        assert_eq!(status, 200);
        assert_eq!(record["vector"], json!([id as f64, 1.0]));
    }
}

#[test]
fn none_durability_rejects_persistent_state_before_touching_the_path() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("none-invalid.vlite");
    let admin = directory.path().join("admin");
    let hex = "ab".repeat(32);
    for (name, value, expected) in [
        (
            "VLITE_ADMIN_DIR",
            admin.to_str().unwrap(),
            "VLITE_ADMIN_DIR",
        ),
        (
            "VLITE_ENCRYPTION_KEY_HEX",
            hex.as_str(),
            "encryption protects data at rest",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .arg(&path)
            .args(["--insecure-local", "--durability", "none"])
            .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_ADMIN_DIR")
            .env(name, value)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(expected), "{name}: {error}");
        assert!(!path.exists());
        assert!(!admin.exists());
    }
}

#[test]
fn none_durability_serves_from_memory_and_loses_everything_on_restart() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let path = directory.path().join("memory.vlite");
    let server = Server::start_with_options(&path, false, &["--durability", "none"]);
    for id in 0..4 {
        let (status, _) = server.request(
            "PUT",
            &format!("/v1/vectors/{id}"),
            json!({"vector":[id,1]}),
        );
        assert_eq!(status, 204);
    }
    let (status, record) = server.request("GET", "/v1/vectors/3", Value::Null);
    assert_eq!(status, 200);
    assert_eq!(record["vector"], json!([3.0, 1.0]));
    assert!(!path.exists(), "--durability none never creates the file");
    drop(server);
    assert!(!path.exists());

    let server = Server::start_with_options(&path, false, &["--durability", "none"]);
    assert_eq!(
        server.request("GET", "/v1/vectors/3", Value::Null).0,
        404,
        "in-memory data does not survive a restart"
    );
    drop(server);

    // An existing file at the path is neither read, locked nor modified.
    std::fs::write(&path, b"not a database").unwrap();
    let server = Server::start_with_options(&path, false, &["--durability", "none"]);
    assert_eq!(
        server
            .request("PUT", "/v1/vectors/1", json!({"vector":[1,2]}))
            .0,
        204
    );
    assert_eq!(server.request("GET", "/v1/vectors/1", Value::Null).0, 200);
    drop(server);
    assert_eq!(std::fs::read(&path).unwrap(), b"not a database");
}

impl Server {
    fn request(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        // No body for Null: a server that answers a GET without reading an
        // unexpected body may reset the connection on close (seen on macOS).
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(120)))
            .unwrap();
        write!(stream,
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()
        ).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
        (
            status,
            if status == 204 {
                Value::Null
            } else {
                serde_json::from_str(body).unwrap()
            },
        )
    }
}

const TOKEN: &str = "test_secret_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ";

impl Drop for Server {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
        }
        self.child.wait().unwrap();
    }
}

fn fails(path: &Path, args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(path)
        .arg("--insecure-local")
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env_remove("VLITE_PROVIDERS_FILE")
        .args(args)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn archive_before_ack_refuses_incompatible_launches_before_opening_the_target() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("no-create.vlite");
    let launch = |args: &[&str], encrypted: bool, scheduled: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .arg(&path)
            .args([
                "--insecure-local",
                "--create-if-missing",
                "2",
                "--archive-before-ack",
                "--serve-mode",
                "writer",
                "--authority-target-file",
                "missing-target.json",
            ])
            .args(args);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("VLITE_") {
                command.env_remove(name);
            }
        }
        if encrypted {
            command.env("VLITE_ENCRYPTION_KEY_HEX", "ab".repeat(32));
        }
        if scheduled {
            command.env("VLITE_AUTO_MAINTENANCE_INTERVAL_SECS", "60");
        }
        let output = command.output().unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("invalid_arguments: --archive-before-ack"),
            "{stderr}"
        );
        assert!(!path.exists());
    };
    let policy = ["--archive-policy-file", "missing-policy.json"];
    let full = [
        "--archive-policy-file",
        "missing-policy.json",
        "--durability",
        "full",
    ];
    launch(&[], true, false);
    launch(&["--durability", "full"], true, false);
    launch(&policy, true, false);
    for durability in ["periodic", "none"] {
        launch(
            &[policy[0], policy[1], "--durability", durability],
            true,
            false,
        );
    }
    launch(&full, false, false);
    launch(&full, true, true);
    launch(
        &[
            full[0],
            full[1],
            full[2],
            full[3],
            "--writer-profile",
            "disposable-v1",
        ],
        true,
        false,
    );
    launch(&["--archive-before-ack"], true, false);
}

#[test]
fn encrypted_disposable_writer_requires_the_managed_launch_before_opening_files() {
    for replaced in [
        None,
        Some("/run/vlite/trust.json"),
        Some("/run/vlite-token/backend.token"),
        Some("/run/vlite/archive-target.json"),
        Some("/run/vlite/archive-policy.json"),
        Some("/run/vlite/writer-image-capacity.json"),
        Some("/data/writer-images"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("VLITE_") {
                command.env_remove(name);
            }
        }
        if replaced.is_some() {
            command
                .env("VLITE_HA_PROJECTION_ROLE", "writer")
                .env("VLITE_HA_PROJECTION_APP_NAME", "writer-test")
                .env("VLITE_HA_PROJECTION_GENERATION", "1")
                .env("VLITE_HA_PROJECTION_DEPLOYMENT_ID", "test");
        }
        command
            .env("VLITE_ENCRYPTION_KEY_HEX", "ab".repeat(32))
            .args([
                "--writer-profile",
                "disposable-v1",
                "--serve-mode",
                "writer",
                "--durability",
                "full",
                "--archive-before-ack",
            ]);
        for (flag, path) in [
            ("--writer-image-root", "/data/writer-images"),
            ("--gateway-trust-file", "/run/vlite/trust.json"),
            ("--token-file", "/run/vlite-token/backend.token"),
            ("--authority-target-file", "/run/vlite/archive-target.json"),
            ("--archive-policy-file", "/run/vlite/archive-policy.json"),
            (
                "--writer-image-capacity-file",
                "/run/vlite/writer-image-capacity.json",
            ),
        ] {
            command.args([
                flag,
                if replaced == Some(path) {
                    "other"
                } else {
                    path
                },
            ]);
        }
        let output = command.output().unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(
            "invalid_arguments: --archive-before-ack with disposable-v1 requires the managed writer projection"
        ), "{replaced:?}");
    }
}

#[test]
fn authentication_configuration_fails_closed_before_creating_a_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("no-create.vlite");
    let secret = directory.path().join("token");
    std::fs::write(&secret, "short").unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .arg(&path)
            .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
            .args(args)
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(!path.exists());
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(run(&[]).contains("select exactly one"));
    assert!(run(&["--token-file", secret.to_str().unwrap()]).contains("base64url"));
    assert!(
        run(&["--insecure-local", "--token-file", secret.to_str().unwrap()])
            .contains("select exactly one")
    );
    assert!(fails(&path, &["--allow-remote", "--bind", "0.0.0.0:0"]).contains("loopback"));
}

#[test]
fn real_http_acknowledged_data_survives_process_termination_and_restart() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("network.vlite");
    let server = Server::start(&path);
    assert_eq!(server.request("GET", "/ready", Value::Null).0, 200);
    assert_eq!(
        server
            .request(
                "POST",
                "/v1/batches",
                json!({"operations":[
                    {"op":"put","id":"18446744073709551615","vector":[1,2],"payload_base64":"AP8="},
                    {"op":"put","id":"0","vector":[4,5]},
                    {"op":"delete","id":"0"}
                ]})
            )
            .0,
        204
    );
    assert!(fails(&path, &["--bind", "127.0.0.1:0"]).contains("already locked"));
    drop(server);
    let bytes = std::fs::read(&path).unwrap();
    let server = Server::start_with_source(&path, true);
    let (status, record) = server.request("GET", "/v1/vectors/18446744073709551615", Value::Null);
    assert_eq!(status, 200);
    assert_eq!(record["payload_base64"], "AP8=");
    assert_eq!(server.request("GET", "/v1/vectors/0", Value::Null).0, 404);
    assert_eq!(
        server
            .request("POST", "/v1/search", json!({"vector":[1,2],"k":1}))
            .1["hits"][0]["distance"],
        0.0
    );
    drop(server);
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[cfg(target_os = "linux")]
#[test]
fn local_backup_reuses_the_verified_snapshot_for_inspection_and_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live.vlite");
    // V3 has no change feed, so the webhook poller cannot add a live-log scan.
    let mut db = vlite::Database::create_with_format(&path, 2, vlite::FormatVersion::V3).unwrap();
    db.put(1, &[1.0, 2.0], &vec![7; 1 << 20]).unwrap();
    db.close().unwrap();
    let bytes = path.metadata().unwrap().len();
    let admin = dir.path().join("admin");
    let server =
        Server::start_with_options_env(&path, false, &[], Some(("VLITE_ADMIN_DIR", &admin)));
    // Count logical reads in the isolated child, independent of page cache and
    // elapsed time. Allow incidental I/O, but not another full traversal.
    let reads = || {
        std::fs::read_to_string(format!("/proc/{}/io", server.child.id()))
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("rchar: "))
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    let before = reads();
    let (status, backup) = server.request("POST", "/v1/admin/backups", Value::Null);
    let created = reads();
    assert_eq!(status, 201, "{backup}");
    assert_eq!(backup["inspection"]["file_bytes"], bytes);
    assert_eq!(backup["inspection"]["live_records"], 1);
    assert_eq!(backup["manifest"]["bytes"], bytes);
    let name = backup["name"].as_str().unwrap();
    let uri = format!("/v1/admin/backups/{name}/verify");
    let (status, verified) = server.request("POST", &uri, Value::Null);
    let checked = reads();
    assert_eq!(status, 200, "{verified}");
    assert_eq!(verified["manifest"]["crc32"], backup["manifest"]["crc32"]);
    assert!(
        created - before < 4 * bytes,
        "only copy, replay and CRC: {} bytes read for {bytes}",
        created - before
    );
    assert!(
        checked - created < 3 * bytes,
        "only replay and CRC: {} bytes read for {bytes}",
        checked - created
    );
}

#[test]
fn startup_never_overwrites_repairs_or_silently_changes_dimensions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("startup.vlite");
    assert!(fails(&path, &["--bind", "127.0.0.1:0"]).contains("startup_or_shutdown_failure"));
    assert!(!path.exists());
    assert!(fails(&path, &["--create-if-missing", "0"]).contains("dimensions"));
    assert!(
        fails(&path, &["--create-if-missing", "2", "--bind", "0.0.0.0:0"])
            .contains("--allow-remote")
    );
    assert!(!path.exists());
    vlite::Database::create(&path, 3).unwrap().close().unwrap();
    let before = std::fs::read(&path).unwrap();
    assert!(
        fails(
            &path,
            &["--create-if-missing", "2", "--bind", "127.0.0.1:0"]
        )
        .contains("expected 2")
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let mut db = vlite::Database::open(&path).unwrap();
    db.put(1, &[1.0, 2.0, 3.0], b"acknowledged").unwrap();
    db.close().unwrap();
    let mut truncated = std::fs::read(&path).unwrap();
    truncated.pop();
    std::fs::write(&path, &truncated).unwrap();
    assert!(
        fails(
            &path,
            &["--create-if-missing", "3", "--bind", "127.0.0.1:0"]
        )
        .contains("incomplete trailing write")
    );
    assert_eq!(std::fs::read(&path).unwrap(), truncated);
    std::fs::write(&path, b"corrupt; never replace").unwrap();
    assert!(
        fails(
            &path,
            &["--create-if-missing", "2", "--bind", "127.0.0.1:0"]
        )
        .contains("startup_or_shutdown_failure")
    );
    assert_eq!(std::fs::read(path).unwrap(), b"corrupt; never replace");
}

#[test]
fn create_if_missing_makes_graph_enabled_files_unless_an_older_format_is_requested() {
    let directory = tempfile::tempdir().unwrap();
    let default_path = directory.path().join("default.vlite");
    drop(Server::start(&default_path));
    let db = vlite::Database::open(&default_path).unwrap();
    assert_eq!(db.format_version(), 5);
    assert!(db.is_graph_enabled());
    drop(db);
    let v3_path = directory.path().join("v3.vlite");
    drop(Server::start_with_options(
        &v3_path,
        false,
        &["--create-format", "3"],
    ));
    let db = vlite::Database::open(&v3_path).unwrap();
    assert_eq!(db.format_version(), 3);
    assert!(!db.is_graph_enabled());
}

#[test]
fn create_format_selects_v4_and_invalid_operational_options_fail_before_creation() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("v4.vlite");
    let v5_path = directory.path().join("v5.vlite");
    let mut v5_command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    v5_command
        .arg(&v5_path)
        .args([
            "--create-if-missing",
            "2",
            "--create-format",
            "5",
            "--bind",
            "127.0.0.1:0",
        ])
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_AUTH_TOKEN", TOKEN);
    let mut v5_child = v5_command.stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(v5_child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let v5_server = Server {
        child: v5_child,
        address: line
            .trim()
            .strip_prefix("LISTENING http://")
            .unwrap()
            .to_owned(),
    };
    assert_eq!(
        v5_server.request("GET", "/v1/database", Value::Null).1["format_version"],
        5
    );
    drop(v5_server);
    assert!(fails(&path, &["--create-format", "4"]).contains("--create-if-missing"));
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(&path)
        .args([
            "--insecure-local",
            "--create-if-missing",
            "2",
            "--bind",
            "127.0.0.1:0",
        ])
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_BACKUP_INTERVAL_SECS", "3600")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("admin directory"),
        "{output:?}"
    );
    assert!(!path.exists());

    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(&path)
        .args([
            "--create-if-missing",
            "2",
            "--create-format",
            "4",
            "--bind",
            "127.0.0.1:0",
        ])
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_AUTH_TOKEN", TOKEN);
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let server = Server {
        child,
        address: line
            .trim()
            .strip_prefix("LISTENING http://")
            .unwrap()
            .to_owned(),
    };
    let (status, created) = server.request(
        "POST",
        "/v1/collections",
        json!({"name":"docs","dimensions":3}),
    );
    assert_eq!(status, 201, "{created}");
    assert_eq!(
        server.request("GET", "/v1/capabilities", Value::Null).1["format_version"],
        4
    );
    drop(server);
    let db = vlite::Database::open(&path).unwrap();
    assert_eq!(db.format_version(), 4);
}

// TEST-008: `--grpc-bind`, `--ann-snapshot` and the shared graceful shutdown.

/// A server with captured stderr JSON events and an optional gRPC address.
struct Launched {
    server: Server,
    #[cfg_attr(not(feature = "grpc"), allow(dead_code))]
    grpc: Option<String>,
    events: mpsc::Receiver<String>,
}

fn launch(path: &Path, extra: &[&str]) -> Launched {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(path)
        .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
        .args(extra)
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Its own process group, so Ctrl-Break reaches only the server.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = command.spawn().unwrap();
    let (lines, receiver) = mpsc::channel();
    let stdout = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { return };
            let _ = lines.send(line);
        }
    });
    let (events_tx, events) = mpsc::channel();
    let stderr = child.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { return };
            let _ = events_tx.send(line);
        }
    });
    let mut server = Server {
        child,
        address: String::new(),
    };
    let line = receiver
        .recv_timeout(Duration::from_secs(120))
        .expect("server startup timed out");
    server.address = line
        .strip_prefix("LISTENING http://")
        .expect("REST address")
        .to_owned();
    let grpc = extra.contains(&"--grpc-bind").then(|| {
        let line = receiver
            .recv_timeout(Duration::from_secs(120))
            .expect("gRPC address");
        let scheme = if extra.contains(&"--grpc-tls-cert") {
            "LISTENING grpcs://"
        } else {
            "LISTENING grpc://"
        };
        line.strip_prefix(scheme)
            .expect("gRPC address line")
            .to_owned()
    });
    Launched {
        server,
        grpc,
        events,
    }
}

impl Launched {
    /// The next stderr JSON line with this event name.
    fn event(&self, name: &str) -> Value {
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        loop {
            let line = self
                .events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|_| panic!("no {name} event"));
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value["event"] == name
            {
                return value;
            }
        }
    }

    /// Every remaining stderr line (after the process exited).
    fn rest_of_stderr(&self) -> Vec<String> {
        // Process exit can precede the stderr reader forwarding its final lines.
        let deadline = std::time::Instant::now() + Duration::from_secs(120);
        let mut lines = Vec::new();
        loop {
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            {
                Ok(line) => lines.push(line),
                Err(mpsc::RecvTimeoutError::Disconnected) => return lines,
                Err(mpsc::RecvTimeoutError::Timeout) => panic!("stderr reader did not finish"),
            }
        }
    }

    /// Sends the platform stop signal and waits for a graceful exit.
    fn stop(&mut self) -> std::process::ExitStatus {
        let pid = self.server.child.id();
        #[cfg(unix)]
        assert!(
            Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status()
                .unwrap()
                .success()
        );
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
            }
            const CTRL_BREAK_EVENT: u32 = 1;
            // SAFETY: plain Win32 call with a process group ID we created.
            let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) };
            assert_ne!(sent, 0, "{}", std::io::Error::last_os_error());
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(600);
        loop {
            if let Some(status) = self.server.child.try_wait().unwrap() {
                return status;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "server did not drain and exit"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn grpc_bind_combinations_are_validated_before_opening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grpc-flags.vlite");
    let create = ["--create-if-missing", "2"];
    #[cfg(feature = "grpc")]
    {
        let equal = fails(
            &path,
            &[
                create[0],
                create[1],
                "--bind",
                "127.0.0.1:18731",
                "--grpc-bind",
                "127.0.0.1:18731",
            ],
        );
        assert!(equal.contains("must differ from --bind"), "{equal}");
        let remote = fails(&path, &[create[0], create[1], "--grpc-bind", "0.0.0.0:0"]);
        assert!(remote.contains("--allow-remote"), "{remote}");
        let insecure = fails(
            &path,
            &[
                create[0],
                create[1],
                "--allow-remote",
                "--grpc-bind",
                "0.0.0.0:0",
            ],
        );
        assert!(insecure.contains("loopback"), "{insecure}");
        assert!(fails(&path, &["--grpc-bind", "not-an-address"]).contains("invalid"));
        let cert = directory.path().join("cert.pem");
        let key = directory.path().join("key.pem");
        std::fs::write(&cert, "not a certificate").unwrap();
        std::fs::write(&key, "not a key").unwrap();
        let (cert, key) = (cert.to_str().unwrap(), key.to_str().unwrap());
        let half = fails(
            &path,
            &[
                create[0],
                create[1],
                "--grpc-bind",
                "127.0.0.1:0",
                "--grpc-tls-cert",
                cert,
            ],
        );
        assert!(half.contains("must be given together"), "{half}");
        let unbound = fails(
            &path,
            &[
                create[0],
                create[1],
                "--grpc-tls-cert",
                cert,
                "--grpc-tls-key",
                key,
            ],
        );
        assert!(unbound.contains("requires --grpc-bind"), "{unbound}");
        let invalid = fails(
            &path,
            &[
                create[0],
                create[1],
                "--grpc-bind",
                "127.0.0.1:0",
                "--grpc-tls-cert",
                cert,
                "--grpc-tls-key",
                key,
            ],
        );
        assert!(invalid.contains("invalid gRPC TLS identity"), "{invalid}");
        let unreadable = fails(
            &path,
            &[
                create[0],
                create[1],
                "--grpc-bind",
                "127.0.0.1:0",
                "--grpc-tls-cert",
                "missing-cert.pem",
                "--grpc-tls-key",
                key,
            ],
        );
        assert!(
            unreadable.contains("cannot read --grpc-tls-cert"),
            "{unreadable}"
        );
        // A port conflict fails before the database is created.
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = taken.local_addr().unwrap().to_string();
        let conflict = fails(&path, &[create[0], create[1], "--grpc-bind", &taken]);
        assert!(
            conflict.contains("startup_or_shutdown_failure"),
            "{conflict}"
        );
    }
    #[cfg(not(feature = "grpc"))]
    {
        let missing = fails(&path, &[create[0], create[1], "--grpc-bind", "127.0.0.1:0"]);
        assert!(
            missing.contains("--grpc-bind requires a build with the grpc feature"),
            "{missing}"
        );
    }
    assert!(!path.exists());
}

#[cfg(feature = "grpc")]
#[test]
fn grpc_listener_reports_health_and_both_listeners_drain_on_signal() {
    use tonic_health::pb::{HealthCheckRequest, health_client::HealthClient};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grpc.vlite");
    let mut launched = launch(&path, &["--grpc-bind", "127.0.0.1:0"]);
    let grpc = launched.grpc.clone().unwrap();
    assert_ne!(grpc, launched.server.address);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let status = runtime.block_on(async {
        let channel = tonic::transport::Channel::from_shared(format!("http://{grpc}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
        let mut health = HealthClient::new(channel);
        let mut statuses = Vec::new();
        for service in ["", "vlite.v1.VLite"] {
            let response = health
                .check(HealthCheckRequest {
                    service: service.into(),
                })
                .await
                .unwrap();
            statuses.push(response.into_inner().status);
        }
        statuses
    });
    // Drop the client runtime so its connection closes during the drain.
    drop(runtime);
    assert_eq!(status, [1, 1], "SERVING");
    assert_eq!(launched.server.request("GET", "/ready", Value::Null).0, 200);
    let exit = launched.stop();
    assert!(exit.success(), "{exit:?}: {:?}", launched.rest_of_stderr());
    assert!(
        !launched
            .rest_of_stderr()
            .iter()
            .any(|line| line.contains("ann_snapshot")),
        "snapshots are opt-in"
    );
    assert!(!vlite::Database::ann_snapshot_path(&path).exists());
    // The datafile was closed cleanly and is reusable.
    vlite::Database::open(&path).unwrap().close().unwrap();
}

#[test]
fn ann_snapshot_is_opt_in_loads_after_graceful_restart_and_rejects_stale() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("snap.vlite");
    let sidecar = vlite::Database::ann_snapshot_path(&path);
    let flag = ["--ann-snapshot"];

    // Run 1: nothing to load; build an index; graceful stop saves it.
    let mut launched = launch(&path, &flag);
    let load = launched.event("ann_snapshot_load");
    assert_eq!(load["outcome"], "missing", "{load}");
    let operations = (0..200)
        .map(|i| json!({"op":"put","id":i.to_string(),"vector":[i as f32, (i % 7) as f32]}))
        .collect::<Vec<_>>();
    assert_eq!(
        launched
            .server
            .request("POST", "/v1/batches", json!({"operations":operations}))
            .0,
        204
    );
    let (status, built) = launched.server.request("POST", "/v1/index/hnsw", json!({}));
    assert!((200..300).contains(&status), "{status} {built}");
    let query = json!({"vector":[17,3],"k":5,"mode":"approximate_ready"});
    let (status, before) = launched.server.request("POST", "/v1/search", query.clone());
    assert_eq!(status, 200, "{before}");
    assert!(launched.stop().success());
    let save = launched.event("ann_snapshot_save");
    assert_eq!(save["outcome"], "saved", "{save}");
    assert!(save["indexes"].as_u64().unwrap() >= 1, "{save}");
    assert!(sidecar.exists());

    // Run 2: the sidecar loads and serves identical ready results without a build.
    let launched = launch(&path, &flag);
    let load = launched.event("ann_snapshot_load");
    assert_eq!(load["outcome"], "loaded", "{load}");
    assert!(load["indexes"].as_u64().unwrap() >= 1, "{load}");
    assert!(load["duration_ms"].is_u64());
    let (status, after) = launched.server.request("POST", "/v1/search", query.clone());
    assert_eq!(status, 200, "{after}");
    assert_eq!(after["hits"], before["hits"]);

    // A committed write followed by a kill (no save) leaves the sidecar stale.
    assert_eq!(
        launched
            .server
            .request("PUT", "/v1/vectors/5000", json!({"vector":[1,1]}))
            .0,
        204
    );
    drop(launched);
    let launched = launch(&path, &flag);
    let load = launched.event("ann_snapshot_load");
    assert_eq!(load["outcome"], "stale", "{load}");
    assert!(
        load["reason"].as_str().unwrap().starts_with("stale"),
        "{load}"
    );
    assert_eq!(
        launched
            .server
            .request("POST", "/v1/search", query.clone())
            .0,
        409,
        "a rejected sidecar installs nothing"
    );
    drop(launched);

    // Without the flag: no sidecar is read, written or reported.
    let before = std::fs::read(&sidecar).unwrap();
    let mut launched = launch(&path, &[]);
    assert_eq!(launched.server.request("GET", "/ready", Value::Null).0, 200);
    assert!(launched.stop().success());
    assert!(
        !launched
            .rest_of_stderr()
            .iter()
            .any(|line| line.contains("ann_snapshot")),
    );
    assert_eq!(std::fs::read(&sidecar).unwrap(), before);
    let other = directory.path().join("plain.vlite");
    let mut launched = launch(&other, &[]);
    assert!(launched.stop().success());
    assert!(!vlite::Database::ann_snapshot_path(&other).exists());
}

#[cfg(feature = "grpc")]
#[test]
fn grpc_listener_serves_native_tls_from_pem_files() {
    use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
    use tonic::transport::{Certificate, Channel, ClientTlsConfig};
    use tonic_health::pb::{HealthCheckRequest, health_client::HealthClient};

    let directory = tempfile::tempdir().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().unwrap()).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .signed_by(&key, &ca)
        .unwrap();
    let cert_path = directory.path().join("server.pem");
    let key_path = directory.path().join("server.key");
    std::fs::write(&cert_path, cert.pem()).unwrap();
    std::fs::write(&key_path, key.serialize_pem()).unwrap();

    let path = directory.path().join("tls.vlite");
    let mut launched = launch(
        &path,
        &[
            "--grpc-bind",
            "127.0.0.1:0",
            "--grpc-tls-cert",
            cert_path.to_str().unwrap(),
            "--grpc-tls-key",
            key_path.to_str().unwrap(),
        ],
    );
    let port = launched
        .grpc
        .clone()
        .unwrap()
        .rsplit(':')
        .next()
        .unwrap()
        .to_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let tls = ClientTlsConfig::new()
            .ca_certificate(Certificate::from_pem(ca.pem()))
            .domain_name("localhost");
        let channel = Channel::from_shared(format!("https://localhost:{port}"))
            .unwrap()
            .tls_config(tls)
            .unwrap()
            .connect()
            .await
            .unwrap();
        let status = HealthClient::new(channel)
            .check(HealthCheckRequest {
                service: "vlite.v1.VLite".into(),
            })
            .await
            .unwrap()
            .into_inner()
            .status;
        assert_eq!(status, 1, "SERVING");
    });
    // Drop the client runtime so its connection closes during the drain.
    drop(runtime);
    let exit = launched.stop();
    assert!(exit.success(), "{exit:?}: {:?}", launched.rest_of_stderr());
}

fn cloud_cli(args: &[&std::ffi::OsStr]) -> (bool, String, Value) {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args(args)
        .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let error = serde_json::from_str(stderr.trim()).unwrap_or(Value::Null);
    (output.status.success(), stdout, error)
}

#[test]
fn cloud_recovery_commands_refuse_bad_requests_before_any_effect() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let target = root.join("target.json");
    // Loopback port 9 (discard) is closed: the only network attempt below
    // must fail promptly instead of hanging or leaking the key.
    std::fs::write(
        &target,
        json!({"account":"devstoreaccount1","container":"vlite-data","prefix":"cli/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}).to_string(),
    )
    .unwrap();
    let key = root.join("key");
    std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
    let password = root.join("password");
    std::fs::write(&password, "correct horse battery staple").unwrap();
    let output = root.join("restored");
    let os = |text: &str| std::ffi::OsString::from(text);
    let restore = |extra: &[&str]| {
        let mut args = vec![
            os("cloud-restore"),
            os("--target-file"),
            target.clone().into_os_string(),
            os("--shared-key-file"),
            key.clone().into_os_string(),
            os("--set"),
            os("20260101T000000Z-0123456789abcdef"),
            os("--output"),
            output.clone().into_os_string(),
            os("--admin-username"),
            os("restorer"),
            os("--admin-password-file"),
            password.clone().into_os_string(),
        ];
        args.extend(extra.iter().map(|text| os(text)));
        let refs: Vec<&std::ffi::OsStr> = args.iter().map(|arg| arg.as_os_str()).collect();
        cloud_cli(&refs)
    };
    let code = |result: &(bool, String, Value)| {
        assert!(!result.0, "{result:?}");
        assert!(result.1.is_empty(), "{result:?}");
        result.2["error"]["code"].as_str().unwrap().to_owned()
    };

    let usage = cloud_cli(&["cloud-sets".as_ref()]);
    assert_eq!(code(&usage), "invalid_arguments");
    assert!(
        usage.2["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--target-file is required")
    );
    assert_eq!(code(&restore(&["--bogus", "x"])), "invalid_arguments");
    assert_eq!(code(&restore(&["--set", "again"])), "invalid_arguments");
    assert_eq!(code(&restore(&["--mode"])), "invalid_arguments");
    assert_eq!(code(&restore(&["--mode", "fast"])), "invalid_arguments");
    assert_eq!(
        code(&restore(&["--mode", "seed"])),
        "cloud_seed_mode_deferred"
    );
    std::fs::write(&output, b"keep").unwrap();
    assert_eq!(code(&restore(&[])), "restore_destination_exists");
    assert_eq!(std::fs::read(&output).unwrap(), b"keep");
    std::fs::remove_file(&output).unwrap();
    std::fs::create_dir(&output).unwrap();
    assert_eq!(code(&restore(&[])), "restore_destination_exists");
    std::fs::remove_dir(&output).unwrap();
    std::fs::write(&target, "{\"account\":\"x\"}").unwrap();
    assert_eq!(code(&restore(&[])), "invalid_target");

    // Diagnostics never echo an argument or a target-file value: a
    // mistyped value may be a secret.
    const MARKER: &str = "FAKE_SECRET_REVIEW_MARKER";
    let marked = format!("sig={MARKER}");
    let mut echoes = vec![
        cloud_cli(&["cloud-sets".as_ref(), marked.as_ref()]),
        restore(&[marked.as_str(), "x"]),
        restore(&["--mode", MARKER]),
    ];
    for document in [
        json!({"account":"devstoreaccount1","container":"vlite-data","prefix":"cli/",MARKER:1}),
        json!({"account":"devstoreaccount1","container":"vlite-data","prefix":"cli/","auth":MARKER}),
        json!({"account":MARKER,"container":"vlite-data","prefix":"cli/"}),
    ] {
        std::fs::write(&target, document.to_string()).unwrap();
        echoes.push(restore(&[]));
    }
    for result in &echoes {
        assert!(
            ["invalid_arguments", "invalid_target"].contains(&code(result).as_str()),
            "{result:?}"
        );
        assert!(!result.2.to_string().contains("MARKER"), "{result:?}");
    }

    std::fs::write(
        &target,
        json!({"account":"devstoreaccount1","container":"vlite-data","prefix":"cli/","endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"}).to_string(),
    )
    .unwrap();
    let started = Instant::now();
    let unreachable = cloud_cli(&[
        "cloud-sets".as_ref(),
        "--target-file".as_ref(),
        target.as_os_str(),
        "--shared-key-file".as_ref(),
        key.as_os_str(),
    ]);
    assert!(code(&unreachable).starts_with("cloud_"), "{unreachable:?}");
    assert!(started.elapsed() < Duration::from_secs(60));
    let failed = restore(&[]);
    assert!(code(&failed).starts_with("cloud_"), "{failed:?}");
    for result in [&unreachable, &failed] {
        assert!(!result.2.to_string().contains("c2VjcmV0"), "{result:?}");
    }
    assert!(!output.exists());
    let leftovers: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().starts_with(".vlite-cloud-restore"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// A loopback fake for one published set: serves `objects` by the last path
/// segment, stores record writes, and answers the record write that releases
/// the pin with 403 so the release fails after publication.
fn serve_until_unpin(
    listener: std::net::TcpListener,
    mut objects: std::collections::BTreeMap<String, Vec<u8>>,
    output: std::path::PathBuf,
) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "the CLI never released its pin");
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(e) => panic!("{e}"),
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        reader.read_line(&mut first).unwrap();
        let fields: Vec<&str> = first.split_whitespace().collect();
        let method = fields[0];
        let (path, query) = fields[1].split_once('?').unwrap_or((fields[1], ""));
        let name = path.rsplit('/').next().unwrap();
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(!line.is_empty(), "truncated request headers");
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse::<usize>().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        if method == "PUT" {
            assert_eq!(name, "record.json");
            let record: Value = serde_json::from_slice(&body).unwrap();
            if record["pins"].as_array().unwrap().is_empty() {
                // The release comes only after the whole output is published.
                assert!(output.join("database.vlite").is_file());
                assert!(output.join("admin").join("users.json").is_file());
                stream
                    .write_all(
                        b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .unwrap();
                return objects.remove("record.json").unwrap();
            }
            assert!(!output.exists(), "nothing is published before the pin");
            objects.insert(name.to_owned(), body);
            stream
                .write_all(b"HTTP/1.1 201 Created\r\nETag: \"1\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .unwrap();
        } else if query.contains("comp=list") {
            // A record pin counts reader pin objects; this set has none.
            assert_eq!(method, "GET", "{first}");
            assert!(query.contains("prefix=cli%2Freader-pins%2F"), "{first}");
            let listing = b"<EnumerationResults><Blobs /><NextMarker /></EnumerationResults>";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                listing.len()
            )
            .unwrap();
            stream.write_all(listing).unwrap();
        } else {
            assert!(matches!(method, "GET" | "HEAD"), "{first}");
            let bytes = objects.get(name).unwrap_or_else(|| panic!("{first}"));
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nETag: \"1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            if method != "HEAD" {
                stream.write_all(bytes).unwrap();
            }
        }
    }
}

#[test]
fn an_unreleased_pin_exits_three_and_keeps_the_output_and_the_pin() {
    use sha2::{Digest, Sha256};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let source = root.join("source.vlite");
    let mut database = vlite::Database::create(&source, 2).unwrap();
    database.put(1, &[1.0, 2.0], b"retained").unwrap();
    database.close().unwrap();
    let verification = vlite::maintenance::verify(&source).unwrap();
    let detail = vlite::maintenance::inspect_detail(&source).unwrap();
    let lineage = detail.lineage.map(|l| format!("{l:016x}"));
    let hash = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let database = std::fs::read(&source).unwrap();
    let database_sha = hash(&database);
    let set = "20260101T000000Z-0123456789abcdef";
    let install = "0123456789abcdef";
    let policy = json!({"revision_unix_ms": 1, "sha256": hash(b"policy"),
        "retention_enabled": false, "keep_sets": 3, "keep_days": 30});
    let bundle = serde_json::to_vec(&json!({
        "schema": "vlite.recovery-bundle/1", "created_unix_ms": 1,
        "installation_id": install, "source_lineage": lineage,
        "database_sha256": database_sha, "policy": policy, "rekey_only": true,
        "config": {"tenants": [], "accounts": [], "credentials": [],
            "webhook_subscriptions": 0, "secret_references": [],
            "excluded": ["sessions", "password_hashes", "credential_secret_hashes",
                "webhook_urls_and_signing_secrets", "bearer_tokens", "tls_material",
                "audit_log", "provider_configuration", "filesystem_paths", "host_identity"]}
    }))
    .unwrap();
    let bundle_sha = hash(&bundle);
    let i = &verification.inspection;
    let manifest = serde_json::to_vec(&json!({
        "schema": "vlite.cloud-backup-manifest/1", "set_id": set,
        "installation_id": install, "created_unix_ms": 1,
        "vlite_version": env!("CARGO_PKG_VERSION"), "source_lineage": lineage,
        "encrypted": false, "rekey_only": true, "policy": policy,
        "database": {"format_version": i.format_version, "dimensions": i.dimensions,
            "live_records": i.live_records, "commits": i.commits,
            "collections": detail.collections, "open_imports": detail.open_imports,
            "bytes": verification.bytes, "crc32": verification.crc32},
        "objects": [{"role": "database", "sha256": database_sha, "bytes": database.len()},
            {"role": "recovery_bundle", "sha256": bundle_sha, "bytes": bundle.len()}]
    }))
    .unwrap();
    let record = serde_json::to_vec(&json!({
        "schema": "vlite.cloud-backup-record/1", "set_id": set,
        "installation_id": install, "state": "published", "created_unix_ms": 1,
        "updated_unix_ms": 1, "revision": "0123456789abcdef",
        "manifest_sha256": hash(&manifest), "pins": [], "last_drill": null,
        "delete_reason": null
    }))
    .unwrap();
    let objects = std::collections::BTreeMap::from([
        ("record.json".to_owned(), record),
        ("manifest.json".to_owned(), manifest),
        (database_sha, database),
        (bundle_sha, bundle),
    ]);
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/devstoreaccount1", listener.local_addr().unwrap());
    let output = root.join("restored");
    let visible = output.clone();
    let fake = std::thread::spawn(move || serve_until_unpin(listener, objects, visible));

    let target = root.join("target.json");
    std::fs::write(
        &target,
        json!({"account": "devstoreaccount1", "container": "vlite-data",
            "coordination_container": "vlite-meta", "prefix": "cli/",
            "endpoint": endpoint, "auth": "emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    const PASSWORD: &str = "correct horse battery staple";
    let password = root.join("password");
    std::fs::write(&password, PASSWORD).unwrap();
    let key = root.join("key");
    std::fs::write(&key, "a2V5").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args(["cloud-restore", "--target-file"])
        .arg(&target)
        .arg("--shared-key-file")
        .arg(&key)
        .args(["--set", set, "--output"])
        .arg(&output)
        .args(["--admin-username", "recovery", "--admin-password-file"])
        .arg(&password)
        .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
        .output()
        .unwrap();
    let stderr = String::from_utf8(result.stderr).unwrap();
    assert_eq!(result.status.code(), Some(3), "{stderr}");
    assert!(result.stdout.is_empty());
    let record: Value = serde_json::from_slice(&fake.join().unwrap()).unwrap();
    let body: Value = serde_json::from_str(stderr.trim()).unwrap();
    assert_eq!(body["error"]["code"], "restore_cleanup_failed");
    assert_eq!(body["report"]["pin_released"], false);
    // The pin stays on the set, named in the report, until an operator
    // removes it.
    let pins = record["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 1, "{record}");
    assert_eq!(pins[0]["id"], body["report"]["pin_id"]);
    assert!(!stderr.contains(PASSWORD));
    // The output was published and is usable.
    let restored = vlite::Database::open(output.join("database.vlite")).unwrap();
    assert_eq!(restored.get(1).unwrap().unwrap().payload, b"retained");
}

#[test]
fn cloud_argument_errors_exit_one_with_a_json_error_and_no_effect() {
    const MARKER: &str = "SYNTHETIC_SECRET_MARKER_005";
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let target = root.join("target.json");
    let password = root.join("password");
    let key = root.join("key");
    let output = root.join("output");
    // Loopback port 9 is closed; no case below gets that far.
    std::fs::write(
        &target,
        json!({"account": "devstoreaccount1", "container": "vlite-data", "prefix": "cli/",
            "endpoint": "http://127.0.0.1:9/devstoreaccount1", "auth": "emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    std::fs::write(&password, "correct horse battery staple").unwrap();
    std::fs::write(&key, "a2V5").unwrap();
    let os = std::ffi::OsString::from;
    let mut baseline = vec![
        os("cloud-restore"),
        os("--target-file"),
        target.into_os_string(),
        os("--set"),
        os("20260101T000000Z-0123456789abcdef"),
        os("--output"),
        output.clone().into_os_string(),
        os("--admin-username"),
        os("recovery"),
        os("--admin-password-file"),
        password.into_os_string(),
        os("--shared-key-file"),
        key.into_os_string(),
        os("--mode"),
        os("rekey"),
    ];
    // Per option, in baseline order: the code for an empty value.
    let empty_codes = [
        "invalid_target",
        "invalid_input",
        "invalid_input",
        "invalid_username",
        "invalid_password_file",
        "invalid_shared_key",
        "invalid_arguments",
    ];
    let mut cases = Vec::new();
    for (pair, empty_code) in empty_codes.into_iter().enumerate() {
        let index = 1 + pair * 2;
        // The first five options are required.
        if pair < 5 {
            let mut missing = baseline.clone();
            missing.drain(index..index + 2);
            cases.push((missing, "invalid_arguments"));
        }
        let mut duplicate = baseline.clone();
        duplicate.extend_from_slice(&baseline[index..index + 2]);
        cases.push((duplicate, "invalid_arguments"));
        let mut empty = baseline.clone();
        empty[index + 1] = os("");
        cases.push((empty, empty_code));
        let no_value = vec![os("cloud-restore"), baseline[index].clone()];
        cases.push((no_value, "invalid_arguments"));
    }
    baseline.extend([os("--unknown"), os(MARKER)]);
    cases.push((baseline, "invalid_arguments"));
    for (args, code) in [
        (vec!["cloud-sets"], "invalid_arguments"),
        (vec!["cloud-sets", "--target-file"], "invalid_arguments"),
        (
            vec!["cloud-sets", "--target-file", "", "--target-file", ""],
            "invalid_arguments",
        ),
        (vec!["cloud-sets", "--set", MARKER], "invalid_arguments"),
        (vec!["cloud-sets", "--target-file", ""], "invalid_target"),
    ] {
        cases.push((args.into_iter().map(os).collect(), code));
    }
    assert_eq!(cases.len(), 32);
    for (args, code) in cases {
        let result = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .args(&args)
            .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
            .output()
            .unwrap();
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(result.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(result.stdout.is_empty(), "{args:?}");
        let body: Value = serde_json::from_str(stderr.trim()).unwrap();
        assert_eq!(body["error"]["code"], code, "{args:?}: {body}");
        assert!(!stderr.contains(MARKER), "{args:?}: {stderr}");
        assert!(!output.exists(), "{args:?}");
        let staging = std::fs::read_dir(root).unwrap().any(|entry| {
            let name = entry.unwrap().file_name();
            name.to_string_lossy().starts_with(".vlite-cloud-restore")
        });
        assert!(!staging, "{args:?}");
    }
}

#[test]
fn databases_named_like_subcommands_need_a_path_prefix() {
    let directory = tempfile::tempdir().unwrap();
    for name in [
        "cloud-sets",
        "cloud-restore",
        "gateway",
        "gateway-keygen",
        "gateway-measure",
        "control-state",
    ] {
        // A bare name is the command, so the server options are refused.
        let bare = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .current_dir(directory.path())
            .args([name, "--create-if-missing", "2"])
            .output()
            .unwrap();
        assert_eq!(bare.status.code(), Some(1), "{name}");
        assert!(bare.stdout.is_empty(), "{name}");
        if name.starts_with("cloud-") {
            let error: Value = serde_json::from_slice(&bare.stderr).unwrap();
            assert_eq!(error["error"]["code"], "invalid_arguments");
        }
        assert!(!directory.path().join(name).exists(), "{name}");

        // With ./ it is a database path and the server starts.
        let mut child = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .current_dir(directory.path())
            .arg(Path::new(".").join(name))
            .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_PROVIDERS_FILE")
            .env_remove("VLITE_ADMIN_DIR")
            .env("VLITE_AUTH_TOKEN", TOKEN)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            let _ = sender.send(line);
        });
        let mut server = Server {
            child,
            address: String::new(),
        };
        let line = receiver.recv_timeout(Duration::from_secs(120)).unwrap();
        server.address = line
            .trim()
            .strip_prefix("LISTENING http://")
            .expect("startup address")
            .to_owned();
        assert_eq!(server.request("GET", "/ready", Value::Null).0, 200);
        drop(server);
        assert!(directory.path().join(name).is_file());
    }
}

// EPIC-002 (FR-006): `--serve-mode` / `VLITE_SERVE_MODE`.

#[test]
fn serve_mode_values_and_reader_incompatible_options_fail_before_opening() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("modes.vlite");
    assert!(
        fails(&path, &["--serve-mode", "primary"])
            .contains("--serve-mode must be standalone, writer or reader")
    );
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(&path)
        .args(["--insecure-local", "--create-if-missing", "2"])
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_SERVE_MODE", "Reader")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("VLITE_SERVE_MODE must be standalone, writer or reader")
    );
    for args in [
        &["--serve-mode", "reader", "--create-if-missing", "2"][..],
        &["--serve-mode", "reader", "--group-commit"],
        &["--serve-mode", "reader", "--durability", "full"],
        &["--serve-mode", "reader", "--ann-snapshot"],
    ] {
        let error = fails(&path, args);
        assert!(error.contains("--serve-mode reader"), "{args:?}: {error}");
    }
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(&path)
        .args(["--insecure-local", "--serve-mode", "reader"])
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env("VLITE_ADMIN_DIR", directory.path().join("admin"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("VLITE_ADMIN_DIR"));
    assert!(!path.exists());
    assert!(!directory.path().join("admin").exists());
}

#[test]
fn reader_serves_an_existing_file_read_only_and_never_writes_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("replica.vlite");
    let server = Server::start(&path);
    assert_eq!(
        server
            .request("PUT", "/v1/vectors/1", json!({"vector":[1,2]}))
            .0,
        204
    );
    drop(server);
    let bytes = std::fs::read(&path).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(&path)
        .args(["--bind", "127.0.0.1:0"])
        .env_remove("VLITE_AUTH_TOKEN_FILE")
        .env_remove("VLITE_PROVIDERS_FILE")
        .env_remove("VLITE_ADMIN_DIR")
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .env("VLITE_SERVE_MODE", "writer")
        // The flag wins over the environment.
        .args(["--serve-mode", "reader"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        let _ = sender.send(line);
    });
    let mut server = Server {
        child,
        address: String::new(),
    };
    let line = receiver.recv_timeout(Duration::from_secs(120)).unwrap();
    server.address = line
        .trim()
        .strip_prefix("LISTENING http://")
        .expect("startup address")
        .to_owned();
    assert_eq!(server.request("GET", "/ready", Value::Null).0, 200);
    assert_eq!(server.request("GET", "/v1/vectors/1", Value::Null).0, 200);
    let (status, error) = server.request("PUT", "/v1/vectors/2", json!({"vector":[3,4]}));
    assert_eq!(status, 403);
    assert_eq!(error["error"]["code"], "reader_mode");
    let (status, report) = server.request("GET", "/v1/admin/serve-status", Value::Null);
    assert_eq!(status, 200);
    assert_eq!(report["mode"], "reader");
    drop(server);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

/// feature-aca-ha EPIC-004: the gateway commands refuse unsafe or
/// contradictory configuration before opening anything, and never print key
/// material.
#[test]
fn gateway_commands_validate_configuration_and_keep_keys_out_of_output() {
    use sha2::{Digest, Sha256};
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let run_with = |args: &[&std::ffi::OsStr], admin_dir: bool, pin: Option<&std::ffi::OsStr>| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .args(args)
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_ADMIN_DIR")
            .env_remove("VLITE_PROVIDERS_FILE")
            .env_remove("VLITE_GATEWAY_CONFIG_SHA256")
            .env("VLITE_AUTH_TOKEN", TOKEN);
        if admin_dir {
            command.env("VLITE_ADMIN_DIR", root.join("admin"));
        }
        if let Some(pin) = pin {
            command.env("VLITE_GATEWAY_CONFIG_SHA256", pin);
        }
        let output = command.output().unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let run = |args: &[&std::ffi::OsStr], admin_dir: bool| run_with(args, admin_dir, None);
    let os = |text: &'static str| -> &std::ffi::OsStr { text.as_ref() };

    // Key generation: a secret seed file and a public bundle; neither key is
    // printed and existing files are never overwritten.
    let key = root.join("signing.key");
    let bundle = root.join("public.json");
    let keygen = [
        os("gateway-keygen"),
        os("--kid"),
        os("k1"),
        os("--generation"),
        os("1"),
        os("--signing-key-out"),
        key.as_os_str(),
        os("--public-bundle-out"),
        bundle.as_os_str(),
    ];
    let (ok, stdout, stderr) = run(&keygen, false);
    assert!(ok, "{stdout} {stderr}");
    let seed = std::fs::read_to_string(&key).unwrap();
    let public: Value = serde_json::from_slice(&std::fs::read(&bundle).unwrap()).unwrap();
    let public_key = public["keys"][0]["public_key"].as_str().unwrap();
    assert_eq!(public["delivery_generation"], 1);
    assert_eq!(public["keys"][0]["kid"], "k1");
    assert!(!seed.trim().is_empty() && !public.to_string().contains(seed.trim()));
    for text in [&stdout, &stderr] {
        assert!(!text.contains(seed.trim()) && !text.contains(public_key));
    }
    let (ok, _, stderr) = run(&keygen, false);
    assert!(!ok && stderr.contains("exists"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&key).unwrap(), seed);

    // Gateway configuration: bounded, unknown fields refused, every timing
    // input explicit and consistent. Refused before any store is contacted.
    let target = root.join("target.json");
    std::fs::write(
        &target,
        json!({"account":"devstoreaccount1","container":"d","coordination_container":"c",
            "prefix":"p/","endpoint":"http://127.0.0.1:9/devstoreaccount1",
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let base = json!({"bind":"127.0.0.1:0","allow_remote":false,
        "control_state":{"target_file":target,"object":"gateway/state.json"},
        "s_ctl_ms":2000,"poll_interval_ms":200,"max_replicas":2,
        "envelope_lifetime_ms":5000,"public_key_bundle_file":bundle,
        "signing_key_file":key,"active_kid":"k1","readiness_propagation_ms":100,
        "drain_timeout_ms":1000,"max_request_bytes":1048576,"max_in_flight":8,
        "upstream_timeout_ms":1000,"max_buckets":16});
    let config = root.join("gateway.json");
    let gateway = [os("gateway"), os("--config"), config.as_os_str()];
    let require = os("--require-reader-only-qualification");
    let strict = [gateway[0], gateway[1], gateway[2], require];
    for policy in [None, Some("normal"), Some("reader_only_qualification")] {
        let mut value = base.clone();
        if let Some(policy) = policy {
            value["read_policy"] = json!(policy);
        }
        std::fs::write(&config, value.to_string()).unwrap();
        let (ok, stdout, stderr) = run(&strict, false);
        assert!(!ok && !stdout.contains("LISTENING") && !stderr.contains(seed.trim()));
        // The test control target is intentionally unusable. Only a matching
        // policy may proceed to the same connection failure as normal launch.
        if policy == Some("reader_only_qualification") {
            let (_, _, normal_error) = run(&gateway, false);
            assert!(!normal_error.is_empty() && !normal_error.contains("invalid_arguments"));
            assert_eq!(stderr, normal_error);
        } else {
            assert!(
                stderr.contains("gateway_config_invalid")
                    && stderr.contains("reader_only_qualification"),
                "{stderr}"
            );
        }
    }
    for args in [
        vec![gateway[0], require, gateway[1], gateway[2]],
        vec![gateway[0], gateway[1], require],
        vec![gateway[0], gateway[1], gateway[2], require, require],
        vec![
            gateway[0],
            gateway[1],
            gateway[2],
            os("--require-reader-only-qualification=true"),
        ],
    ] {
        let (ok, stdout, stderr) = run(&args, false);
        assert!(
            !ok && stdout.is_empty() && stderr.contains("invalid_arguments"),
            "{stderr}"
        );
    }
    // ITEM-010: a synthetic, ledger-observed launch may add one distinct
    // trailing flag after the strict one. It then requires a plain
    // VLITE_GATEWAY_CONFIG_SHA256: the lowercase hex SHA-256 of the exact
    // configuration bytes read, compared before they are parsed or any file
    // they name is opened. The variable is refused without the flag, every
    // pin refusal is one fixed message, and no digest is ever printed.
    let pin_flag = os("--require-gateway-config-pin");
    let pinned = [gateway[0], gateway[1], gateway[2], require, pin_flag];
    let mut qualified = base.clone();
    qualified["read_policy"] = json!("reader_only_qualification");
    let exact = qualified.to_string();
    std::fs::write(&config, &exact).unwrap();
    let sha = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let digest = sha(exact.as_bytes());
    let (_, _, strict_error) = run(&strict, false);
    let (ok, stdout, stderr) = run_with(&pinned, false, Some(digest.as_ref()));
    assert!(!ok && !stdout.contains("LISTENING") && !stderr.contains(&digest));
    assert_eq!(stderr, strict_error);
    let refused = |args: &[&std::ffi::OsStr], pin: Option<&std::ffi::OsStr>| {
        let (ok, stdout, stderr) = run_with(args, false, pin);
        assert!(!ok && stdout.is_empty(), "{stdout}");
        assert!(!stderr.contains(&digest), "{stderr}");
        assert!(!stderr.contains(&digest.to_ascii_uppercase()), "{stderr}");
        assert!(!stderr.contains(seed.trim()), "{stderr}");
        stderr
    };
    let mut flipped = digest.clone().into_bytes();
    flipped[63] = if flipped[63] == b'0' { b'1' } else { b'0' };
    let flipped = String::from_utf8(flipped).unwrap();
    let malformed = [
        String::new(),
        digest[..63].to_owned(),
        format!("{digest}0"),
        digest.to_ascii_uppercase(),
        flipped,
        format!("{digest}\n"),
        format!(" {digest}"),
        format!("sha256:{digest}"),
        "g".repeat(64),
    ];
    let mut messages = vec![refused(&pinned, None)];
    for pin in &malformed {
        messages.push(refused(&pinned, Some(pin.as_ref())));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let non_unicode = std::ffi::OsStr::from_bytes(b"\xff");
        messages.push(refused(&pinned, Some(non_unicode)));
        messages.push(refused(&strict, Some(non_unicode)));
    }
    // A pin set where the launch did not ask for one is never ignored.
    for args in [&gateway[..], &strict[..]] {
        messages.push(refused(args, Some(digest.as_ref())));
        messages.push(refused(args, Some("".as_ref())));
    }
    // One changed byte, even a trailing newline JSON accepts, is refused; the
    // pin of the bytes actually read launches like the unpinned strict form.
    for changed in [
        format!("{exact}\n"),
        exact.replacen("\"max_in_flight\":8", "\"max_in_flight\":9", 1),
    ] {
        assert_ne!(changed, exact);
        std::fs::write(&config, &changed).unwrap();
        let stderr = refused(&pinned, Some(digest.as_ref()));
        assert!(!stderr.contains(&sha(changed.as_bytes())), "{stderr}");
        messages.push(stderr);
        let own = sha(changed.as_bytes());
        let (_, _, stderr) = run_with(&pinned, false, Some(own.as_ref()));
        assert_eq!(stderr, strict_error);
    }
    // Checked before parsing, and before any file the configuration names
    // is opened: a mismatch wins over unparsable bytes or a missing key.
    let mut missing_key = qualified.clone();
    missing_key["signing_key_file"] = json!(root.join("missing.key"));
    for (bytes, later) in [
        ("{not json".to_owned(), "gateway_config_invalid"),
        (missing_key.to_string(), "signing key"),
    ] {
        std::fs::write(&config, &bytes).unwrap();
        messages.push(refused(&pinned, Some(digest.as_ref())));
        let own = sha(bytes.as_bytes());
        let stderr = refused(&pinned, Some(own.as_ref()));
        assert!(
            stderr.contains(later) && !stderr.contains("VLITE_GATEWAY_CONFIG_SHA256"),
            "{stderr}"
        );
    }
    assert!(
        messages[0].contains("gateway_config_invalid")
            && messages[0].contains("VLITE_GATEWAY_CONFIG_SHA256"),
        "{}",
        messages[0]
    );
    assert!(messages.iter().all(|message| message == &messages[0]));
    // Only the exact ordered form is accepted.
    std::fs::write(&config, &exact).unwrap();
    for args in [
        vec![gateway[0], gateway[1], gateway[2], pin_flag],
        vec![gateway[0], gateway[1], gateway[2], pin_flag, require],
        vec![
            gateway[0], gateway[1], gateway[2], require, pin_flag, pin_flag,
        ],
        vec![
            gateway[0], gateway[1], gateway[2], require, require, pin_flag,
        ],
        vec![gateway[0], gateway[1], pin_flag, require],
        vec![gateway[0], gateway[1], pin_flag],
        vec![gateway[0], pin_flag, gateway[1], gateway[2], require],
        vec![
            gateway[0],
            gateway[1],
            gateway[2],
            require,
            os("--require-gateway-config-pin=true"),
        ],
        vec![
            gateway[0],
            gateway[1],
            gateway[2],
            require,
            os("--Require-Gateway-Config-Pin"),
        ],
    ] {
        let stderr = refused(&args, Some(digest.as_ref()));
        assert!(stderr.contains("invalid_arguments"), "{stderr}");
    }
    let mutate = |change: &dyn Fn(&mut Value)| {
        let mut value = base.clone();
        change(&mut value);
        std::fs::write(&config, value.to_string()).unwrap();
        let (ok, stdout, stderr) = run(&gateway, false);
        assert!(!ok, "{stdout}");
        assert!(!stdout.contains("LISTENING"), "{stdout}");
        assert!(!stderr.contains(seed.trim()), "{stderr}");
        stderr
    };
    for change in [
        &(|v: &mut Value| v["surprise"] = json!(true)) as &dyn Fn(&mut Value),
        &|v| v["control_state"]["extra"] = json!(1),
        &|v| {
            v.as_object_mut().unwrap().remove("s_ctl_ms");
        },
        &|v| v["poll_interval_ms"] = json!(2000),
        &|v| v["poll_interval_ms"] = json!(0),
        &|v| v["max_replicas"] = json!(0),
        &|v| v["envelope_lifetime_ms"] = json!(0),
        &|v| v["drain_timeout_ms"] = json!(0),
        &|v| v["max_request_bytes"] = json!(0),
        &|v| v["bind"] = json!("0.0.0.0:0"),
        &|v| v["active_kid"] = json!("k9"),
        &|v| v["signing_key_file"] = json!(bundle),
        &|v| v["control_state"]["object"] = json!("../escape"),
        &|v| v["control_state"]["object"] = json!("owner.json"),
    ] {
        let stderr = mutate(change);
        assert!(stderr.contains("gateway_config_invalid"), "{stderr}");
    }
    // OD-004: the opt-in `dashboard` block is as strict, and neither the
    // users export nor the session key reaches the output.
    let hash = format!(
        "$argon2id$v=19$m=19456,t=2,p=1${}${}",
        "A".repeat(22),
        "A".repeat(43)
    );
    let export = |role: &str, tenant: Value| {
        json!({"schema":1,"users":[{"id":"11111111111111111111111111111111",
            "username":"alice","role":role,"tenant_id":tenant,"disabled":false,
            "must_change_password":false,"password":hash,"created_unix_ms":1,
            "updated_unix_ms":1,"version":1}]})
        .to_string()
    };
    let tenant_users = root.join("dashboard-users.json");
    std::fs::write(
        &tenant_users,
        export("viewer", json!("0123456789abcdef0123456789abcdef")),
    )
    .unwrap();
    let admin_users = root.join("dashboard-admins.json");
    std::fs::write(&admin_users, export("super_admin", Value::Null)).unwrap();
    let session_key = root.join("dashboard-session.key");
    let secret = "KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=";
    std::fs::write(&session_key, secret).unwrap();
    let short_key = root.join("dashboard-short.key");
    std::fs::write(&short_key, "c2hvcnQtc2Vzc2lvbi1rZXk=").unwrap();
    let dashboard = |users: &std::path::Path, key: &std::path::Path, extra: Value| {
        let mut block = json!({"users_file":users,"session_key_file":key});
        block
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let stderr = mutate(&|v: &mut Value| v["dashboard"] = block.clone());
        assert!(stderr.contains("gateway_config_invalid"), "{stderr}");
        for secret in [secret, "c2hvcnQtc2Vzc2lvbi1rZXk", hash.as_str()] {
            assert!(!stderr.contains(secret), "{stderr}");
        }
        stderr
    };
    let cases: [(&std::path::Path, &std::path::Path, Value, &str); 6] = [
        (
            &tenant_users,
            &session_key,
            json!({"surprise":true}),
            "unknown field `surprise`",
        ),
        (
            &root.join("missing.json"),
            &session_key,
            json!({}),
            "dashboard users file",
        ),
        (&admin_users, &session_key, json!({}), "super admins"),
        (&tenant_users, &short_key, json!({}), "at least 32"),
        (
            &tenant_users,
            &root.join("missing.key"),
            json!({}),
            "dashboard session key",
        ),
        (
            &tenant_users,
            &session_key,
            json!({"lifetime_ms":1000}),
            "dashboard.lifetime_ms",
        ),
    ];
    for (users, key, extra, expected) in cases {
        let stderr = dashboard(users, key, extra);
        assert!(stderr.contains(expected), "{expected}: {stderr}");
    }
    std::fs::write(&config, vec![b' '; 70 * 1024]).unwrap();
    let (ok, _, stderr) = run(&gateway, false);
    assert!(!ok && stderr.contains("gateway_config_invalid"), "{stderr}");
    let (ok, _, stderr) = run(&[os("gateway"), os("--config")], false);
    assert!(!ok && !stderr.is_empty());
    let (ok, _, stderr) = run(
        &[
            os("gateway"),
            os("--config"),
            config.as_os_str(),
            os("--bind"),
        ],
        false,
    );
    assert!(!ok && !stderr.is_empty());

    // A gateway-trusted backend refuses options that would add another
    // authority next to the envelope, before creating the database.
    let trust = root.join("trust.json");
    let trust_base = json!({"audience":"shared-pool","public_key_bundle_file":bundle,
        "control_state":{"target_file":target,"object":"gateway/state.json"},
        "s_ctl_ms":2000,"poll_interval_ms":200,"skew_ms":1000,"max_lifetime_ms":5000,
        "readiness_propagation_ms":100});
    std::fs::write(&trust, trust_base.to_string()).unwrap();
    let database = root.join("backend.vlite");
    let backend = |extra: &[&std::ffi::OsStr], admin_dir: bool| {
        let mut args = vec![
            database.as_os_str(),
            os("--create-if-missing"),
            os("2"),
            os("--bind"),
            os("127.0.0.1:0"),
            os("--gateway-trust-file"),
            trust.as_os_str(),
        ];
        args.extend_from_slice(extra);
        run(&args, admin_dir)
    };
    for (extra, admin_dir) in [
        (vec![os("--insecure-local")], false),
        (vec![os("--grpc-bind"), os("127.0.0.1:0")], false),
        (vec![], true),
    ] {
        let (ok, stdout, stderr) = backend(&extra, admin_dir);
        assert!(!ok && !stdout.contains("LISTENING"), "{extra:?} {stderr}");
    }
    for change in [
        &(|v: &mut Value| v["surprise"] = json!(true)) as &dyn Fn(&mut Value),
        &|v| v["poll_interval_ms"] = json!(5000),
        &|v| v["max_lifetime_ms"] = json!(0),
        &|v| {
            v.as_object_mut().unwrap().remove("skew_ms");
        },
    ] {
        let mut value = trust_base.clone();
        change(&mut value);
        std::fs::write(&trust, value.to_string()).unwrap();
        let (ok, _, stderr) = backend(&[], false);
        assert!(!ok && stderr.contains("gateway_trust_invalid"), "{stderr}");
    }
    // design-tenant-provisioning ITEM-006: deciding from the tenant's control
    // projection is opt-in by `control_projection`, exclusive with
    // `control_state`. Even without a clock proof, startup reads the
    // projection to check for a pending validation admission. An unreachable
    // store must refuse before creating the database or opening a listener.
    let projection_target = root.join("projection-target.json");
    std::fs::write(
        &projection_target,
        json!({"account":"devstoreaccount1","container":"data","coordination_container":"coord",
            "prefix":"p/","endpoint":"http://127.0.0.1:9/devstoreaccount1",
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let shared_key = root.join("shared.key");
    std::fs::write(&shared_key, "a2V5").unwrap();
    let mut projection = trust_base.clone();
    projection.as_object_mut().unwrap().remove("control_state");
    projection["control_projection"] = json!({"store":{"target_file":projection_target,
        "object":"gateway/projection-t.json","shared_key_file":shared_key},
        "tenant":"0123456789abcdef0123456789abcdef"});
    std::fs::write(&trust, projection.to_string()).unwrap();
    let (ok, stdout, stderr) = backend(&[], false);
    assert!(!ok && !stdout.contains("LISTENING"), "{stderr}");
    assert!(stderr.contains("projection_unavailable"), "{stderr}");
    for change in [
        &(|v: &mut Value| v["control_state"] = trust_base["control_state"].clone())
            as &dyn Fn(&mut Value),
        &|v| v["control_projection"]["tenant"] = json!("0123"),
        &|v| v["control_projection"]["clock_uncertainty_ms"] = json!(500),
    ] {
        let mut value = projection.clone();
        change(&mut value);
        std::fs::write(&trust, value.to_string()).unwrap();
        let (ok, _, stderr) = backend(&[], false);
        assert!(!ok && stderr.contains("gateway_trust_invalid"), "{stderr}");
    }
    assert!(!database.exists(), "nothing is created on a refused start");

    std::fs::write(&trust, trust_base.to_string()).unwrap();
    vlite::Database::create(&database, 2)
        .unwrap()
        .close()
        .unwrap();
    let (ok, stdout, stderr) = run(
        &[
            database.as_os_str(),
            os("--bind"),
            os("127.0.0.1:0"),
            os("--gateway-trust-file"),
            trust.as_os_str(),
            os("--serve-mode"),
            os("reader"),
        ],
        false,
    );
    assert!(!ok && !stdout.contains("LISTENING"), "{stderr}");
    assert!(
        !stderr.contains("cannot be used with --serve-mode reader"),
        "{stderr}"
    );
    assert!(stderr.contains("control state store"), "{stderr}");

    // control-state refuses unknown or duplicate flags and conflicting
    // mutations before touching the store or the admin directory.
    for args in [
        vec![os("control-state"), os("publish")],
        vec![os("control-state"), os("rotate")],
        vec![
            os("control-state"),
            os("update"),
            os("--target-file"),
            target.as_os_str(),
            os("--object"),
            os("o.json"),
            os("--admin-dir"),
            root.as_os_str(),
            os("--suspend-tenant"),
            os("a"),
            os("--resume-tenant"),
            os("a"),
        ],
        vec![
            os("control-state"),
            os("publish"),
            os("--target-file"),
            target.as_os_str(),
            os("--target-file"),
            target.as_os_str(),
        ],
    ] {
        let (ok, stdout, stderr) = run(&args, false);
        assert!(!ok && stdout.is_empty() && !stderr.is_empty(), "{args:?}");
    }
}

/// The managed tenant deployment REST routes are served only with an
/// explicit `--tenant-deployments-file`; every unusable combination is
/// refused before a database is created, and nothing contacts the store
/// (a closed loopback port) for a request it can refuse locally.
#[test]
fn tenant_deployment_routes_are_opt_in_and_refused_before_creating_a_database() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let target = root.join("target.json");
    std::fs::write(
        &target,
        json!({"account":"devstoreaccount1","container":"data","coordination_container":"coord",
            "prefix":"p/","endpoint":"http://127.0.0.1:9/devstoreaccount1",
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let key = root.join("key");
    std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
    let config = root.join("tenant-deployments.json");
    std::fs::write(
        &config,
        json!({"target_file": target, "object": "control/state.json", "shared_key_file": key})
            .to_string(),
    )
    .unwrap();
    let invalid = root.join("invalid.json");
    std::fs::write(
        &invalid,
        json!({"target_file": target, "unknown": 1}).to_string(),
    )
    .unwrap();
    let admin = root.join("admin");
    let command = |path: &Path, args: &[&std::ffi::OsStr], admin_dir: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .arg(path)
            .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
            .args(args)
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_ADMIN_DIR")
            .env_remove("VLITE_PROVIDERS_FILE")
            .env("VLITE_AUTH_TOKEN", TOKEN);
        if admin_dir {
            command.env("VLITE_ADMIN_DIR", &admin);
        }
        command
    };
    let flag: &std::ffi::OsStr = "--tenant-deployments-file".as_ref();
    let refused = root.join("refused.vlite");
    for (args, admin_dir, expected) in [
        (
            vec![flag, config.as_os_str()],
            false,
            "--tenant-deployments-file needs VLITE_ADMIN_DIR",
        ),
        (
            vec![flag, config.as_os_str(), "--insecure-local".as_ref()],
            true,
            "--tenant-deployments-file cannot be used with --insecure-local",
        ),
        (
            vec![
                flag,
                config.as_os_str(),
                "--durability".as_ref(),
                "none".as_ref(),
            ],
            true,
            "--tenant-deployments-file cannot be used with --durability none",
        ),
        (
            vec![flag, invalid.as_os_str()],
            true,
            "tenant_deployments_invalid",
        ),
        (
            vec![flag, config.as_os_str(), flag, config.as_os_str()],
            true,
            "\"usage: ",
        ),
    ] {
        let mut command = command(&refused, &args, admin_dir);
        if args.contains(&"--insecure-local".as_ref()) {
            command.env_remove("VLITE_AUTH_TOKEN");
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{args:?}");
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        assert!(!refused.exists(), "{args:?}");
    }

    let start = |path: &Path, args: &[&std::ffi::OsStr]| {
        let mut child = command(path, args, true)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .trim()
            .strip_prefix("LISTENING http://")
            .unwrap_or_else(|| panic!("startup address: {line:?}"))
            .to_owned();
        Server { child, address }
    };
    let status = "/v1/admin/tenant-deployment-operations/not-an-operation";
    // Default: the routes exist but answer unconfigured.
    let server = start(&root.join("default.vlite"), &[]);
    let (code, body) = server.request("GET", status, Value::Null);
    assert_eq!(code, 409, "{body}");
    assert_eq!(body["error"]["code"], "tenant_deployments_not_configured");
    drop(server);
    // Opted in: the same request reaches the operation surface.
    let server = start(&root.join("served.vlite"), &[flag, config.as_os_str()]);
    let (code, body) = server.request("GET", status, Value::Null);
    assert_eq!(code, 404, "{body}");
    assert_eq!(body["error"]["code"], "operation_not_found");
    // The server holds the admin directory: the offline CLI is refused.
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args([
            "tenant-deployment",
            "status",
            "--operation",
            "0",
            "--object",
        ])
        .arg("control/state.json")
        .arg("--target-file")
        .arg(&target)
        .arg("--admin-dir")
        .arg(&admin)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("admin_dir_busy"));
}

/// DD-009 decision 23(a), condition 1: the transfer verbs connect the
/// target's coordination store only through the files they are given
/// (`connect_explicit`). An emulator target without
/// --authority-shared-key-file is refused although
/// VLITE_CLOUD_BACKUP_SHARED_KEY_FILE names a key; given explicitly, the
/// same key connects and the command goes on to its admin directory check.
/// The target's port is closed: no request is sent either way.
#[test]
fn tenant_deployment_transfer_verbs_take_no_ambient_shared_key() {
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("target.json");
    std::fs::write(
        &target,
        json!({"account":"devstoreaccount1","container":"data","coordination_container":"coord",
            "prefix":"p/","endpoint":"http://127.0.0.1:9/devstoreaccount1",
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let key = directory.path().join("key");
    std::fs::write(&key, "c2VjcmV0LWtleS1ub3QtZWNob2Vk").unwrap();
    let transfer_report = |explicit: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", &key)
            .args(["tenant-deployment", "transfer-report", "--tenant"])
            .arg("0123456789abcdef0123456789abcdef")
            .arg("--authority-target-file")
            .arg(&target);
        if explicit {
            command.arg("--authority-shared-key-file").arg(&key);
        }
        let output = command
            .arg("--target-file")
            .arg(&target)
            .args(["--object", "control/state.json", "--admin-dir"])
            .arg(directory.path().join("missing-admin"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let ambient = transfer_report(false);
    assert!(
        ambient.contains("emulator_shared_key needs a shared key file"),
        "{ambient}"
    );
    let explicit = transfer_report(true);
    assert!(
        explicit.contains("--admin-dir must be an existing admin directory"),
        "{explicit}"
    );
}

/// CR-S3-3 (DD-009 S2 section 1): a disposable-v1 writer requires
/// --archive-policy-file and refuses VLITE_ADMIN_DIR, selected by the flag or
/// by VLITE_WRITER_PROFILE, before anything is created or contacted.
#[test]
fn disposable_writer_requires_an_archive_policy_and_refuses_the_admin_directory() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("writer-images");
    let admin = directory.path().join("admin");
    let target = directory.path().join("target.json");
    let policy = directory.path().join("policy.json");
    let target_value = json!({"account":"devstoreaccount1","container":"data",
        "coordination_container":"coord","prefix":"p/",
        "endpoint":"http://127.0.0.1:9/devstoreaccount1","auth":"emulator_shared_key"});
    std::fs::write(&target, target_value.to_string()).unwrap();
    std::fs::write(
        &policy,
        json!({"target": target_value, "enabled": true, "drill_every": 0,
            "archive": {"enabled": true},
            "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576}})
        .to_string(),
    )
    .unwrap();
    let refused = |by_flag: bool, with_policy: bool, admin_dir: bool, expected: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        if by_flag {
            command.args(["--writer-profile", "disposable-v1"]);
        }
        command
            .arg("--writer-image-root")
            .arg(&root)
            .args(["--serve-mode", "writer", "--insecure-local"])
            .arg("--authority-target-file")
            .arg(&target)
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_PROVIDERS_FILE")
            .env_remove("VLITE_SERVE_MODE")
            .env_remove("VLITE_ADMIN_DIR")
            .env_remove("VLITE_WRITER_PROFILE");
        if with_policy {
            command.arg("--archive-policy-file").arg(&policy);
        }
        if !by_flag {
            command.env("VLITE_WRITER_PROFILE", "disposable-v1");
        }
        if admin_dir {
            command.env("VLITE_ADMIN_DIR", &admin);
        }
        let output = command.output().unwrap();
        assert!(!output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let error: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let error = error["error"].as_str().unwrap();
        assert!(error.starts_with("invalid_arguments: "), "{error}");
        assert!(error.contains(expected), "{error}");
    };
    let no_policy = "--writer-profile disposable-v1 requires --archive-policy-file";
    let no_admin = "--writer-profile disposable-v1 cannot be used with VLITE_ADMIN_DIR";
    for by_flag in [true, false] {
        refused(by_flag, false, false, no_policy);
        refused(by_flag, true, true, no_admin);
    }
    let mut left: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(left, ["policy.json", "target.json"], "nothing was created");
}

/// Server launch flags as listed by `vlite-server --help`.
fn help_server_flags(stdout: &str) -> Vec<String> {
    let lines: Vec<&str> = stdout
        .lines()
        .filter(|line| line.starts_with("server flags: "))
        .collect();
    assert_eq!(lines.len(), 1, "{stdout}");
    lines[0]["server flags: ".len()..]
        .split(' ')
        .map(str::to_owned)
        .collect()
}

#[test]
fn help_alone_prints_usage_and_server_flags_without_opening_or_creating_anything() {
    let directory = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg("--help")
        .current_dir(directory.path())
        // Settings that would otherwise be read or refused must be ignored.
        .env("VLITE_SERVE_MODE", "invalid")
        .env("VLITE_AUTH_TOKEN", "short")
        .env("VLITE_ADMIN_DIR", directory.path().join("admin"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.starts_with("usage: vlite-server <database-path> "),
        "{stdout}"
    );
    let flags = help_server_flags(&stdout);
    assert!(!flags.is_empty());
    let mut sorted = flags.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), flags.len(), "duplicate flag in {flags:?}");
    for flag in &flags {
        assert!(
            flag.len() > 2 && flag.starts_with("--") && !flag[2..].contains(char::is_whitespace),
            "{flag}"
        );
    }
    for required in [
        "--serve-mode",
        "--gateway-trust-file",
        "--authority-target-file",
        "--authority-binding",
        "--archive-policy-file",
        "--archive-before-ack",
        "--reader-apply-file",
        "--writer-profile",
        "--writer-image-root",
        "--writer-image-capacity-file",
    ] {
        assert!(flags.iter().any(|flag| flag == required), "{required}");
    }
    // DD-009 S2 section 1, with slice C's capacity file (decision 24(d)): the
    // frozen help text ends the writer authority line.
    let writer_authority = stdout
        .lines()
        .find(|line| line.starts_with("Writer authority: "))
        .unwrap();
    assert!(
        writer_authority.ends_with("; [--writer-profile legacy|disposable-v1 | VLITE_WRITER_PROFILE] [--writer-image-root <dir>] [--writer-image-capacity-file <json>] (disposable-v1 only; it requires both: the capacity file is its measured capacity profile, vlite.writer-image-capacity/1, with no environment variable)"),
        "{writer_authority}"
    );
    assert_eq!(
        std::fs::read_dir(directory.path()).unwrap().count(),
        0,
        "--help created something"
    );
}

#[test]
fn help_is_recognized_only_as_the_sole_argument() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("db.vlite");
    // After a database path, --help stays an unknown option.
    let stderr = fails(&path, &["--create-if-missing", "2", "--help"]);
    assert!(stderr.contains("usage: vlite-server"), "{stderr}");
    assert!(!path.exists());
    // With more arguments, --help stays the database path, as before.
    for extra in [&["--bogus"][..], &["--help"], &["--durability", "bogus"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .arg("--help")
            .args(extra)
            .current_dir(directory.path())
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_PROVIDERS_FILE")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{extra:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{extra:?}: {output:?}");
    }
    // `-h` and `help` are not aliases.
    for alias in ["-h", "help", "--HELP"] {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .arg(alias)
            .current_dir(directory.path())
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_PROVIDERS_FILE")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{alias}: {output:?}");
        assert!(!String::from_utf8_lossy(&output.stdout).contains("server flags: "));
    }
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn help_server_flags_match_the_launch_parser_exactly() {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let mut listed = help_server_flags(&stdout);
    listed.sort();

    // Every quoted `--flag` literal in the launch parser `config()`.
    let source = include_str!("../src/bin/vlite-server.rs");
    let start = source.find("\nfn config() -> Result<Config").unwrap();
    let end = start
        + source[start..]
            .find("_ => return Err(USAGE.into()),")
            .unwrap();
    let mut parsed: Vec<String> = source[start..end]
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|literal| {
            literal.len() > 2
                && literal.starts_with("--")
                && literal[2..]
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
        .map(str::to_owned)
        .collect();
    parsed.sort();
    parsed.dedup();
    assert_eq!(listed, parsed);

    // Each listed flag is documented in the usage text and accepted by the
    // parser: an unknown option fails with the bare usage text, while a listed
    // flag, alone or with a value, gets past the parser's unknown-option arm.
    let usage = stdout.split("\nserver flags: ").next().unwrap();
    let strict_gateway = "gateway --config <json> [--require-reader-only-qualification]";
    assert!(usage.contains(strict_gateway));
    // ITEM-010: the synthetic configuration pin is explained once, only as a
    // trailing addition to the strict form, and matches the gateway parser's
    // own usage; neither gateway flag is a server launch flag.
    assert!(
        usage.contains(&format!(
            "{strict_gateway} (synthetic launch-ledger-observed runs only: --require-gateway-config-pin directly after it requires VLITE_GATEWAY_CONFIG_SHA256, the lowercase hex SHA-256 of the exact configuration file bytes, which the gateway refuses without that flag)"
        )),
        "{usage}"
    );
    for gateway_only in [
        "--require-gateway-config-pin",
        "VLITE_GATEWAY_CONFIG_SHA256",
    ] {
        assert_eq!(usage.matches(gateway_only).count(), 1, "{gateway_only}");
    }
    let gateway = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args(["gateway", "--require-gateway-config-pin"])
        .output()
        .unwrap();
    assert!(!gateway.status.success() && gateway.stdout.is_empty());
    assert!(
        String::from_utf8(gateway.stderr).unwrap().contains(
            "invalid_arguments: usage: vlite-server gateway --config <json> [--require-reader-only-qualification [--require-gateway-config-pin]]"
        )
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("missing.vlite");
    let bare_usage = |stderr: &str| stderr.contains("usage: vlite-server <database-path>");
    assert!(bare_usage(&fails(&path, &["--not-a-server-flag"])));
    for gateway_only in [
        "--require-reader-only-qualification",
        "--require-gateway-config-pin",
    ] {
        assert!(!listed.iter().any(|flag| flag == gateway_only));
        assert!(bare_usage(&fails(&path, &[gateway_only])), "{gateway_only}");
    }
    for flag in &listed {
        // A whole token: not a prefix of a longer flag such as
        // --group-commit-requests, nor the tail of another word.
        let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_';
        let documented = usage.match_indices(flag.as_str()).any(|(at, _)| {
            let before = usage.as_bytes().get(at.wrapping_sub(1)).copied();
            let after = usage.as_bytes().get(at + flag.len()).copied();
            !before.is_some_and(word) && !after.is_some_and(word)
        });
        assert!(documented, "{flag} is not documented");
        // `fails` already passes --insecure-local, so repeating it is refused.
        if flag != "--insecure-local" {
            assert!(
                !bare_usage(&fails(&path, &[flag.as_str()]))
                    || !bare_usage(&fails(&path, &[flag.as_str(), "x"])),
                "{flag} is not parsed"
            );
        }
    }
    assert!(!path.exists());
}

/// CR-S5-S2b and the DD-009 seed-publish wiring: the `authority` usage lists
/// exactly the flags its parser accepts and marks the ones only some verbs
/// accept, `--writer-profile` and the seed-publish flags among them: each
/// verb accepts the unmarked flags and its own `<verb> only` ones, and
/// refuses every other listed flag as not its option.
#[test]
fn authority_usage_lists_exactly_the_flags_each_verb_accepts() {
    let error = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        line["error"].as_str().unwrap().to_owned()
    };
    let flags = |text: &str| {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|word| word.starts_with("--"))
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let usage = error(&["authority"]);
    let usage = usage.split("; usage: ").nth(1).expect("usage").to_owned();
    // DD-009 S7 bootstrap: `prepare-transfer` exists only in fault-barrier
    // builds (a_release_build_refuses_authority_prepare_transfer_...).
    let barriers = cfg!(feature = "ha-fault-barriers");
    assert!(
        usage.starts_with(if barriers {
            "vlite-server authority init|show|seed-publish|prepare-transfer "
        } else {
            "vlite-server authority init|show|seed-publish "
        }),
        "{usage}"
    );
    assert!(
        usage.contains("[init only: --writer-profile legacy|disposable-v1]"),
        "{usage}"
    );
    let listed = flags(&usage);
    // WP-B1: the seed-only approval pair is listed too.
    let mut expected = vec![
        "--approve-no-readers",
        "--archive-policy-file",
        "--authority-binding",
        "--dimensions",
        "--installation-id",
        "--lineage",
        "--scope-id",
        "--seed-id",
        "--shared-key-file",
        "--staging-dir",
        "--target-file",
        "--tenant-id",
        "--writer-profile",
    ];
    if barriers {
        expected.extend(["--expected-epoch", "--expected-etag", "--expected-revision"]);
        expected.sort_unstable();
    }
    assert_eq!(
        listed.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    let verbs: &[&str] = if barriers {
        &["init", "show", "seed-publish", "prepare-transfer"]
    } else {
        &["init", "show", "seed-publish"]
    };
    // The flags of every `[<verb> only ...]` bracket of that verb.
    let only = |verb: &str| {
        usage
            .split('[')
            .filter(|part| part.starts_with(&format!("{verb} only")))
            .flat_map(|part| flags(part.split(']').next().unwrap()))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let marked: std::collections::BTreeSet<_> = verbs.iter().flat_map(|verb| only(verb)).collect();
    for &verb in verbs {
        let own = only(verb);
        for flag in &listed {
            let accepted = !marked.contains(flag) || own.contains(flag);
            let refused = error(&["authority", verb, flag.as_str(), "x"]);
            assert_eq!(
                refused.contains("argument 1 is not an option of this command"),
                !accepted,
                "{verb} {flag}: {refused}"
            );
        }
    }
}

/// DD-009 S5 23(c), wired by S2: `authority seed-publish` is an offline
/// operator command. It refuses the protocol's own outputs, an unreadable
/// target and a policy for another target before anything is seeded or
/// any store is contacted, and it exits without serving.
#[test]
fn authority_seed_publish_refuses_before_any_effect_and_exits_without_serving() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name).to_str().unwrap().to_owned();
    std::fs::create_dir(directory.path().join("staging")).unwrap();
    let target = json!({"account":"devstoreaccount1","container":"vlite-data",
        "coordination_container":"vlite-meta","prefix":"seed/",
        "endpoint":"http://127.0.0.1:1/devstoreaccount1","auth":"emulator_shared_key"});
    std::fs::write(path("target.json"), target.to_string()).unwrap();
    // The published Azurite development key, not a credential.
    std::fs::write(
        path("emulator.key"),
        "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
    )
    .unwrap();
    let mut foreign = target.clone();
    foreign["prefix"] = json!("other/");
    std::fs::write(
        path("policy.json"),
        json!({"target": foreign, "enabled": true, "drill_every": 0,
            "archive": {"enabled": true, "interval_secs": 60},
            "disposable_writer": {"max_unarchived_commits": 8, "max_unarchived_bytes": 1048576}})
        .to_string(),
    )
    .unwrap();
    let args = [
        "authority".to_owned(),
        "seed-publish".into(),
        "--target-file".into(),
        path("target.json"),
        "--shared-key-file".into(),
        path("emulator.key"),
        "--installation-id".into(),
        "fedcba9876543210".into(),
        "--scope-id".into(),
        "scope".into(),
        "--archive-policy-file".into(),
        path("policy.json"),
        "--staging-dir".into(),
        path("staging"),
        "--seed-id".into(),
        "0123456789abcdef0123456789abcdef".into(),
        "--dimensions".into(),
        "3".into(),
    ];
    let refused = |extra: &[&str], says: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .args(&args)
            .args(extra)
            .env_remove("VLITE_ADMIN_DIR")
            .env_remove("VLITE_AUTH_TOKEN")
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_SERVE_MODE")
            .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{extra:?}: {output:?}");
        assert!(output.stdout.is_empty(), "{extra:?}: {output:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        let error = line["error"].as_str().unwrap();
        assert!(error.starts_with(says), "{extra:?}: {error}");
    };
    for flag in ["--lineage", "--writer-id", "--bind"] {
        refused(
            &[flag, "0123456789abcdef"],
            "invalid_arguments: argument 17 is not an option of this command",
        );
    }
    refused(&[], "writer_authority_target_mismatch: ");
    std::fs::remove_file(path("target.json")).unwrap();
    refused(&[], "invalid_target: ");
    assert_eq!(
        std::fs::read_dir(directory.path().join("staging"))
            .unwrap()
            .count(),
        0,
        "nothing was seeded"
    );
}

/// DD-009 S7 bootstrap: `authority prepare-transfer` exists only in test and
/// fault-barrier builds. A release build refuses it as an unknown verb
/// before it reads any argument or target, and neither the `authority` usage
/// nor `--help` names it.
#[cfg(not(feature = "ha-fault-barriers"))]
#[test]
fn a_release_build_refuses_authority_prepare_transfer_as_an_unknown_verb() {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args([
            "authority",
            "prepare-transfer",
            "--target-file",
            "missing-target.json",
            "--expected-epoch",
            "1",
            "--expected-revision",
            "0123456789abcdef0123456789abcdef",
            "--expected-etag",
            "\"0x1\"",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
    let error = line["error"].as_str().unwrap();
    assert!(
        error.starts_with(
            "invalid_arguments: the verb must be init, show or seed-publish; usage: vlite-server authority init|show|seed-publish "
        ),
        "{error}"
    );
    for absent in ["prepare-transfer", "--expected-"] {
        assert!(!error.contains(absent), "{error}");
    }
    let help = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success(), "{help:?}");
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(
        help.contains("vlite-server authority init|show|seed-publish "),
        "{help}"
    );
    assert!(!help.contains("prepare-transfer"), "{help}");
}

/// DD-009 S7 bootstrap (fault-barrier builds): `authority prepare-transfer`
/// through the binary, against a fake Blob endpoint.
#[cfg(feature = "ha-fault-barriers")]
mod prepare_transfer {
    use super::*;
    use std::net::{SocketAddr, TcpListener};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const REVISION: &str = "0123456789abcdef0123456789abcdef";
    const ETAG: &str = "\"0x8D0000000000001\"";
    const RECORD: &str = "/devstoreaccount1/vlite-meta/boot/authority.json";

    /// How [`FakeBlob`] treats the first PUT.
    #[derive(Clone, Copy, PartialEq)]
    enum OnPut {
        /// A conditional write: applied when its `If-Match` is the current
        /// ETag, else 412.
        Apply,
        /// Read whole, then its connection is closed unanswered, as is every
        /// request after it: the answer and every readback are lost.
        Lose,
    }

    struct State {
        body: Vec<u8>,
        etag: String,
        lost: bool,
        log: Vec<String>,
    }

    /// A Blob endpoint holding one valid E=1 disposable-v1 authority record,
    /// served one request per connection. It logs each request's method and
    /// path.
    struct FakeBlob {
        address: SocketAddr,
        state: Arc<Mutex<State>>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl FakeBlob {
        fn start(on_put: OnPut) -> Self {
            let record = json!({"schema":"vlite.writer-authority/1",
                "installation_id":"installation","scope_id":"scope",
                "lineage":"0123456789abcdef","writer_id":null,"epoch":1,
                "revision":REVISION,"phase":"recovering","base":null,"head":null,
                "claimed_unix_ms":null,"writer_profile":"disposable-v1"});
            let state = Arc::new(Mutex::new(State {
                body: serde_json::to_vec(&record).unwrap(),
                etag: ETAG.into(),
                lost: false,
                log: Vec::new(),
            }));
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let address = listener.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let thread = {
                let (state, stop) = (state.clone(), stop.clone());
                std::thread::spawn(move || {
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((stream, _)) => serve(stream, &state, on_put),
                            Err(_) => std::thread::sleep(Duration::from_millis(5)),
                        }
                    }
                })
            };
            Self {
                address,
                state,
                stop,
                thread: Some(thread),
            }
        }

        fn log(&self) -> Vec<String> {
            self.state.lock().unwrap().log.clone()
        }

        /// The current record and its ETag.
        fn record(&self) -> (Value, String) {
            let state = self.state.lock().unwrap();
            (
                serde_json::from_slice(&state.body).unwrap(),
                state.etag.clone(),
            )
        }
    }

    impl Drop for FakeBlob {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn serve(stream: std::net::TcpStream, state: &Mutex<State>, on_put: OnPut) {
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        if reader.read_line(&mut head).is_err() {
            return;
        }
        let mut parts = head.split_whitespace();
        let method = parts.next().unwrap_or("").to_owned();
        let path = parts.next().unwrap_or("").to_owned();
        let mut headers = std::collections::BTreeMap::new();
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() || line.is_empty() {
                return;
            }
            let line = line.trim_end();
            if line.is_empty() {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        let length = headers
            .get("content-length")
            .and_then(|length| length.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0; length];
        if reader.read_exact(&mut body).is_err() {
            return;
        }
        let mut state = state.lock().unwrap();
        state.log.push(format!("{method} {path}"));
        if state.lost || path != RECORD {
            return;
        }
        let response = match method.as_str() {
            "GET" => format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nETag: {}\r\nConnection: close\r\n\r\n",
                state.body.len(),
                state.etag
            )
            .into_bytes()
            .into_iter()
            .chain(state.body.iter().copied())
            .collect::<Vec<_>>(),
            "PUT" if on_put == OnPut::Lose => {
                state.lost = true;
                return;
            }
            "PUT" if headers.get("if-match") == Some(&state.etag) => {
                state.body = body;
                state.etag = "\"0x8D0000000000002\"".into();
                format!(
                    "HTTP/1.1 201 Created\r\nContent-Length: 0\r\nETag: {}\r\nConnection: close\r\n\r\n",
                    state.etag
                )
                .into_bytes()
            }
            "PUT" => b"HTTP/1.1 412 Precondition Failed\r\nx-ms-error-code: ConditionNotMet\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            _ => return,
        };
        drop(state);
        let mut stream = reader.into_inner();
        let _ = stream.write_all(&response);
        let _ = stream.flush();
    }

    /// A target file for `fake` and the emulator key file, in `directory`.
    fn target(directory: &Path, fake: &FakeBlob) -> (String, String) {
        let target = directory.join("target.json");
        std::fs::write(
            &target,
            json!({"account":"devstoreaccount1","container":"vlite-data",
                "coordination_container":"vlite-meta","prefix":"boot/",
                "endpoint":format!("http://{}/devstoreaccount1", fake.address),
                "auth":"emulator_shared_key"})
            .to_string(),
        )
        .unwrap();
        let key = directory.join("emulator.key");
        // The published Azurite development key, not a credential.
        std::fs::write(
            &key,
            "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==",
        )
        .unwrap();
        (
            target.to_str().unwrap().to_owned(),
            key.to_str().unwrap().to_owned(),
        )
    }

    /// Runs `authority prepare-transfer` with `args`, without any of the
    /// environment variables the server reads.
    fn run(args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_vlite-server"))
            .args(["authority", "prepare-transfer"])
            .args(args)
            .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
            .env_remove("VLITE_ADMIN_DIR")
            .env_remove("VLITE_SERVE_MODE")
            .env_remove("VLITE_WRITER_PROFILE")
            .output()
            .unwrap()
    }

    /// The `error` of a failed run's last stderr line.
    fn error(output: &std::process::Output) -> String {
        assert!(output.stdout.is_empty(), "{output:?}");
        let stderr = String::from_utf8(output.stderr.clone()).unwrap();
        let line: Value = serde_json::from_str(stderr.lines().last().unwrap()).unwrap();
        line["error"].as_str().unwrap().to_owned()
    }

    /// Each required flag, the epoch, the revision and the ETag are checked
    /// before the target is read; only then is a missing target refused.
    #[test]
    fn authority_prepare_transfer_refuses_its_arguments_before_reading_the_target() {
        let complete = [
            "--target-file",
            "missing-target.json",
            "--expected-epoch",
            "1",
            "--expected-revision",
            REVISION,
            "--expected-etag",
            ETAG,
        ];
        let refused = |args: &[&str], says: &str| {
            let output = run(args);
            assert_eq!(output.status.code(), Some(1), "{args:?}: {output:?}");
            let refusal = error(&output);
            assert!(refusal.starts_with(says), "{args:?}: {refusal}");
        };
        for at in [0, 2, 4, 6] {
            let mut args = complete.to_vec();
            let flag = args.remove(at);
            args.remove(at);
            refused(
                &args,
                &format!("invalid_arguments: {flag} is required; usage: "),
            );
        }
        let with = |flag: &str, value: &'static str| {
            let mut args = complete.to_vec();
            let at = args.iter().position(|arg| *arg == flag).unwrap();
            args[at + 1] = value;
            args
        };
        refused(
            &with("--expected-epoch", "0"),
            "invalid_arguments: --expected-epoch must be a positive decimal integer; ",
        );
        refused(
            &with("--expected-revision", "0123456789ABCDEF0123456789ABCDEF"),
            "invalid_arguments: --expected-revision must be 32 lowercase hexadecimal characters; ",
        );
        refused(
            &with("--expected-etag", ""),
            "invalid_arguments: --expected-etag must be 1 to 256 characters without controls; ",
        );
        refused(
            &[&complete[..], &["--lineage", "0123456789abcdef"]].concat(),
            "invalid_arguments: argument 9 is not an option of this command; ",
        );
        refused(&complete, "invalid_target: ");
    }

    /// One CAS from the expectation: exit 0 and one JSON line whose CAS and
    /// readback are equal, E=2 and `recovering`; the same expectation again
    /// is stale, refused before any write.
    #[test]
    fn authority_prepare_transfer_prints_one_line_of_one_cas_and_a_rerun_is_stale() {
        let directory = tempfile::tempdir().unwrap();
        let fake = FakeBlob::start(OnPut::Apply);
        let (target, key) = target(directory.path(), &fake);
        let args = [
            "--target-file",
            &target,
            "--shared-key-file",
            &key,
            "--expected-epoch",
            "1",
            "--expected-revision",
            REVISION,
            "--expected-etag",
            ETAG,
        ];
        let output = run(&args);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        let printed: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(printed["cas"], printed["readback"]);
        let (record, etag) = fake.record();
        assert_eq!(printed["readback"], json!({"record": record, "etag": etag}));
        assert_eq!(record["epoch"], 2);
        assert_eq!(record["phase"], "recovering");
        assert_ne!(record["revision"], REVISION);
        let (get, put) = (format!("GET {RECORD}"), format!("PUT {RECORD}"));
        let (get, put) = (get.as_str(), put.as_str());
        assert_eq!(fake.log(), [get, put, get]);
        let stale = run(&args);
        assert_eq!(stale.status.code(), Some(1), "{stale:?}");
        let refusal = error(&stale);
        assert!(
            refusal.starts_with(
                "authority_mismatch: intent does not match observation; nothing was sent; "
            ),
            "{refusal}"
        );
        assert_eq!(fake.log(), [get, put, get, get]);
        assert_eq!(fake.record(), (record, etag));
    }

    /// The CAS's answer and every readback lost: `transfer_unresolved`, exit
    /// 4, and exactly one PUT was sent; a stale ETag sends none and exits 1.
    #[test]
    fn authority_prepare_transfer_exits_4_on_an_unknown_outcome_and_never_retries() {
        let directory = tempfile::tempdir().unwrap();
        let fake = FakeBlob::start(OnPut::Lose);
        let (target, key) = target(directory.path(), &fake);
        let args = |etag: &'static str| {
            [
                "--target-file".to_owned(),
                target.clone(),
                "--shared-key-file".into(),
                key.clone(),
                "--expected-epoch".into(),
                "1".into(),
                "--expected-revision".into(),
                REVISION.into(),
                "--expected-etag".into(),
                etag.into(),
            ]
        };
        let get = format!("GET {RECORD}");
        let get = get.as_str();
        let stale = run(&args("\"0x8D0000000000009\"").each_ref().map(String::as_str));
        assert_eq!(stale.status.code(), Some(1), "{stale:?}");
        let refusal = error(&stale);
        assert!(refusal.starts_with("authority_mismatch: "), "{refusal}");
        assert!(refusal.contains(ETAG.trim_matches('"')), "{refusal}");
        assert_eq!(fake.log(), [get]);
        let output = run(&args(ETAG).each_ref().map(String::as_str));
        assert_eq!(output.status.code(), Some(4), "{output:?}");
        let unresolved = error(&output);
        assert!(
            unresolved.starts_with(
                "transfer_unresolved: the CAS outcome is unknown and it is never retried; "
            ),
            "{unresolved}"
        );
        let log = fake.log();
        let puts = log.iter().filter(|line| line.starts_with("PUT ")).count();
        assert_eq!(puts, 1, "{log:?}");
        let at = log
            .iter()
            .position(|line| line.starts_with("PUT "))
            .unwrap();
        assert_eq!(log[..at], [get, get], "{log:?}");
        assert!(log.len() > at + 1, "a readback follows the CAS: {log:?}");
        assert!(log[at + 1..].iter().all(|line| line == get), "{log:?}");
    }
}
mod writer_image_probe {
    use serde_json::Value;
    use std::{
        ffi::OsString,
        path::Path,
        process::{Command, Output},
    };

    const USAGE: &str = "usage: vlite-server writer-image-probe --writer-image-root <dir>";

    fn run(args: &[OsString], root: &Path, garbage: bool) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
        command
            .arg("writer-image-probe")
            .args(args)
            .current_dir(root);
        if garbage {
            for name in [
                "VLITE_WRITER_PROFILE",
                "VLITE_WRITER_IMAGE_ROOT",
                "VLITE_SERVE_MODE",
                "VLITE_ADMIN_DIR",
                "VLITE_AUTH_TOKEN_FILE",
                "VLITE_PROVIDERS_FILE",
                "VLITE_HA_CONTROL",
                "VLITE_ENCRYPTION_KEY",
                "VLITE_AUTH_TOKEN",
            ] {
                command.env(name, "secret-garbage-must-not-be-echoed");
            }
        }
        command.output().unwrap()
    }

    fn error(output: &Output) -> String {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        let value: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(value.as_object().unwrap().len(), 1);
        value["error"].as_str().unwrap().to_owned()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_binary_prints_one_manifest_line_with_its_own_sha256() {
        use sha2::{Digest, Sha256};
        let dir = tempfile::tempdir().unwrap();
        let output = run(
            &["--writer-image-root".into(), dir.path().as_os_str().into()],
            dir.path(),
            true,
        );
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        let text = std::str::from_utf8(&output.stdout).unwrap();
        assert_eq!(text.lines().count(), 1);
        let manifest: Value = serde_json::from_str(text).unwrap();
        assert_eq!(text, format!("{manifest}\n"));
        assert_eq!(manifest["schema"], "vlite.writer-image-measurement/1");
        assert_eq!(manifest["platform"]["os"], std::env::consts::OS);
        assert_eq!(manifest["platform"]["architecture"], std::env::consts::ARCH);
        let bytes = std::fs::read(env!("CARGO_BIN_EXE_vlite-server")).unwrap();
        assert_eq!(
            manifest["platform"]["binary_sha256"],
            format!("{:x}", Sha256::digest(bytes))
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_binary_refuses_its_arguments_and_reads_no_environment() {
        let dir = tempfile::tempdir().unwrap();
        for args in [
            vec![],
            vec!["--writer-image-root"],
            vec!["--unknown", "secret-value"],
            vec![
                "--writer-image-root",
                ".",
                "--writer-image-root",
                "secret-value",
            ],
            vec!["--writer-image-root", ".", "secret-value"],
        ] {
            let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
            let clean = run(&args, dir.path(), false);
            let dirty = run(&args, dir.path(), true);
            let message = error(&clean);
            assert!(message.starts_with("invalid_arguments: "), "{message}");
            assert!(message.ends_with(USAGE), "{message}");
            assert!(!message.contains("secret-value"), "{message}");
            assert_eq!(clean.status.code(), dirty.status.code());
            assert_eq!(clean.stdout, dirty.stdout);
            assert_eq!(clean.stderr, dirty.stderr);
        }
        let args = ["--writer-image-root".into(), dir.path().as_os_str().into()];
        let clean = run(&args, dir.path(), false);
        let dirty = run(&args, dir.path(), true);
        assert_eq!(clean.status.code(), dirty.status.code());
        #[cfg(target_os = "linux")]
        {
            assert!(clean.status.success(), "{clean:?}");
            let clean: Value = serde_json::from_slice(&clean.stdout).unwrap();
            let dirty: Value = serde_json::from_slice(&dirty.stdout).unwrap();
            assert_eq!(clean["platform"], dirty["platform"]);
            assert_eq!(clean["schema"], dirty["schema"]);
            assert_eq!(clean["volume"]["measured"], dirty["volume"]["measured"]);
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert!(error(&clean).starts_with("writer_image_measurement_unavailable: "));
            assert_eq!(clean.stderr, dirty.stderr);
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn the_probe_is_in_release_builds() {
        let dir = tempfile::tempdir().unwrap();
        let output = run(&[], dir.path(), true);
        let message = error(&output);
        assert!(message.starts_with("invalid_arguments: "), "{message}");
        assert!(message.ends_with(USAGE), "{message}");
    }
}
