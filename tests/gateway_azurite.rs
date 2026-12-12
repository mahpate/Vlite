//! feature-aca-ha EPIC-004 local tier (ITEM-017): a DB-free gateway and
//! gateway-trusted backends, all real `vlite-server` processes, sharing
//! control state in a local Azurite Blob emulator. Ignored by default: it
//! needs a running emulator, for example
//!
//! ```text
//! docker run -d --name vlite-azurite-gw -p 127.0.0.1:10000:10000 \
//!   mcr.microsoft.com/azure-storage/azurite azurite-blob --blobHost 0.0.0.0 \
//!   --skipApiVersionCheck --inMemoryPersistence
//! VLITE_AZURITE_BLOB_ENDPOINT=http://127.0.0.1:10000/devstoreaccount1 \
//!   cargo test --features server --test gateway_azurite -- --ignored
//! ```
//!
//! The dedicated backend holds the writer authority (ITEM-024), so the
//! gateway's epoch check runs against a real `x-vlite-epoch` stamp.
//!
//! Local evidence only: no ACA ingress, managed identity, replica scaling,
//! failover fencing (OD-002) or measured timing (MEAS-004/005/007) is
//! exercised.

use base64::Engine as _;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const ACCOUNT: &str = "devstoreaccount1";
/// The emulator's published development key (not a secret); override with
/// VLITE_AZURITE_ACCOUNT_KEY for an emulator started with another key.
const WELL_KNOWN_KEY: &str =
    "Eby8vdM02xNOcqFlqUwJPLlmEtlCDXJ1OUzFT50uSRZ6IFsuFq2UVErCz4I6tq/K1SZFPTOtr/KBHBeksoGMGw==";
const TOKEN: &str = "gateway_e2e_0123456789_ABCDEFGHIJKLMNOPQRSTUVWX";
const S_CTL_MS: u64 = 2_000;
const PROPAGATION_MS: u64 = 1_500;
/// Bound for every process to report a published generation (`observe`):
/// each polls every 200 ms, so this only absorbs a slow CI host.
const OBSERVE: Duration = Duration::from_secs(60);

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

/// A child `vlite-server`: stdout announces the address, stderr is collected.
struct Proc {
    child: Child,
    address: String,
    events: mpsc::Receiver<String>,
    seen: Vec<String>,
}

impl Proc {
    fn spawn(mut command: Command) -> Self {
        // Only an archiving writer is given the backup key, explicitly.
        if !command
            .get_envs()
            .any(|(name, value)| name == "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE" && value.is_some())
        {
            command.env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE");
        }
        command
            .env_remove("VLITE_AUTH_TOKEN_FILE")
            .env_remove("VLITE_ADMIN_USERNAME")
            .env_remove("VLITE_ADMIN_PASSWORD_FILE")
            .env_remove("VLITE_PROVIDERS_FILE")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Its own process group, so Ctrl-Break reaches only this child.
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        let mut child = command.spawn().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (lines, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { return };
                let _ = lines.send(line);
            }
        });
        let stderr = child.stderr.take().unwrap();
        let (events_tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { return };
                let _ = events_tx.send(line);
            }
        });
        let mut process = Self {
            child,
            address: String::new(),
            events,
            seen: Vec::new(),
        };
        match receiver.recv_timeout(Duration::from_secs(120)) {
            Ok(line) => {
                process.address = line
                    .strip_prefix("LISTENING http://")
                    .unwrap_or_else(|| panic!("unexpected stdout {line}"))
                    .to_owned();
            }
            Err(_) => {
                let _ = process.child.kill();
                let _ = process.child.wait();
                process.drain_events();
                panic!("startup failed: {:?}", process.seen);
            }
        }
        process
    }

    fn drain_events(&mut self) {
        while let Ok(line) = self.events.try_recv() {
            self.seen.push(line);
        }
    }

    /// Waits (bounded) for a stderr JSON event with this name and code.
    fn wait_event(&mut self, name: &str, code: Option<&str>) {
        let deadline = Instant::now() + Duration::from_secs(30);
        let matches = |line: &str| {
            serde_json::from_str::<Value>(line).is_ok_and(|value| {
                value["event"] == name && code.is_none_or(|code| value["code"] == code)
            })
        };
        if self.seen.iter().any(|line| matches(line)) {
            return;
        }
        loop {
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(line) => {
                    let hit = matches(&line);
                    self.seen.push(line);
                    if hit {
                        return;
                    }
                }
                Err(_) => panic!("no {name}/{code:?} event in {:?}", self.seen),
            }
        }
    }

    fn signal(&self) {
        let pid = self.child.id();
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
    }

    fn wait_exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status;
            }
            assert!(Instant::now() < deadline, "process did not exit");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn call(&self, method: &str, path: &str, body: &str, headers: &[(&str, &str)]) -> Reply {
        call(&self.address, method, path, body, headers)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
        }
        self.child.wait().unwrap();
    }
}

#[derive(Debug)]
struct Reply {
    status: u16,
    head: String,
    body: Value,
}

impl Reply {
    fn code(&self) -> Option<&str> {
        self.body["error"]["code"].as_str()
    }
}

fn dechunk(mut body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_end = body.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = std::str::from_utf8(&body[..line_end]).unwrap();
        let size = usize::from_str_radix(size.split(';').next().unwrap().trim(), 16).unwrap();
        body = &body[line_end + 2..];
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

fn call(address: &str, method: &str, path: &str, body: &str, headers: &[(&str, &str)]) -> Reply {
    try_call(address, method, path, body, headers).unwrap_or_else(|error| panic!("{error}"))
}

/// Like `call`, but a connection that fails or closes before a complete
/// response (its head, and a body of the declared length or through the final
/// chunk) is an error instead of a panic (a killed replica).
fn try_call(
    address: &str,
    method: &str,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> Result<Reply, String> {
    let mut stream = TcpStream::connect(address).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream
        .write_all(request.as_bytes())
        .map_err(|error| error.to_string())?;
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .map_err(|error| error.to_string())?;
    let split = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("no response head: {response:?}"))?;
    let head = String::from_utf8(response[..split].to_vec()).unwrap();
    let mut payload = response[split + 4..].to_vec();
    let lower = head.to_ascii_lowercase();
    if lower.contains("transfer-encoding: chunked") {
        if !payload.ends_with(b"0\r\n\r\n") {
            return Err(format!("truncated chunked body after: {head}"));
        }
        payload = dechunk(&payload);
    } else if let Some(length) = lower
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
        && payload.len() < length
    {
        return Err(format!(
            "truncated body, {} of {length} bytes, after: {head}",
            payload.len()
        ));
    }
    Ok(Reply {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: serde_json::from_slice(&payload).unwrap_or(Value::Null),
        head,
    })
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

/// Repeats `probe` until it returns true or the bounded deadline passes.
fn eventually(what: &str, within: Duration, mut probe: impl FnMut() -> bool) {
    let deadline = Instant::now() + within;
    while !probe() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.iter().map(|b| b ^ byte).collect::<Vec<_>>();
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn http_date() -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let secs = now_ms() / 1000;
    let days = (secs / 86_400) as i64;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let t = secs % 86_400;
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[(month - 1) as usize],
        t / 3600,
        t / 60 % 60,
        t % 60
    )
}

/// Creates or deletes a container with a SharedKey-signed request.
fn container(endpoint: &str, key: &[u8], verb: &str, name: &str) -> u16 {
    let date = http_date();
    let version = "2021-08-06";
    let path = format!("/{ACCOUNT}/{name}");
    let to_sign = format!(
        "{verb}\n\n\n\n\n\n\n\n\n\n\n\nx-ms-date:{date}\nx-ms-version:{version}\n/{ACCOUNT}{path}\nrestype:container"
    );
    let signature =
        base64::engine::general_purpose::STANDARD.encode(hmac_sha256(key, to_sign.as_bytes()));
    let authority = endpoint
        .strip_prefix("http://")
        .and_then(|rest| rest.split('/').next())
        .expect("an http://host:port/devstoreaccount1 endpoint");
    let mut stream = TcpStream::connect(authority).unwrap();
    write!(
        stream,
        "{verb} {path}?restype=container HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\nx-ms-date: {date}\r\nx-ms-version: {version}\r\nAuthorization: SharedKey {ACCOUNT}:{signature}\r\nContent-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn cli(args: &[&std::ffi::OsStr]) -> (bool, Value, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_vlite-server"))
        .args(args)
        .env_remove("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE")
        .env_remove("VLITE_ADMIN_DIR")
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    let value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    (output.status.success(), value, stderr)
}

/// A standalone server owning `admin` (credential and tenant issuance).
fn standalone(database: &Path, admin: &Path) -> Proc {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(database)
        .args(["--create-if-missing", "2", "--bind", "127.0.0.1:0"])
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .env("VLITE_ADMIN_DIR", admin);
    Proc::spawn(command)
}

/// A gateway-trusted backend: no admin directory, envelopes only.
fn backend(database: &Path, trust: &Path) -> Proc {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(database)
        .args(["--bind", "127.0.0.1:0", "--gateway-trust-file"])
        .arg(trust)
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .env_remove("VLITE_ADMIN_DIR");
    Proc::spawn(command)
}

/// A gateway-trusted dedicated writer that claims the writer authority, so
/// its responses carry the epoch stamp the gateway requires for a
/// dedicated route with an epoch. Its startup archive policy publishes the
/// base a reader enrolls from.
fn authority_backend(
    database: &Path,
    trust: &Path,
    authority: &Path,
    key: &Path,
    policy: &Path,
) -> Proc {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(database)
        .args(["--bind", "127.0.0.1:0", "--serve-mode", "writer"])
        .arg("--gateway-trust-file")
        .arg(trust)
        .arg("--authority-target-file")
        .arg(authority)
        .arg("--authority-shared-key-file")
        .arg(key)
        .arg("--archive-policy-file")
        .arg(policy)
        .env("VLITE_CLOUD_BACKUP_SHARED_KEY_FILE", key)
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .env_remove("VLITE_ADMIN_DIR")
        .env_remove("VLITE_SERVE_MODE");
    Proc::spawn(command)
}

fn gateway(config: &Path) -> Proc {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .args(["gateway", "--config"])
        .arg(config)
        .env_remove("VLITE_AUTH_TOKEN")
        .env_remove("VLITE_ADMIN_DIR");
    Proc::spawn(command)
}

fn admin(server: &Proc, method: &str, path: &str, body: Value) -> Value {
    let reply = server.call(
        method,
        path,
        &body.to_string(),
        &[("Authorization", &bearer(TOKEN))],
    );
    assert!(reply.status < 300, "{method} {path}: {reply:?}");
    reply.body
}

/// Issues a tenant credential; returns (token, credential id, lineage).
fn issue(server: &Proc, tenant: &str, rps: Option<u32>) -> (String, String, u64) {
    let mut body = json!({"name":"gw","collections":["*"],
        "operations":["read","write","collections","import","diagnostics"],
        "expires_unix_ms":now_ms() + 3_600_000,"tenant_id":tenant});
    if let Some(rps) = rps {
        body["requests_per_second"] = json!(rps);
    }
    let created = admin(server, "POST", "/v1/admin/credentials", body);
    let lineage = created["credential"]["lineage"].as_str().unwrap();
    (
        created["token"].as_str().unwrap().to_owned(),
        created["credential"]["id"].as_str().unwrap().to_owned(),
        u64::from_str_radix(lineage, 16).unwrap(),
    )
}

/// The gateway's view of a "TCP reset after the request was sent": reads one
/// whole request, forwards it to the backend, reads the response head and
/// then drops the connection without answering. `slow` instead holds each
/// whole request for a delay and then relays the backend's whole answer.
struct Relay {
    address: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Relay {
    fn start(backend: String) -> Self {
        Self::serve(backend, None)
    }

    fn slow(backend: String, delay: Duration) -> Self {
        Self::serve(backend, Some(delay))
    }

    fn serve(backend: String, answer_after: Option<Duration>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (count, done) = (requests.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(client) = stream else { continue };
                let (backend, count) = (backend.clone(), count.clone());
                if answer_after.is_some() {
                    std::thread::spawn(move || relay_one(client, &backend, &count, answer_after));
                } else {
                    relay_one(client, &backend, &count, None);
                }
            }
        });
        Self {
            address,
            requests,
            stop,
            thread: Some(thread),
        }
    }
}

/// One relayed connection; see Relay. Slow mode runs each on its own
/// thread, so several requests can be held in flight at once.
fn relay_one(
    mut client: TcpStream,
    backend: &str,
    count: &AtomicUsize,
    answer_after: Option<Duration>,
) {
    client
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut request = Vec::new();
    let mut buffer = [0u8; 8192];
    let head_end = loop {
        let n = client.read(&mut buffer).unwrap_or(0);
        if n == 0 {
            break None;
        }
        request.extend_from_slice(&buffer[..n]);
        if let Some(at) = request.windows(4).position(|w| w == b"\r\n\r\n") {
            break Some(at + 4);
        }
    };
    let Some(head_end) = head_end else { return };
    let head = String::from_utf8_lossy(&request[..head_end]).to_ascii_lowercase();
    let length = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .map_or(0, |value| value.trim().parse::<usize>().unwrap());
    while request.len() < head_end + length {
        let n = client.read(&mut buffer).unwrap();
        assert!(n > 0, "truncated request");
        request.extend_from_slice(&buffer[..n]);
    }
    count.fetch_add(1, Ordering::SeqCst);
    if let Some(delay) = answer_after {
        std::thread::sleep(delay);
    }
    let mut upstream = TcpStream::connect(backend).unwrap();
    upstream.write_all(&request).unwrap();
    upstream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut response = Vec::new();
    while !response.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = upstream.read(&mut buffer).unwrap();
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buffer[..n]);
    }
    if answer_after.is_some() {
        let head_end = response
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("backend response head")
            + 4;
        let head = String::from_utf8_lossy(&response[..head_end]).to_ascii_lowercase();
        let length = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map_or(0, |value| value.trim().parse::<usize>().unwrap());
        while response.len() < head_end + length {
            let n = upstream.read(&mut buffer).unwrap();
            assert!(n > 0, "truncated response");
            response.extend_from_slice(&buffer[..n]);
        }
        let _ = client.write_all(&response);
        let _ = client.shutdown(std::net::Shutdown::Both);
        return;
    }
    // The backend applied the write; the caller never hears.
    drop(upstream);
    let _ = client.shutdown(std::net::Shutdown::Both);
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A plain TCP proxy to the emulator for one replica's control-state
/// reads. `cut` severs every open connection and drops new ones, so that
/// replica alone loses the store; `heal` lets connections through again.
struct Partition {
    address: String,
    cut: Arc<AtomicBool>,
    open: Arc<std::sync::Mutex<Vec<TcpStream>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Partition {
    fn start(upstream: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let cut = Arc::new(AtomicBool::new(false));
        let open = Arc::new(std::sync::Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (blocked, streams, done) = (cut.clone(), open.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if done.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(client) = stream else { continue };
                if blocked.load(Ordering::SeqCst) {
                    continue;
                }
                let Ok(server) = TcpStream::connect(&upstream) else {
                    continue;
                };
                // Checked again under the lock `cut` drains, so no
                // connection opened around a cut survives it.
                let mut open = streams.lock().unwrap();
                if blocked.load(Ordering::SeqCst) {
                    continue;
                }
                open.push(client.try_clone().unwrap());
                open.push(server.try_clone().unwrap());
                for (mut from, mut to) in [
                    (client.try_clone().unwrap(), server.try_clone().unwrap()),
                    (server, client),
                ] {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
            }
        });
        Self {
            address,
            cut,
            open,
            stop,
            thread: Some(thread),
        }
    }

    fn cut(&self) {
        self.cut.store(true, Ordering::SeqCst);
        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }

    fn heal(&self) {
        self.cut.store(false, Ordering::SeqCst);
    }
}

impl Drop for Partition {
    fn drop(&mut self) {
        self.cut();
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Paths {
    target: PathBuf,
    key: PathBuf,
    admin: PathBuf,
}

fn control_state(paths: &Paths, verb: &str, extra: &[&std::ffi::OsStr]) -> Value {
    let (ok, value, stderr) = control_state_cli(paths, verb, extra);
    assert!(ok, "control-state {verb}: {value} {stderr}");
    assert!(value["generation"].as_u64().is_some(), "{value}");
    value
}

/// One `vlite-server control-state` run, which may fail: (ok, stdout JSON,
/// stderr).
fn control_state_cli(
    paths: &Paths,
    verb: &str,
    extra: &[&std::ffi::OsStr],
) -> (bool, Value, String) {
    let mut args: Vec<&std::ffi::OsStr> = vec![
        "control-state".as_ref(),
        verb.as_ref(),
        "--target-file".as_ref(),
        paths.target.as_os_str(),
        "--object".as_ref(),
        "gateway/control-state.json".as_ref(),
        "--shared-key-file".as_ref(),
        paths.key.as_os_str(),
        "--admin-dir".as_ref(),
        paths.admin.as_os_str(),
    ];
    args.extend_from_slice(extra);
    cli(&args)
}

fn write_directory(path: &Path, routes: &[Value]) -> PathBuf {
    std::fs::write(path, serde_json::to_vec(routes).unwrap()).unwrap();
    path.to_owned()
}

fn ready_generation(process: &Proc) -> Option<u64> {
    let reply = process.call("GET", "/ready", "", &[]);
    (reply.status == 200).then(|| reply.body["generation"].as_u64().unwrap())
}

/// Waits until each named process answers `/ready` with `generation`, or
/// fails naming the first one that did not and its last answer. Each
/// process polls the control state on its own, so right after a publish
/// some may still decide from the previous generation. A gateway refreshes
/// and remints once on a backend's pre-execution `envelope_stale` refusal;
/// tests needing all replicas to have converged still use this barrier.
#[track_caller]
fn observe(generation: u64, within: Duration, processes: &[(&str, &Proc)]) {
    let deadline = Instant::now() + within;
    for (name, process) in processes {
        loop {
            let reply = process.call("GET", "/ready", "", &[]);
            if reply.status == 200 && reply.body["generation"].as_u64() == Some(generation) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{name} did not observe control-state generation {generation} within {within:?}; last /ready: {} {}",
                reply.status,
                reply.body
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn tenants_created_after_gateway_start_do_not_interrupt_unchanged_tenants() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT")
        .expect("set VLITE_AZURITE_BLOB_ENDPOINT to a local Azurite Blob endpoint");
    let endpoint = endpoint.trim_end_matches('/');
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| WELL_KNOWN_KEY.into());
    let key = base64::engine::general_purpose::STANDARD
        .decode(key_text.trim())
        .unwrap();
    let unique = format!("{:x}-skew", now_ms());
    let data = format!("vlite-gw-data-{unique}");
    let coordination = format!("vlite-gw-coord-{unique}");
    for name in [&data, &coordination] {
        assert_eq!(container(endpoint, &key, "PUT", name), 201);
    }
    let directory = tempfile::tempdir_in(".").unwrap();
    let root = directory.path();
    let paths = Paths {
        target: root.join("target.json"),
        key: root.join("emulator.key"),
        admin: root.join("admin"),
    };
    std::fs::write(&paths.key, &key_text).unwrap();
    std::fs::write(
        &paths.target,
        json!({"account":ACCOUNT,"container":data,"coordination_container":coordination,
            "prefix":"gw/","endpoint":endpoint,"auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let signing_key = root.join("gateway.key");
    let bundle = root.join("gateway.public.json");
    let (ok, value, stderr) = cli(&[
        "gateway-keygen".as_ref(),
        "--kid".as_ref(),
        "k1".as_ref(),
        "--generation".as_ref(),
        "1".as_ref(),
        "--signing-key-out".as_ref(),
        signing_key.as_os_str(),
        "--public-bundle-out".as_ref(),
        bundle.as_os_str(),
    ]);
    assert!(ok, "{value} {stderr}");
    let issuer_db = root.join("issuer.vlite");
    let backend_db = root.join("backend.vlite");
    let issuer = standalone(&issuer_db, &paths.admin);
    let old_tenant =
        admin(&issuer, "POST", "/v1/admin/tenants", json!({"name":"old"}))["tenant"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
    let (old_token, _, lineage) = issue(&issuer, &old_tenant, None);
    drop(issuer);
    // The issuer can keep administering this lineage without opening the
    // backend's database; only the backend below receives data requests.
    std::fs::copy(&issuer_db, &backend_db).unwrap();
    control_state(&paths, "publish", &[]);
    let control = json!({"target_file":paths.target,"object":"gateway/control-state.json",
        "shared_key_file":paths.key});
    let trust = root.join("trust.json");
    std::fs::write(
        &trust,
        json!({"audience":"shared-pool","public_key_bundle_file":bundle,
            "control_state":control,"s_ctl_ms":120000,"poll_interval_ms":20,
            "skew_ms":1000,"max_lifetime_ms":5000,"readiness_propagation_ms":0})
        .to_string(),
    )
    .unwrap();
    let backend = backend(&backend_db, &trust);
    let route = |tenant: &str| {
        json!({"tenant":tenant,"kind":"shared-pool",
            "writer":format!("http://{}",backend.address),
            "audience":"shared-pool","lineage":lineage})
    };
    let routes = root.join("routes.json");
    write_directory(&routes, &[route(&old_tenant)]);
    let routed = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes.as_os_str()],
    );
    assert_eq!(routed["generation"], 2);
    let config = root.join("gateway.json");
    // Deliberately keep both gateway pollers behind the backend. Requests
    // must close the skew themselves, not wait for periodic convergence.
    std::fs::write(
        &config,
        json!({"bind":"127.0.0.1:0","allow_remote":false,"control_state":control,
            "s_ctl_ms":120000,"poll_interval_ms":60000,"max_replicas":2,
            "envelope_lifetime_ms":5000,"public_key_bundle_file":bundle,
            "signing_key_file":signing_key,"active_kid":"k1",
            "readiness_propagation_ms":0,"drain_timeout_ms":5000,
            "max_request_bytes":1048576,"max_in_flight":64,
            "upstream_timeout_ms":10000,"max_buckets":1024})
        .to_string(),
    )
    .unwrap();
    let gateways = [gateway(&config), gateway(&config)];
    let issuer = standalone(&issuer_db, &paths.admin);
    let new_tenant =
        admin(&issuer, "POST", "/v1/admin/tenants", json!({"name":"new"}))["tenant"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
    let (new_token, _, new_lineage) = issue(&issuer, &new_tenant, None);
    assert_eq!(new_lineage, lineage);
    drop(issuer);
    write_directory(&routes, &[route(&old_tenant), route(&new_tenant)]);
    let published = control_state(
        &paths,
        "update",
        &[
            "--reimport-if-generation".as_ref(),
            "2".as_ref(),
            "--directory-file".as_ref(),
            routes.as_os_str(),
        ],
    );
    assert_eq!(published["generation"], 3);
    eventually("backend generation fence", OBSERVE, || {
        backend.call("GET", "/ready", "", &[]).body["minimum_generation"] == 3
    });
    for gateway in &gateways {
        assert_eq!(ready_generation(gateway), Some(2), "skew must be exercised");
        let reply = gateway.call(
            "GET",
            "/v1/collections",
            "",
            &[("Authorization", &bearer(&old_token))],
        );
        assert_eq!(reply.status, 200, "{reply:?}");
        assert_eq!(ready_generation(gateway), Some(3));
        let reply = gateway.call(
            "GET",
            "/v1/collections",
            "",
            &[("Authorization", &bearer(&new_token))],
        );
        assert_eq!(reply.status, 200, "{reply:?}");
    }
    drop(gateways);
    drop(backend);
    for name in [&data, &coordination] {
        assert_eq!(container(endpoint, &key, "DELETE", name), 202);
    }
}

#[test]
#[ignore = "needs a local Azurite Blob endpoint in VLITE_AZURITE_BLOB_ENDPOINT"]
fn gateway_and_trusted_backends_serve_isolate_and_fail_closed() {
    let endpoint = std::env::var("VLITE_AZURITE_BLOB_ENDPOINT")
        .expect("set VLITE_AZURITE_BLOB_ENDPOINT, e.g. http://127.0.0.1:10000/devstoreaccount1");
    let endpoint = endpoint.trim_end_matches('/').to_owned();
    let key_text =
        std::env::var("VLITE_AZURITE_ACCOUNT_KEY").unwrap_or_else(|_| WELL_KNOWN_KEY.into());
    let account_key = base64::engine::general_purpose::STANDARD
        .decode(key_text.trim())
        .unwrap();
    let unique = format!("{:x}", now_ms() % 0xffff_ffff_ffff);
    let data = format!("vlite-gw-data-{unique}");
    let coordination = format!("vlite-gw-coord-{unique}");
    // The writer authority lives apart from the control state, which the
    // store-outage step below deletes and recreates.
    let authority = format!("vlite-gw-auth-{unique}");
    for name in [&data, &coordination, &authority] {
        assert_eq!(
            container(&endpoint, &account_key, "PUT", name),
            201,
            "{name}"
        );
    }

    let directory = tempfile::tempdir_in(".").unwrap();
    let root = directory.path();
    let paths = Paths {
        target: root.join("target.json"),
        key: root.join("emulator.key"),
        admin: root.join("admin"),
    };
    std::fs::write(&paths.key, format!("{}\n", key_text.trim())).unwrap();
    std::fs::write(
        &paths.target,
        json!({"account":ACCOUNT,"container":data,"coordination_container":coordination,
            "prefix":"gw/","endpoint":endpoint,"auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();

    // Gateway signing key: the secret seed and the public bundle are
    // separate files; the command prints neither key.
    let signing_key = root.join("gateway.signing-key");
    let bundle = root.join("gateway.public.json");
    let (ok, value, stderr) = cli(&[
        "gateway-keygen".as_ref(),
        "--kid".as_ref(),
        "k1".as_ref(),
        "--generation".as_ref(),
        "1".as_ref(),
        "--signing-key-out".as_ref(),
        signing_key.as_os_str(),
        "--public-bundle-out".as_ref(),
        bundle.as_os_str(),
    ]);
    assert!(ok, "{value} {stderr}");
    let secret = std::fs::read_to_string(&signing_key).unwrap();
    assert!(!value.to_string().contains(secret.trim()) && !stderr.contains(secret.trim()));

    // Standalone servers issue tenants and credentials into one admin
    // directory, and the shared pool gets data to compare against.
    let pool_db = root.join("pool.vlite");
    let dedicated_db = root.join("dedicated.vlite");
    let pool = standalone(&pool_db, &paths.admin);
    let tenant = |name: &str| {
        admin(&pool, "POST", "/v1/admin/tenants", json!({"name":name}))["tenant"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (t1, t2, t3) = (tenant("one"), tenant("two"), tenant("three"));
    let (c1, _, pool_lineage) = issue(&pool, &t1, None);
    let (c2, c2_id, _) = issue(&pool, &t2, None);
    let (c1_rate, c1_rate_id, _) = issue(&pool, &t1, Some(2));
    let (c1_half, _, _) = issue(&pool, &t1, Some(1));
    let t1_auth = bearer(&c1);
    let as_t1: &[(&str, &str)] = &[("Authorization", &t1_auth)];
    assert_eq!(
        pool.call(
            "POST",
            "/v1/collections",
            r#"{"name":"docs","dimensions":2}"#,
            as_t1
        )
        .status,
        201
    );
    assert_eq!(
        pool.call(
            "PUT",
            "/v1/collections/docs/vectors/1",
            r#"{"vector":[1.0,0.0]}"#,
            as_t1
        )
        .status,
        204
    );
    let reads = [
        ("GET", "/v1/collections/docs/vectors/1", ""),
        ("GET", "/v1/collections", ""),
        (
            "POST",
            "/v1/collections/docs/search",
            r#"{"vector":[1.0,0.0],"k":1}"#,
        ),
        ("GET", "/v1/collections/docs/kv/entries?namespace=n", ""),
    ];
    let expected: Vec<(u16, Value)> = reads
        .iter()
        .map(|(method, path, body)| {
            let reply = pool.call(method, path, body, as_t1);
            (reply.status, reply.body)
        })
        .collect();
    drop(pool);
    let dedicated = standalone(&dedicated_db, &paths.admin);
    let (c3, _, dedicated_lineage) = issue(&dedicated, &t3, None);
    drop(dedicated);
    let authority_target = root.join("authority-target.json");
    std::fs::write(
        &authority_target,
        json!({"account":ACCOUNT,"container":data,"coordination_container":authority,
            "prefix":"gw-authority/","endpoint":endpoint,"auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let authority_cli = |verb: &str, extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "authority".as_ref(),
            verb.as_ref(),
            "--target-file".as_ref(),
            authority_target.as_os_str(),
            "--shared-key-file".as_ref(),
            paths.key.as_os_str(),
        ];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        let (ok, value, stderr) = cli(&args);
        assert!(ok, "authority {verb}: {value} {stderr}");
        value
    };
    let lineage_hex = format!("{dedicated_lineage:016x}");
    let initialized = authority_cli(
        "init",
        &[
            "--installation-id",
            // Hexadecimal, as the archive policy requires.
            "0a7e3a7e2e000001",
            "--scope-id",
            "tenant-three",
            "--lineage",
            &lineage_hex,
        ],
    );
    assert_eq!(
        (&initialized["epoch"], &initialized["writer_present"]),
        (&json!(1), &json!(false)),
        "{initialized}"
    );

    // Bootstrap: publish generation 1 from the admin directory (no routes yet).
    let routes_file = root.join("routes.json");
    write_directory(&routes_file, &[]);
    let published = control_state(
        &paths,
        "publish",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    );
    assert_eq!(published["generation"], 1);
    let again = cli(&[
        "control-state".as_ref(),
        "publish".as_ref(),
        "--target-file".as_ref(),
        paths.target.as_os_str(),
        "--object".as_ref(),
        "gateway/control-state.json".as_ref(),
        "--shared-key-file".as_ref(),
        paths.key.as_os_str(),
        "--admin-dir".as_ref(),
        paths.admin.as_os_str(),
    ]);
    assert!(
        !again.0 && again.2.contains("control_state_exists"),
        "{again:?}"
    );

    let control = json!({"target_file":paths.target,"object":"gateway/control-state.json",
        "shared_key_file":paths.key});
    let trust = |audience: &str, name: &str| {
        let path = root.join(name);
        std::fs::write(
            &path,
            json!({"audience":audience,"public_key_bundle_file":bundle,
                "control_state":control,"s_ctl_ms":S_CTL_MS,"poll_interval_ms":200,
                "skew_ms":1000,"max_lifetime_ms":5000,
                "readiness_propagation_ms":PROPAGATION_MS})
            .to_string(),
        )
        .unwrap();
        path
    };
    let backend_a = backend(&pool_db, &trust("shared-pool", "trust-a.json"));
    // Scheduled snapshots and archive runs stay far away: the reader below
    // needs only the startup base.
    let archive_policy = root.join("archive-policy.json");
    std::fs::write(
        &archive_policy,
        json!({"target":serde_json::from_slice::<Value>(&std::fs::read(&authority_target).unwrap()).unwrap(),
            "enabled":true,"interval_secs":604800,"drill_every":0,
            "archive":{"enabled":true,"interval_secs":3600}})
        .to_string(),
    )
    .unwrap();
    let backend_b = authority_backend(
        &dedicated_db,
        &trust("tenant-three", "trust-b.json"),
        &authority_target,
        &paths.key,
        &archive_policy,
    );
    let claimed = authority_cli("show", &[]);
    assert_eq!(
        (&claimed["epoch"], &claimed["writer_present"]),
        (&json!(1), &json!(true)),
        "{claimed}"
    );
    let a_url = format!("http://{}", backend_a.address);
    // The dedicated route's writer and epoch, changed only by the failover
    // step below.
    let dedicated_writer = std::cell::RefCell::new((format!("http://{}", backend_b.address), 1u64));
    let routes = |pool_writer: &str| {
        let (dedicated, epoch) = dedicated_writer.borrow().clone();
        vec![
            json!({"tenant":t1,"kind":"shared-pool","writer":pool_writer,
                "audience":"shared-pool","lineage":pool_lineage}),
            json!({"tenant":t2,"kind":"shared-pool","writer":a_url,
                "audience":"shared-pool","lineage":pool_lineage}),
            json!({"tenant":t3,"kind":"dedicated","writer":dedicated,
                "audience":"tenant-three","lineage":dedicated_lineage,"epoch":epoch}),
        ]
    };
    write_directory(&routes_file, &routes(&a_url));
    let routed = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    );
    let generation = routed["generation"].as_u64().unwrap();
    assert_eq!(generation, 2);
    // The gateways started below read it before they serve.
    observe(
        generation,
        OBSERVE,
        &[("backend_a", &backend_a), ("backend_b", &backend_b)],
    );

    let config_for = |name: &str, control: &Value| {
        let path = root.join(name);
        std::fs::write(
            &path,
            json!({"bind":"127.0.0.1:0","allow_remote":false,"control_state":control,
                "s_ctl_ms":S_CTL_MS,"poll_interval_ms":200,"max_replicas":2,
                "envelope_lifetime_ms":5000,"public_key_bundle_file":bundle,
                "signing_key_file":signing_key,"active_kid":"k1",
                "readiness_propagation_ms":PROPAGATION_MS,"drain_timeout_ms":5000,
                "max_request_bytes":1048576,"max_in_flight":64,
                "upstream_timeout_ms":10000,"max_buckets":1024})
            .to_string(),
        )
        .unwrap();
        path
    };
    let config = |name: &str| config_for(name, &control);
    let g1_config = config("gateway-1.json");
    let mut g1 = gateway(&g1_config);
    let mut g2 = gateway(&config("gateway-2.json"));
    assert_eq!(ready_generation(&g1), Some(generation));
    assert_eq!(g1.call("GET", "/health", "", &[]).status, 200);
    // TEST-012/AC-011: the gateway's status output says its replicas add no
    // write capacity.
    g1.wait_event("gateway_started", None);
    assert!(
        g1.seen.iter().any(|line| {
            serde_json::from_str::<Value>(line).is_ok_and(|event| {
                event["event"] == "gateway_started"
                    && event["write_capacity"]
                        .as_str()
                        .is_some_and(|text| text.contains("no write capacity"))
            })
        }),
        "{:?}",
        g1.seen
    );

    // Equivalence: the same reads through either gateway replica answer
    // exactly as the standalone server did.
    for gateway in [&g1, &g2] {
        for ((method, path, body), expected) in reads.iter().zip(&expected) {
            let reply = gateway.call(method, path, body, as_t1);
            assert_eq!(
                (reply.status, &reply.body),
                (expected.0, &expected.1),
                "{path}"
            );
        }
    }
    // Writes and queries go to the tenant's writer.
    let reply = g1.call(
        "PUT",
        "/v1/collections/docs/vectors/2",
        r#"{"vector":[0.0,1.0]}"#,
        as_t1,
    );
    assert_eq!(reply.status, 204, "{reply:?}");
    assert_eq!(
        g2.call("GET", "/v1/collections/docs/vectors/2", "", as_t1)
            .status,
        200
    );

    // Isolation on the shared pool: T2 does not see T1's collection.
    let t2_auth = bearer(&c2);
    let as_t2: &[(&str, &str)] = &[("Authorization", &t2_auth)];
    assert_eq!(
        g1.call("GET", "/v1/collections/docs/vectors/1", "", as_t2)
            .status,
        404
    );
    let listed = g1.call("GET", "/v1/collections", "", as_t2);
    assert_eq!(listed.status, 200);
    assert!(!listed.body.to_string().contains("docs"), "{listed:?}");
    // The dedicated tenant reaches its own backend and nothing else.
    let t3_auth = bearer(&c3);
    let as_t3: &[(&str, &str)] = &[("Authorization", &t3_auth)];
    let created = g1.call(
        "POST",
        "/v1/collections",
        r#"{"name":"own","dimensions":2}"#,
        as_t3,
    );
    assert_eq!(created.status, 201, "{created:?}");
    assert_eq!(
        g1.call("GET", "/v1/collections/docs/vectors/1", "", as_t3)
            .status,
        404
    );

    // Denials at the gateway, before anything is forwarded.
    let reply = g1.call("GET", "/v1/collections", "", &[]);
    assert_eq!(reply.status, 401, "{reply:?}");
    let reply = g1.call(
        "GET",
        "/v1/collections",
        "",
        &[("Authorization", &bearer(TOKEN))],
    );
    assert_eq!(reply.status, 401, "{reply:?}");
    let reply = g1.call("GET", "/v1/admin/credentials", "", as_t1);
    assert_eq!(reply.status, 403, "{reply:?}");
    let reply = g1.call("GET", "/v1/collections/docs/../docs", "", as_t1);
    assert!(matches!(reply.status, 400 | 404), "{reply:?}");
    // A caller cannot smuggle a principal or an admin bearer through.
    let reply = g1.call(
        "GET",
        "/v1/collections/docs/vectors/1",
        "",
        &[
            ("Authorization", &t2_auth),
            ("X-VLite-Principal", "forged"),
            ("Cookie", "vlite_session=forged"),
        ],
    );
    assert_eq!(reply.status, 404, "{reply:?}");

    // The trusted backend refuses everything but a valid envelope; its
    // readiness probe is unauthenticated and needs no admin token.
    assert_eq!(backend_a.call("GET", "/ready", "", &[]).status, 200);
    for headers in [
        vec![("Authorization", t1_auth.clone())],
        vec![("Authorization", bearer(TOKEN))],
        vec![("X-VLite-Principal", "garbage".to_owned())],
    ] {
        let headers: Vec<(&str, &str)> = headers.iter().map(|(n, v)| (*n, v.as_str())).collect();
        let reply = backend_a.call("GET", "/v1/collections", "", &headers);
        assert_eq!(reply.status, 401, "{headers:?} {reply:?}");
    }

    // Restart independence: a replaced replica serves from the shared
    // state with no local state of its own; the other replica is untouched.
    g1.signal();
    assert!(g1.wait_exit().success());
    let mut g1 = gateway(&g1_config);
    assert_eq!(
        g1.call("GET", "/v1/collections/docs/vectors/1", "", as_t1)
            .status,
        200
    );

    // Edge rate limit: rps 2 shared by max_replicas 2 is one request per
    // second per replica; rps 1 is below one per replica and fails closed.
    let rate_auth = bearer(&c1_rate);
    let as_rate: &[(&str, &str)] = &[("Authorization", &rate_auth)];
    assert_eq!(g1.call("GET", "/v1/collections", "", as_rate).status, 200);
    let limited = g1.call("GET", "/v1/collections", "", as_rate);
    assert_eq!(
        (limited.status, limited.code()),
        (429, Some("rate_limited")),
        "{limited:?}"
    );
    assert!(limited.head.to_ascii_lowercase().contains("retry-after: 1"));
    let half = g1.call(
        "GET",
        "/v1/collections",
        "",
        &[("Authorization", &bearer(&c1_half))],
    );
    assert_eq!(
        (half.status, half.code()),
        (503, Some("rate_limit_share_below_one")),
        "{half:?}"
    );

    // Revocation and suspension propagate through the control state to
    // every replica within the poll interval (bounded here by S_ctl).
    let revoked = control_state(
        &paths,
        "update",
        &["--revoke-credential".as_ref(), c2_id.as_ref()],
    );
    // Repeating the same update after a failed or unknown publish is safe:
    // the revoke is idempotent and it publishes the next generation.
    let repeated = control_state(
        &paths,
        "update",
        &["--revoke-credential".as_ref(), c2_id.as_ref()],
    );
    assert_eq!(
        repeated["generation"].as_u64(),
        revoked["generation"]
            .as_u64()
            .map(|generation| generation + 1)
    );
    // Within the bound each replica has polled the revocation and refuses
    // the credential itself. Before that, a replica still forwards it, and
    // a backend that has polled the revocation answers 401 envelope_stale
    // too, so the status is checked only once the replica observed it.
    observe(
        repeated["generation"].as_u64().unwrap(),
        Duration::from_millis(S_CTL_MS * 3),
        &[("g1", &g1), ("g2", &g2)],
    );
    for gateway in [&g1, &g2] {
        let reply = gateway.call("GET", "/v1/collections", "", as_t2);
        assert_eq!(reply.status, 401, "{reply:?}");
    }
    let suspended = control_state(
        &paths,
        "update",
        &["--suspend-tenant".as_ref(), t3.as_ref()],
    );
    let after = suspended["generation"].as_u64().unwrap();
    observe(
        after,
        Duration::from_millis(S_CTL_MS * 3),
        &[("g1", &g1), ("g2", &g2)],
    );
    for gateway in [&g1, &g2] {
        let reply = gateway.call("GET", "/v1/collections", "", as_t3);
        assert_eq!(reply.code(), Some("tenant_suspended"), "{reply:?}");
    }
    // The backends advance their own minimum A from the poll, not only from
    // envelopes they happen to see (backend B got no request since then).
    eventually("backend minimum", Duration::from_secs(10), || {
        let reply = backend_b.call("GET", "/ready", "", &[]);
        reply.status == 200 && reply.body["minimum_generation"].as_u64() == Some(after)
    });
    // The replica and the tenant's backend each admit it again from their
    // own snapshot.
    let resumed =
        control_state(&paths, "update", &["--resume-tenant".as_ref(), t3.as_ref()])["generation"]
            .as_u64()
            .unwrap();
    observe(
        resumed,
        Duration::from_millis(S_CTL_MS * 3),
        &[("g1", &g1), ("backend_b", &backend_b)],
    );
    let reply = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(reply.status, 200, "{reply:?}");

    // A backend connection lost after the write was sent is reported as an
    // unknown outcome, never replayed; the write is applied exactly once.
    let relay = Relay::start(backend_a.address.clone());
    write_directory(&routes_file, &routes(&format!("http://{}", relay.address)));
    let relayed = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(relayed, OBSERVE, &[("g1", &g1), ("backend_a", &backend_a)]);
    let reply = g1.call(
        "PUT",
        "/v1/collections/docs/vectors/3",
        r#"{"vector":[0.5,0.5]}"#,
        as_t1,
    );
    assert_eq!(
        (reply.status, reply.code()),
        (502, Some("write_outcome_unknown")),
        "{reply:?}"
    );
    assert_eq!(relay.requests.load(Ordering::SeqCst), 1, "no replay");
    drop(relay);
    write_directory(&routes_file, &routes(&a_url));
    let restored = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(restored, OBSERVE, &[("g1", &g1), ("backend_a", &backend_a)]);
    let written = g1.call("GET", "/v1/collections/docs/vectors/3", "", as_t1);
    assert_eq!(written.status, 200, "{written:?}");

    // Step 5.4: a writer that refuses the connection proves nothing was
    // sent, so the write is 502 backend_unavailable and never applied. The
    // port is reserved and released, so nothing listens on it. A closed port
    // cannot count connection attempts, but the gateway logs every failed
    // attempt, so exactly one failure event means zero retries.
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap()
    };
    write_directory(&routes_file, &routes(&format!("http://{closed}")));
    let refused_route = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(refused_route, OBSERVE, &[("g1", &g1)]);
    let refused = g1.call(
        "PUT",
        "/v1/collections/docs/vectors/4",
        r#"{"vector":[0.25,0.75]}"#,
        as_t1,
    );
    assert_eq!(
        (refused.status, refused.code()),
        (502, Some("backend_unavailable")),
        "{refused:?}"
    );
    g1.wait_event("gateway_upstream_failed", Some("backend_unavailable"));
    std::thread::sleep(Duration::from_millis(200));
    g1.drain_events();
    let refusals = g1
        .seen
        .iter()
        .filter(|line| {
            serde_json::from_str::<Value>(line).is_ok_and(|event| {
                event["event"] == "gateway_upstream_failed"
                    && event["code"] == "backend_unavailable"
                    && event["operation"] == "write"
            })
        })
        .count();
    assert_eq!(refusals, 1, "{:?}", g1.seen);
    write_directory(&routes_file, &routes(&a_url));
    let restored = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(restored, OBSERVE, &[("g1", &g1), ("backend_a", &backend_a)]);
    let unapplied = g1.call("GET", "/v1/collections/docs/vectors/4", "", as_t1);
    assert_eq!(unapplied.status, 404, "{unapplied:?}");

    // Steps 3.3 and 3.4: kill one gateway replica hard (SIGKILL on Unix,
    // TerminateProcess on Windows) under load from both replicas, with one
    // request held in flight on it by a slow relay. The surviving replica
    // answers every request correctly throughout; the killed one only ever
    // gives correct answers or connection errors; the held request gets a
    // connection error. The restarted replica serves from the shared state.
    let held = Relay::slow(backend_a.address.clone(), Duration::from_millis(3_500));
    write_directory(&routes_file, &routes(&format!("http://{}", held.address)));
    let held_route = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(
        held_route,
        OBSERVE,
        &[
            ("g1", &g1),
            ("g2", &g2),
            ("backend_a", &backend_a),
            ("backend_b", &backend_b),
        ],
    );
    // Both replicas are at the latest generation (T3 resumed).
    let t3_listing = g2.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(t3_listing.status, 200, "{t3_listing:?}");
    let stop_load = Arc::new(AtomicBool::new(false));
    let load = [g1.address.clone(), g2.address.clone()].map(|address| {
        let (stop, auth) = (stop_load.clone(), t3_auth.clone());
        std::thread::spawn(move || {
            let mut results = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                let reply = try_call(
                    &address,
                    "GET",
                    "/v1/collections",
                    "",
                    &[("Authorization", &auth)],
                );
                results.push((
                    Instant::now(),
                    reply.map(|reply| (reply.status, reply.body)),
                ));
                std::thread::sleep(Duration::from_millis(10));
            }
            results
        })
    });
    let g1_address = g1.address.clone();
    let held_auth = t1_auth.clone();
    let held_read = std::thread::spawn(move || {
        try_call(
            &g1_address,
            "GET",
            "/v1/collections/docs/vectors/1",
            "",
            &[("Authorization", &held_auth)],
        )
    });
    eventually("read held in flight", Duration::from_secs(10), || {
        held.requests.load(Ordering::SeqCst) == 1
    });
    std::thread::sleep(Duration::from_millis(300));
    g1.child.kill().unwrap();
    let killed_at = Instant::now();
    let _ = g1.wait_exit();
    std::thread::sleep(Duration::from_millis(1_000));
    stop_load.store(true, Ordering::SeqCst);
    let [killed, survivor] = load.map(|thread| thread.join().unwrap());
    let held_reply = held_read.join().unwrap();
    assert!(held_reply.is_err(), "{held_reply:?}");
    let expected = Ok((t3_listing.status, t3_listing.body.clone()));
    assert!(
        survivor.iter().all(|(_, reply)| *reply == expected),
        "{survivor:?}"
    );
    assert!(survivor.iter().any(|(at, _)| *at > killed_at));
    assert!(
        killed
            .iter()
            .all(|(_, reply)| reply.is_err() || *reply == expected),
        "{killed:?}"
    );
    assert!(
        killed
            .iter()
            .any(|(at, reply)| *at < killed_at && *reply == expected)
    );
    assert!(
        killed
            .iter()
            .any(|(at, reply)| *at > killed_at && reply.is_err())
    );
    assert_eq!(held.requests.load(Ordering::SeqCst), 1, "no replay");
    let mut g1 = gateway(&g1_config);
    assert_eq!(ready_generation(&g1), Some(held_route));
    let relisted = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (relisted.status, &relisted.body),
        (t3_listing.status, &t3_listing.body)
    );
    drop(held);
    write_directory(&routes_file, &routes(&a_url));
    let direct = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(
        direct,
        OBSERVE,
        &[("g1", &g1), ("g2", &g2), ("backend_a", &backend_a)],
    );

    // Step 4.4, as a store partition of one live replica (not a process
    // pause): a third gateway reads the control state through a proxy that
    // is then cut, and a revocation is published meanwhile. Past S_ctl that
    // replica alone fails readiness and denies with 503 control_state_stale,
    // never authorizing from its expired snapshot, while the other replicas
    // stay ready, serve and refuse the revoked credential. Healed, it
    // catches up and refuses the credential too.
    let (emulator_host, account_path) = endpoint
        .strip_prefix("http://")
        .and_then(|rest| rest.split_once('/'))
        .expect("an http://host:port/account emulator endpoint");
    let partition = Partition::start(emulator_host.to_owned());
    let partitioned_target = root.join("partitioned-target.json");
    std::fs::write(
        &partitioned_target,
        json!({"account":ACCOUNT,"container":data,"coordination_container":coordination,
            "prefix":"gw/","endpoint":format!("http://{}/{account_path}", partition.address),
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    let partitioned_control = json!({"target_file":partitioned_target,
        "object":"gateway/control-state.json","shared_key_file":paths.key});
    let mut g3 = gateway(&config_for("gateway-3.json", &partitioned_control));
    assert_eq!(ready_generation(&g3), Some(direct));
    let vector_path = "/v1/collections/docs/vectors/1";
    assert_eq!(g3.call("GET", vector_path, "", as_t1).status, 200);
    partition.cut();
    let cut_at = Instant::now();
    let revoked_rate = control_state(
        &paths,
        "update",
        &["--revoke-credential".as_ref(), c1_rate_id.as_ref()],
    )["generation"]
        .as_u64()
        .unwrap();
    // The other replicas refuse it themselves once they have polled it (as
    // for the first revocation, a status taken earlier proves nothing).
    observe(
        revoked_rate,
        Duration::from_millis(S_CTL_MS * 3),
        &[("g1", &g1), ("g2", &g2)],
    );
    for gateway in [&g1, &g2] {
        let reply = gateway.call("GET", "/v1/collections", "", as_rate);
        assert_eq!(reply.status, 401, "{reply:?}");
    }
    eventually(
        "partitioned replica stale",
        Duration::from_millis(S_CTL_MS * 4),
        || {
            let reply = g3.call("GET", "/ready", "", &[]);
            (reply.status, reply.code()) == (503, Some("control_state_stale"))
        },
    );
    // Its last confirmation came at most one poll interval before the cut.
    assert!(cut_at.elapsed() >= Duration::from_millis(S_CTL_MS - 200));
    g3.wait_event("control_state_poll_failed", None);
    let stale_until = Instant::now() + Duration::from_millis(1_000);
    while Instant::now() < stale_until {
        for auth in [as_rate, as_t1] {
            let denied = g3.call("GET", vector_path, "", auth);
            assert_eq!(
                (denied.status, denied.code()),
                (503, Some("control_state_stale")),
                "{denied:?}"
            );
        }
        for gateway in [&g1, &g2] {
            assert_eq!(ready_generation(gateway), Some(revoked_rate));
            assert_eq!(gateway.call("GET", vector_path, "", as_t1).status, 200);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    partition.heal();
    observe(
        revoked_rate,
        OBSERVE,
        &[("g3", &g3), ("backend_a", &backend_a)],
    );
    assert_eq!(g3.call("GET", "/v1/collections", "", as_rate).status, 401);
    assert_eq!(g3.call("GET", vector_path, "", as_t1).status, 200);
    drop((g3, partition));

    // Reader routing (steps 4.1 partly, and the reader faults of 3.x/4.x):
    // a dedicated route opted into `readers`, with a real archive-following
    // reader behind the same gateway trust. Reads go to the reader while it
    // is eligible; otherwise each is tried there, refused, logged as
    // `gateway_reader_fallback` and answered by the writer, never by the
    // reader's refusal. The reader reaches the store through a proxy, so it
    // can be cut off until it goes stale. The binding generation and the
    // epoch are changed by control-state edits only: no admin path changes
    // a memory binding through the control state, so binding propagation
    // itself is not tested. DD-009 G9 makes a published dedicated epoch a
    // permanent floor for its tenant lineage, so this section stays at
    // epoch 1; the reader's epoch check runs at the failover's epoch-2 fence
    // below, and the killed-reader fallback after that failover.
    let reader_partition = Partition::start(emulator_host.to_owned());
    let absolute = root.canonicalize().unwrap();
    let reader_target = absolute.join("reader-target.json");
    std::fs::write(
        &reader_target,
        json!({"account":ACCOUNT,"container":data,"coordination_container":authority,
            "prefix":"gw-authority/",
            "endpoint":format!("http://{}/{account_path}", reader_partition.address),
            "auth":"emulator_shared_key"})
        .to_string(),
    )
    .unwrap();
    const READER_STALENESS_MS: u64 = 3_000;
    let follower_dir = absolute.join("follower");
    let reader_apply = root.join("reader-apply.json");
    std::fs::write(
        &reader_apply,
        json!({"target_file":reader_target,
            "shared_key_file":paths.key.canonicalize().unwrap(),
            "follower_dir":follower_dir,"capacity_bytes":1073741824u64,
            "staleness_bound_ms":READER_STALENESS_MS,"poll_interval_ms":250})
        .to_string(),
    )
    .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_vlite-server"));
    command
        .arg(follower_dir.join("reader-a").join("database.vlite"))
        .args(["--serve-mode", "reader", "--reader-apply-file"])
        .arg(&reader_apply)
        .args(["--bind", "127.0.0.1:0", "--gateway-trust-file"])
        .arg(trust("tenant-three", "trust-reader.json"))
        .env("VLITE_AUTH_TOKEN", TOKEN)
        .env_remove("VLITE_ADMIN_DIR")
        .env_remove("VLITE_SERVE_MODE")
        .env_remove("VLITE_ENCRYPTION_KEY")
        .env_remove("VLITE_ENCRYPTION_KEY_HEX");
    let reader = Proc::spawn(command);
    let reader_ready = |reader: &Proc| reader.call("GET", "/ready", "", &[]).status == 200;
    eventually("reader readiness", Duration::from_secs(30), || {
        reader_ready(&reader)
    });
    let reader_url = format!("http://{}", reader.address);
    let reader_directory = |binding_generation: u64, epoch: u64| {
        let mut directory = routes(&a_url);
        directory[2]["reader"] = json!(reader_url);
        directory[2]["read_routing"] = json!("readers");
        directory[2]["binding_generation"] = json!(binding_generation);
        directory[2]["epoch"] = json!(epoch);
        directory
    };
    // Publishes the reader route and waits for `serving`, the processes the
    // next reads reach.
    let reader_route = |binding_generation: u64, epoch: u64, serving: &[(&str, &Proc)]| {
        write_directory(&routes_file, &reader_directory(binding_generation, epoch));
        let generation = control_state(
            &paths,
            "update",
            &["--directory-file".as_ref(), routes_file.as_os_str()],
        )["generation"]
            .as_u64()
            .unwrap();
        observe(generation, OBSERVE, serving);
        generation
    };
    let count = |gateway: &mut Proc, name: &str, code: &str| {
        gateway.drain_events();
        gateway
            .seen
            .iter()
            .filter(|line| {
                serde_json::from_str::<Value>(line)
                    .is_ok_and(|event| event["event"] == name && event["code"] == code)
            })
            .count()
    };
    let fallback = "gateway_reader_fallback";
    let upstream_failed = "gateway_upstream_failed";
    let served_by_reader = |reply: &Reply| reply.head.contains("x-vlite-applied-sequence:");
    // Three reads, each answered by the writer after exactly one fallback
    // with `code`: the writer's own listing, not the reader's base.
    let falls_back = |gateway: &mut Proc, code: &str| {
        let before = count(gateway, fallback, code);
        for _ in 0..3 {
            let reply = gateway.call("GET", "/v1/collections", "", as_t3);
            assert_eq!(
                (reply.status, &reply.body),
                (t3_listing.status, &t3_listing.body)
            );
            assert!(!served_by_reader(&reply), "{reply:?}");
        }
        gateway.wait_event(fallback, Some(code));
        assert_eq!(
            count(gateway, fallback, code) - before,
            3,
            "{:?}",
            gateway.seen
        );
    };
    // Three reads served by the reader; returns their (identical) body.
    let reader_serves = |gateway: &mut Proc| {
        let before = count(gateway, fallback, "reader_ineligible")
            + count(gateway, fallback, "backend_unavailable");
        let mut base: Option<Value> = None;
        for _ in 0..3 {
            // The reader holds the startup base, from before `own` existed.
            let reply = gateway.call("GET", "/v1/collections", "", as_t3);
            assert_eq!(reply.status, 200, "{reply:?}");
            assert!(served_by_reader(&reply), "{reply:?}");
            assert!(
                reply.head.contains("x-vlite-binding-generation: 0"),
                "{reply:?}"
            );
            assert_eq!(base.get_or_insert(reply.body.clone()), &reply.body);
        }
        assert_eq!(
            count(gateway, fallback, "reader_ineligible")
                + count(gateway, fallback, "backend_unavailable"),
            before,
            "{:?}",
            gateway.seen
        );
        base.unwrap()
    };
    // The reader reports binding generation 0 (it has no memory bindings)
    // and the authority's epoch 1.
    reader_route(0, 1, &[("g1", &g1), ("reader", &reader)]);
    let archived_base = reader_serves(&mut g1);

    // A stale reader: cut off from the store past its staleness bound, it
    // fails readiness and refuses reads with 503, so it is ineligible.
    reader_partition.cut();
    eventually(
        "reader stale",
        Duration::from_millis(READER_STALENESS_MS * 4),
        || {
            let reply = reader.call("GET", "/ready", "", &[]);
            reply.status == 503
                && matches!(reply.code(), Some("reader_stale" | "reader_apply_failed"))
        },
    );
    falls_back(&mut g1, "reader_ineligible");
    reader_partition.heal();
    eventually("reader caught up", Duration::from_secs(30), || {
        reader_ready(&reader)
    });
    reader_serves(&mut g1);

    // A binding generation the reader does not report.
    reader_route(
        1,
        1,
        &[("g1", &g1), ("reader", &reader), ("backend_b", &backend_b)],
    );
    falls_back(&mut g1, "reader_ineligible");
    // Back to the generation the reader reports: it serves again.
    reader_route(0, 1, &[("g1", &g1), ("reader", &reader)]);
    reader_serves(&mut g1);

    // Writer-only routing, still at epoch 1: every epoch-1 route is
    // published before the first epoch-2 one (G9). The reader keeps
    // running, unrouted, for the fence below.
    write_directory(&routes_file, &routes(&a_url));
    let writer_only = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(
        writer_only,
        OBSERVE,
        &[("g1", &g1), ("g2", &g2), ("backend_b", &backend_b)],
    );

    // Writer failover behind the gateway (recovery, offline): the route is
    // fenced at epoch 2 first, so the still-running epoch-1 writer's
    // answers are refused, not served; while the reader is still routed,
    // that fence is an epoch above both backends'. The old writer is then
    // stopped, which is what `--old-replicas 0` attests here (test-only; a
    // real operator must prove every old replica stopped), and the
    // dedicated route fails closed with 502. `failover execute` moves the
    // authority to epoch 2 over the archived base; a replacement writer
    // starting from no database file restores exactly that base and
    // claims; routed to it, the gateway serves the restored base with
    // epoch-2 stamps and accepts new writes. Writes acknowledged after the
    // archived base (`own`) are lost, as the report's `archived` head
    // bounds. This exercises the existing authority, restore and gateway
    // epoch check together; it is not ACA revision fencing, a failover
    // automation or a measurement.
    let failover_cli = |verb: &str, extra: &[&str]| {
        let mut args: Vec<&std::ffi::OsStr> = vec![
            "failover".as_ref(),
            verb.as_ref(),
            "--target-file".as_ref(),
            authority_target.as_os_str(),
            "--shared-key-file".as_ref(),
            paths.key.as_os_str(),
        ];
        args.extend(extra.iter().map(|arg| std::ffi::OsStr::new(*arg)));
        let (ok, value, stderr) = cli(&args);
        assert!(ok, "failover {verb}: {value} {stderr}");
        value
    };
    let publish_dedicated = |writer: String, epoch: u64, processes: &[(&str, &Proc)]| {
        dedicated_writer.replace((writer, epoch));
        write_directory(&routes_file, &routes(&a_url));
        let generation = control_state(
            &paths,
            "update",
            &["--directory-file".as_ref(), routes_file.as_os_str()],
        )["generation"]
            .as_u64()
            .unwrap();
        observe(generation, OBSERVE, processes);
    };
    let epoch_one = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (epoch_one.status, &epoch_one.body),
        (t3_listing.status, &t3_listing.body)
    );
    assert!(epoch_one.head.contains("x-vlite-epoch: 1"), "{epoch_one:?}");
    // The fence with the reader still routed: an epoch above both backends'
    // (a directory edit before the failover). The reader is ineligible and
    // the writer's answer is refused as deposed, so the read fails closed
    // instead of serving either.
    let fenced_generation = reader_route(
        0,
        2,
        &[("g1", &g1), ("reader", &reader), ("backend_b", &backend_b)],
    );
    let before = (
        count(&mut g1, fallback, "reader_ineligible"),
        count(&mut g1, upstream_failed, "backend_epoch_stale"),
    );
    let refused = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (refused.status, refused.code()),
        (503, Some("backend_epoch_stale")),
        "{refused:?}"
    );
    g1.wait_event(upstream_failed, Some("backend_epoch_stale"));
    assert_eq!(
        (
            count(&mut g1, fallback, "reader_ineligible"),
            count(&mut g1, upstream_failed, "backend_epoch_stale"),
        ),
        (before.0 + 1, before.1 + 1),
        "{:?}",
        g1.seen
    );
    // G9: the published epoch never goes back. Lowering it to 1 (the reader
    // route this test once restored here) is refused with
    // route_epoch_regression and publishes nothing: the gateway still
    // fails closed, and the next accepted update takes the very next
    // generation.
    write_directory(&routes_file, &reader_directory(0, 1));
    let (lowered, value, stderr) = control_state_cli(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    );
    assert!(
        !lowered && stderr.contains("route_epoch_regression"),
        "lowering the published epoch to 1 must be refused: {value} {stderr}"
    );
    let still = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (still.status, still.code()),
        (503, Some("backend_epoch_stale")),
        "{still:?}"
    );
    // The writer-only fence: the epoch-1 writer alone is refused as deposed.
    publish_dedicated(
        format!("http://{}", backend_b.address),
        2,
        &[("g1", &g1), ("backend_b", &backend_b)],
    );
    assert_eq!(
        ready_generation(&g1),
        Some(fenced_generation + 1),
        "the refused update must not publish a generation"
    );
    let before = count(&mut g1, upstream_failed, "backend_epoch_stale");
    let fenced = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (fenced.status, fenced.code()),
        (503, Some("backend_epoch_stale")),
        "{fenced:?}"
    );
    g1.wait_event(upstream_failed, Some("backend_epoch_stale"));
    assert_eq!(
        count(&mut g1, upstream_failed, "backend_epoch_stale") - before,
        1,
        "{:?}",
        g1.seen
    );
    // The reader stops here; its fallback is checked after the failover.
    drop(reader);
    drop(backend_b);
    let down = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (down.status, down.code()),
        (502, Some("backend_unavailable")),
        "{down:?}"
    );
    let shown = authority_cli("show", &[]);
    assert_eq!(
        (&shown["epoch"], &shown["writer_present"]),
        (&json!(1), &json!(true)),
        "{shown}"
    );
    let report = failover_cli("report", &[]);
    let report = &report["report"];
    assert_eq!(report["archived"], shown["head"], "{report}");
    let executed = failover_cli(
        "execute",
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
    assert_eq!(
        (
            &executed["result"]["record"]["epoch"],
            &executed["result"]["record"]["base"]
        ),
        (&json!(2), &shown["head"]),
        "{executed}"
    );
    let replacement_db = root.join("dedicated-replacement.vlite");
    assert!(!replacement_db.exists());
    let replacement = authority_backend(
        &replacement_db,
        &trust("tenant-three", "trust-b.json"),
        &authority_target,
        &paths.key,
        &archive_policy,
    );
    let claimed = authority_cli("show", &[]);
    assert_eq!(
        (&claimed["epoch"], &claimed["writer_present"]),
        (&json!(2), &json!(true)),
        "{claimed}"
    );
    publish_dedicated(
        format!("http://{}", replacement.address),
        2,
        &[("g1", &g1), ("replacement", &replacement)],
    );
    let restored = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (restored.status, &restored.body),
        (200, &archived_base),
        "{restored:?}"
    );
    assert!(restored.head.contains("x-vlite-epoch: 2"), "{restored:?}");
    assert_ne!(restored.body, t3_listing.body, "`own` postdates the base");
    let recreated = g1.call(
        "POST",
        "/v1/collections",
        r#"{"name":"own","dimensions":2}"#,
        as_t3,
    );
    assert_eq!(recreated.status, 201, "{recreated:?}");
    assert!(recreated.head.contains("x-vlite-epoch: 2"), "{recreated:?}");
    let listing = g1.call("GET", "/v1/collections", "", as_t3);
    assert_eq!(
        (listing.status, &listing.body),
        (t3_listing.status, &t3_listing.body)
    );
    // A killed reader (stopped at the fence): nothing reaches it, so each
    // read is sent once more, to the writer, now the epoch-2 replacement.
    reader_route(0, 2, &[("g1", &g1), ("replacement", &replacement)]);
    let before = count(&mut g1, upstream_failed, "backend_unavailable");
    falls_back(&mut g1, "backend_unavailable");
    assert_eq!(
        count(&mut g1, upstream_failed, "backend_unavailable") - before,
        3,
        "{:?}",
        g1.seen
    );
    // The next read goes through g2 to backend A: g2 must have polled this
    // generation too, or its envelope, minted from the previous one, is
    // refused as 401 envelope_stale by a backend A that already polled it.
    publish_dedicated(
        format!("http://{}", replacement.address),
        2,
        &[
            ("g1", &g1),
            ("replacement", &replacement),
            ("g2", &g2),
            ("backend_a", &backend_a),
        ],
    );
    drop(reader_partition);
    let backend_b = replacement;

    // Drain: readiness reports draining before the listener closes, then
    // the replica exits cleanly within the bounded drain. Step 5.2: reads
    // and writes already in flight when the stop signal arrives complete
    // with their normal results, and each write is applied once. The slow
    // relay holds them, concurrently, past readiness_propagation_ms, so they
    // are still running when the listener closes, and well inside
    // drain_timeout_ms after that.
    let vector_one = g2.call("GET", "/v1/collections/docs/vectors/1", "", as_t1);
    assert_eq!(vector_one.status, 200, "{vector_one:?}");
    let slow = Relay::slow(backend_a.address.clone(), Duration::from_millis(3_500));
    write_directory(&routes_file, &routes(&format!("http://{}", slow.address)));
    let slowed = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(slowed, OBSERVE, &[("g2", &g2), ("backend_a", &backend_a)]);
    let drained_writes = ["5", "6", "7"];
    let mut in_flight = Vec::new();
    for id in drained_writes {
        let (address, auth) = (g2.address.clone(), t1_auth.clone());
        in_flight.push(std::thread::spawn(move || {
            let reply = call(
                &address,
                "PUT",
                &format!("/v1/collections/docs/vectors/{id}"),
                r#"{"vector":[0.75,0.25]}"#,
                &[("Authorization", &auth)],
            );
            (204, Value::Null, reply)
        }));
        let (address, auth) = (g2.address.clone(), t1_auth.clone());
        let expected_read = vector_one.body.clone();
        in_flight.push(std::thread::spawn(move || {
            let reply = call(
                &address,
                "GET",
                "/v1/collections/docs/vectors/1",
                "",
                &[("Authorization", &auth)],
            );
            (200, expected_read, reply)
        }));
    }
    eventually("requests held in flight", Duration::from_secs(10), || {
        slow.requests.load(Ordering::SeqCst) == in_flight.len()
    });
    g2.signal();
    // The draining event is logged as readiness flips, before the listener
    // closes; waiting for it only removes the signal-delivery race.
    g2.wait_event("draining", None);
    let drained = g2.call("GET", "/ready", "", &[]);
    assert_eq!(
        (drained.status, drained.code()),
        (503, Some("draining")),
        "{drained:?}"
    );
    let held_count = in_flight.len();
    for request in in_flight {
        let (status, body, reply) = request.join().unwrap();
        assert_eq!((reply.status, &reply.body), (status, &body), "{reply:?}");
    }
    assert!(g2.wait_exit().success());
    g2.wait_event("server_shutdown", None);
    assert!(
        !g2.seen.iter().any(|line| line.contains("drain_cancelled")),
        "{:?}",
        g2.seen
    );
    assert_eq!(
        slow.requests.load(Ordering::SeqCst),
        held_count,
        "no replay"
    );
    drop(slow);
    write_directory(&routes_file, &routes(&a_url));
    let restored = control_state(
        &paths,
        "update",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    )["generation"]
        .as_u64()
        .unwrap();
    observe(restored, OBSERVE, &[("g1", &g1), ("backend_a", &backend_a)]);
    for id in drained_writes {
        let applied = g1.call(
            "GET",
            &format!("/v1/collections/docs/vectors/{id}"),
            "",
            as_t1,
        );
        assert_eq!(applied.status, 200, "{applied:?}");
    }

    // Store outage: every process becomes not-ready after S_ctl and denies
    // data requests; poll failures are logged, not swallowed.
    assert_eq!(
        container(&endpoint, &account_key, "DELETE", &coordination),
        202
    );
    for process in [&g1, &backend_a, &backend_b] {
        eventually(
            "stale control state",
            Duration::from_millis(S_CTL_MS * 4),
            || process.call("GET", "/ready", "", &[]).status == 503,
        );
    }
    let denied = g1.call("GET", "/v1/collections", "", as_t1);
    assert_eq!(
        (denied.status, denied.code()),
        (503, Some("control_state_stale"))
    );
    g1.wait_event("control_state_poll_failed", None);

    // A recreated object at a lower generation is refused, not adopted.
    eventually("container recreated", Duration::from_secs(30), || {
        container(&endpoint, &account_key, "PUT", &coordination) == 201
    });
    control_state(
        &paths,
        "publish",
        &["--directory-file".as_ref(), routes_file.as_os_str()],
    );
    g1.wait_event("control_state_poll_failed", Some("control_state_regressed"));
    assert_eq!(g1.call("GET", "/ready", "", &[]).status, 503);
    assert_eq!(backend_a.call("GET", "/ready", "", &[]).status, 503);

    drop((g1, backend_a, backend_b));
    for name in [&data, &coordination, &authority] {
        container(&endpoint, &account_key, "DELETE", name);
    }
}
