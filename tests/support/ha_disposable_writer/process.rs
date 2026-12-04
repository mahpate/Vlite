//! Owned `vlite-server` children. The guard exists from the moment spawn
//! returns: an exit watcher reaps the child without blocking a signaller,
//! stdout and stderr drain on separate threads through bounded frame readers
//! into bounded logs and a ring, termination is TERM, a bounded grace, then
//! KILL, and a drop (also while a test unwinds) kills at once, reaps within a
//! bound and never panics. Every stop reaps the child and records how it
//! stopped and its exit status. The stdout drain is the stream's single
//! consumer and passes every frame through the strict per-child stdout
//! protocol, so a violation anywhere in the stream fails the waits and the
//! case. The stderr drain also captures the S2d control journal and the
//! startup refusal line (`capture`).
//!
//! Only a child's owning cell signals or reaps it, under its lock.
//! Verification is a non-reaping observation (`observe_child`), and every
//! unreaped child keeps an owner (`owner_of`), also after a drop that could
//! not reap it. Without an exit watcher, the owner reaps inline by bounded
//! `try_wait` polling; a bound cannot force the reap of a child the OS cannot
//! kill at once, so such a child stays owned and is reported.

use super::capability::Capability;
use super::capture::{Capture, LogEvent, LogMiss};
use super::control::{Control, Ledger};
use super::evidence::SecretSet;
use super::frames::{
    Frame, FrameReader, JournalEvent, MAX_FRAME, RingSnapshot, SharedRing, StartupRefusal,
    StdoutProtocol, Stream, clip,
};
use super::http::DataPort;
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Value, json};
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
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The capability-file variable S2d's control transport reads.
pub const CONTROL_VAR: &str = "VLITE_HA_CONTROL";
/// The per-process emulator key file of a writer's archive runtime.
pub const SHARED_KEY_VAR: &str = "VLITE_CLOUD_BACKUP_SHARED_KEY_FILE";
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
/// The most stdout an operator command may print; its document is kept whole.
const TOOL_STDOUT_CAP: usize = 1024 * 1024;
/// A drop kills at once, then waits this long for the reap.
pub const DROP_REAP: Duration = Duration::from_secs(5);
/// Then this long for the drains.
pub const DROP_DRAIN: Duration = Duration::from_secs(2);
/// How often an owner without an exit watcher polls `try_wait`.
const REAP_POLL: Duration = Duration::from_millis(10);
/// How often `wait_stopped` re-observes a child that is not yet stopped.
const STOP_POLL: Duration = Duration::from_millis(5);
/// How long the drains may take to reach end of file once the child is gone.
pub const DRAIN_GRACE: Duration = Duration::from_secs(10);
const DISCONNECT_EXIT: Duration = Duration::from_secs(2);
/// After a control transport failure, how long the child may take to exit
/// before the failure is reported as the transport's own.
const REFUSAL_EXIT: Duration = Duration::from_secs(10);
const TRUNCATED_MARK: &str = " [S7: line truncated]";

/// How to start one child.
#[derive(Clone, Debug)]
pub struct WriterSpec {
    args: Vec<OsString>,
    /// Set after the inherited environment is scrubbed.
    env: Vec<(OsString, OsString)>,
    control: Option<Capability>,
    /// A disposable-v1 start's image root, while the start has no capacity
    /// file of its own.
    capacity_root: Option<PathBuf>,
    /// Self-test only: a program other than the server binary.
    program: Option<PathBuf>,
    /// An operator command: its whole stdout is kept for `wait_tool`.
    collect_stdout: bool,
    inject_post_spawn_failure: bool,
    inject_watcher_start_failure: bool,
    inject_watch_error: Option<i32>,
    inject_lost_kill: bool,
}

impl WriterSpec {
    fn with_args(args: Vec<OsString>) -> Self {
        Self {
            args,
            env: Vec::new(),
            control: None,
            capacity_root: None,
            program: None,
            collect_stdout: false,
            inject_post_spawn_failure: false,
            inject_watcher_start_failure: false,
            inject_watch_error: None,
            inject_lost_kill: false,
        }
    }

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
        Self::with_args(args)
    }

    /// A plain local legacy writer on an existing database: as
    /// [`Self::legacy_local`], but with no `--create-if-missing` or
    /// `--create-format`, so a missing file refuses the start rather than
    /// being created. A02's calibration serves a private copy of H1's
    /// database this way (`Fixture::private_copy`).
    pub fn legacy_existing(database: &Path) -> Self {
        let mut args = vec![database.as_os_str().to_owned()];
        args.extend(
            [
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
        Self::with_args(args)
    }

    /// A DD-009 disposable-v1 writer on a loopback ephemeral port: no
    /// database path (each attempt restores its own), its image root, the
    /// authority target, the emulator key file and the archive policy. The
    /// archive runtime gets the same key file by path, never the key. Its
    /// mandatory capacity file (C2d) is the image root's generated one,
    /// which `Fixture::spawn_writer` supplies, unless the row gives its own
    /// ([`Self::capacity_file`]).
    pub fn disposable(image_root: &Path, target: &Path, key: &Path, policy: &Path) -> Self {
        let mut args: Vec<OsString> = ["--writer-profile", "disposable-v1", "--writer-image-root"]
            .map(OsString::from)
            .into();
        args.push(image_root.into());
        args.extend(
            [
                "--serve-mode",
                "writer",
                "--durability",
                "full",
                "--insecure-local",
                "--bind",
                "127.0.0.1:0",
                "--authority-recheck-ms",
                "500",
                "--authority-target-file",
            ]
            .map(OsString::from),
        );
        args.push(target.into());
        args.push("--authority-shared-key-file".into());
        args.push(key.into());
        args.push("--archive-policy-file".into());
        args.push(policy.into());
        let mut spec = Self::with_args(args).with_env(SHARED_KEY_VAR, key);
        spec.capacity_root = Some(image_root.to_path_buf());
        spec
    }

    /// An operator command of the same binary, such as `authority init`. It
    /// binds no listener; its whole stdout is kept.
    pub fn tool<I, A>(args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        let mut spec = Self::with_args(args.into_iter().map(Into::into).collect());
        spec.collect_stdout = true;
        spec
    }

    /// Self-test only: runs `program` instead of the server binary, under
    /// the same guard, drains, stdout protocol and scrubbed environment. The
    /// harness self-tests use it for a scripted child and to re-run this
    /// test binary as a canary child.
    pub fn self_test_program<I, A>(program: impl Into<PathBuf>, args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        let mut spec = Self::with_args(args.into_iter().map(Into::into).collect());
        spec.program = Some(program.into());
        spec
    }

    /// Self-test only: an operator command run by `program` instead of the
    /// server binary; its whole stdout is kept.
    pub fn self_test_tool<I, A>(program: impl Into<PathBuf>, args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        let mut spec = Self::self_test_program(program, args);
        spec.collect_stdout = true;
        spec
    }

    /// Sets `name` on top of the scrubbed environment.
    #[must_use]
    pub fn with_env(mut self, name: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((name.into(), value.into()));
        self
    }

    /// `--writer-image-capacity-file <path>`: the writer-image capacity file
    /// (`capacity::CapacityFile`) of a disposable-v1 start. A start given its
    /// own file no longer needs its root's generated one.
    #[must_use]
    pub fn capacity_file(mut self, path: &Path) -> Self {
        self.args.push("--writer-image-capacity-file".into());
        self.args.push(path.into());
        self.capacity_root = None;
        self
    }

    /// The image root of a disposable-v1 start that has no capacity file of
    /// its own yet: `Fixture::spawn_writer` gives it the root's generated
    /// file. `None` for every other spec.
    pub fn needs_capacity(&self) -> Option<&Path> {
        self.capacity_root.as_deref()
    }

    /// The `--writer-image-root` this spec names, if any: a disposable-v1
    /// writer's root, or the one an operator such as the capacity probe
    /// reads. `Fixture::attempt_copy` waits for every child on a root.
    pub fn image_root(&self) -> Option<&Path> {
        self.args
            .windows(2)
            .find(|pair| pair[0].as_os_str() == OsStr::new("--writer-image-root"))
            .map(|pair| Path::new(&pair[1]))
    }

    /// `--group-commit --group-commit-requests <requests>
    /// --group-commit-delay-ms <delay_ms>`: group commit with these limits,
    /// each after the flag, as the server requires. Set it once per spec:
    /// the server refuses a second `--group-commit`.
    #[must_use]
    pub fn group_commit(mut self, requests: u32, delay_ms: u64) -> Self {
        self.args.extend(
            [
                "--group-commit".to_owned(),
                "--group-commit-requests".to_owned(),
                requests.to_string(),
                "--group-commit-delay-ms".to_owned(),
                delay_ms.to_string(),
            ]
            .map(OsString::from),
        );
        self
    }

    /// Hands the child a control capability by path, and only by path.
    #[must_use]
    pub fn control(mut self, capability: &Capability) -> Self {
        self.control = Some(capability.clone());
        self
    }

    pub fn capability(&self) -> Option<&Capability> {
        self.control.as_ref()
    }

    /// Self-test only: fail right after spawn, once the guard exists.
    #[must_use]
    pub fn inject_post_spawn_failure(mut self) -> Self {
        self.inject_post_spawn_failure = true;
        self
    }

    /// Self-test only: the exit watcher fails to start, so the guard must
    /// reap the child inline, within a bound.
    #[must_use]
    pub fn inject_watcher_start_failure(mut self) -> Self {
        self.inject_watcher_start_failure = true;
        self
    }

    /// Self-test only: the exit watcher's `waitid` fails at once with
    /// `errno` instead of waiting, while the child runs on.
    #[must_use]
    pub fn inject_watch_error(mut self, errno: i32) -> Self {
        self.inject_watch_error = Some(errno);
        self
    }

    /// Self-test only: the first KILL the owner sends never arrives, as for
    /// a child the OS cannot kill at once. A drop must still return within
    /// its bound and keep the child owned.
    #[must_use]
    pub fn inject_lost_kill(mut self) -> Self {
        self.inject_lost_kill = true;
        self
    }

    pub fn args(&self) -> &[OsString] {
        &self.args
    }

    /// The variables set on top of the scrubbed environment, besides the
    /// control path.
    pub fn env(&self) -> &[(OsString, OsString)] {
        &self.env
    }

    /// The real server binary Cargo built for this test target.
    pub fn program() -> &'static Path {
        Path::new(env!("CARGO_BIN_EXE_vlite-server"))
    }

    /// What this spec runs: the server binary, unless a self-test replaced it.
    pub fn executable(&self) -> &Path {
        match &self.program {
            Some(program) => program,
            None => Self::program(),
        }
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
        let mut command = Command::new(self.executable());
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
        for (name, value) in &self.env {
            command.env(name, value);
        }
        if let Some(capability) = &self.control {
            command.env(CONTROL_VAR, capability.path());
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

    /// How the child stopped, for evidence.
    pub fn how(&self) -> &'static str {
        match self {
            Self::AlreadyExited(_) => "already-exited",
            Self::AfterTerm(_) => "term",
            Self::AfterKill(_) => "kill",
        }
    }
}

fn signal_name(signal: libc::c_int) -> &'static str {
    match signal {
        libc::SIGTERM => "TERM",
        libc::SIGKILL => "KILL",
        libc::SIGSTOP => "STOP",
        libc::SIGCONT => "CONT",
        _ => "other",
    }
}

pub fn exit_text(status: &ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("exit code {code}"),
        (None, Some(signal)) => format!("signal {signal}"),
        (None, None) => status.to_string(),
    }
}

/// An exit status as evidence: its code or its signal.
pub fn exit_json(status: &ExitStatus) -> Value {
    json!({"code": status.code(), "signal": status.signal()})
}

/// What a non-reaping observation of a child found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observed {
    /// Not an unreaped child of this process: reaped already, or never ours.
    NotAChild,
    Running,
    /// Stopped by job control (SIGSTOP and kin).
    Stopped,
    /// Exited or killed and not yet reaped: a zombie.
    Exited,
}

/// Observes child `pid` without reaping it, consuming its stop report or
/// signalling it (`WNOWAIT`), so it never competes with the child's owner.
/// Only the owner's lock makes the answer stable.
pub fn observe_child(pid: u32) -> HarnessResult<Observed> {
    loop {
        // SAFETY: an all-zero siginfo_t is a valid output buffer.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: WNOHANG never blocks, and WNOWAIT leaves the child's state
        // for its owner to consume.
        let result = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WSTOPPED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if result == 0 {
            // SAFETY: waitid filled `info`; its PID is zero when the child
            // has no state to report.
            if unsafe { info.si_pid() } == 0 {
                return Ok(Observed::Running);
            }
            return Ok(if info.si_code == libc::CLD_STOPPED {
                Observed::Stopped
            } else {
                Observed::Exited
            });
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::ECHILD) => return Ok(Observed::NotAChild),
            _ => {
                return Err(
                    HarnessError::io(Kind::Process, &format!("observe pid {pid}"), &error)
                        .with_pid(pid),
                );
            }
        }
    }
}

/// What the owner does after its exit watcher's `waitid` failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchFailure {
    /// ECHILD: something else reaped the child, so its PID may already be
    /// reused. It is never signalled again; the child is lost.
    ReapedElsewhere,
    /// Any other failure: the child may run on unwatched, so the owner kills
    /// it and reaps within a bound.
    KillAndReap,
}

pub fn watch_failure(error: &std::io::Error) -> WatchFailure {
    if error.raw_os_error() == Some(libc::ECHILD) {
        WatchFailure::ReapedElsewhere
    } else {
        WatchFailure::KillAndReap
    }
}

/// Every cell this process spawned, weakly, so a self-test can reach a
/// child through its owner. A cell whose drop could not reap its child is
/// kept strongly in `UNREAPED`: an unreaped child never loses its owner.
static CELLS: Mutex<Vec<Weak<ChildCell>>> = Mutex::new(Vec::new());
static UNREAPED: Mutex<Vec<Arc<ChildCell>>> = Mutex::new(Vec::new());

fn register(cell: &Arc<ChildCell>) {
    let mut cells = CELLS.lock().unwrap_or_else(PoisonError::into_inner);
    cells.retain(|weak| weak.strong_count() > 0);
    cells.push(Arc::downgrade(cell));
}

fn keep_unreaped(cell: &Arc<ChildCell>) {
    let mut kept = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
    kept.retain(|kept| kept.unreaped());
    if !kept.iter().any(|kept| Arc::ptr_eq(kept, cell)) {
        kept.push(cell.clone());
    }
}

/// The owner of child `pid` while it is unreaped: the one place that may
/// signal or reap it.
pub fn owner_of(pid: u32) -> Option<Arc<ChildCell>> {
    let kept: Vec<Arc<ChildCell>> = UNREAPED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let cells: Vec<Arc<ChildCell>> = CELLS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    kept.into_iter()
        .chain(cells)
        .find(|cell| cell.pid == pid && cell.unreaped())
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
    /// How the first stop that settled ended, whoever asked for it.
    stopped: Mutex<Option<Termination>>,
    /// Every signal delivered to the child, in order.
    signals: Mutex<Vec<libc::c_int>>,
    /// An exit watcher reaps the child. Without one, every wait reaps inline.
    watched: AtomicBool,
    /// Self-test only: the next KILL is not delivered.
    lose_kill: AtomicBool,
}

impl fmt::Debug for ChildCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// The owner's lock, held: nothing reaps the child or signals it except
/// through this guard. Self-test only.
pub struct Held<'a> {
    cell: &'a ChildCell,
    state: MutexGuard<'a, ChildState>,
}

impl Held<'_> {
    /// Sends `signal` while the child is unreaped.
    pub fn signal(&self, signal: libc::c_int) -> HarnessResult<bool> {
        self.cell.send(&self.state, signal)
    }
}

impl ChildCell {
    fn new(label: &str, child: Child, lose_kill: bool) -> Self {
        Self {
            pid: child.id(),
            label: label.to_owned(),
            state: Mutex::new(ChildState::Running(child)),
            changed: Condvar::new(),
            stopped: Mutex::new(None),
            signals: Mutex::default(),
            watched: AtomicBool::new(false),
            lose_kill: AtomicBool::new(lose_kill),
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

    fn unreaped(&self) -> bool {
        matches!(*self.lock(), ChildState::Running(_))
    }

    /// Self-test only: runs `f` while holding the owner's lock, so no reap
    /// and no other signal reaches the child meanwhile.
    pub fn while_held<R>(&self, f: impl FnOnce(&Held<'_>) -> R) -> R {
        let held = Held {
            cell: self,
            state: self.lock(),
        };
        f(&held)
    }

    /// Sends `signal` while the child is unreaped. False once it is reaped.
    pub fn signal(&self, signal: libc::c_int) -> HarnessResult<bool> {
        let state = self.lock();
        self.send(&state, signal)
    }

    fn send(&self, state: &ChildState, signal: libc::c_int) -> HarnessResult<bool> {
        if !matches!(*state, ChildState::Running(_)) {
            return Ok(false);
        }
        if signal == libc::SIGKILL && self.lose_kill.swap(false, Ordering::SeqCst) {
            return Ok(true);
        }
        // SAFETY: every reap takes the state lock, which the caller holds, so
        // the child is unreaped and its PID cannot have been reused.
        if unsafe { libc::kill(self.pid as libc::pid_t, signal) } == 0 {
            self.signals
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(signal);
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

    /// Without an exit watcher the owner reaps here, under its lock, without
    /// blocking.
    fn reap_unwatched(&self, state: &mut ChildState) {
        if self.watched.load(Ordering::SeqCst) {
            return;
        }
        let next = match state {
            ChildState::Running(child) => match child.try_wait() {
                Ok(Some(status)) => ChildState::Exited(status),
                Ok(None) => return,
                Err(error) => ChildState::Lost(format!("try_wait: {error}")),
            },
            _ => return,
        };
        *state = next;
        self.changed.notify_all();
    }

    pub fn exited(&self) -> HarnessResult<Option<ExitStatus>> {
        let mut state = self.lock();
        self.reap_unwatched(&mut state);
        match &*state {
            ChildState::Running(_) => Ok(None),
            ChildState::Exited(status) => Ok(Some(*status)),
            ChildState::Lost(why) => Err(self.lost(why)),
        }
    }

    /// The exit status once reaped, or `None` at the deadline. Without an
    /// exit watcher it polls `try_wait` under the lock, never blocking past
    /// the deadline.
    pub fn wait_reaped(&self, deadline: Instant) -> HarnessResult<Option<ExitStatus>> {
        let mut state = self.lock();
        loop {
            self.reap_unwatched(&mut state);
            match &*state {
                ChildState::Exited(status) => return Ok(Some(*status)),
                ChildState::Lost(why) => return Err(self.lost(why)),
                ChildState::Running(_) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let step = if self.watched.load(Ordering::SeqCst) {
                left
            } else {
                left.min(REAP_POLL)
            };
            state = self
                .changed
                .wait_timeout(state, step)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits until the child is observed stopped by job control, or until
    /// `deadline` (false). It never reaps the child or consumes the stop, and
    /// re-observes under the owner's lock, which it releases between polls.
    pub fn wait_stopped(&self, deadline: Instant) -> HarnessResult<bool> {
        let mut state = self.lock();
        loop {
            self.reap_unwatched(&mut state);
            match &*state {
                ChildState::Exited(status) => {
                    return Err(HarnessError::new(
                        Kind::Process,
                        format!(
                            "{} exited ({}) before it was observed stopped",
                            self.describe(),
                            exit_text(status)
                        ),
                    )
                    .with_pid(self.pid));
                }
                ChildState::Lost(why) => return Err(self.lost(why)),
                ChildState::Running(_) => {}
            }
            // The lock is held and the child is unreaped, so `pid` is ours.
            match observe_child(self.pid)? {
                Observed::Stopped => return Ok(true),
                Observed::NotAChild => {
                    return Err(self.lost("observing it found no such child"));
                }
                Observed::Running | Observed::Exited => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            state = self
                .changed
                .wait_timeout(state, left.min(STOP_POLL))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// TERM, up to `term_grace` for the reap, then KILL and up to
    /// `kill_grace`. A reaped child is never signalled. The stop is recorded.
    pub fn terminate(
        &self,
        term_grace: Duration,
        kill_grace: Duration,
    ) -> HarnessResult<Termination> {
        let stopped = self.term_then_kill(term_grace, kill_grace);
        self.record(stopped)
    }

    fn term_then_kill(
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

    /// KILL at once and up to `grace` for the reap. The stop is recorded.
    pub fn kill(&self, grace: Duration) -> HarnessResult<Termination> {
        let stopped = self.kill_now(grace);
        self.record(stopped)
    }

    fn kill_now(&self, grace: Duration) -> HarnessResult<Termination> {
        if let Some(status) = self.exited()? {
            return Ok(Termination::AlreadyExited(status));
        }
        self.signal(libc::SIGKILL)?;
        self.settled(Instant::now() + grace)
    }

    /// Keeps the first stop that settled: how the child stopped, and its
    /// exit status.
    fn record(&self, stopped: HarnessResult<Termination>) -> HarnessResult<Termination> {
        if let Ok(termination) = &stopped {
            self.stopped
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert(*termination);
        }
        stopped
    }

    /// How the first settled stop ended; `None` until one settled.
    pub fn stopped(&self) -> Option<Termination> {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every signal delivered to the child, in order, by name: whether a
    /// stop was a KILL at once or a TERM first.
    pub fn signals(&self) -> Vec<&'static str> {
        self.signals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|&signal| signal_name(signal))
            .collect()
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

    /// Reaps the exited child under the state lock. After ECHILD something
    /// else reaped it, so it is lost and never signalled. After another
    /// `waitid` failure it is killed first, so it never runs on unwatched.
    /// Either way the reap is bounded; a child still running afterwards stays
    /// owned, and every later wait reaps it inline.
    fn reap(&self, watch_error: Option<std::io::Error>) {
        let mut state = self.lock();
        let failure = watch_error.as_ref().map(watch_failure);
        let next = match &mut *state {
            ChildState::Running(_) if failure == Some(WatchFailure::ReapedElsewhere) => {
                Some(ChildState::Lost(format!(
                    "its exit watcher found no such child ({}): something else reaped it, so its \
                     PID is never signalled again",
                    watch_error
                        .as_ref()
                        .map(ToString::to_string)
                        .unwrap_or_default()
                )))
            }
            ChildState::Running(child) => {
                let mut why = watch_error
                    .as_ref()
                    .map(|error| format!("waitid: {error}; "))
                    .unwrap_or_default();
                if failure == Some(WatchFailure::KillAndReap)
                    && let Err(error) = child.kill()
                {
                    why.push_str(&format!("kill: {error}; "));
                }
                match reap_within(child, Instant::now() + DROP_REAP) {
                    Ok(Some(status)) => Some(ChildState::Exited(status)),
                    Ok(None) => None,
                    Err(error) => Some(ChildState::Lost(format!("{why}wait: {error}"))),
                }
            }
            _ => None,
        };
        if let Some(next) = next {
            *state = next;
        }
        self.watched.store(false, Ordering::SeqCst);
        drop(state);
        self.changed.notify_all();
    }
}

/// Polls `try_wait` until the child is reaped or `deadline`; `None` means it
/// still runs.
fn reap_within(child: &mut Child, deadline: Instant) -> std::io::Result<Option<ExitStatus>> {
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        thread::sleep(left.min(REAP_POLL));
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
pub struct LogFile {
    file: Option<File>,
    written: u64,
    dropped: u64,
}

impl LogFile {
    pub(super) fn create(path: &Path) -> HarnessResult<Self> {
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

    pub(super) fn line(&mut self, frame: &Frame) {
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

    pub(super) fn finish(&mut self) {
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

/// One child's stdout, as its drain (the stream's single consumer) saw it:
/// every frame passed the strict per-child stdout protocol in order, the
/// first violation is kept, and an operator command's stdout is kept whole.
pub struct StdoutWatch {
    state: Mutex<StdoutState>,
    changed: Condvar,
}

struct StdoutState {
    protocol: StdoutProtocol,
    violation: Option<String>,
    closed: bool,
    /// An operator command's stdout, and the first reason it is unusable.
    text: Option<String>,
    text_error: Option<String>,
    /// An operator command's stdout exactly as it was read, before framing.
    raw: Option<Vec<u8>>,
}

impl StdoutWatch {
    fn new(protocol: StdoutProtocol, collect: bool) -> Self {
        Self {
            state: Mutex::new(StdoutState {
                protocol,
                violation: None,
                closed: false,
                text: collect.then(String::new),
                text_error: None,
                raw: collect.then(Vec::new),
            }),
            changed: Condvar::new(),
        }
    }

    fn collects(&self) -> bool {
        self.lock().raw.is_some()
    }

    /// Keeps the bytes an operator command printed, as read, within the
    /// same bound as its text.
    fn tap(&self, bytes: &[u8]) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.text_error.is_none()
            && let Some(raw) = &mut state.raw
        {
            if raw.len() + bytes.len() > TOOL_STDOUT_CAP {
                state.text_error = Some(format!(
                    "printed more than {TOOL_STDOUT_CAP} bytes of stdout"
                ));
            } else {
                raw.extend_from_slice(bytes);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, StdoutState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn observe(&self, frame: &Frame) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.text_error.is_none()
            && let Some(text) = &mut state.text
        {
            if frame.truncated {
                state.text_error = Some(format!("printed a truncated stdout line ({})", frame.seq));
            } else if text.len() + frame.text.len() + 1 > TOOL_STDOUT_CAP {
                state.text_error = Some(format!(
                    "printed more than {TOOL_STDOUT_CAP} bytes of stdout"
                ));
            } else {
                text.push_str(&frame.text);
                text.push('\n');
            }
        }
        if state.violation.is_none()
            && let Err(error) = state.protocol.observe(frame)
        {
            state.violation = Some(error.message().to_owned());
        }
        drop(guard);
        self.changed.notify_all();
    }

    fn close(&self) {
        self.lock().closed = true;
        self.changed.notify_all();
    }

    /// The first stdout protocol violation, anywhere in the stream so far.
    pub fn violation(&self) -> Option<String> {
        self.lock().violation.clone()
    }
}

/// One stream's drain: frames are redacted, logged, offered to the stdout
/// protocol (stdout) or the capture (stderr), and kept in the ring.
struct Drain {
    stream: Stream,
    log: LogFile,
    secrets: SecretSet,
    ring: Arc<SharedRing>,
    stdout: Option<Arc<StdoutWatch>>,
    capture: Option<Arc<Capture>>,
    hits: Arc<AtomicU64>,
}

/// What an operator command printed, byte for byte, before framing: the
/// frames' text is sanitized, so it cannot be hashed as the output.
struct RawTap<R> {
    inner: R,
    watch: Option<Arc<StdoutWatch>>,
}

impl<R: Read> Read for RawTap<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let count = self.inner.read(buf)?;
        if let Some(watch) = &self.watch {
            watch.tap(&buf[..count]);
        }
        Ok(count)
    }
}

impl Drain {
    fn run(mut self, reader: impl Read, done: DrainDone) {
        let _done = done;
        let watch = self.stdout.clone().filter(|watch| watch.collects());
        let reader = RawTap {
            inner: reader,
            watch,
        };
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
            if let Some(stdout) = &self.stdout {
                stdout.observe(&frame);
            }
            if let Some(capture) = &self.capture {
                capture.observe(&frame);
            }
            self.ring.push(frame);
        }
        self.log.finish();
        if let Some(stdout) = &self.stdout {
            stdout.close();
        }
        if let Some(capture) = &self.capture {
            capture.close();
        }
    }
}

/// What a fixture keeps of each child it spawned.
#[derive(Clone)]
pub struct WriterHandle {
    cell: Arc<ChildCell>,
    drains: Arc<DrainTracker>,
    hits: Arc<AtomicU64>,
    logs: [PathBuf; 2],
    control_log: Option<PathBuf>,
    stdout: Arc<StdoutWatch>,
    capture: Arc<Capture>,
    ledger: Option<Arc<Ledger>>,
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

    /// The control journal's own log, for a child with a capability.
    pub fn control_log(&self) -> Option<&Path> {
        self.control_log.as_deref()
    }

    /// The first stdout protocol violation anywhere in the child's stream;
    /// any fails the case.
    pub fn stdout_violation(&self) -> Option<String> {
        self.stdout.violation()
    }

    /// The child's captured control journal and startup refusal.
    pub fn capture(&self) -> &Arc<Capture> {
        &self.capture
    }

    /// What the harness did on the child's control channel, for a child
    /// with a capability.
    pub fn ledger(&self) -> Option<&Arc<Ledger>> {
        self.ledger.as_ref()
    }

    /// The journal once `satisfied` holds, waiting until `deadline`.
    pub fn journal_until(
        &self,
        deadline: Instant,
        satisfied: impl FnMut(&[JournalEvent]) -> bool,
    ) -> HarnessResult<Vec<JournalEvent>> {
        self.capture
            .until(deadline, satisfied)
            .ok_or_else(|| self.journal_missing("the awaited events"))
    }

    /// The first journal event that matches `predicate`, waiting until
    /// `deadline`.
    pub fn journal_event(
        &self,
        deadline: Instant,
        mut predicate: impl FnMut(&JournalEvent) -> bool,
    ) -> HarnessResult<JournalEvent> {
        self.capture
            .until(deadline, |events| events.iter().any(&mut predicate))
            .and_then(|events| events.into_iter().find(|event| predicate(event)))
            .ok_or_else(|| self.journal_missing("the awaited event"))
    }

    /// The first server log event named `name` whose fields satisfy
    /// `predicate`, in stderr order, waiting until `deadline`.
    pub fn wait_event(
        &self,
        deadline: Instant,
        name: &str,
        predicate: impl FnMut(&Value) -> bool,
    ) -> HarnessResult<LogEvent> {
        self.wait_event_from(0, deadline, name, predicate)
    }

    /// As [`Self::wait_event`], among the events kept from `cursor` (an
    /// [`Self::event_cursor`]) on.
    pub fn wait_event_from(
        &self,
        cursor: usize,
        deadline: Instant,
        name: &str,
        predicate: impl FnMut(&Value) -> bool,
    ) -> HarnessResult<LogEvent> {
        self.capture
            .wait_log_event(cursor, name, deadline, predicate)
            .map_err(|miss| {
                let (events, missed) = self.capture.log_events();
                let why = match miss {
                    LogMiss::Deadline => "before the deadline",
                    LogMiss::Closed => "before its stderr closed",
                    LogMiss::Incomplete => "that it kept, and its event log missed some",
                };
                HarnessError::new(
                    Kind::Protocol,
                    format!(
                        "{} logged no matching {name} event from event {cursor} {why} ({} \
                         events kept, {missed} missed)",
                        self.cell.describe(),
                        events.len()
                    ),
                )
                .with_pid(self.cell.pid())
            })
    }

    /// How many server log events are kept so far: a cursor for
    /// [`Self::wait_event_from`], to wait only for later ones.
    pub fn event_cursor(&self) -> usize {
        self.capture.log_events().0.len()
    }

    /// Every server log event of the child, once it has exited and its
    /// output drains have finished: the complete list, for absence and
    /// count checks. Refused while the child runs, before its drains finish,
    /// and when its event log missed any.
    pub fn events_after_exit(&self) -> HarnessResult<Vec<LogEvent>> {
        let refused = |why: String| {
            HarnessError::new(
                Kind::Protocol,
                format!(
                    "the complete event log of {} is not available: {why}",
                    self.cell.describe()
                ),
            )
            .with_pid(self.cell.pid())
        };
        match self.cell.exited()? {
            Some(_) => {}
            None => return Err(refused("it still runs".into())),
        }
        if !self.drains.wait(Instant::now() + DRAIN_GRACE) || !self.capture.closed() {
            return Err(refused("its output drains did not finish".into()));
        }
        let (events, missed) = self.capture.log_events();
        if missed > 0 {
            return Err(refused(format!("{missed} events were missed")));
        }
        Ok(events)
    }

    fn journal_missing(&self, what: &str) -> HarnessError {
        let events = self.capture.events();
        let names: Vec<&str> = events.iter().map(|event| event.event.as_str()).collect();
        HarnessError::new(
            Kind::Protocol,
            format!(
                "the control journal of {} showed no {what} before {} ({} events: {}; \
                 violations: {:?})",
                self.cell.describe(),
                if self.capture.closed() {
                    "its stderr closed"
                } else {
                    "the deadline"
                },
                events.len(),
                names.join(", "),
                self.capture.violations()
            ),
        )
        .with_pid(self.cell.pid())
    }

    /// The error of a wait (for `waited`) that ended because the child
    /// refused its startup: `Some` once the child has exited, within a bound,
    /// and printed a refusal line. A typed refusal keeps its exact code and
    /// status. The line is read only after stderr closed, so it is complete.
    pub fn refusal_after_exit(&self, waited: &str) -> Option<HarnessError> {
        let status = match self.cell.wait_reaped(Instant::now() + REFUSAL_EXIT) {
            Ok(Some(status)) => status,
            Ok(None) | Err(_) => return None,
        };
        let complete = self.drains.wait(Instant::now() + DRAIN_GRACE);
        let refusal = self.capture.refusal()?;
        let mut error = HarnessError::new(
            Kind::Refused,
            format!(
                "{} refused its startup while the harness waited for {waited}, and exited ({}): \
                 {}{}",
                self.cell.describe(),
                exit_text(&status),
                clip(&refusal.error),
                if complete {
                    ""
                } else {
                    "; its output drains did not finish"
                }
            ),
        )
        .with_pid(self.cell.pid());
        if let (Some(code), Some(status)) = (&refusal.code, refusal.status) {
            error = error.with_code(code.as_str()).with_status(status);
        }
        Some(error)
    }

    /// The child's part of a failure manifest: how it stopped, its exit
    /// status, its refusal, and its control channel and journal.
    pub fn evidence(&self, root: &Path) -> Value {
        let exit = match self.cell.exited() {
            Ok(Some(status)) => exit_json(&status),
            Ok(None) | Err(_) => Value::Null,
        };
        let control = self.ledger.as_ref().map(|ledger| {
            let mut summary = ledger.summary();
            summary["journal"] = self.capture.summary();
            summary["journal"]["log"] = json!(
                self.control_log
                    .as_deref()
                    .map(|log| super::evidence::relative(root, log))
            );
            summary
        });
        json!({
            "stopped": self.cell.stopped().map(|termination| termination.how()),
            "signals": self.cell.signals(),
            "exit": exit,
            "refusal": self.capture.refusal().map(|refusal| refusal.to_json()),
            "violations": self.capture.violations(),
            "stdout_violation": self.stdout.violation(),
            "control": control,
        })
    }
}

/// A running child and its guard.
pub struct WriterProcess {
    cell: Arc<ChildCell>,
    watcher: Option<JoinHandle<()>>,
    drains: Arc<DrainTracker>,
    drain_threads: Vec<JoinHandle<()>>,
    ring: Arc<SharedRing>,
    stdout: Arc<StdoutWatch>,
    port: Option<DataPort>,
    capability: Option<Capability>,
    control_taken: bool,
    program: PathBuf,
    logs: [PathBuf; 2],
    control_log: Option<PathBuf>,
    capture: Arc<Capture>,
    ledger: Option<Arc<Ledger>>,
    hits: Arc<AtomicU64>,
}

impl fmt::Debug for WriterProcess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (port, control_port) = {
            let state = self.stdout.lock();
            (state.protocol.data_address(), state.protocol.control_port())
        };
        f.debug_struct("WriterProcess")
            .field("child", &self.cell.describe())
            .field("port", &port)
            .field("control_port", &control_port)
            .finish_non_exhaustive()
    }
}

impl WriterProcess {
    /// Spawns `spec` with `logs/<label>.stdout.log` and `.stderr.log`, and
    /// `.control.jsonl` for a child with a capability. The guard is in place
    /// before anything else can fail.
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
        let control_log = spec
            .control
            .as_ref()
            .map(|_| logs.join(format!("{label}.control.jsonl")));
        let stdout_log = LogFile::create(&paths[0])?;
        let stderr_log = LogFile::create(&paths[1])?;
        let journal_log = control_log.as_deref().map(LogFile::create).transpose()?;
        let mut child = spec.command(cwd).spawn().map_err(|error| {
            HarnessError::io(
                Kind::Process,
                &format!("spawn {} as {label}", spec.executable().display()),
                &error,
            )
        })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let run = spec
            .control
            .as_ref()
            .map(|capability| capability.run().clone());
        let capture = Arc::new(Capture::new(run.clone(), child.id(), journal_log));
        // The guard: from here a drop, an early return or a panic kills and
        // reaps the child.
        let cell = Arc::new(ChildCell::new(label, child, spec.inject_lost_kill));
        register(&cell);
        let protocol = StdoutProtocol::for_child(spec.control.is_some());
        let mut process = Self {
            cell,
            watcher: None,
            drains: Arc::new(DrainTracker::new()),
            drain_threads: Vec::new(),
            ring: Arc::new(SharedRing::new(RING_FRAMES, RING_BYTES)),
            stdout: Arc::new(StdoutWatch::new(protocol, spec.collect_stdout)),
            port: None,
            capability: spec.control.clone(),
            control_taken: false,
            program: spec.executable().to_path_buf(),
            logs: paths,
            control_log,
            capture,
            ledger: run.map(|run| Arc::new(Ledger::new(run))),
            hits: Arc::default(),
        };
        let pid = process.pid();
        let watched = process.cell.clone();
        process.cell.watched.store(true, Ordering::SeqCst);
        let watch_error = spec.inject_watch_error;
        let watcher = if spec.inject_watcher_start_failure {
            Err(std::io::Error::other(
                "S7 self-test: the exit watcher was injected to fail to start",
            ))
        } else {
            thread::Builder::new()
                .name(format!("s7-reap-{pid}"))
                .spawn(move || match watch_error {
                    Some(errno) => watched.reap(Some(std::io::Error::from_raw_os_error(errno))),
                    None => watch_exit(&watched),
                })
        };
        match watcher {
            Ok(watcher) => process.watcher = Some(watcher),
            Err(error) => {
                // No watcher: the owner reaps inline, the guard's drop included.
                process.cell.watched.store(false, Ordering::SeqCst);
                return Err(
                    HarnessError::io(Kind::Process, "start the exit watcher", &error).with_pid(pid),
                );
            }
        }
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
        process.start_drain(Stream::Stdout, stdout, stdout_log, secrets)?;
        process.start_drain(Stream::Stderr, stderr, stderr_log, secrets)?;
        Ok(process)
    }

    fn start_drain(
        &mut self,
        stream: Stream,
        reader: impl Read + Send + 'static,
        log: LogFile,
        secrets: &SecretSet,
    ) -> HarnessResult<()> {
        let drain = Drain {
            stream,
            log,
            secrets: secrets.clone(),
            ring: self.ring.clone(),
            stdout: (stream == Stream::Stdout).then(|| self.stdout.clone()),
            capture: (stream == Stream::Stderr).then(|| self.capture.clone()),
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

    /// The program the child runs: the server binary, unless a self-test
    /// replaced it.
    pub fn program(&self) -> &Path {
        &self.program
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
            control_log: self.control_log.clone(),
            stdout: self.stdout.clone(),
            capture: self.capture.clone(),
            ledger: self.ledger.clone(),
        }
    }

    pub fn signal(&self, signal: libc::c_int) -> HarnessResult<bool> {
        self.cell.signal(signal)
    }

    /// Waits until the child is observed stopped by job control (after
    /// SIGSTOP), without reaping it; false at the deadline.
    pub fn wait_stopped(&self, deadline: Instant) -> HarnessResult<bool> {
        self.cell.wait_stopped(deadline)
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

    /// The child's exit status once it is reaped; `None` while it runs.
    pub fn exit_status(&self) -> HarnessResult<Option<ExitStatus>> {
        self.cell.exited()
    }

    /// How the first settled stop of the child ended, whoever asked for it.
    pub fn stopped(&self) -> Option<Termination> {
        self.cell.stopped()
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

    /// See [`WriterHandle::wait_event`].
    pub fn wait_event(
        &self,
        deadline: Instant,
        name: &str,
        predicate: impl FnMut(&Value) -> bool,
    ) -> HarnessResult<LogEvent> {
        self.handle().wait_event(deadline, name, predicate)
    }

    /// See [`WriterHandle::wait_event_from`].
    pub fn wait_event_from(
        &self,
        cursor: usize,
        deadline: Instant,
        name: &str,
        predicate: impl FnMut(&Value) -> bool,
    ) -> HarnessResult<LogEvent> {
        self.handle()
            .wait_event_from(cursor, deadline, name, predicate)
    }

    /// See [`WriterHandle::event_cursor`].
    pub fn event_cursor(&self) -> usize {
        self.handle().event_cursor()
    }

    /// See [`WriterHandle::events_after_exit`].
    pub fn events_after_exit(&self) -> HarnessResult<Vec<LogEvent>> {
        self.handle().events_after_exit()
    }

    /// The stdout and stderr logs.
    pub fn log_paths(&self) -> (&Path, &Path) {
        (&self.logs[0], &self.logs[1])
    }

    /// The control journal's own log, for a child with a capability.
    pub fn control_log(&self) -> Option<&Path> {
        self.control_log.as_deref()
    }

    /// How many secret occurrences the drains redacted.
    pub fn secret_hits(&self) -> u64 {
        self.hits.load(Ordering::SeqCst)
    }

    /// The first stdout protocol violation anywhere in the stream so far.
    pub fn stdout_violation(&self) -> Option<String> {
        self.stdout.violation()
    }

    /// The validated control journal so far.
    pub fn journal_events(&self) -> Vec<JournalEvent> {
        self.capture.events()
    }

    /// Malformed journal frames and refusal lines; any of them fails the
    /// case at finish.
    pub fn journal_violations(&self) -> Vec<String> {
        self.capture.violations()
    }

    /// The startup refusal line the child printed, if any.
    pub fn refusal(&self) -> Option<StartupRefusal> {
        self.capture.refusal()
    }

    /// The journal once `satisfied` holds, waiting until `deadline`.
    pub fn journal_until(
        &self,
        deadline: Instant,
        satisfied: impl FnMut(&[JournalEvent]) -> bool,
    ) -> HarnessResult<Vec<JournalEvent>> {
        self.handle().journal_until(deadline, satisfied)
    }

    /// The first journal event that matches `predicate`, waiting until
    /// `deadline`.
    pub fn journal_event(
        &self,
        deadline: Instant,
        predicate: impl FnMut(&JournalEvent) -> bool,
    ) -> HarnessResult<JournalEvent> {
        self.handle().journal_event(deadline, predicate)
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

    fn violation(&self, violation: &str) -> HarnessError {
        HarnessError::new(
            Kind::Protocol,
            format!(
                "{} broke its stdout protocol: {violation}",
                self.cell.describe()
            ),
        )
        .with_pid(self.pid())
    }

    /// Waits until the stdout drain has seen what `ready` needs. Any
    /// violation the drain recorded, anywhere in the stream so far, fails the
    /// wait first. A child that closes stdout after a startup refusal yields
    /// that refusal.
    fn wait_stdout(
        &self,
        deadline: Instant,
        what: &str,
        ready: impl Fn(&StdoutProtocol) -> bool,
    ) -> HarnessResult<()> {
        let mut state = self.stdout.lock();
        loop {
            if let Some(violation) = state.violation.clone() {
                drop(state);
                return Err(self.violation(&violation));
            }
            if ready(&state.protocol) {
                return Ok(());
            }
            if state.closed {
                drop(state);
                let refused = self
                    .handle()
                    .refusal_after_exit(&format!("its {what} frame"));
                return Err(refused.unwrap_or_else(|| {
                    self.failure(&format!("closed stdout without a {what} frame"), true)
                }));
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(state);
                return Err(self.failure(
                    &format!("printed no {what} frame before the deadline"),
                    false,
                ));
            }
            state = self
                .stdout
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits for the child's `LISTENING` frame and returns its serialized
    /// data port. Every stdout frame passes the strict stdout protocol in its
    /// drain; a violation anywhere before this call fails it.
    pub fn wait_listening(&mut self, deadline: Instant) -> HarnessResult<DataPort> {
        self.wait_stdout(deadline, "LISTENING", |protocol| {
            protocol.data_address().is_some()
        })?;
        if let Some(port) = &self.port {
            return Ok(port.clone());
        }
        let address = self.stdout.lock().protocol.data_address();
        let address = address.ok_or_else(|| self.failure("has no data port", false))?;
        let port = DataPort::new(address, self.pid())?;
        self.port = Some(port.clone());
        Ok(port)
    }

    /// Waits for `CONTROL_READY` and returns the child's control client,
    /// built from the capability it was spawned with. A child has one
    /// client; a second request is refused.
    pub fn wait_control(&mut self, deadline: Instant) -> HarnessResult<Control> {
        let (Some(capability), Some(ledger)) = (self.capability.clone(), self.ledger.clone())
        else {
            return Err(HarnessError::new(
                Kind::Control,
                format!(
                    "{} was spawned without a control capability",
                    self.cell.describe()
                ),
            )
            .with_pid(self.pid()));
        };
        if self.control_taken {
            return Err(HarnessError::new(
                Kind::Control,
                format!(
                    "the control client of {} was already handed out; a child has one",
                    self.cell.describe()
                ),
            )
            .with_pid(self.pid()));
        }
        self.wait_stdout(deadline, "CONTROL_READY", |protocol| {
            protocol.control_port().is_some()
        })?;
        let port = self.stdout.lock().protocol.control_port();
        let port = port.ok_or_else(|| self.failure("has no control port", false))?;
        self.control_taken = true;
        Control::new(port, &capability, ledger, self.handle())
    }

    /// For an operator command: waits for its exit and its complete output,
    /// and returns its status and stdout, which must hold no truncated line.
    pub fn wait_tool(&self, deadline: Instant) -> HarnessResult<(ExitStatus, String)> {
        let status = self.wait_exit(deadline)?;
        if !self.drains.wait(Instant::now() + DRAIN_GRACE) {
            return Err(self.failure("did not finish its output", false));
        }
        let (violation, text, text_error) = {
            let state = self.stdout.lock();
            (
                state.violation.clone(),
                state.text.clone(),
                state.text_error.clone(),
            )
        };
        if let Some(violation) = violation {
            return Err(self.violation(&violation));
        }
        if let Some(problem) = text_error {
            return Err(self.failure(&problem, false));
        }
        let text = text.ok_or_else(|| {
            self.failure(
                "was not spawned as an operator command, so its stdout was not kept",
                false,
            )
        })?;
        Ok((status, text))
    }

    /// [`Self::wait_tool`], with the exact bytes the command printed on
    /// stdout instead of its frames' text.
    pub fn wait_tool_bytes(&self, deadline: Instant) -> HarnessResult<(ExitStatus, Vec<u8>)> {
        let (status, _) = self.wait_tool(deadline)?;
        let raw = self.stdout.lock().raw.clone();
        let raw = raw.ok_or_else(|| {
            self.failure(
                "was not spawned as an operator command, so its stdout was not kept",
                false,
            )
        })?;
        Ok((status, raw))
    }

    /// TERM, a bounded grace, then KILL; then waits for complete logs. The
    /// stop and the exit status are recorded.
    pub fn terminate(
        &self,
        term_grace: Duration,
        kill_grace: Duration,
    ) -> HarnessResult<Termination> {
        let termination = self.cell.terminate(term_grace, kill_grace)?;
        self.logs_complete(termination)
    }

    /// KILL at once, a bounded wait for the reap, then complete logs. The
    /// stop and the exit status are recorded.
    pub fn kill(&self, grace: Duration) -> HarnessResult<Termination> {
        let termination = self.cell.kill(grace)?;
        self.logs_complete(termination)
    }

    fn logs_complete(&self, termination: Termination) -> HarnessResult<Termination> {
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
        // never panic. Without an exit watcher the kill reaps inline, within
        // the same bound.
        let mut notes = Vec::new();
        let killed = self.cell.kill(DROP_REAP);
        if let Err(error) = killed {
            notes.push(error.to_string());
        }
        if self.cell.unreaped() {
            keep_unreaped(&self.cell);
            notes.push(format!(
                "it was not reaped within {DROP_REAP:?} of KILL, so its owner is kept \
                 (process::owner_of) and reports it"
            ));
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
