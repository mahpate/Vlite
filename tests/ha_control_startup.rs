//! DD-009 S7 hook items 1, 2 and 4 in the real binary (S2d; coordinator
//! decision 22): with `VLITE_HA_CONTROL`, the private control channel starts
//! right after the configuration is read, before any listener binds or the
//! database is opened, and holds the startup until `go`. A failed control
//! start takes the startup failure path, and a parked shutdown holds the
//! drain until it is unparked. Unix only: the capability file's 0600 check
//! has no portable equivalent, so other platforms refuse it.
#![cfg(all(unix, feature = "ha-fault-barriers"))]

#[path = "support/ha_control/mod.rs"]
mod ha_control;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const TOKEN: &str = "5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0de5ec0";
const LINE: Duration = Duration::from_secs(35);

struct Server {
    child: Child,
    stdout: mpsc::Receiver<String>,
    stderr: mpsc::Receiver<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lines(stream: impl Read + Send + 'static) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

fn control_file(dir: &Path, run: &str, mode: u32) -> PathBuf {
    let path = dir.join("control.json");
    std::fs::write(&path, format!(r#"{{"run":"{run}","token":"{TOKEN}"}}"#)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

/// A standalone server on an ephemeral loopback port with `control`.
fn spawn(dir: &Path, control: &Path) -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .arg(dir.join("data.vlite"))
        .args([
            "--create-if-missing",
            "3",
            "--bind",
            "127.0.0.1:0",
            "--insecure-local",
        ])
        .env_clear()
        .env("VLITE_HA_CONTROL", control)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stdout = lines(child.stdout.take().unwrap());
    let stderr = lines(child.stderr.take().unwrap());
    Server {
        child,
        stdout,
        stderr,
    }
}

/// The stderr line holding every one of `needles`, waiting for it.
fn wait_stderr(server: &Server, needles: &[&str]) -> String {
    loop {
        let line = server
            .stderr
            .recv_timeout(LINE)
            .unwrap_or_else(|_| panic!("no stderr line with {needles:?}"));
        if needles.iter().all(|needle| line.contains(needle)) {
            return line;
        }
    }
}

fn wait_exit(server: &mut Server) -> std::process::ExitStatus {
    let deadline = std::time::Instant::now() + LINE;
    loop {
        if let Some(status) = server.child.try_wait().unwrap() {
            return status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the server did not exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn client(server: &Server, run: &str) -> ha_control::Client {
    let ready = server
        .stdout
        .recv_timeout(LINE)
        .expect("a first stdout line");
    let port = ready
        .strip_prefix("CONTROL_READY ")
        .unwrap_or_else(|| panic!("the first stdout line is CONTROL_READY: {ready}"))
        .parse()
        .unwrap();
    ha_control::Client::new(port, run.into(), TOKEN.into(), LINE).unwrap()
}

fn health(address: &str) -> String {
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream
        .write_all(b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.lines().next().unwrap_or_default().to_owned()
}

/// Items 1, 2 and 4: the control channel is the first thing the server
/// starts. Nothing listens before `go`; after it the server binds and
/// serves. A parked shutdown holds the drain on SIGTERM until unparked, and
/// the server then stops cleanly.
#[test]
fn the_control_channel_gates_the_startup_and_parks_the_shutdown() {
    const RUN: &str = "s2d-control-gate";
    let dir = tempfile::tempdir().unwrap();
    let mut server = spawn(dir.path(), &control_file(dir.path(), RUN, 0o600));
    let control = client(&server, RUN);
    assert!(
        server
            .stdout
            .recv_timeout(Duration::from_millis(300))
            .is_err(),
        "nothing listens before go"
    );
    assert!(
        !dir.path().join("data.vlite").exists(),
        "nothing is opened before go"
    );
    control.go().unwrap();
    let listening = server.stdout.recv_timeout(LINE).unwrap();
    let address = listening
        .strip_prefix("LISTENING http://")
        .unwrap_or_else(|| panic!("{listening}"))
        .to_owned();
    assert_eq!(health(&address), "HTTP/1.1 200 OK");

    control.park("shutdown").unwrap();
    let pid = server.child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    wait_stderr(&server, &["park_point_entered", r#""task":"shutdown""#]);
    assert!(
        server.child.try_wait().unwrap().is_none(),
        "the drain waits"
    );
    assert_eq!(health(&address), "HTTP/1.1 200 OK", "still serving");
    control.unpark("shutdown").unwrap();
    wait_stderr(&server, &["park_point_completed", r#""ok":true"#]);
    assert!(wait_exit(&mut server).success());
}

/// Item 4 and review F3: a parked shutdown that is never unparked fails at
/// the control's deadline (30 s). The failure still stops the listeners,
/// and the server exits nonzero within a bounded time of the signal.
#[test]
fn a_failed_shutdown_park_still_stops_the_server_in_bounded_time() {
    const RUN: &str = "s2d-control-park-fails";
    let dir = tempfile::tempdir().unwrap();
    let mut server = spawn(dir.path(), &control_file(dir.path(), RUN, 0o600));
    let control = client(&server, RUN);
    control.go().unwrap();
    let listening = server.stdout.recv_timeout(LINE).unwrap();
    assert!(listening.starts_with("LISTENING http://"), "{listening}");
    control.park("shutdown").unwrap();
    let signalled = std::time::Instant::now();
    let pid = server.child.id().to_string();
    assert!(
        Command::new("kill")
            .args(["-TERM", &pid])
            .status()
            .unwrap()
            .success()
    );
    wait_stderr(&server, &["park_point_entered", r#""task":"shutdown""#]);
    wait_stderr(&server, &["park_point_completed", r#""ok":false"#]);
    let status = wait_exit(&mut server);
    assert!(!status.success(), "a failed park exits nonzero: {status:?}");
    let elapsed = signalled.elapsed();
    assert!(elapsed < Duration::from_secs(45), "bounded: {elapsed:?}");
}

/// Item 2: without `go` the control gate expires; the startup fails
/// before any listener binds or the database is created.
#[test]
fn without_go_the_startup_fails_before_any_listener() {
    const RUN: &str = "s2d-control-nogo";
    let dir = tempfile::tempdir().unwrap();
    let mut server = spawn(dir.path(), &control_file(dir.path(), RUN, 0o600));
    let _control = client(&server, RUN);
    wait_stderr(&server, &["go_gate", r#""ok":false"#]);
    assert!(!wait_exit(&mut server).success());
    let rest: Vec<String> = server.stdout.iter().collect();
    assert!(rest.is_empty(), "never LISTENING: {rest:?}");
    assert!(!dir.path().join("data.vlite").exists());
    wait_stderr(&server, &["startup_or_shutdown_failure", "control gate"]);
}

/// Item 2: an unsafe capability file fails the startup at once, before the
/// control channel or any listener exists.
#[test]
fn an_unsafe_control_file_fails_the_startup_before_any_listener() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = spawn(
        dir.path(),
        &control_file(dir.path(), "s2d-control-mode", 0o644),
    );
    assert!(!wait_exit(&mut server).success());
    let stdout: Vec<String> = server.stdout.iter().collect();
    assert!(
        stdout.is_empty(),
        "neither CONTROL_READY nor LISTENING: {stdout:?}"
    );
    assert!(!dir.path().join("data.vlite").exists());
    wait_stderr(&server, &["startup_or_shutdown_failure", "control_file"]);
}
