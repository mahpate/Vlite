//! The outer watchdog: once its deadline passes it terminates every watched
//! child (TERM, a bounded grace, then KILL) and records what it did, so a
//! wedged child or a wait only the child's death can end never hangs a run.

use super::process::ChildCell;
use super::{HarnessError, HarnessResult, Kind};
use std::panic;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const TERM_GRACE: Duration = Duration::from_secs(5);
const KILL_GRACE: Duration = Duration::from_secs(5);
/// A cancel waits at most this long for a watchdog that already fired.
const CANCEL_WAIT: Duration = Duration::from_secs(15);

#[derive(Default)]
struct State {
    cancelled: bool,
    fired: bool,
    done: bool,
    targets: Vec<Weak<ChildCell>>,
    actions: Vec<String>,
}

struct Shared {
    label: String,
    deadline: Instant,
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Watchdog {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Watchdog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watchdog")
            .field("label", &self.shared.label)
            .field("fired", &self.fired())
            .finish_non_exhaustive()
    }
}

impl Watchdog {
    pub fn start(label: &str, deadline: Instant) -> HarnessResult<Self> {
        let shared = Arc::new(Shared {
            label: label.to_owned(),
            deadline,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let watched = shared.clone();
        let thread = thread::Builder::new()
            .name("s7-watchdog".into())
            .spawn(move || run(&watched))
            .map_err(|error| HarnessError::io(Kind::Watchdog, "start the watchdog", &error))?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn deadline(&self) -> Instant {
        self.shared.deadline
    }

    /// Adds a child. After the deadline the child is killed and refused.
    pub fn watch(&self, cell: &Arc<ChildCell>) -> HarnessResult<()> {
        let mut state = self.shared.lock();
        if state.fired {
            drop(state);
            let _ = cell.kill(KILL_GRACE);
            return Err(HarnessError::new(
                Kind::Watchdog,
                format!(
                    "watchdog {} already expired; killed {}",
                    self.shared.label,
                    cell.describe()
                ),
            )
            .with_pid(cell.pid()));
        }
        state.targets.push(Arc::downgrade(cell));
        Ok(())
    }

    /// The PIDs of the watched children still owned somewhere.
    pub fn watched_pids(&self) -> Vec<u32> {
        self.shared
            .lock()
            .targets
            .iter()
            .filter_map(Weak::upgrade)
            .map(|cell| cell.pid())
            .collect()
    }

    pub fn fired(&self) -> bool {
        self.shared.lock().fired
    }

    /// True once the watchdog fired and finished acting, before `deadline`.
    pub fn wait_fired(&self, deadline: Instant) -> bool {
        let mut state = self.shared.lock();
        loop {
            if state.fired && state.done {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    pub fn actions(&self) -> Vec<String> {
        self.shared.lock().actions.clone()
    }

    /// Stops the watchdog; true when it had fired.
    pub fn cancel(&mut self) -> bool {
        let deadline = Instant::now() + CANCEL_WAIT;
        let mut state = self.shared.lock();
        state.cancelled = true;
        self.shared.changed.notify_all();
        while !state.done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self
                .shared
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let (fired, done) = (state.fired, state.done);
        drop(state);
        if done && let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        fired
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn run(shared: &Shared) {
    let mut state = shared.lock();
    loop {
        if state.cancelled {
            state.done = true;
            drop(state);
            shared.changed.notify_all();
            return;
        }
        let left = shared.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        state = shared
            .changed
            .wait_timeout(state, left)
            .unwrap_or_else(PoisonError::into_inner)
            .0;
    }
    state.fired = true;
    let targets: Vec<Arc<ChildCell>> = state.targets.iter().filter_map(Weak::upgrade).collect();
    drop(state);
    shared.changed.notify_all();
    let mut actions = Vec::new();
    for cell in targets {
        let action = match cell.terminate(TERM_GRACE, KILL_GRACE) {
            Ok(termination) => format!(
                "watchdog {}: {} {}",
                shared.label,
                cell.describe(),
                termination.describe()
            ),
            Err(error) => format!("watchdog {}: {error}", shared.label),
        };
        // Captured by the test harness when it captures; a failing stderr
        // never stops the watchdog.
        let _ = panic::catch_unwind(|| eprintln!("{action}"));
        actions.push(action);
    }
    let mut state = shared.lock();
    state.actions.extend(actions);
    state.done = true;
    drop(state);
    shared.changed.notify_all();
}
