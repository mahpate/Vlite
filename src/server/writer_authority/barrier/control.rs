//! Private, opt-in test transport. No data listener, router, fence proof or
//! actuator capability is reachable from this module.
#![cfg_attr(not(test), allow(dead_code))]

use super::{Barrier, Site, arm, disarm, release, wait_arrival};
use crate::server::authority::{AuthorityError, AuthorityStore, Observed};
use crate::server::writer_authority::bootstrap::{
    Expected, Refused, Step, observation, prepare_transfer_once,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(unix)]
use std::io::Read;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use subtle::ConstantTimeEq;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_FRAME: usize = 16 * 1024;
const MAX_WORKERS: usize = 16;
static STARTED: AtomicBool = AtomicBool::new(false);
static ACTIVE: OnceLock<Arc<Control>> = OnceLock::new();

#[derive(Debug)]
pub(in crate::server) struct Error {
    code: &'static str,
    message: String,
}

impl Error {
    fn new(code: &'static str, message: impl ToString) -> Self {
        Self {
            code,
            message: message.to_string(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Error {}

fn io(error: std::io::Error) -> Error {
    Error::new("io", error)
}

pub(super) struct ConfigFile {
    run: String,
    token: [u8; 32],
}

fn decode_token(token: &str) -> Option<[u8; 32]> {
    if token.len() != 64 {
        return None;
    }
    let mut decoded = [0; 32];
    for (out, pair) in decoded.iter_mut().zip(token.as_bytes().as_chunks::<2>().0) {
        let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        *out = digit(pair[0])? * 16 + digit(pair[1])?;
    }
    Some(decoded)
}

impl ConfigFile {
    pub(super) fn read(path: &std::path::Path) -> Result<Self, Error> {
        // Mode/owner verification has no portable std equivalent. Do not silently
        // weaken the capability-file contract on non-Unix hosts.
        #[cfg(not(unix))]
        {
            let _ = path;
            Err(Error::new(
                "control_file",
                "0600 verification requires Unix",
            ))
        }
        #[cfg(unix)]
        {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct FileBody {
                run: String,
                token: String,
            }
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(path)
                .map_err(io)?;
            let meta = file.metadata().map_err(io)?;
            // SAFETY: geteuid has no preconditions.
            if !meta.is_file()
                || meta.mode() & 0o7777 != 0o600
                || meta.uid() != unsafe { libc::geteuid() }
                || meta.nlink() != 1
                || meta.len() > 4096
            {
                return Err(Error::new(
                    "control_file",
                    "expected owned, regular 0600 file",
                ));
            }
            let mut bytes = Vec::new();
            (&mut file).take(4097).read_to_end(&mut bytes).map_err(io)?;
            if bytes.len() > 4096 {
                return Err(Error::new("control_file", "file too large"));
            }
            let body: FileBody = serde_json::from_slice(&bytes)
                .map_err(|error| Error::new("control_file", error))?;
            Ok(Self {
                run: body.run,
                token: decode_token(&body.token)
                    .ok_or_else(|| Error::new("control_file", "token must be 64 hex digits"))?,
            })
        }
    }
}

pub(super) struct Config {
    pub run: String,
    pub token: [u8; 32],
    pub timeout: Duration,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WireSite {
    tenant: String,
    attempt: String,
    epoch: u64,
    request: Option<String>,
}

impl From<&Site> for WireSite {
    fn from(site: &Site) -> Self {
        Self {
            tenant: site.tenant.clone(),
            attempt: site.attempt.clone(),
            epoch: site.epoch,
            request: site.request.clone(),
        }
    }
}

impl From<WireSite> for Site {
    fn from(site: WireSite) -> Self {
        Self {
            tenant: site.tenant,
            attempt: site.attempt,
            epoch: site.epoch,
            request: site.request,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::server) enum Task {
    Monitor,
    Shutdown,
}

impl Task {
    fn index(self) -> usize {
        match self {
            Self::Monitor => 0,
            Self::Shutdown => 1,
        }
    }
}

#[derive(Deserialize)]
struct Request {
    run: String,
    token: String,
    id: u64,
    #[serde(flatten)]
    command: Command,
}

#[cfg(feature = "ha-fault-barriers")]
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum StorageFullPhase {
    DownloadWrite,
    ReplayWrite,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
enum Command {
    Go,
    WaitAttempt {
        timeout_ms: u64,
    },
    Continue {
        site: WireSite,
    },
    Arm {
        site: WireSite,
        barrier: String,
        occurrence: u32,
    },
    WaitArrival {
        site: WireSite,
        barrier: String,
        timeout_ms: u64,
    },
    Release {
        site: WireSite,
        barrier: String,
        timeout_ms: u64,
    },
    Disarm {
        site: WireSite,
        barrier: String,
    },
    ArchiveTrigger {
        site: WireSite,
    },
    /// DD-009 decision 22(b): one real `StorageFull` on this attempt's own
    /// restore payload writes, in fault-barrier builds only.
    #[cfg(feature = "ha-fault-barriers")]
    InjectStorageFull {
        site: WireSite,
        phase: StorageFullPhase,
        occurrence: u64,
    },
    PrepareTransfer {
        site: WireSite,
        expected_epoch: u64,
        expected_revision: String,
        expected_etag: String,
    },
    Park {
        task: Task,
    },
    Unpark {
        task: Task,
    },
}

#[derive(Default)]
struct State {
    go: bool,
    failed: bool,
    attempt: Option<Site>,
    continued: bool,
    archive: bool,
    #[cfg(feature = "ha-fault-barriers")]
    injected: bool,
    parked: [bool; 2],
    authority: Option<Arc<AuthorityStore>>,
    transfer_started: bool,
    armed: Vec<(Barrier, Site)>,
}

struct Shared {
    config: Config,
    state: Mutex<State>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn fail_run(&self) {
        let armed = {
            let mut state = self.state.lock().expect("control state poisoned");
            if state.failed {
                return;
            }
            state.failed = true;
            std::mem::take(&mut state.armed)
        };
        self.changed.notify_all();
        let count = armed.len();
        for (barrier, site) in armed {
            disarm(&self.config.run, barrier, &site);
        }
        self.journal(
            "owned_barriers_disarmed",
            None,
            Value::Null,
            json!({"count":count}),
        );
    }

    fn listener_error(&self, error: std::io::Error) {
        self.journal(
            "listener_error",
            None,
            Value::Null,
            json!(error.to_string()),
        );
        self.fail_run();
    }

    fn journal(&self, event: &str, id: Option<u64>, command: Value, detail: Value) {
        let state = self.state.lock().expect("control state poisoned");
        let site = state.attempt.as_ref().map(WireSite::from);
        eprintln!(
            "{}",
            json!({
                "schema":"vlite.ha-control/1", "event":event, "run":self.config.run,
                "pid":std::process::id(), "id":id, "site":site,
                "command":command, "detail":detail,
            })
        );
    }

    fn wait(&self, timeout: Duration, done: impl Fn(&State) -> bool) -> Result<(), Error> {
        let deadline = Instant::now() + timeout;
        let mut state = self.state.lock().expect("control state poisoned");
        loop {
            if state.failed || self.stop.load(Ordering::Acquire) {
                return Err(Error::new("stopped", "control gate failed or stopped"));
            }
            if done(&state) {
                return Ok(());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::new("timeout", "control gate deadline expired"));
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .expect("control state poisoned")
                .0;
        }
    }

    fn site(&self, wire: &WireSite) -> Result<Site, Error> {
        let state = self.state.lock().expect("control state poisoned");
        let site: Site = wire.clone().into();
        if state.failed || !state.go {
            return Err(Error::new("not_started", "go gate is not open"));
        }
        if !state.attempt.as_ref().is_some_and(|known| {
            known.tenant == site.tenant
                && known.attempt == site.attempt
                && known.epoch == site.epoch
        }) {
            return Err(Error::new(
                "attempt_mismatch",
                "site was not announced by this server",
            ));
        }
        Ok(site)
    }

    fn timeout(&self, ms: u64) -> Result<Duration, Error> {
        let timeout = Duration::from_millis(ms);
        if timeout.is_zero() || timeout > self.config.timeout {
            return Err(Error::new(
                "invalid_timeout",
                "timeout must be positive and within server bound",
            ));
        }
        Ok(timeout)
    }

    fn execute(self: &Arc<Self>, command: &Command, id: u64) -> Result<Value, Error> {
        if self.stop.load(Ordering::Acquire) {
            return Err(Error::new("stopped", "control stopped"));
        }
        if !matches!(command, Command::Go) {
            let state = self.state.lock().expect("control state poisoned");
            if !state.go || state.failed {
                return Err(Error::new("not_started", "go gate is not open"));
            }
        }
        let registry = |error: String| Error::new("registry", error);
        match command {
            Command::Go => {
                let mut state = self.state.lock().expect("control state poisoned");
                if self.stop.load(Ordering::Acquire) {
                    return Err(Error::new("stopped", "control stopped"));
                }
                if state.failed || state.go {
                    return Err(Error::new("conflict", "go is one-shot"));
                }
                state.go = true;
                self.changed.notify_all();
            }
            Command::WaitAttempt { timeout_ms } => {
                self.wait(self.timeout(*timeout_ms)?, |state| state.attempt.is_some())?;
                let state = self.state.lock().expect("control state poisoned");
                return Ok(json!(state.attempt.as_ref().map(WireSite::from)));
            }
            Command::Continue { site } => {
                self.site(site)?;
                let mut state = self.state.lock().expect("control state poisoned");
                if state.continued {
                    return Err(Error::new("conflict", "continue is one-shot"));
                }
                state.continued = true;
                self.changed.notify_all();
            }
            Command::Arm {
                site,
                barrier,
                occurrence,
            } => {
                let site = self.site(site)?;
                let barrier = parse_barrier(barrier)?;
                let mut state = self.state.lock().expect("control state poisoned");
                if self.stop.load(Ordering::Acquire) {
                    return Err(Error::new("stopped", "control stopped"));
                }
                if state.armed.len() >= 128 {
                    return Err(Error::new("capacity", "too many armed barriers"));
                }
                arm(&self.config.run, barrier, site.clone(), *occurrence).map_err(registry)?;
                state.armed.push((barrier, site));
            }
            Command::WaitArrival {
                site,
                barrier,
                timeout_ms,
            } => {
                wait_arrival(
                    &self.config.run,
                    parse_barrier(barrier)?,
                    &self.site(site)?,
                    self.timeout(*timeout_ms)?,
                )
                .map_err(registry)?;
            }
            Command::Release {
                site,
                barrier,
                timeout_ms,
            } => {
                let site = self.site(site)?;
                let barrier = parse_barrier(barrier)?;
                let mut state = self.state.lock().expect("control state poisoned");
                release(&self.config.run, barrier, &site, self.timeout(*timeout_ms)?)
                    .map_err(registry)?;
                state.armed.retain(|(b, s)| *b != barrier || s != &site);
            }
            Command::Disarm { site, barrier } => {
                let site = self.site(site)?;
                let barrier = parse_barrier(barrier)?;
                let mut state = self.state.lock().expect("control state poisoned");
                if !disarm(&self.config.run, barrier, &site) {
                    return Err(Error::new("not_armed", "no owned barrier at this site"));
                }
                state.armed.retain(|(b, s)| *b != barrier || s != &site);
            }
            Command::ArchiveTrigger { site } => {
                self.site(site)?;
                let mut state = self.state.lock().expect("control state poisoned");
                if state.archive {
                    return Err(Error::new("conflict", "archive trigger already pending"));
                }
                state.archive = true;
            }
            #[cfg(feature = "ha-fault-barriers")]
            Command::InjectStorageFull {
                site,
                phase,
                occurrence,
            } => {
                use crate::server::cloud_backup::inject;
                let site = self.site(site)?;
                if site.request.is_some() {
                    return Err(Error::new(
                        "site_invalid",
                        "an injection names the attempt site, without a request",
                    ));
                }
                let (name, phase) = match phase {
                    StorageFullPhase::DownloadWrite => {
                        ("download-write", inject::Phase::DownloadWrite)
                    }
                    StorageFullPhase::ReplayWrite => ("replay-write", inject::Phase::ReplayWrite),
                };
                let detail = json!({"phase": name, "occurrence": occurrence});
                {
                    let mut state = self.state.lock().expect("control state poisoned");
                    if state.injected {
                        return Err(Error::new("conflict", "inject-storage-full is one-shot"));
                    }
                    let journal = Arc::downgrade(self);
                    let consumed = detail.clone();
                    inject::arm_attempt(
                        &site.attempt,
                        phase,
                        *occurrence,
                        Box::new(move || {
                            if let Some(shared) = journal.upgrade() {
                                shared.journal(
                                    "storage_full_consumed",
                                    Some(id),
                                    Value::Null,
                                    consumed,
                                );
                            }
                        }),
                    )
                    .map_err(|error| {
                        let code = match error.split_once(": ").map(|(code, _)| code) {
                            Some("storage_full_mismatch") => "storage_full_mismatch",
                            Some("storage_full_late") => "storage_full_late",
                            Some("storage_full_conflict") => "storage_full_conflict",
                            Some("storage_full_invalid") => "storage_full_invalid",
                            _ => "storage_full_refused",
                        };
                        Error::new(code, error)
                    })?;
                    state.injected = true;
                }
                // `journal` takes the state lock: journal after releasing it.
                self.journal("storage_full_armed", Some(id), Value::Null, detail);
            }
            Command::PrepareTransfer { site, .. } => {
                self.site(site)?;
                {
                    let mut state = self.state.lock().expect("control state poisoned");
                    if state.transfer_started {
                        return Err(Error::new(
                            "transfer_consumed",
                            "transfer is one-shot; never retry an uncertain CAS",
                        ));
                    }
                    if state.authority.is_none() {
                        return Err(Error::new("authority_missing", "authority is not attached"));
                    }
                    state.transfer_started = true;
                }
                let shared = self.clone();
                let command = command.clone();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                std::thread::Builder::new()
                    .name("ha-control-transfer".into())
                    .spawn(move || {
                        let result = shared.transfer(&command, id);
                        if tx.send(result).is_err() {
                            shared.journal(
                                "transfer_late_completion",
                                Some(id),
                                json!(command),
                                Value::Null,
                            );
                        }
                    })
                    .map_err(io)?;
                return match rx.recv_timeout(self.config.timeout) {
                    Ok(result) => result,
                    Err(error) => {
                        self.fail_run();
                        Err(Error::new(
                            "transfer_unresolved",
                            format!("bounded wait ended; CAS may still apply: {error}"),
                        ))
                    }
                };
            }
            Command::Park { task } | Command::Unpark { task } => {
                let mut state = self.state.lock().expect("control state poisoned");
                state.parked[task.index()] = matches!(command, Command::Park { .. });
                self.changed.notify_all();
            }
        }
        Ok(Value::Null)
    }

    fn transfer(&self, command: &Command, id: u64) -> Result<Value, Error> {
        let Command::PrepareTransfer {
            site,
            expected_epoch,
            expected_revision,
            expected_etag,
        } = command
        else {
            return Err(Error::new("protocol", "expected transfer command"));
        };
        let site = self.site(site)?;
        let store = self
            .state
            .lock()
            .expect("control state poisoned")
            .authority
            .clone()
            .ok_or_else(|| Error::new("authority_missing", "authority is not attached"))?;
        self.journal(
            "transfer_intent",
            Some(id),
            json!(command),
            json!({"prefix":store.prefix()}),
        );
        let expected = Expected {
            epoch: *expected_epoch,
            revision: expected_revision,
            etag: expected_etag,
            binding: None,
        };
        let outcome = |result: &Result<Observed, AuthorityError>| match result {
            Ok(value) => json!({"ok":true,"observed":observation(value)}),
            Err(error) => json!({"ok":false,"error":format!("{error:?}")}),
        };
        let (cas, readback) = prepare_transfer_once(
            &store,
            &expected,
            |observed| *expected_epoch == site.epoch && observed.record.scope_id == site.tenant,
            |step| {
                let (event, detail) = match step {
                    Step::Observed(observed) => ("transfer_observed", observation(observed)),
                    Step::Cas(cas) => ("transfer_cas", outcome(cas)),
                    Step::Readback(readback) => ("transfer_readback", outcome(readback)),
                };
                self.journal(event, Some(id), json!(command), detail);
            },
        )
        .map_err(|refused| match refused {
            Refused::Read(e) => Error::new("authority_read", format!("{e:?}")),
            Refused::Mismatch(_) => {
                Error::new("authority_mismatch", "intent does not match observation")
            }
            // Never a definite refusal: like the bounded wait, it fails the
            // run, because the CAS may still apply.
            Refused::Cas(AuthorityError::Unresolved, _) => {
                self.fail_run();
                Error::new(
                    "transfer_unresolved",
                    "CAS outcome unknown; it may still apply and is never retried",
                )
            }
            Refused::Cas(e, _) => Error::new("authority_cas", format!("{e:?}")),
            Refused::Readback(_, e) => Error::new("authority_readback", format!("{e:?}")),
            Refused::Changed(..) => Error::new("readback_changed", "authority changed after CAS"),
        })?;
        Ok(json!({"cas":observation(&cas),"readback":observation(&readback)}))
    }

    fn serve(self: &Arc<Self>, mut stream: TcpStream) {
        let result = (|| {
            // Windows accepted sockets inherit the listener's nonblocking mode.
            stream.set_nonblocking(false).map_err(io)?;
            let deadline = Instant::now() + self.config.timeout;
            let bytes = read_frame(&mut stream, deadline)?;
            let request: Request =
                serde_json::from_slice(&bytes).map_err(|e| Error::new("protocol", e))?;
            let command = json!(&request.command);
            let decoded = decode_token(&request.token).unwrap_or([0; 32]);
            // Always compare all 32 bytes, including malformed-token requests.
            let authorized = bool::from(self.config.token.ct_eq(&decoded))
                & decode_token(&request.token).is_some();
            if !authorized {
                self.journal(
                    "authentication_refused",
                    Some(request.id),
                    command,
                    json!({"supplied_run":request.run}),
                );
                return Err(Error::new("unauthorized", "invalid control token"));
            }
            if request.run != self.config.run {
                self.journal(
                    "ownership_refused",
                    Some(request.id),
                    command,
                    json!({"supplied_run":request.run}),
                );
                return Err(Error::new(
                    "run_mismatch",
                    "this process belongs to another run",
                ));
            }
            self.journal(
                "command_received",
                Some(request.id),
                command.clone(),
                Value::Null,
            );
            let result = self.execute(&request.command, request.id);
            self.journal(
                "command_completed",
                Some(request.id),
                command,
                match &result {
                    Ok(value) => json!({"ok":true,"result":value}),
                    Err(error) => json!({"ok":false,"code":error.code,"error":error.message}),
                },
            );
            result
        })();
        let frame = match result {
            Ok(data) => format!("OK {data}\n"),
            Err(error) => {
                self.journal(
                    "request_error",
                    None,
                    Value::Null,
                    json!({"code":error.code,"error":error.message}),
                );
                format!("ERR {} {}\n", error.code, json!(error.message))
            }
        };
        if let Err(error) = stream
            .set_write_timeout(Some(self.config.timeout))
            .and_then(|()| stream.write_all(frame.as_bytes()))
        {
            self.journal(
                "response_error",
                None,
                Value::Null,
                json!({"error":error.to_string()}),
            );
        }
    }
}

fn parse_barrier(name: &str) -> Result<Barrier, Error> {
    [
        Barrier::BeforeHeadCas,
        Barrier::AfterFinalAuthorityCheckBeforeAck,
        Barrier::AfterRestoreBeforeClaim,
        Barrier::AfterClaimBeforeFirstHead,
        Barrier::AfterFirstHeadBeforeReady,
        Barrier::AfterUploadBeforeResponse,
        Barrier::BeforeNewWriteAdmission,
        Barrier::AfterCommitCheckBeforeLocalMutation,
        Barrier::BeforeLocalFlush,
        Barrier::BeforeBackupStateWrite,
        Barrier::DuringRestoreReplay,
    ]
    .into_iter()
    .find(|barrier| barrier.name() == name)
    .ok_or_else(|| Error::new("unknown_barrier", name))
}

fn read_frame(stream: &mut TcpStream, deadline: Instant) -> Result<Vec<u8>, Error> {
    let mut reader = BufReader::new(stream);
    let mut frame = Vec::new();
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::new("timeout", "request frame deadline expired"));
        }
        reader.get_ref().set_read_timeout(Some(left)).map_err(io)?;
        let available = reader.fill_buf().map_err(|error| match error.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                Error::new("timeout", "request frame deadline expired")
            }
            _ => io(error),
        })?;
        if available.is_empty() {
            return Err(Error::new("protocol", "unterminated frame"));
        }
        let end = available.iter().position(|b| *b == b'\n').map(|i| i + 1);
        let count = end.unwrap_or(available.len());
        if frame.len() + count > MAX_FRAME {
            return Err(Error::new("protocol", "request frame too large"));
        }
        frame.extend_from_slice(&available[..count]);
        reader.consume(count);
        if end.is_some() {
            return Ok(frame);
        }
    }
}

pub(in crate::server) struct Control {
    shared: Arc<Shared>,
    address: SocketAddr,
    thread: Option<JoinHandle<()>>,
}

impl Control {
    pub(super) fn bind(config: Config) -> Result<Self, Error> {
        if !(1..=64).contains(&config.run.len())
            || !config
                .run
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || config.timeout.is_zero()
            || config.timeout > DEFAULT_TIMEOUT
        {
            return Err(Error::new("config", "invalid run or timeout"));
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
        listener.set_nonblocking(true).map_err(io)?;
        let address = listener.local_addr().map_err(io)?;
        let shared = Arc::new(Shared {
            config,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let worker = shared.clone();
        let thread = std::thread::Builder::new()
            .name("ha-control".into())
            .spawn(move || {
                let mut workers: Vec<JoinHandle<()>> = Vec::new();
                while !worker.stop.load(Ordering::Acquire) {
                    let mut i = 0;
                    while i < workers.len() {
                        if workers[i].is_finished() {
                            if workers.swap_remove(i).join().is_err() {
                                worker.journal("worker_panic", None, Value::Null, Value::Null);
                            }
                        } else {
                            i += 1;
                        }
                    }
                    match listener.accept() {
                        Ok((stream, _)) if workers.len() < MAX_WORKERS => {
                            let shared = worker.clone();
                            match std::thread::Builder::new()
                                .name("ha-control-request".into())
                                .spawn(move || shared.serve(stream))
                            {
                                Ok(handle) => workers.push(handle),
                                Err(error) => worker.journal(
                                    "worker_error",
                                    None,
                                    Value::Null,
                                    json!(error.to_string()),
                                ),
                            }
                        }
                        Ok((_, peer)) => worker.journal(
                            "capacity_refused",
                            None,
                            Value::Null,
                            json!(peer.to_string()),
                        ),
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        Err(error) => {
                            worker.listener_error(error);
                            break;
                        }
                    }
                }
                for handle in workers {
                    if handle.join().is_err() {
                        worker.journal("worker_panic", None, Value::Null, Value::Null);
                    }
                }
            })
            .map_err(io)?;
        Ok(Self {
            shared,
            address,
            thread: Some(thread),
        })
    }

    pub(in crate::server) fn address(&self) -> SocketAddr {
        self.address
    }

    #[cfg(test)]
    pub(super) fn listener_error(&self, error: std::io::Error) {
        self.shared.listener_error(error);
    }

    fn fail(&self) {
        self.shared.fail_run();
    }

    pub(in crate::server) fn wait_go(&self, timeout: Duration) -> Result<(), Error> {
        let result = self
            .shared
            .wait(timeout.min(self.shared.config.timeout), |state| state.go);
        if result.is_err() {
            self.fail();
        }
        self.shared
            .journal("go_gate", None, Value::Null, json!({"ok":result.is_ok()}));
        result
    }

    pub(in crate::server) fn announce_attempt(&self, site: &Site) -> Result<(), Error> {
        if site.attempt.len() != 32
            || !site
                .attempt
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || site.attempt.bytes().all(|b| b == b'0')
            || site.epoch == 0
            || site.request.is_some()
        {
            return Err(Error::new(
                "attempt_invalid",
                "expected server-generated nonce and attempt-scoped site",
            ));
        }
        {
            let mut state = self.shared.state.lock().expect("control state poisoned");
            if !state.go || state.failed || state.attempt.is_some() {
                return Err(Error::new(
                    "conflict",
                    "attempt announcement requires go and is one-shot",
                ));
            }
            state.attempt = Some(site.clone());
            self.shared.changed.notify_all();
        }
        self.shared.journal(
            "attempt_announced",
            None,
            Value::Null,
            json!(WireSite::from(site)),
        );
        let result = self
            .shared
            .wait(self.shared.config.timeout, |state| state.continued);
        if result.is_err() {
            self.fail();
        }
        self.shared.journal(
            "continue_gate",
            None,
            Value::Null,
            json!({"ok":result.is_ok()}),
        );
        result
    }

    pub(in crate::server) fn attach_authority(
        &self,
        site: &Site,
        store: Arc<AuthorityStore>,
    ) -> Result<(), Error> {
        self.shared.site(&WireSite::from(site))?;
        let mut state = self.shared.state.lock().expect("control state poisoned");
        if state.authority.is_some() {
            return Err(Error::new("conflict", "authority attachment is one-shot"));
        }
        state.authority = Some(store);
        drop(state);
        self.shared
            .journal("authority_attached", None, Value::Null, Value::Null);
        Ok(())
    }

    pub(in crate::server) fn consume_archive_trigger(&self, site: &Site) -> Result<bool, Error> {
        self.shared.site(&WireSite::from(site))?;
        let consumed = std::mem::take(
            &mut self
                .shared
                .state
                .lock()
                .expect("control state poisoned")
                .archive,
        );
        if consumed {
            self.shared.journal(
                "archive_trigger_consumed",
                None,
                Value::Null,
                json!(WireSite::from(site)),
            );
        }
        Ok(consumed)
    }

    pub(in crate::server) fn park_point(&self, task: Task) -> Result<(), Error> {
        self.shared.journal(
            "park_point_entered",
            None,
            json!({"task":task}),
            Value::Null,
        );
        let result = self.shared.wait(self.shared.config.timeout, |state| {
            !state.parked[task.index()]
        });
        if result.is_err() {
            self.fail();
        }
        self.shared.journal(
            "park_point_completed",
            None,
            json!({"task":task}),
            json!({"ok":result.is_ok()}),
        );
        result
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        self.shared.changed.notify_all();
        // No registry lock is held while a transport worker is being joined.
        let armed = std::mem::take(
            &mut self
                .shared
                .state
                .lock()
                .expect("control state poisoned")
                .armed,
        );
        for (barrier, site) in armed {
            disarm(&self.shared.config.run, barrier, &site);
        }
        if self
            .thread
            .take()
            .is_some_and(|thread| thread.join().is_err())
        {
            self.shared
                .journal("listener_panic", None, Value::Null, Value::Null);
        }
    }
}

/// Call before authority startup or binding *any* data listener; propagate
/// failure to the process exit path. Absence of the env var means no listener.
pub(in crate::server) fn start() -> Result<Option<Arc<Control>>, Error> {
    let Some(path) = std::env::var_os("VLITE_HA_CONTROL") else {
        return Ok(None);
    };
    if STARTED.swap(true, Ordering::AcqRel) {
        return Err(Error::new(
            "run_conflict",
            "only one control run per process",
        ));
    }
    let file = ConfigFile::read(std::path::Path::new(&path))?;
    let control = Arc::new(Control::bind(Config {
        run: file.run,
        token: file.token,
        timeout: DEFAULT_TIMEOUT,
    })?);
    ACTIVE
        .set(control.clone())
        .map_err(|_| Error::new("run_conflict", "control already started"))?;
    control.shared.journal(
        "control_bound",
        None,
        Value::Null,
        json!({"port":control.address.port()}),
    );
    {
        let mut stdout = std::io::stdout().lock();
        writeln!(stdout, "CONTROL_READY {}", control.address.port()).map_err(io)?;
        stdout.flush().map_err(io)?;
    }
    control.wait_go(DEFAULT_TIMEOUT)?;
    Ok(Some(control))
}

pub(in crate::server) fn active() -> Option<&'static Arc<Control>> {
    ACTIVE.get()
}

pub(in crate::server) fn announce_attempt(site: &Site) -> Result<(), Error> {
    match active() {
        Some(control) => control.announce_attempt(site),
        None => Ok(()),
    }
}

/// Used by the server, never by the wire protocol. S2 must use the same nonce
/// for its durable intent, AttemptIdentity and barrier sites.
pub(in crate::server) fn new_attempt_nonce() -> Result<String, Error> {
    loop {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|error| Error::new("random", error))?;
        if nonce.iter().any(|b| *b != 0) {
            return Ok(nonce.iter().map(|b| format!("{b:02x}")).collect());
        }
    }
}
