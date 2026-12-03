//! What a child's stderr drain captures beyond its log. For a controlled
//! child: S2d's `vlite.ha-control/1` journal, every frame validated against
//! the child's run and PID, kept in a bounded list and in its own log
//! (`logs/<label>.control.jsonl`). For every child: its decision-22(c)
//! startup refusal line. Anything malformed is a violation, and a violation
//! fails the case.

use super::capability::RunId;
use super::frames::{self, Frame, JournalEvent, StartupRefusal};
use super::process::LogFile;
use serde_json::{Value, json};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

/// The journal events one capture keeps; later events are only counted.
pub const MAX_EVENTS: usize = 4096;
const MAX_VIOLATIONS: usize = 32;

#[derive(Default)]
struct State {
    events: Vec<JournalEvent>,
    dropped: u64,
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

    /// The journal's part of a manifest entry.
    pub fn summary(&self) -> Value {
        let state = self.lock();
        json!({
            "events": state.events.len(),
            "dropped": state.dropped,
            "closed": state.closed,
        })
    }
}
