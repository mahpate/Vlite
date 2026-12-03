//! Owned `vlite-server` children. The guard exists from the moment spawn
//! returns: an exit watcher reaps the child without blocking a signaller,
//! stdout and stderr drain on separate threads through bounded frame readers
//! into bounded logs and a ring, termination is TERM, a bounded grace, then
//! KILL, and a drop (also while a test unwinds) kills at once, reaps within a
//! bound and never panics.

use super::capability::Capability;
use super::evidence::SecretSet;
use super::frames::{
    Frame, FrameReader, MAX_FRAME, RingSnapshot, SharedRing, StdoutEvent, StdoutProtocol, Stream,
};
use super::http::DataPort;
use super::{HarnessError, HarnessResult, Kind};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The capability-file variable S2d's control transport reads.
pub const CONTROL_VAR: &str = "VLITE_HA_CONTROL";
/// Never inherited by a child: VLite settings, Azure identities and
/// credentials, and emulator settings.
const SCRUBBED_PREFIXES: [&str; 3] = ["VLITE_", "AZURE_", "AZURITE_"];
const SCRUBBED: [&str; 4] = [
    "IDENTITY_ENDPOINT",
    "IDENTITY_HEADER",
    "MSI_ENDPOINT",
    "MSI_SECRET",
];
const RING_FRAMES: usize = 512;
const RING_BYTES: usize = 512 * 1024;
const LOG_CAP: u64 = 8 * 1024 * 1024;
const EVENT_QUEUE: usize = 256;
/// A drop kills at once, then waits this long for the reap.
const DROP_REAP: Duration = Duration::from_secs(5);
const DROP_DRAIN: Duration = Duration::from_secs(2);
/// How long the drains may take to reach end of file once the child is gone.
pub const DRAIN_GRACE: Duration = Duration::from_secs(10);
const DISCONNECT_EXIT: Duration = Duration::from_secs(2);
const TRUNCATED_MARK: &str = " [S7: line truncated]";

/// How to start one writer.
#[derive(Clone, Debug)]
pub struct WriterSpec {
    args: Vec<OsString>,
    control: Option<PathBuf>,
    inject_post_spawn_failure: bool,
}

impl WriterSpec {
    /// A plain local legacy writer: a new two-dimensional format-4 database in
    /// writer mode with full durability, on a loopback ephemeral port, with
    /// no authority, archive, gateway or gRPC listener.
    pub fn legacy_local(database: &Path) -> Self {
        let mut args = vec![database.as_os_str().to_owned()];
        args.extend(
            [
                "--create-if-missing",
                "2",
                "--create-format",
                "4",
                "--serve-mode",
                "writer",
                "--durability",
                "full",
                "--insecure-local",
                "--bind",
                "127.0.0.1:0",
            ]
            .map(OsString::from),
        );
        Self {
            args,
            control: None,
            inject_post_spawn_failure: false,
        }
    }

    /// Hands the child a control capability by path, and only by path.
    #[must_use]
    pub fn control(mut self, capability: &Capability) -> Self {
        self.control = Some(capability.path().to_path_buf());
        self
    }

    /// Self-test only: fail right after spawn, once the guard exists.
    #[must_use]
    pub fn inject_post_spawn_failure(mut self) -> Self {
        self.inject_post_spawn_failure = true;
        self
    }

    pub fn args(&self) -> &[OsString] {
        &self.args
    }

    /// The real server binary Cargo built for this test target.
    pub fn program() -> &'static Path {
        Path::new(env!("CARGO_BIN_EXE_vlite-server"))
    }

    pub fn command(&self, cwd: &Path) -> Command {
        self.command_with_env(cwd, std::env::vars_os())
    }

    /// The command for a child of a process whose environment is `inherited`.
    pub fn command_with_env(
        &self,
        cwd: &Path,
        inherited: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Command {
        let mut command = Command::new(Self::program());
        command
            .args(&self.args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, _) in inherited {
            if scrubbed(&name) {
                command.env_remove(name);
            }
        }
        if let Some(path) = &self.control {
            command.env(CONTROL_VAR, path);
        }
        command
    }
}

fn scrubbed(name: &OsStr) -> bool {
    let name = name.as_bytes();
    SCRUBBED_PREFIXES
        .iter()
        .any(|prefix| name.starts_with(prefix.as_bytes()))
        || SCRUBBED.iter().any(|exact| name == exact.as_bytes())
}

/// How a child ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Termination {
    AlreadyExited(ExitStatus),
    AfterTerm(ExitStatus),
    AfterKill(ExitStatus),
}

impl Termination {
    pub fn status(&self) -> ExitStatus {
        match *self {
            Self::AlreadyExited(status) | Self::AfterTerm(status) | Self::AfterKill(status) => {
                status
            }
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::AlreadyExited(status) => format!("had already exited ({})", exit_text(status)),
            Self::AfterTerm(status) => format!("stopped after TERM ({})", exit_text(status)),
            Self::AfterKill(status) => format!(
                "was killed: the TERM grace expired, then KILL ({})",
                exit_text(status)
            ),
        }
    }
}

pub fn exit_text(status: &ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => status.to_string(),
    }
}

enum ChildState {
    Running(Child),
    Exited(ExitStatus),
    /// Reaped elsewhere, or its wait failed: never signalled again.
    Lost(String),
}

/// One owned child. Every signal and every reap happens under one lock, so a
/// signal never reaches a recycled PID.
pub struct ChildCell {
    pid: u32,
    label: String,
    state: Mutex<ChildState>,
    changed: Condvar,
}

impl fmt::Debug for ChildCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

impl ChildCell {
    fn new(label: &str, child: Child) -> Self {
        Self {
            pid: child.id(),
            label: label.to_owned(),
            state: Mutex::new(ChildState::Running(child)),
            changed: Condvar::new(),
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn describe(&self) -> String {
        format!("{} (pid {})", self.label, self.pid)
    }

    fn lock(&self) -> MutexGuard<'_, ChildState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn lost(&self, why: &str) -> HarnessError {
        HarnessError::new(
            Kind::Process,
            format!("{} was lost: {why}", self.describe()),
        )
        .with_pid(self.pid)
    }

    /// Sends `signal` while the child is unreaped. False once it is reaped.
    pub fn signal(&self, signal: libc::c_int) -> HarnessResult<bool> {
        let state = self.lock();
        if !matches!(*state, ChildState::Running(_)) {
            return Ok(false);
        }
        // SAFETY: every reap takes this lock, which is held, so the child is
        // unreaped and its PID cannot have been reused.
        if unsafe { libc::kill(self.pid as libc::pid_t, signal) } == 0 {
            Ok(true)
        } else {
            Err(HarnessError::io(
                Kind::Process,
                &format!("signal {signal} to {}", self.describe()),
                &std::io::Error::last_os_error(),
            )
            .with_pid(self.pid))
        }
    }

    pub fn exited(&self) -> HarnessResult<Option<ExitStatus>> {
        match &*self.lock() {
            ChildState::Running(_) => Ok(None),
            ChildState::Exited(status) => Ok(Some(*status)),
            ChildState::Lost(why) => Err(self.lost(why)),
        }
    }

    /// The exit status once reaped, or `None` at the deadline.
    pub fn wait_reaped(&self, deadline: Instant) -> HarnessResult<Option<ExitStatus>> {
        let mut state = self.lock();
        loop {
            match &*state {
                ChildState::Exited(status) => return Ok(Some(*status)),
                ChildState::Lost(why) => return Err(self.lost(why)),
                ChildState::Running(_) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// TERM, up to `term_grace` for the reap, then KILL and up to
    /// `kill_grace`. A reaped child is never signalled.
    pub fn terminate(
        &self,
        term_grace: Duration,
        kill_grace: Duration,
    ) -> HarnessResult<Termination> {
        if let Some(status) = self.exited()? {
            return Ok(Termination::AlreadyExited(status));
        }
        if !self.signal(libc::SIGTERM)? {
            return self.settled(Instant::now() + kill_grace);
        }
        if let Some(status) = self.wait_reaped(Instant::now() + term_grace)? {
            return Ok(Termination::AfterTerm(status));
        }
        self.signal(libc::SIGKILL)?;
        self.settled(Instant::now() + kill_grace)
    }

    /// KILL at once and up to `grace` for the reap.
    pub fn kill(&self, grace: Duration) -> HarnessResult<Termination> {
        if let Some(status) = self.exited()? {
            return Ok(Termination::AlreadyExited(status));
        }
        self.signal(libc::SIGKILL)?;
        self.settled(Instant::now() + grace)
    }

    fn settled(&self, deadline: Instant) -> HarnessResult<Termination> {
        match self.wait_reaped(deadline)? {
            Some(status) if status.signal() == Some(libc::SIGKILL) => {
                Ok(Termination::AfterKill(status))
            }
            Some(status) => Ok(Termination::AfterTerm(status)),
            None => Err(HarnessError::new(
                Kind::Process,
                format!("{} was not reaped after KILL", self.describe()),
            )
            .with_pid(self.pid)),
        }
    }

    /// Reaps the exited child under the state lock. After a failed waitid
    /// the child is killed first, so it is never left running unwatched.
    fn reap(&self, watch_error: Option<std::io::Error>) {
        let mut state = self.lock();
        let next = match &mut *state {
            ChildState::Running(child) => {
                if watch_error.is_some() {
                    let _ = child.kill();
                }
                Some(match child.wait() {
                    Ok(status) => ChildState::Exited(status),
                    Err(error) => ChildState::Lost(match &watch_error {
                        Some(watch) => format!("waitid: {watch}; wait: {error}"),
                        None => format!("wait: {error}"),
                    }),
                })
            }
            _ => None,
        };
        if let Some(next) = next {
            *state = next;
        }
        drop(state);
        self.changed.notify_all();
    }
}

/// Blocks until the child exits without reaping it (WNOWAIT), then reaps it
/// under the state lock.
fn watch_exit(cell: &ChildCell) {
    let error = loop {
        // SAFETY: an all-zero siginfo_t is a valid output buffer.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: WNOWAIT leaves the child unreaped, so its PID stays ours
        // until reap() takes the state lock.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                cell.pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if result == 0 {
            break None;
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted {
            break Some(error);
        }
    };
    cell.reap(error);
}

/// Counts live drains so a waiter can bound its wait for complete logs.
pub struct DrainTracker {
    live: Mutex<usize>,
    done: Condvar,
}

impl DrainTracker {
    fn new() -> Self {
        Self {
            live: Mutex::new(0),
            done: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, usize> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// True once every drain reached the end of its stream.
    pub fn wait(&self, deadline: Instant) -> bool {
        let mut live = self.lock();
        loop {
            if *live == 0 {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            live = self
                .done
                .wait_timeout(live, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// Marks one drain finished when dropped, even by a panic.
struct DrainDone(Arc<DrainTracker>);

impl DrainDone {
    fn start(tracker: &Arc<DrainTracker>) -> Self {
        *tracker.lock() += 1;
        Self(tracker.clone())
    }
}

impl Drop for DrainDone {
    fn drop(&mut self) {
        let mut live = self.0.lock();
        *live = live.saturating_sub(1);
        drop(live);
        self.0.done.notify_all();
    }
}

/// A private, bounded log of one stream.
struct LogFile {
    file: Option<File>,
    written: u64,
    dropped: u64,
}

impl LogFile {
    fn create(path: &Path) -> HarnessResult<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| {
                HarnessError::io(
                    Kind::Process,
                    &format!("create the log {}", path.display()),
                    &error,
                )
            })?;
        Ok(Self {
            file: Some(file),
            written: 0,
            dropped: 0,
        })
    }

    fn line(&mut self, frame: &Frame) {
        let mut line = String::with_capacity(frame.text.len() + TRUNCATED_MARK.len() + 1);
        line.push_str(&frame.text);
        if frame.truncated {
            line.push_str(TRUNCATED_MARK);
        }
        line.push('\n');
        self.append(line.as_bytes());
    }

    fn append(&mut self, bytes: &[u8]) {
        let Some(file) = &mut self.file else {
            self.dropped += 1;
            return;
        };
        if self.written + bytes.len() as u64 > LOG_CAP {
            self.dropped += 1;
        } else if file.write_all(bytes).is_ok() {
            self.written += bytes.len() as u64;
        } else {
            self.file = None;
            self.dropped += 1;
        }
    }

    fn finish(&mut self) {
        if let Some(file) = &mut self.file {
            if self.dropped > 0 {
                let _ = writeln!(
                    file,
                    "[S7: {} lines dropped at the {LOG_CAP}-byte bound or on a write error]",
                    self.dropped
                );
            }
            let _ = file.sync_all();
        }
    }
}

/// One stream's drain: frames are redacted, logged, offered to the protocol
/// (stdout only) and kept in the ring.
struct Drain {
    stream: Stream,
    log: LogFile,
    secrets: SecretSet,
    ring: Arc<SharedRing>,
    events: Option<SyncSender<Frame>>,
    lost: Arc<AtomicBool>,
    hits: Arc<AtomicU64>,
}

impl Drain {
    fn run(mut self, reader: impl Read, done: DrainDone) {
        let _done = done;
        let mut frames = FrameReader::new(self.stream, reader, MAX_FRAME);
        loop {
            let mut frame = match frames.next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(error) => {
                    self.log.append(
                        format!("[S7: reading {} failed: {error}]\n", self.stream.name())
                            .as_bytes(),
                    );
                    break;
                }
            };
            let (text, hits) = self.secrets.redact(&frame.text);
            if hits > 0 {
                self.hits.fetch_add(hits as u64, Ordering::SeqCst);
                frame.text = text;
            }
            self.log.line(&frame);
            if let Some(events) = &self.events
                && let Err(TrySendError::Full(_)) = events.try_send(frame.clone())
            {
                self.lost.store(true, Ordering::SeqCst);
            }
            self.ring.push(frame);
        }
        self.log.finish();
    }
}

/// What a fixture keeps of each child it spawned.
#[derive(Clone)]
pub struct WriterHandle {
    cell: Arc<ChildCell>,
    drains: Arc<DrainTracker>,
    hits: Arc<AtomicU64>,
    logs: [PathBuf; 2],
}

impl WriterHandle {
    pub fn cell(&self) -> &Arc<ChildCell> {
        &self.cell
    }

    pub fn drains_done(&self, deadline: Instant) -> bool {
        self.drains.wait(deadline)
    }

    pub fn secret_hits(&self) -> u64 {
        self.hits.load(Ordering::SeqCst)
    }

    /// The stdout and stderr logs.
    pub fn logs(&self) -> &[PathBuf; 2] {
        &self.logs
    }
}

/// A running writer and its guard.
pub struct WriterProcess {
    cell: Arc<ChildCell>,
    watcher: Option<JoinHandle<()>>,
    drains: Arc<DrainTracker>,
    drain_threads: Vec<JoinHandle<()>>,
    ring: Arc<SharedRing>,
    events: Receiver<Frame>,
    lost: Arc<AtomicBool>,
    protocol: StdoutProtocol,
    port: Option<DataPort>,
    logs: [PathBuf; 2],
    hits: Arc<AtomicU64>,
}

impl fmt::Debug for WriterProcess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WriterProcess")
            .field("child", &self.cell.describe())
            .field("port", &self.port.as_ref().map(DataPort::address))
            .finish_non_exhaustive()
    }
}

impl WriterProcess {
    /// Spawns `spec` with `logs/<label>.stdout.log` and `.stderr.log`. The
    /// guard is in place before anything else can fail.
    pub fn spawn(
        label: &str,
        spec: &WriterSpec,
        cwd: &Path,
        logs: &Path,
        secrets: &SecretSet,
    ) -> HarnessResult<Self> {
        let paths = [
            logs.join(format!("{label}.stdout.log")),
            logs.join(format!("{label}.stderr.log")),
        ];
        let stdout_log = LogFile::create(&paths[0])?;
        let stderr_log = LogFile::create(&paths[1])?;
        let (sender, events) = mpsc::sync_channel(EVENT_QUEUE);
        let mut child = spec.command(cwd).spawn().map_err(|error| {
            HarnessError::io(
                Kind::Process,
                &format!("spawn {} as {label}", WriterSpec::program().display()),
                &error,
            )
        })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        // The guard: from here a drop, an early return or a panic kills and
        // reaps the child.
        let mut process = Self {
            cell: Arc::new(ChildCell::new(label, child)),
            watcher: None,
            drains: Arc::new(DrainTracker::new()),
            drain_threads: Vec::new(),
            ring: Arc::new(SharedRing::new(RING_FRAMES, RING_BYTES)),
            events,
            lost: Arc::default(),
            protocol: StdoutProtocol::default(),
            port: None,
            logs: paths,
            hits: Arc::default(),
        };
        let pid = process.pid();
        let watched = process.cell.clone();
        let watcher = thread::Builder::new()
            .name(format!("s7-reap-{pid}"))
            .spawn(move || watch_exit(&watched))
            .map_err(|error| {
                HarnessError::io(Kind::Process, "start the exit watcher", &error).with_pid(pid)
            })?;
        process.watcher = Some(watcher);
        if spec.inject_post_spawn_failure {
            return Err(HarnessError::new(
                Kind::Injected,
                format!(
                    "S7a self-test: a failure injected right after spawning {}",
                    process.cell.describe()
                ),
            )
            .with_pid(pid));
        }
        let (Some(stdout), Some(stderr)) = (stdout, stderr) else {
            return Err(HarnessError::new(
                Kind::Process,
                "the child's stdout and stderr must be pipes",
            )
            .with_pid(pid));
        };
        process.start_drain(Stream::Stdout, stdout, stdout_log, Some(sender), secrets)?;
        process.start_drain(Stream::Stderr, stderr, stderr_log, None, secrets)?;
        Ok(process)
    }

    fn start_drain(
        &mut self,
        stream: Stream,
        reader: impl Read + Send + 'static,
        log: LogFile,
        events: Option<SyncSender<Frame>>,
        secrets: &SecretSet,
    ) -> HarnessResult<()> {
        let drain = Drain {
            stream,
            log,
            secrets: secrets.clone(),
            ring: self.ring.clone(),
            events,
            lost: self.lost.clone(),
            hits: self.hits.clone(),
        };
        let done = DrainDone::start(&self.drains);
        let pid = self.pid();
        let handle = thread::Builder::new()
            .name(format!("s7-{}-{pid}", stream.name()))
            .spawn(move || drain.run(reader, done))
            .map_err(|error| {
                HarnessError::io(
                    Kind::Process,
                    &format!("start the {} drain", stream.name()),
                    &error,
                )
                .with_pid(pid)
            })?;
        self.drain_threads.push(handle);
        Ok(())
    }

    pub fn pid(&self) -> u32 {
        self.cell.pid()
    }

    pub fn label(&self) -> &str {
        self.cell.label()
    }

    pub fn program(&self) -> &'static Path {
        WriterSpec::program()
    }

    pub fn cell(&self) -> &Arc<ChildCell> {
        &self.cell
    }

    pub fn handle(&self) -> WriterHandle {
        WriterHandle {
            cell: self.cell.clone(),
            drains: self.drains.clone(),
            hits: self.hits.clone(),
            logs: self.logs.clone(),
        }
    }

    pub fn signal(&self, signal: libc::c_int) -> HarnessResult<bool> {
        self.cell.signal(signal)
    }

    pub fn wait_exit(&self, deadline: Instant) -> HarnessResult<ExitStatus> {
        self.cell.wait_reaped(deadline)?.ok_or_else(|| {
            HarnessError::new(
                Kind::Process,
                format!("{} did not exit before the deadline", self.cell.describe()),
            )
            .with_pid(self.pid())
        })
    }

    pub fn ring(&self) -> RingSnapshot {
        self.ring.snapshot()
    }

    /// The first retained frame matching `predicate`, waiting until `deadline`.
    pub fn wait_frame(
        &self,
        deadline: Instant,
        mut predicate: impl FnMut(&Frame) -> bool,
    ) -> Option<Frame> {
        self.ring.wait_for(deadline, &mut predicate)
    }

    /// The stdout and stderr logs.
    pub fn log_paths(&self) -> (&Path, &Path) {
        (&self.logs[0], &self.logs[1])
    }

    /// How many secret occurrences the drains redacted.
    pub fn secret_hits(&self) -> u64 {
        self.hits.load(Ordering::SeqCst)
    }

    fn failure(&self, what: &str, await_exit: bool) -> HarnessError {
        let exit = if await_exit {
            self.cell.wait_reaped(Instant::now() + DISCONNECT_EXIT)
        } else {
            self.cell.exited()
        };
        let exit = match exit {
            Ok(Some(status)) => exit_text(&status),
            Ok(None) => "still running".into(),
            Err(error) => error.message().to_owned(),
        };
        let ring = self.ring.snapshot();
        HarnessError::new(
            Kind::Protocol,
            format!(
                "{} {what} ({exit}); {}; newest output:\n{}",
                self.cell.describe(),
                ring.report(),
                ring.tail(20)
            ),
        )
        .with_pid(self.pid())
    }

    /// Waits for the child's `LISTENING` frame and returns its serialized
    /// data port. Every stdout frame passes the strict stdout protocol.
    pub fn wait_listening(&mut self, deadline: Instant) -> HarnessResult<DataPort> {
        if let Some(port) = &self.port {
            return Ok(port.clone());
        }
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let frame = match self.events.recv_timeout(left) {
                Ok(frame) => frame,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(
                        self.failure("printed no LISTENING frame before the deadline", false)
                    );
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(self.failure("closed stdout without a LISTENING frame", true));
                }
            };
            if self.lost.load(Ordering::SeqCst) {
                return Err(self.failure("overflowed its stdout event queue", false));
            }
            let event = self
                .protocol
                .observe(&frame)
                .map_err(|error| error.with_pid(self.pid()))?;
            if let StdoutEvent::Listening(address) = event {
                let port = DataPort::new(address, self.pid())?;
                self.port = Some(port.clone());
                return Ok(port);
            }
        }
    }

    /// TERM, a bounded grace, then KILL; then waits for complete logs.
    pub fn terminate(
        &self,
        term_grace: Duration,
        kill_grace: Duration,
    ) -> HarnessResult<Termination> {
        let termination = self.cell.terminate(term_grace, kill_grace)?;
        if !self.drains.wait(Instant::now() + DRAIN_GRACE) {
            return Err(HarnessError::new(
                Kind::Process,
                format!(
                    "the output drains of {} did not reach end of file within {DRAIN_GRACE:?} of \
                     its exit",
                    self.cell.describe()
                ),
            )
            .with_pid(self.pid()));
        }
        Ok(termination)
    }
}

impl Drop for WriterProcess {
    fn drop(&mut self) {
        // This also runs while a test unwinds: kill at once (a TERM grace
        // could wait out a stopped or wedged child), bound every wait, and
        // never panic.
        let mut notes = Vec::new();
        let killed = if self.watcher.is_some() {
            self.cell.kill(DROP_REAP)
        } else {
            self.kill_and_reap_inline()
        };
        if let Err(error) = killed {
            notes.push(error.to_string());
        }
        if self.drains.wait(Instant::now() + DROP_DRAIN) {
            for handle in self.drain_threads.drain(..) {
                let _ = handle.join();
            }
        } else {
            notes.push("its output drains are still running and were detached".into());
        }
        if !matches!(self.cell.exited(), Ok(None))
            && let Some(watcher) = self.watcher.take()
        {
            let _ = watcher.join();
        }
        for note in notes {
            let _ = writeln!(
                std::io::stderr(),
                "S7 guard for {}: {note}",
                self.cell.describe()
            );
        }
    }
}

impl WriterProcess {
    /// Without an exit watcher: kill and reap on this thread.
    fn kill_and_reap_inline(&self) -> HarnessResult<Termination> {
        let mut state = self.cell.lock();
        let next = match &mut *state {
            ChildState::Running(child) => {
                let _ = child.kill();
                Some(match child.wait() {
                    Ok(status) => ChildState::Exited(status),
                    Err(error) => ChildState::Lost(format!("wait: {error}")),
                })
            }
            _ => None,
        };
        if let Some(next) = next {
            *state = next;
        }
        let outcome = match &*state {
            ChildState::Exited(status) => Ok(Termination::AfterKill(*status)),
            ChildState::Lost(why) => Err(self.cell.lost(why)),
            ChildState::Running(_) => Err(self.cell.lost("still running")),
        };
        drop(state);
        self.cell.changed.notify_all();
        outcome
    }
}
