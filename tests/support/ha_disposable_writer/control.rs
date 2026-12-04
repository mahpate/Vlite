//! S7's side of S2d's private control channel (D2), through
//! `ha_control::Client` unchanged: one client per controlled child. Every
//! command is bounded. `go` and `continue` are sent at most once and never
//! retried, and neither is a release whose reply was lost. A wait's
//! `timeout_ms` never exceeds the server's own bound, and a passed deadline
//! is never sent. A command the server refuses keeps its exact code. A
//! transport failure after the child refused its startup and exited surfaces
//! as that refusal (`Kind::Refused`, with its code and status). The ledger
//! records what was sent, for the fixture's manifest and its finish check: a
//! live child with an outstanding barrier or park fails the case and is
//! killed.
//!
//! Parks (S2d hook item 4) are decided from the journal alone. S2d journals
//! every line under the lock that guards its park flags, and sets a flag
//! before it journals the park's `command_completed`, so a park point entry
//! journaled after that completion waits (`park_state`).

use super::bootstrap::{AuthorityView, Transfer};
use super::capability::{Capability, RunId};
use super::capture::LogMiss;
use super::frames::{self, AttemptExpectation, JournalEvent, clip};
use super::ha_control::{self, Client, Site};
use super::process::{WriterHandle, exit_text};
use super::{HarnessError, HarnessResult, Kind};
use serde_json::{Value, json};
use std::fmt;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The server's bound on any wait (`DEFAULT_TIMEOUT` in S2d's `control.rs`).
pub const SERVER_WAIT_MAX: Duration = Duration::from_secs(30);
/// The client's deadline per command: the server's bound plus a margin for
/// the frames themselves (the client allows at most 60 s).
pub const CLIENT_DEADLINE: Duration = Duration::from_secs(35);
/// How far the journal may trail a reply it belongs with.
const JOURNAL_LAG: Duration = Duration::from_secs(10);

/// An S2d fault barrier, by its wire name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarrierPoint {
    BeforeHeadCas,
    AfterFinalAuthorityCheckBeforeAck,
    AfterRestoreBeforeClaim,
    AfterClaimBeforeFirstHead,
    AfterFirstHeadBeforeReady,
    AfterUploadBeforeResponse,
    BeforeNewWriteAdmission,
    AfterCommitCheckBeforeLocalMutation,
    BeforeLocalFlush,
    BeforeBackupStateWrite,
    DuringRestoreReplay,
}

impl BarrierPoint {
    /// Every barrier, in the order of S2d's `parse_barrier`.
    pub const ALL: [Self; 11] = [
        Self::BeforeHeadCas,
        Self::AfterFinalAuthorityCheckBeforeAck,
        Self::AfterRestoreBeforeClaim,
        Self::AfterClaimBeforeFirstHead,
        Self::AfterFirstHeadBeforeReady,
        Self::AfterUploadBeforeResponse,
        Self::BeforeNewWriteAdmission,
        Self::AfterCommitCheckBeforeLocalMutation,
        Self::BeforeLocalFlush,
        Self::BeforeBackupStateWrite,
        Self::DuringRestoreReplay,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::BeforeHeadCas => "before-head-cas",
            Self::AfterFinalAuthorityCheckBeforeAck => "after-final-authority-check-before-ack",
            Self::AfterRestoreBeforeClaim => "after-restore-before-claim",
            Self::AfterClaimBeforeFirstHead => "after-claim-before-first-head",
            Self::AfterFirstHeadBeforeReady => "after-first-head-before-ready",
            Self::AfterUploadBeforeResponse => "after-upload-before-response",
            Self::BeforeNewWriteAdmission => "before-new-write-admission",
            Self::AfterCommitCheckBeforeLocalMutation => "after-commit-check-before-local-mutation",
            Self::BeforeLocalFlush => "before-local-flush",
            Self::BeforeBackupStateWrite => "before-backup-state-write",
            Self::DuringRestoreReplay => "during-restore-replay",
        }
    }

    /// Reached at a data-port request's site (decision 22(d)), named by the
    /// request's `x-request-id`, rather than at the attempt's own site.
    pub fn request_scoped(self) -> bool {
        matches!(
            self,
            Self::AfterFinalAuthorityCheckBeforeAck
                | Self::BeforeNewWriteAdmission
                | Self::AfterCommitCheckBeforeLocalMutation
                | Self::BeforeLocalFlush
        )
    }

    /// Reached on the startup path that `continue` releases, so it is armed
    /// after `wait-attempt` and before `continue` (decision 22 addendum):
    /// armed later, its occurrence may already have passed.
    pub fn before_continue(self) -> bool {
        matches!(
            self,
            Self::AfterRestoreBeforeClaim
                | Self::DuringRestoreReplay
                | Self::AfterClaimBeforeFirstHead
                | Self::AfterFirstHeadBeforeReady
        )
    }
}

/// Where an armed barrier pauses: at the announced attempt's own site, or
/// at one of its data-port requests, named by its `x-request-id`
/// (`<pid>-<counter>`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BarrierScope {
    Attempt,
    Request(String),
}

/// The harness's arming rules, checked before anything is sent: the scope
/// matches where the barrier is reached, a request is this child's
/// `<pid>-<counter>` with a canonical nonzero counter, and a startup barrier
/// is armed before `continue`.
pub fn check_arm(
    barrier: BarrierPoint,
    scope: &BarrierScope,
    continued: bool,
    pid: u32,
) -> HarnessResult<()> {
    let refuse = |why: String| {
        HarnessError::new(
            Kind::Control,
            format!("arming {} refused: {why}", barrier.name()),
        )
    };
    match scope {
        BarrierScope::Attempt if barrier.request_scoped() => {
            return Err(refuse(
                "it is reached at a request's site, so the scope names the request".into(),
            ));
        }
        BarrierScope::Request(_) if !barrier.request_scoped() => {
            return Err(refuse(
                "it is reached at the attempt's own site, which names no request".into(),
            ));
        }
        BarrierScope::Request(id) => {
            let owned = id.split_once('-').is_some_and(|(owner, counter)| {
                owner == pid.to_string() && canonical_counter(counter)
            });
            if !owned {
                return Err(refuse(format!(
                    "request {:?} is not this child's <{pid}>-<counter>",
                    clip(id)
                )));
            }
        }
        BarrierScope::Attempt => {}
    }
    if continued && barrier.before_continue() {
        return Err(refuse(
            "a startup barrier is armed after wait-attempt and before continue; after continue \
             its occurrence may already have passed"
                .into(),
        ));
    }
    Ok(())
}

fn canonical_counter(text: &str) -> bool {
    (1..=20).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && !text.starts_with('0')
}

/// The `timeout_ms` a bounded wait sends: what is left of `deadline`, never
/// more than the server's bound. `None` once less than a millisecond is
/// left: such a wait is not sent.
pub fn wait_budget(deadline: Instant, now: Instant) -> Option<u64> {
    let left = deadline.checked_duration_since(now)?.min(SERVER_WAIT_MAX);
    u64::try_from(left.as_millis())
        .ok()
        .filter(|&millis| millis >= 1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BarrierState {
    Armed,
    /// Its release was sent and the reply lost: unresolved, never retried.
    Releasing,
    Released,
    Disarmed,
}

impl BarrierState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Armed => "armed",
            Self::Releasing => "release-unresolved",
            Self::Released => "released",
            Self::Disarmed => "disarmed",
        }
    }
}

struct Entry {
    barrier: BarrierPoint,
    site: Site,
    occurrence: u32,
    state: BarrierState,
}

/// A task with a park point (S2d hook item 4): the authority monitor parks
/// there before every recheck, and the shutdown once, before its drain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkTask {
    Monitor,
    Shutdown,
}

impl ParkTask {
    pub const ALL: [Self; 2] = [Self::Monitor, Self::Shutdown];

    /// Its wire name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Monitor => "monitor",
            Self::Shutdown => "shutdown",
        }
    }

    fn index(self) -> usize {
        match self {
            Self::Monitor => 0,
            Self::Shutdown => 1,
        }
    }
}

/// What the harness knows of one task's park.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskState {
    Parked,
    /// A park or unpark was sent and its outcome is unknown.
    Unresolved,
    Unparked,
}

impl TaskState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Parked => "parked",
            Self::Unresolved => "unresolved",
            Self::Unparked => "unparked",
        }
    }
}

#[derive(Default)]
struct LedgerState {
    port: Option<u16>,
    go: bool,
    attempt: Option<Site>,
    continued: bool,
    barriers: Vec<Entry>,
    /// The one transfer: sent, refused, unresolved or applied.
    transfer: Option<&'static str>,
    /// Each task's park, by `ParkTask::index`.
    parks: [Option<TaskState>; 2],
    /// Archive triggers the server accepted.
    archive_triggers: u32,
    /// The one storage-full injection: sent, refused, unresolved, armed or
    /// consumed.
    injection: Option<&'static str>,
}

fn site_json(site: &Site) -> Value {
    json!({
        "tenant": site.tenant,
        "attempt": site.attempt,
        "epoch": site.epoch,
        "request": site.request,
    })
}

/// What the harness sent on one child's control channel. The fixture reads
/// it for the manifest, and a live child with an outstanding barrier or
/// park fails the case and is killed rather than terminated.
pub struct Ledger {
    run: RunId,
    state: Mutex<LedgerState>,
}

impl Ledger {
    pub fn new(run: RunId) -> Self {
        Self {
            run,
            state: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, LedgerState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn run(&self) -> &RunId {
        &self.run
    }

    /// Every barrier still armed, or whose release is unresolved, and every
    /// task parked, or whose park or unpark is unresolved.
    pub fn outstanding(&self) -> Vec<String> {
        let state = self.lock();
        let barriers = state
            .barriers
            .iter()
            .filter(|entry| matches!(entry.state, BarrierState::Armed | BarrierState::Releasing))
            .map(|entry| {
                format!(
                    "{}@{} ({})",
                    entry.barrier.name(),
                    entry.occurrence,
                    entry.state.as_str()
                )
            });
        let parks = ParkTask::ALL
            .into_iter()
            .filter_map(|task| match state.parks[task.index()] {
                Some(park @ (TaskState::Parked | TaskState::Unresolved)) => {
                    Some(format!("{} {}", task.name(), park.as_str()))
                }
                _ => None,
            });
        barriers.chain(parks).collect()
    }

    /// The control channel's part of a manifest entry.
    pub fn summary(&self) -> Value {
        let state = self.lock();
        let parks: serde_json::Map<String, Value> = ParkTask::ALL
            .into_iter()
            .map(|task| {
                let park = state.parks[task.index()].map(TaskState::as_str);
                (task.name().to_owned(), json!(park))
            })
            .collect();
        json!({
            "run": self.run.as_str(),
            "port": state.port,
            "go": state.go,
            "attempt": state.attempt.as_ref().map(site_json),
            "continued": state.continued,
            "transfer": state.transfer,
            "parks": parks,
            "archive_triggers": state.archive_triggers,
            "injection": state.injection,
            "barriers": state
                .barriers
                .iter()
                .map(|entry| {
                    json!({
                        "barrier": entry.barrier.name(),
                        "request": entry.site.request,
                        "occurrence": entry.occurrence,
                        "state": entry.state.as_str(),
                    })
                })
                .collect::<Vec<_>>(),
        })
    }
}

/// A barrier this control armed. It names its child's run, so it never acts
/// on another child; its state lives in the ledger.
#[derive(Clone, Debug)]
pub struct ArmedBarrier {
    run: RunId,
    index: usize,
    barrier: BarrierPoint,
    site: Site,
    occurrence: NonZeroU32,
}

impl ArmedBarrier {
    pub fn barrier(&self) -> BarrierPoint {
        self.barrier
    }

    pub fn site(&self) -> &Site {
        &self.site
    }

    pub fn occurrence(&self) -> NonZeroU32 {
        self.occurrence
    }
}

/// Request 7: an armed barrier's occurrence that paused at the server, as
/// `Control::wait_arrival` answered it, with its child's pid and its site: a
/// request's (`<pid>-<counter>`) or the attempt's own. `PendingHttp::arrived`
/// checks a pending call against it.
#[derive(Clone, Debug)]
pub struct Arrival {
    pid: u32,
    barrier: BarrierPoint,
    site: Site,
}

impl Arrival {
    /// Self-test only: an arrival no barrier answered, for the data port's
    /// own tests against a fake writer.
    pub fn self_test(pid: u32, barrier: BarrierPoint, request: Option<&str>) -> Self {
        Self {
            pid,
            barrier,
            site: Site {
                tenant: "s7-self-test".into(),
                attempt: "0".repeat(32),
                epoch: 1,
                request: request.map(str::to_owned),
            },
        }
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn barrier(&self) -> BarrierPoint {
        self.barrier
    }

    pub fn site(&self) -> &Site {
        &self.site
    }

    /// The request the barrier paused, or `None` at the attempt's own site.
    pub fn request(&self) -> Option<&str> {
        self.site.request.as_deref()
    }
}

/// A failure that answered definitely: nothing happened at the server.
fn definite(error: &ha_control::Error) -> bool {
    matches!(
        error,
        ha_control::Error::Remote { .. } | ha_control::Error::InvalidInput(_)
    )
}

const ENTERED: &str = "park_point_entered";
const COMPLETED: &str = "park_point_completed";

/// One park point line of the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParkPoint {
    Entered(ParkTask),
    /// With whether its wait ended well (`false`: the control failed).
    Completed(ParkTask, bool),
}

/// Journal event `index` as a park point line, `None` for any other event.
/// A park point line must be exactly as S2d's `park_point` journals it: a
/// `{"task"}` command naming a task, and a null detail on entry or `{"ok"}`
/// on completion.
fn park_point(index: usize, event: &JournalEvent) -> Result<Option<ParkPoint>, String> {
    let entered = match event.event.as_str() {
        ENTERED => true,
        COMPLETED => false,
        _ => return Ok(None),
    };
    let malformed = |what: &str, value: &Value| {
        format!(
            "journal event {index} ({}) has a malformed {what}: {}",
            event.event,
            clip(&value.to_string())
        )
    };
    let task = ParkTask::ALL
        .into_iter()
        .find(|task| event.command == json!({ "task": task.name() }))
        .ok_or_else(|| malformed("command", &event.command))?;
    if entered {
        return if event.detail.is_null() {
            Ok(Some(ParkPoint::Entered(task)))
        } else {
            Err(malformed("detail", &event.detail))
        };
    }
    let ok = event
        .detail
        .as_object()
        .filter(|detail| detail.len() == 1)
        .and_then(|detail| detail.get("ok"))
        .and_then(Value::as_bool)
        .ok_or_else(|| malformed("detail", &event.detail))?;
    Ok(Some(ParkPoint::Completed(task, ok)))
}

/// Where a task stands after a park the server applied, decided from the
/// journal alone ([`park_state`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkState {
    /// It entered its park point after the park applied, at this journal
    /// index, and waits there.
    Parked(usize),
    /// It never entered its park point, or it completed its last entry: its
    /// next entry waits.
    Pending,
    /// It entered its park point, at this journal index, before the park
    /// applied and has not completed it: it may wait there, or be about to
    /// pass. Only an unpark settles which.
    Unsettled(usize),
}

/// Where `task` stands once the park whose `command_completed` is journal
/// event `applied` took effect. An entry journaled after that completion
/// waits; one before it may not. A failed park point (the control failed),
/// an entry after the park that completed (the task passed while parked),
/// and an entry or completion out of turn are errors.
pub fn park_state(
    events: &[JournalEvent],
    task: ParkTask,
    applied: usize,
) -> Result<ParkState, String> {
    match events.get(applied) {
        Some(event) if event.event == "command_completed" => {}
        Some(event) => {
            return Err(format!(
                "journal event {applied} is {}, not a command_completed",
                clip(&event.event)
            ));
        }
        None => {
            return Err(format!(
                "journal event {applied} is not in the journal ({} events)",
                events.len()
            ));
        }
    }
    let mut open = None;
    for (index, event) in events.iter().enumerate() {
        match park_point(index, event)? {
            Some(ParkPoint::Entered(of)) if of == task => {
                if let Some(entry) = open {
                    return Err(format!(
                        "the {} entered its park point again at journal event {index}, without \
                         completing its entry at {entry}",
                        task.name()
                    ));
                }
                open = Some(index);
            }
            Some(ParkPoint::Completed(of, ok)) if of == task => {
                let Some(entry) = open.take() else {
                    return Err(format!(
                        "the {} completed a park point at journal event {index} that it never \
                         entered",
                        task.name()
                    ));
                };
                if !ok {
                    return Err(format!(
                        "the {} park point entered at journal event {entry} failed at {index}: \
                         the control failed",
                        task.name()
                    ));
                }
                if entry > applied {
                    return Err(format!(
                        "the {} passed its park point at journal event {index} while parked: it \
                         entered at {entry}, after the park at {applied}",
                        task.name()
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(match open {
        Some(entry) if entry > applied => ParkState::Parked(entry),
        Some(entry) => ParkState::Unsettled(entry),
        None => ParkState::Pending,
    })
}

/// The journal index of `task`'s first park point entry before journal
/// event `before`, if any. The shutdown passes its park point once, so an
/// entry before its park means the park came too late.
pub fn entered_before(
    events: &[JournalEvent],
    task: ParkTask,
    before: usize,
) -> Result<Option<usize>, String> {
    for (index, event) in events.iter().enumerate().take(before) {
        if park_point(index, event)? == Some(ParkPoint::Entered(task)) {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// The journal index of the completion of `task`'s park point entry at
/// journal index `entry`, once it is journaled; an error if it failed.
pub fn entry_completed(
    events: &[JournalEvent],
    task: ParkTask,
    entry: usize,
) -> Option<Result<usize, String>> {
    for (index, event) in events.iter().enumerate().skip(entry + 1) {
        match park_point(index, event) {
            Err(why) => return Some(Err(why)),
            Ok(Some(ParkPoint::Completed(of, ok))) if of == task => {
                return Some(if ok {
                    Ok(index)
                } else {
                    Err(format!(
                        "the {} park point entered at journal event {entry} failed at {index}: \
                         the control failed",
                        task.name()
                    ))
                });
            }
            Ok(_) => {}
        }
    }
    None
}

/// The first `command_completed` at journal index `from` or later whose
/// command is exactly `command`: its index, and whether it succeeded.
pub fn command_completed(
    events: &[JournalEvent],
    from: usize,
    command: &Value,
) -> Option<(usize, bool)> {
    events
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, event)| event.event == "command_completed" && &event.command == command)
        .map(|(index, event)| (index, event.detail["ok"] == json!(true)))
}

/// The journal index of the second monitor `park_point_completed` at
/// journal index `cursor` or later, once journaled
/// ([`Control::monitor_rechecked`]); an error if a park point line is
/// malformed or the monitor's failed.
pub fn rechecked(events: &[JournalEvent], cursor: usize) -> Option<Result<usize, String>> {
    let mut completed = 0;
    for (index, event) in events.iter().enumerate().skip(cursor) {
        match park_point(index, event) {
            Err(why) => return Some(Err(why)),
            Ok(Some(ParkPoint::Completed(ParkTask::Monitor, ok))) => {
                if !ok {
                    return Some(Err(format!(
                        "the monitor's park point failed at journal event {index}: the control \
                         failed"
                    )));
                }
                completed += 1;
                if completed == 2 {
                    return Some(Ok(index));
                }
            }
            Ok(_) => {}
        }
    }
    None
}

/// The journal index of the first `archive_trigger_consumed` at journal
/// index `from` or later, once journaled; it must name `site`.
pub fn trigger_consumed(
    events: &[JournalEvent],
    from: usize,
    site: &Site,
) -> Option<Result<usize, String>> {
    let (index, event) = events
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, event)| event.event == "archive_trigger_consumed")?;
    Some(if event.detail == site_json(site) {
        Ok(index)
    } else {
        Err(format!(
            "journal event {index} consumed an archive trigger at {}, not at the attempt's site",
            clip(&event.detail.to_string())
        ))
    })
}

/// The restore write an `inject-storage-full` fails once with a real
/// `StorageFull` (decision 22(b), S2d), in fault-barrier builds only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageFullPhase {
    /// A write of the base database's download into the attempt's staging
    /// directory.
    DownloadWrite,
    /// A write applying an archived frame to the downloaded database.
    ReplayWrite,
}

impl StorageFullPhase {
    /// The wire name.
    pub fn name(self) -> &'static str {
        match self {
            Self::DownloadWrite => "download-write",
            Self::ReplayWrite => "replay-write",
        }
    }
}

/// An injection the server armed for the announced attempt: of its writes
/// of `phase` counted from the arming, the `occurrence`-th fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Injection {
    pub phase: StorageFullPhase,
    pub occurrence: NonZeroU32,
    /// The journal index of its `storage_full_armed`.
    pub armed: usize,
}

/// The journal index of the first `name` event (`storage_full_armed` or
/// `storage_full_consumed`) at journal index `from` or later, once
/// journaled. Its detail must be exactly `phase` and `occurrence`.
pub fn storage_full_event(
    events: &[JournalEvent],
    from: usize,
    name: &str,
    phase: StorageFullPhase,
    occurrence: NonZeroU32,
) -> Option<Result<usize, String>> {
    let (index, event) = events
        .iter()
        .enumerate()
        .skip(from)
        .find(|(_, event)| event.event == name)?;
    let expected = json!({"phase": phase.name(), "occurrence": occurrence.get()});
    Some(if event.detail == expected {
        Ok(index)
    } else {
        Err(format!(
            "journal event {index}, {name}, names {}, not {expected}",
            clip(&event.detail.to_string())
        ))
    })
}

/// A park the server applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Parked {
    pub task: ParkTask,
    /// The journal index of the park's `command_completed`.
    pub applied: usize,
    /// The journal index of the `park_point_entered` where the task waits:
    /// set by `park` for the monitor, and by `wait_parked` for the shutdown.
    pub entered: Option<usize>,
}

/// One controlled child's control client.
pub struct Control {
    client: Client,
    port: u16,
    run: RunId,
    child: WriterHandle,
    ledger: Arc<Ledger>,
    go_sent: bool,
    site: Option<Site>,
    continued: bool,
    transfer_sent: bool,
    injection_sent: bool,
    /// Each task's current park, by `ParkTask::index`.
    parks: [Option<Parked>; 2],
}

impl fmt::Debug for Control {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Control")
            .field("child", &self.child.cell().describe())
            .field("run", &self.run)
            .field("port", &self.port)
            .field("go_sent", &self.go_sent)
            .field("attempt", &self.site.as_ref().map(|site| &site.attempt))
            .field("continued", &self.continued)
            .field("parks", &self.parks)
            .finish_non_exhaustive()
    }
}

impl Control {
    pub(super) fn new(
        port: u16,
        capability: &Capability,
        ledger: Arc<Ledger>,
        child: WriterHandle,
    ) -> HarnessResult<Self> {
        let client = Client::new(
            port,
            capability.run().as_str().to_owned(),
            capability.token_hex(),
            CLIENT_DEADLINE,
        )
        .map_err(|error| {
            HarnessError::new(
                Kind::Control,
                format!(
                    "the control client of {} refused its settings: {error}",
                    child.cell().describe()
                ),
            )
            .with_pid(child.cell().pid())
        })?;
        ledger.lock().port = Some(port);
        Ok(Self {
            client,
            port,
            run: capability.run().clone(),
            child,
            ledger,
            go_sent: false,
            site: None,
            continued: false,
            transfer_sent: false,
            injection_sent: false,
            parks: [None; 2],
        })
    }

    /// The port `CONTROL_READY` announced.
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn run(&self) -> &RunId {
        &self.run
    }

    /// The announced attempt, once `wait_attempt` returned it.
    pub fn site(&self) -> Option<&Site> {
        self.site.as_ref()
    }

    pub fn child(&self) -> &WriterHandle {
        &self.child
    }

    fn pid(&self) -> u32 {
        self.child.cell().pid()
    }

    /// A command the harness refuses to send.
    fn local(&self, why: &str) -> HarnessError {
        HarnessError::new(
            Kind::Control,
            format!(
                "{why}; nothing was sent to {}",
                self.child.cell().describe()
            ),
        )
        .with_pid(self.pid())
    }

    /// A failed command: the server's refusal with its exact code, the
    /// child's startup refusal once it exited, or the transport failure.
    fn failed(&self, op: &str, error: ha_control::Error) -> HarnessError {
        let child = self.child.cell().describe();
        match error {
            ha_control::Error::Remote { code, message_json } => {
                let message = serde_json::from_str::<String>(&message_json).unwrap_or(message_json);
                HarnessError::new(
                    Kind::Control,
                    format!("{child} refused {op}: {code}: {}", clip(&message)),
                )
                .with_code(code)
                .with_pid(self.pid())
            }
            ha_control::Error::InvalidInput(why) => HarnessError::new(
                Kind::Control,
                format!("{op} for {child} was not sent: {why}"),
            )
            .with_pid(self.pid()),
            transport => self
                .child
                .refusal_after_exit(&format!("the reply to {op}"))
                .unwrap_or_else(|| {
                    let state = match self.child.cell().exited() {
                        Ok(Some(status)) => format!(
                            "it exited ({}) without a startup refusal line",
                            exit_text(&status)
                        ),
                        Ok(None) => "it still runs".into(),
                        Err(lost) => lost.message().to_owned(),
                    };
                    HarnessError::new(
                        Kind::Control,
                        format!("{op} to {child} failed on the transport ({transport}); {state}"),
                    )
                    .with_pid(self.pid())
                }),
        }
    }

    /// Opens the go gate. One-shot: sent at most once and never retried,
    /// even after a lost reply.
    pub fn go(&mut self) -> HarnessResult<()> {
        if self.go_sent {
            return Err(self.local("go is one-shot: it was already sent and is never retried"));
        }
        self.go_sent = true;
        self.ledger.lock().go = true;
        self.client.go().map_err(|error| self.failed("go", error))
    }

    /// Waits, until `deadline` but never past the server's bound, for the
    /// attempt the child announces. The reply must be exactly the expected
    /// site and match the journal's `attempt_announced` frame. With no
    /// announcement the server answers `timeout` (`Kind::Control`, code
    /// `timeout`) and the run goes on. A passed deadline is not sent.
    pub fn wait_attempt(
        &mut self,
        expected: &AttemptExpectation,
        deadline: Instant,
    ) -> HarnessResult<Site> {
        if !self.go_sent {
            return Err(self.local(
                "wait-attempt before go: the server refuses every command but go until its go \
                 gate opens",
            ));
        }
        if self.site.is_some() {
            return Err(self.local("the attempt was already announced; a child announces one"));
        }
        let Some(timeout_ms) = wait_budget(deadline, Instant::now()) else {
            return Err(self.local("wait-attempt's deadline has passed"));
        };
        let reply = self
            .client
            .wait_attempt(timeout_ms)
            .map_err(|error| self.failed("wait-attempt", error))?;
        let pid = self.pid();
        let site =
            frames::parse_announced_site(&reply, expected).map_err(|error| error.with_pid(pid))?;
        let event = self
            .child
            .journal_event(Instant::now() + JOURNAL_LAG, |event| {
                event.event == "attempt_announced"
            })?;
        let journaled =
            frames::announced_site(&event, expected).map_err(|error| error.with_pid(pid))?;
        if (&journaled.tenant, &journaled.attempt, journaled.epoch)
            != (&site.tenant, &site.attempt, site.epoch)
        {
            return Err(HarnessError::new(
                Kind::Protocol,
                format!(
                    "wait-attempt answered attempt {} at E={}, but the journal announced {} at \
                     E={}",
                    site.attempt, site.epoch, journaled.attempt, journaled.epoch
                ),
            )
            .with_pid(pid));
        }
        self.ledger.lock().attempt = Some(site.clone());
        self.site = Some(site.clone());
        Ok(site)
    }

    /// Lets the announced attempt continue. One-shot: sent at most once and
    /// never retried.
    pub fn continue_attempt(&mut self) -> HarnessResult<()> {
        let Some(site) = self.site.clone() else {
            return Err(self.local("continue needs the announced attempt; wait for it first"));
        };
        if self.continued {
            return Err(
                self.local("continue is one-shot: it was already sent and is never retried")
            );
        }
        self.continued = true;
        self.ledger.lock().continued = true;
        self.client
            .continue_attempt(&site)
            .map_err(|error| self.failed("continue", error))
    }

    /// Arms `barrier` at its `occurrence` (1-based), at the announced
    /// attempt's site or one of its requests, after `check_arm`.
    pub fn arm(
        &mut self,
        barrier: BarrierPoint,
        scope: BarrierScope,
        occurrence: NonZeroU32,
    ) -> HarnessResult<ArmedBarrier> {
        let Some(attempt) = self.site.clone() else {
            return Err(self.local("arming needs the announced attempt; wait for it first"));
        };
        let pid = self.pid();
        check_arm(barrier, &scope, self.continued, pid).map_err(|error| error.with_pid(pid))?;
        let site = Site {
            request: match scope {
                BarrierScope::Attempt => None,
                BarrierScope::Request(id) => Some(id),
            },
            ..attempt
        };
        self.client
            .arm(&site, barrier.name(), occurrence.get())
            .map_err(|error| self.failed("arm", error))?;
        let mut ledger = self.ledger.lock();
        ledger.barriers.push(Entry {
            barrier,
            site: site.clone(),
            occurrence: occurrence.get(),
            state: BarrierState::Armed,
        });
        Ok(ArmedBarrier {
            run: self.run.clone(),
            index: ledger.barriers.len() - 1,
            barrier,
            site,
            occurrence,
        })
    }

    /// Refuses a barrier of another run, or one no longer armed.
    fn armed_here(&self, armed: &ArmedBarrier, op: &str) -> HarnessResult<()> {
        if armed.run != self.run {
            return Err(self.local(&format!(
                "{op} of {} names run {}, not this child's",
                armed.barrier.name(),
                armed.run.as_str()
            )));
        }
        let state = self
            .ledger
            .lock()
            .barriers
            .get(armed.index)
            .map(|entry| entry.state);
        match state {
            Some(BarrierState::Armed) => Ok(()),
            Some(state) => Err(self.local(&format!(
                "{op} of {}: it is {}",
                armed.barrier.name(),
                state.as_str()
            ))),
            None => Err(self.local(&format!(
                "{op} of {}: this control never armed it",
                armed.barrier.name()
            ))),
        }
    }

    fn set_state(&self, armed: &ArmedBarrier, state: BarrierState) {
        if let Some(entry) = self.ledger.lock().barriers.get_mut(armed.index) {
            entry.state = state;
        }
    }

    /// Waits, until `deadline` but never past the server's bound, for the
    /// armed occurrence to pause, and answers with that [`Arrival`].
    pub fn wait_arrival(&self, armed: &ArmedBarrier, deadline: Instant) -> HarnessResult<Arrival> {
        self.armed_here(armed, "wait-arrival")?;
        let Some(timeout_ms) = wait_budget(deadline, Instant::now()) else {
            return Err(self.local("wait-arrival's deadline has passed"));
        };
        self.client
            .wait_arrival(&armed.site, armed.barrier.name(), timeout_ms)
            .map_err(|error| self.failed("wait-arrival", error))?;
        Ok(Arrival {
            pid: self.pid(),
            barrier: armed.barrier,
            site: armed.site.clone(),
        })
    }

    /// Resumes the paused occurrence. It succeeds only when the server
    /// acknowledges the resume; a release whose reply was lost stays
    /// unresolved and is never retried.
    pub fn release(&mut self, armed: &ArmedBarrier, deadline: Instant) -> HarnessResult<()> {
        self.armed_here(armed, "release")?;
        let Some(timeout_ms) = wait_budget(deadline, Instant::now()) else {
            return Err(self.local("release's deadline has passed"));
        };
        self.set_state(armed, BarrierState::Releasing);
        match self
            .client
            .release(&armed.site, armed.barrier.name(), timeout_ms)
        {
            Ok(()) => {
                self.set_state(armed, BarrierState::Released);
                Ok(())
            }
            Err(error) => {
                if definite(&error) {
                    self.set_state(armed, BarrierState::Armed);
                }
                Err(self.failed("release", error))
            }
        }
    }

    /// Disarms a barrier whose occurrence has not paused.
    pub fn disarm(&mut self, armed: &ArmedBarrier) -> HarnessResult<()> {
        self.armed_here(armed, "disarm")?;
        self.client
            .disarm(&armed.site, armed.barrier.name())
            .map_err(|error| self.failed("disarm", error))?;
        self.set_state(armed, BarrierState::Disarmed);
        Ok(())
    }

    /// Moves the authority to the next epoch through this child's control
    /// (S2d's `prepare-transfer`), conditioned on the epoch, revision and
    /// ETag of `current`, the `show` taken just before. The server attaches
    /// the attempt's authority only once `continue` has released its
    /// announcement, so a transfer needs the continued attempt and waits for
    /// the journal's `authority_attached`: a row transfers while its attempt
    /// is parked at a barrier. One shot, as the server's is: sent at most
    /// once and never retried, after a refusal, a lost reply or
    /// `transfer_unresolved` (the CAS may still apply). The reply's CAS and
    /// readback are parsed strictly and must be equal;
    /// `bootstrap::check_transferred` checks them against `current`.
    pub fn prepare_transfer(&mut self, current: &AuthorityView) -> HarnessResult<Transfer> {
        let Some(site) = self.site.clone() else {
            return Err(self.local("a transfer needs the announced attempt; wait for it first"));
        };
        if !self.continued {
            return Err(self.local(
                "a transfer needs the continued attempt: the server attaches its authority only after continue",
            ));
        }
        if self.transfer_sent {
            return Err(
                self.local("a transfer is one-shot: it was already sent and is never retried")
            );
        }
        let Some(etag) = current.etag.clone() else {
            return Err(self.local("the show a transfer is conditioned on printed no ETag"));
        };
        if (current.epoch, current.scope_id.as_str()) != (site.epoch, site.tenant.as_str()) {
            return Err(self.local(&format!(
                "the show is of E={} for {}, not this attempt's E={} for {}",
                current.epoch, current.scope_id, site.epoch, site.tenant
            )));
        }
        let attached = self
            .child
            .journal_event(Instant::now() + JOURNAL_LAG, |event| {
                event.event == "authority_attached"
            });
        if attached.is_err() {
            return Err(self.local("the journal shows no authority_attached for the attempt"));
        }
        self.transfer_sent = true;
        self.ledger.lock().transfer = Some("sent");
        let reply = self
            .client
            .prepare_transfer(&site, current.epoch, &current.revision, &etag);
        let outcome = match &reply {
            Ok(_) => "answered",
            Err(ha_control::Error::Remote { code, .. }) if code == "transfer_unresolved" => {
                "unresolved"
            }
            Err(error) if definite(error) => "refused",
            Err(_) => "unresolved",
        };
        self.ledger.lock().transfer = Some(outcome);
        let reply = reply.map_err(|error| self.failed("prepare-transfer", error))?;
        let pid = self.pid();
        let protocol = |why: String| {
            HarnessError::new(Kind::Protocol, format!("the transfer's reply {why}")).with_pid(pid)
        };
        let value: Value = serde_json::from_str(&reply)
            .map_err(|error| protocol(format!("is not JSON: {error}")))?;
        let transfer =
            Transfer::parse(&value).map_err(|why| protocol(format!("is invalid: {why}")))?;
        if transfer.cas != transfer.readback {
            return Err(protocol("has a readback that differs from its CAS".into()));
        }
        self.ledger.lock().transfer = Some("applied");
        Ok(transfer)
    }

    /// The journal events captured so far: an absolute journal cursor.
    pub fn journal_cursor(&self) -> usize {
        self.child.capture().journal_len()
    }

    /// Waits, until `deadline`, until `decided` returns `Some` for the
    /// child's journal (`Capture::decide`); an `Err` it returns is a
    /// protocol failure.
    fn decide<T>(
        &self,
        deadline: Instant,
        what: &str,
        decided: impl FnMut(&[JournalEvent]) -> Option<Result<T, String>>,
    ) -> HarnessResult<T> {
        let pid = self.pid();
        let capture = self.child.capture();
        let decided = capture.decide(deadline, decided).map_err(|miss| {
            let why = match miss {
                LogMiss::Deadline => "the deadline passed",
                LogMiss::Closed => "its stderr closed",
                LogMiss::Incomplete => "the journal dropped events at its bound",
            };
            HarnessError::new(
                Kind::Protocol,
                format!(
                    "the control journal of {} showed no {what}: {why} ({} events)",
                    self.child.cell().describe(),
                    capture.journal_len()
                ),
            )
            .with_pid(pid)
        })?;
        decided.map_err(|why| HarnessError::new(Kind::Protocol, why).with_pid(pid))
    }

    /// Sends `op` (`park` or `unpark`) for `task`, and returns the journal
    /// index of its `command_completed`. S2d journals that completion before
    /// it replies, so a reply lost on the transport is settled by the
    /// journal: the command applied exactly when its successful completion
    /// is there. A refusal changes nothing. Every sent command returns only
    /// once its completion is captured, so the next command's cursor is past
    /// it: a refusal's completion can never settle a later command's lost
    /// reply, however far the stderr drain lags the reply.
    fn task_command(&mut self, op: &'static str, task: ParkTask) -> HarnessResult<usize> {
        let from = self.journal_cursor();
        let previous = self.ledger.lock().parks[task.index()];
        let done = if op == "park" {
            TaskState::Parked
        } else {
            TaskState::Unparked
        };
        let command = json!({ "op": op, "task": task.name() });
        self.ledger.lock().parks[task.index()] = Some(TaskState::Unresolved);
        let sent = if op == "park" {
            self.client.park(task.name())
        } else {
            self.client.unpark(task.name())
        };
        let lost = match sent {
            Ok(()) => {
                self.ledger.lock().parks[task.index()] = Some(done);
                None
            }
            Err(error) if definite(&error) => {
                self.ledger.lock().parks[task.index()] = previous;
                if matches!(error, ha_control::Error::Remote { .. }) {
                    self.decide(
                        Instant::now() + JOURNAL_LAG,
                        &format!("command_completed for the refused {op} {}", task.name()),
                        |events| command_completed(events, from, &command).map(Ok),
                    )?;
                }
                return Err(self.failed(op, error));
            }
            Err(error) => Some(error),
        };
        let completed = self.decide(
            Instant::now() + JOURNAL_LAG,
            &format!("command_completed for {op} {}", task.name()),
            |events| command_completed(events, from, &command).map(Ok),
        );
        match (completed, lost) {
            (Ok((index, true)), _) => {
                self.ledger.lock().parks[task.index()] = Some(done);
                Ok(index)
            }
            (Ok((index, false)), None) => Err(HarnessError::new(
                Kind::Protocol,
                format!(
                    "{op} {} was answered OK, but its journaled completion at {index} failed",
                    task.name()
                ),
            )
            .with_pid(self.pid())),
            (Ok((index, false)), Some(_)) => {
                self.ledger.lock().parks[task.index()] = previous;
                Err(HarnessError::new(
                    Kind::Control,
                    format!(
                        "{} refused {op} {} (journal event {index}); its reply was lost",
                        self.child.cell().describe(),
                        task.name()
                    ),
                )
                .with_pid(self.pid()))
            }
            (Err(error), None) => Err(error),
            (Err(_), Some(error)) => Err(self.failed(op, error)),
        }
    }

    /// Parks `task` (S2d hook item 4). The monitor parks only at its next
    /// park point entry, so this returns once it waits there, with that
    /// entry. A park that raced the monitor's entry (an entry before the
    /// park's completion, not completed) is settled by an unpark: the
    /// monitor then completes that entry, and the park is sent again. The
    /// shutdown reaches its park point only once it stops (a signal or a
    /// fence), so its park returns once applied, and `wait_parked` waits
    /// for its entry; a shutdown that already entered its park point is
    /// refused, since it is not parked.
    pub fn park(&mut self, task: ParkTask, deadline: Instant) -> HarnessResult<Parked> {
        if !self.go_sent {
            return Err(self.local(
                "park before go: the server refuses every command but go until its go gate opens",
            ));
        }
        let state = self.ledger.lock().parks[task.index()];
        match state {
            Some(TaskState::Parked) => {
                return Err(self.local(&format!("the {} is already parked", task.name())));
            }
            Some(TaskState::Unresolved) => {
                return Err(self.local(&format!(
                    "the last park or unpark of the {} is unresolved; unpark it first",
                    task.name()
                )));
            }
            _ => {}
        }
        loop {
            let applied = self.task_command("park", task)?;
            let mut parked = Parked {
                task,
                applied,
                entered: None,
            };
            if task == ParkTask::Shutdown {
                self.parks[task.index()] = Some(parked);
                let pid = self.pid();
                let events = self.child.capture().events();
                let early = entered_before(&events, task, applied)
                    .map_err(|why| HarnessError::new(Kind::Protocol, why).with_pid(pid))?;
                if let Some(entry) = early {
                    return Err(HarnessError::new(
                        Kind::Protocol,
                        format!(
                            "the shutdown of {} entered its park point at journal event {entry}, \
                             before the park at {applied}: it is not parked",
                            self.child.cell().describe()
                        ),
                    )
                    .with_pid(pid));
                }
                return Ok(parked);
            }
            let state = self.decide(
                deadline,
                "monitor park point entry after its park",
                |events| match park_state(events, task, applied) {
                    Ok(ParkState::Pending) => None,
                    decided => Some(decided),
                },
            )?;
            match state {
                ParkState::Parked(entry) => {
                    parked.entered = Some(entry);
                    self.parks[task.index()] = Some(parked);
                    return Ok(parked);
                }
                ParkState::Unsettled(entry) => {
                    self.task_command("unpark", task)?;
                    self.decide(
                        deadline,
                        "completion of the monitor park point the park raced",
                        |events| entry_completed(events, task, entry),
                    )?;
                }
                ParkState::Pending => unreachable!("a pending park is never decided"),
            }
        }
    }

    /// Waits, until `deadline`, until `task` waits at its park point after
    /// its park, and returns that entry's journal index. `park` already
    /// waited for the monitor's. The shutdown enters once it stops: on a
    /// signal, or on a fence (the authority's stop).
    pub fn wait_parked(&mut self, task: ParkTask, deadline: Instant) -> HarnessResult<usize> {
        let Some(mut parked) = self.parks[task.index()] else {
            return Err(self.local(&format!("the {} is not parked", task.name())));
        };
        if let Some(entry) = parked.entered {
            return Ok(entry);
        }
        let applied = parked.applied;
        let entry = self.decide(
            deadline,
            &format!("{} park point entry after its park", task.name()),
            |events| match park_state(events, task, applied) {
                Ok(ParkState::Pending) => None,
                Ok(ParkState::Parked(entry)) => Some(Ok(entry)),
                Ok(ParkState::Unsettled(entry)) => Some(Err(format!(
                    "the {} entered its park point at journal event {entry}, before the park at \
                     {applied}",
                    task.name()
                ))),
                Err(why) => Some(Err(why)),
            },
        )?;
        parked.entered = Some(entry);
        self.parks[task.index()] = Some(parked);
        Ok(entry)
    }

    /// Unparks `task`, and returns the journal index of the unpark's
    /// `command_completed`. A task waiting at its park point then completes
    /// it: the monitor goes on to its recheck, the shutdown to its drain. It
    /// also settles a park or unpark whose reply was lost.
    pub fn unpark(&mut self, task: ParkTask) -> HarnessResult<usize> {
        let state = self.ledger.lock().parks[task.index()];
        if !matches!(state, Some(TaskState::Parked | TaskState::Unresolved)) {
            return Err(self.local(&format!("the {} is not parked", task.name())));
        }
        let applied = self.task_command("unpark", task)?;
        self.parks[task.index()] = None;
        Ok(applied)
    }

    /// Waits, until `deadline`, for the monitor to recheck after journal
    /// cursor `cursor`, and returns the journal index of the proof: the
    /// second monitor `park_point_completed` at `cursor` or later. The first
    /// may complete an entry made before `cursor`, but the recheck after it
    /// starts after `cursor`, and the next completion comes only once that
    /// recheck ended. Refused while the monitor is parked.
    pub fn monitor_rechecked(&self, cursor: usize, deadline: Instant) -> HarnessResult<usize> {
        let state = self.ledger.lock().parks[ParkTask::Monitor.index()];
        if matches!(state, Some(TaskState::Parked | TaskState::Unresolved)) {
            return Err(self.local("the monitor is parked: it rechecks only once unparked"));
        }
        self.decide(
            deadline,
            &format!("two monitor rechecks from journal event {cursor}"),
            |events| rechecked(events, cursor),
        )
    }

    /// Sends `archive-trigger` for the announced attempt and waits, until
    /// `deadline`, for the journal's `archive_trigger_consumed` at its site:
    /// the attempt's archive runtime took it and started a cycle (S2d hook
    /// item 5). A busy or closed runtime leaves it pending, and the server
    /// refuses another trigger meanwhile. Returns the consumption's journal
    /// index.
    pub fn archive_trigger(&mut self, deadline: Instant) -> HarnessResult<usize> {
        let Some(site) = self.site.clone() else {
            return Err(
                self.local("an archive trigger names the announced attempt; wait for it first")
            );
        };
        let from = self.journal_cursor();
        self.client
            .archive_trigger(&site)
            .map_err(|error| self.failed("archive-trigger", error))?;
        self.ledger.lock().archive_triggers += 1;
        self.decide(
            deadline,
            "archive_trigger_consumed at the attempt's site",
            |events| trigger_consumed(events, from, &site),
        )
    }

    /// Sends `inject-storage-full` for the announced attempt (decision
    /// 22(b), S2d): of its restore's `phase` writes counted from the arming,
    /// the `occurrence`-th fails once with a real `StorageFull`. The server
    /// takes one injection per control channel, so this is sent once and
    /// never retried. Waits, until `deadline`, for the journal's
    /// `storage_full_armed` of exactly this injection, which the server
    /// journals before it replies.
    pub fn inject_storage_full(
        &mut self,
        phase: StorageFullPhase,
        occurrence: NonZeroU32,
        deadline: Instant,
    ) -> HarnessResult<Injection> {
        let Some(site) = self.site.clone() else {
            return Err(self.local("an injection names the announced attempt; wait for it first"));
        };
        if self.injection_sent {
            return Err(
                self.local("an injection is one-shot: it was already sent and is never retried")
            );
        }
        let from = self.journal_cursor();
        self.injection_sent = true;
        self.ledger.lock().injection = Some("sent");
        let fields = format!(
            "\"op\":\"inject-storage-full\",\"site\":{},\"phase\":\"{}\",\"occurrence\":{occurrence}",
            site_json(&site),
            phase.name()
        );
        let reply = self.client.command(&fields);
        self.ledger.lock().injection = Some(match &reply {
            Ok(_) => "answered",
            Err(error) if definite(error) => "refused",
            Err(_) => "unresolved",
        });
        reply.map_err(|error| self.failed("inject-storage-full", error))?;
        let armed = self.decide(deadline, "storage_full_armed for the injection", |events| {
            storage_full_event(events, from, "storage_full_armed", phase, occurrence)
        })?;
        self.ledger.lock().injection = Some("armed");
        Ok(Injection {
            phase,
            occurrence,
            armed,
        })
    }

    /// Waits, until `deadline`, for the journal's `storage_full_consumed` of
    /// `injection`: its write failed with `StorageFull`. Returns its journal
    /// index. The journal is read as captured, so this holds after the
    /// child's exit too.
    pub fn wait_storage_full_consumed(
        &self,
        injection: &Injection,
        deadline: Instant,
    ) -> HarnessResult<usize> {
        let consumed = self.decide(
            deadline,
            "storage_full_consumed for the injection",
            |events| {
                storage_full_event(
                    events,
                    injection.armed + 1,
                    "storage_full_consumed",
                    injection.phase,
                    injection.occurrence,
                )
            },
        )?;
        self.ledger.lock().injection = Some("consumed");
        Ok(consumed)
    }
}
