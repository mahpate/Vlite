//! S7's side of S2d's private control channel (D2), through
//! `ha_control::Client` unchanged: one client per controlled child. Every
//! command is bounded. `go` and `continue` are sent at most once and never
//! retried, and neither is a release whose reply was lost. A wait's
//! `timeout_ms` never exceeds the server's own bound, and a passed deadline
//! is never sent. A command the server refuses keeps its exact code. A
//! transport failure after the child refused its startup and exited surfaces
//! as that refusal (`Kind::Refused`, with its code and status). The ledger
//! records what was sent, for the fixture's manifest and its finish check: a
//! live child with an outstanding barrier fails the case and is killed.

use super::bootstrap::{AuthorityView, Transfer};
use super::capability::{Capability, RunId};
use super::frames::{self, AttemptExpectation, clip};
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

#[derive(Default)]
struct LedgerState {
    port: Option<u16>,
    go: bool,
    attempt: Option<Site>,
    continued: bool,
    barriers: Vec<Entry>,
    /// The one transfer: sent, refused, unresolved or applied.
    transfer: Option<&'static str>,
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
/// it for the manifest, and a live child with an outstanding barrier fails
/// the case and is killed rather than terminated.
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

    /// Every barrier still armed, or whose release is unresolved.
    pub fn outstanding(&self) -> Vec<String> {
        self.lock()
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
            })
            .collect()
    }

    /// The control channel's part of a manifest entry.
    pub fn summary(&self) -> Value {
        let state = self.lock();
        json!({
            "run": self.run.as_str(),
            "port": state.port,
            "go": state.go,
            "attempt": state.attempt.as_ref().map(site_json),
            "continued": state.continued,
            "transfer": state.transfer,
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

/// A failure that answered definitely: nothing happened at the server.
fn definite(error: &ha_control::Error) -> bool {
    matches!(
        error,
        ha_control::Error::Remote { .. } | ha_control::Error::InvalidInput(_)
    )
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
    /// armed occurrence to pause.
    pub fn wait_arrival(&self, armed: &ArmedBarrier, deadline: Instant) -> HarnessResult<()> {
        self.armed_here(armed, "wait-arrival")?;
        let Some(timeout_ms) = wait_budget(deadline, Instant::now()) else {
            return Err(self.local("wait-arrival's deadline has passed"));
        };
        self.client
            .wait_arrival(&armed.site, armed.barrier.name(), timeout_ms)
            .map_err(|error| self.failed("wait-arrival", error))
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
}
