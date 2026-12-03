//! What a child's stderr drain captures beyond its log. For a controlled
//! child: S2d's `vlite.ha-control/1` journal, every frame validated against
//! the child's run and PID, kept in a bounded list and in its own log
//! (`logs/<label>.control.jsonl`). For every child: its decision-22(c)
//! startup refusal line, and the server's structured log events in stderr
//! order. Anything malformed in the journal or the refusal is a violation,
//! and a violation fails the case. The event log is bounded too: an event
//! dropped at the bound, or a line that could have been one but could not
//! be read, is counted as missed, and once one is missed no wait can rule
//! an event out and no absence or count can be checked.

use super::capability::RunId;
use super::frames::{self, Frame, JournalEvent, StartupRefusal};
use super::process::LogFile;
use serde_json::{Value, json};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The journal events one capture keeps; later events are only counted.
pub const MAX_EVENTS: usize = 4096;
/// The server log events one capture keeps; later ones are only counted.
pub const MAX_LOG_EVENTS: usize = 4096;
const MAX_VIOLATIONS: usize = 32;

/// One structured server log event: a whole stderr line that is a JSON
/// object with a string `event` (`frames::log_event`), in stderr order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEvent {
    /// Its stderr frame number.
    pub seq: u64,
    pub event: String,
    /// The whole object.
    pub fields: Value,
}

/// Why a wait for a log event or a journal decision ended without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogMiss {
    Deadline,
    /// stderr closed: nothing more comes.
    Closed,
    /// An event was missed, and it could have been the one awaited.
    Incomplete,
}

#[derive(Default)]
struct State {
    events: Vec<JournalEvent>,
    dropped: u64,
    log_events: Vec<LogEvent>,
    log_missed: u64,
    violations: Vec<String>,
    violations_dropped: u64,
    refusal: Option<StartupRefusal>,
    closed: bool,
    log: Option<LogFile>,
}

impl State {
    fn violation(&mut self, why: String) {
        if self.violations.len() < MAX_VIOLATIONS {
            self.violations.push(why);
        } else {
            self.violations_dropped += 1;
        }
    }
}

/// One child's captured journal and refusal, shared by its stderr drain and
/// its waiters.
pub struct Capture {
    run: Option<RunId>,
    pid: u32,
    state: Mutex<State>,
    changed: Condvar,
}

impl Capture {
    /// `run` is the child's control run when it has a capability, and `log`
    /// the journal's own log.
    pub fn new(run: Option<RunId>, pid: u32, log: Option<LogFile>) -> Self {
        Self {
            run,
            pid,
            state: Mutex::new(State {
                log,
                ..State::default()
            }),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes one redacted stderr frame.
    pub fn observe(&self, frame: &Frame) {
        if frame.is_journal() {
            self.journal(frame);
            return;
        }
        if self.log_event(frame) {
            return;
        }
        let refusal = frames::parse_refusal_line(&frame.text);
        let mut state = self.lock();
        match refusal {
            Ok(None) => return,
            Ok(Some(refusal)) if state.refusal.is_none() => state.refusal = Some(refusal),
            Ok(Some(_)) => state.violation(format!(
                "stderr frame {}: a second startup refusal line",
                frame.seq
            )),
            Err(error) => {
                state.violation(format!("stderr frame {}: {}", frame.seq, error.message()))
            }
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Keeps `frame` if it is a log event, and says whether it was one. A
    /// line that could have been one but cannot be read (a truncated line
    /// that starts as an object, or one that starts as an object but is not
    /// JSON) is counted as missed and still goes on to the refusal check.
    fn log_event(&self, frame: &Frame) -> bool {
        let parsed = frames::log_event(frame);
        let event = parsed
            .as_ref()
            .and_then(|fields| fields["event"].as_str())
            .map(str::to_owned);
        let unreadable = parsed.is_none() && frame.text.trim_start().starts_with('{');
        if event.is_none() && !unreadable {
            return false;
        }
        let mut state = self.lock();
        let taken = match (event, parsed) {
            (Some(event), Some(fields)) => {
                if state.log_events.len() < MAX_LOG_EVENTS {
                    state.log_events.push(LogEvent {
                        seq: frame.seq,
                        event,
                        fields,
                    });
                } else {
                    state.log_missed += 1;
                }
                true
            }
            _ => {
                state.log_missed += 1;
                false
            }
        };
        drop(state);
        self.changed.notify_all();
        taken
    }

    fn journal(&self, frame: &Frame) {
        let parsed = match &self.run {
            None => Err("a control journal frame from a child without a control capability".into()),
            Some(_) if frame.truncated || !frame.terminated => {
                Err("a truncated or unterminated control journal frame".into())
            }
            Some(run) => match frames::parse_journal_frame(&frame.text, run.as_str(), self.pid) {
                Ok(Some(event)) => Ok(event),
                Ok(None) => Err("not a control journal frame".into()),
                Err(error) => Err(error.message().to_owned()),
            },
        };
        let mut state = self.lock();
        match parsed {
            Ok(event) => {
                if let Some(log) = &mut state.log {
                    log.line(frame);
                }
                if state.events.len() < MAX_EVENTS {
                    state.events.push(event);
                } else {
                    state.dropped += 1;
                }
            }
            Err(why) => state.violation(format!("stderr frame {}: {why}", frame.seq)),
        }
        drop(state);
        self.changed.notify_all();
    }

    /// The stderr drain reached the end of the stream: nothing more comes.
    pub fn close(&self) {
        let mut state = self.lock();
        if let Some(log) = &mut state.log {
            log.finish();
        }
        state.closed = true;
        drop(state);
        self.changed.notify_all();
    }

    pub fn closed(&self) -> bool {
        self.lock().closed
    }

    pub fn events(&self) -> Vec<JournalEvent> {
        self.lock().events.clone()
    }

    /// The journal events kept so far: an absolute journal cursor.
    pub fn journal_len(&self) -> usize {
        self.lock().events.len()
    }

    /// The first `Some` that `decided` returns for the journal, waiting
    /// until `deadline`. A miss is reported at once when stderr closed
    /// without it, and once the journal dropped an event at its bound: no
    /// later journal position is known then.
    pub fn decide<T>(
        &self,
        deadline: Instant,
        mut decided: impl FnMut(&[JournalEvent]) -> Option<T>,
    ) -> Result<T, LogMiss> {
        let mut state = self.lock();
        loop {
            if state.dropped > 0 {
                return Err(LogMiss::Incomplete);
            }
            if let Some(value) = decided(&state.events) {
                return Ok(value);
            }
            if state.closed {
                return Err(LogMiss::Closed);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LogMiss::Deadline);
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Every violation, and how many more were only counted.
    pub fn violations(&self) -> Vec<String> {
        let state = self.lock();
        let mut violations = state.violations.clone();
        if state.violations_dropped > 0 {
            violations.push(format!("and {} more violations", state.violations_dropped));
        }
        violations
    }

    pub fn refusal(&self) -> Option<StartupRefusal> {
        self.lock().refusal.clone()
    }

    /// The log events kept so far, in stderr order, and how many were
    /// missed.
    pub fn log_events(&self) -> (Vec<LogEvent>, u64) {
        let state = self.lock();
        (state.log_events.clone(), state.log_missed)
    }

    /// The first kept log event at index `from` or later that is named
    /// `name` and whose fields satisfy `predicate`, waiting until
    /// `deadline`. A miss is reported at once when stderr closed without
    /// it, or when an event was missed, since that one could have been it.
    pub fn wait_log_event(
        &self,
        from: usize,
        name: &str,
        deadline: Instant,
        mut predicate: impl FnMut(&Value) -> bool,
    ) -> Result<LogEvent, LogMiss> {
        let mut state = self.lock();
        loop {
            if let Some(event) = state
                .log_events
                .iter()
                .skip(from)
                .find(|event| event.event == name && predicate(&event.fields))
            {
                return Ok(event.clone());
            }
            if state.log_missed > 0 {
                return Err(LogMiss::Incomplete);
            }
            if state.closed {
                return Err(LogMiss::Closed);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(LogMiss::Deadline);
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The events once `satisfied` holds; `None` at the deadline, or as soon
    /// as stderr closed without it.
    pub fn until(
        &self,
        deadline: Instant,
        mut satisfied: impl FnMut(&[JournalEvent]) -> bool,
    ) -> Option<Vec<JournalEvent>> {
        let mut state = self.lock();
        loop {
            if satisfied(&state.events) {
                return Some(state.events.clone());
            }
            if state.closed {
                return None;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            state = self
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The journal's part of a manifest entry, with the event log's counts.
    pub fn summary(&self) -> Value {
        let state = self.lock();
        json!({
            "events": state.events.len(),
            "dropped": state.dropped,
            "log_events": state.log_events.len(),
            "log_missed": state.log_missed,
            "closed": state.closed,
        })
    }
}
