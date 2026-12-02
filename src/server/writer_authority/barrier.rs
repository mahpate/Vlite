//! DD-009 D-S8-1: named fault barriers for the S8 qualification image.
//!
//! [`reach`] does nothing unless the crate is built for its own tests or with
//! the off-by-default `ha-fault-barriers` feature, which release and container
//! builds never enable (`tests/graph_build_boundary.py`). Even then a barrier
//! pauses only when it was armed for its exact tenant, attempt nonce, epoch
//! and request id, at one chosen occurrence, and only the run that armed it
//! can release it. A barrier only pauses and resumes the calling thread: it
//! never mints a fence proof or an actuator stop, and never opens a mutation
//! path. The authenticated control channel that arms barriers in a live test
//! image (its pre-listening handshake, deterministic archive trigger, transfer
//! dispatch through the real `prepare_transfer` CAS and monitor/shutdown
//! parking) is S7 work; see the design PRD.

#[cfg(any(test, feature = "ha-fault-barriers"))]
pub(in crate::server) mod control;

#[cfg(test)]
mod control_tests;

/// The named points S8 pauses a writer at. Each slice places the barriers on
/// the path it builds: S2 the restore and claim barriers, S3 the admission,
/// commit and archive barriers.
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::server) enum Barrier {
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

/// Where a barrier is reached: the tenant, the writer attempt, its epoch and,
/// for request-scoped barriers, the request id.
#[cfg_attr(not(any(test, feature = "ha-fault-barriers")), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::server) struct Site {
    pub tenant: String,
    pub attempt: String,
    pub epoch: u64,
    pub request: Option<String>,
}

#[cfg(not(any(test, feature = "ha-fault-barriers")))]
#[allow(dead_code)]
#[inline(always)]
pub(in crate::server) fn reach(_barrier: Barrier, _site: &Site) {}

/// [`reach`] for hot paths: `site` is built only in builds that can arm a
/// barrier, so ordinary builds allocate nothing.
#[cfg(not(any(test, feature = "ha-fault-barriers")))]
#[allow(dead_code)]
#[inline(always)]
pub(in crate::server) fn reach_with(_barrier: Barrier, _site: impl FnOnce() -> Site) {}

/// [`reach`] for hot paths: `site` is built only in builds that can arm a
/// barrier, so ordinary builds allocate nothing.
#[cfg(any(test, feature = "ha-fault-barriers"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::server) fn reach_with(barrier: Barrier, site: impl FnOnce() -> Site) {
    reach(barrier, &site());
}

#[cfg(any(test, feature = "ha-fault-barriers"))]
#[cfg_attr(not(test), allow(unused_imports))]
pub(in crate::server) use armed::{arm, disarm, reach, release, wait_arrival};

#[cfg(any(test, feature = "ha-fault-barriers"))]
#[cfg_attr(not(test), allow(dead_code))]
mod armed {
    use std::sync::{Condvar, Mutex, MutexGuard};
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::{Barrier, Site};

    impl Barrier {
        pub(in crate::server) fn name(self) -> &'static str {
            match self {
                Self::BeforeHeadCas => "before-head-cas",
                Self::AfterFinalAuthorityCheckBeforeAck => "after-final-authority-check-before-ack",
                Self::AfterRestoreBeforeClaim => "after-restore-before-claim",
                Self::AfterClaimBeforeFirstHead => "after-claim-before-first-head",
                Self::AfterFirstHeadBeforeReady => "after-first-head-before-ready",
                Self::AfterUploadBeforeResponse => "after-upload-before-response",
                Self::BeforeNewWriteAdmission => "before-new-write-admission",
                Self::AfterCommitCheckBeforeLocalMutation => {
                    "after-commit-check-before-local-mutation"
                }
                Self::BeforeLocalFlush => "before-local-flush",
                Self::BeforeBackupStateWrite => "before-backup-state-write",
                Self::DuringRestoreReplay => "during-restore-replay",
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Status {
        Armed,
        Arrived,
        Released,
        Resumed,
    }

    struct Entry {
        run: String,
        barrier: Barrier,
        site: Site,
        occurrence: u32,
        seen: u32,
        status: Status,
    }

    static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    static CHANGED: Condvar = Condvar::new();

    fn lock() -> MutexGuard<'static, Vec<Entry>> {
        ENTRIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn log(event: &str, entry: &Entry) {
        crate::server::log_stderr(
            "info",
            "ha_fault_barrier",
            json!({
                "event": event, "run": entry.run, "barrier": entry.barrier.name(),
                "tenant": entry.site.tenant, "attempt": entry.site.attempt,
                "epoch": entry.site.epoch, "request": entry.site.request,
                "occurrence": entry.occurrence,
            })
            .to_string(),
        );
    }

    fn position(entries: &[Entry], barrier: Barrier, site: &Site) -> Option<usize> {
        entries
            .iter()
            .position(|entry| entry.barrier == barrier && &entry.site == site)
    }

    /// Arms `barrier` to pause the `occurrence`-th (1-based) arrival at
    /// exactly `site`, owned by `run`; earlier arrivals pass.
    pub(in crate::server) fn arm(
        run: &str,
        barrier: Barrier,
        site: Site,
        occurrence: u32,
    ) -> Result<(), String> {
        if !(1..=64).contains(&run.len())
            || !run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(
                "ha_fault_barrier_invalid: the run id must be 1-64 letters, digits or '-'".into(),
            );
        }
        if occurrence == 0 {
            return Err("ha_fault_barrier_invalid: the occurrence is 1-based".into());
        }
        let mut entries = lock();
        if position(&entries, barrier, &site).is_some() {
            return Err(
                "ha_fault_barrier_conflict: this barrier is already armed for the site".into(),
            );
        }
        entries.push(Entry {
            run: run.to_owned(),
            barrier,
            site,
            occurrence,
            seen: 0,
            status: Status::Armed,
        });
        log("ha_fault_barrier_armed", entries.last().expect("pushed"));
        Ok(())
    }

    /// Pauses the caller at the armed occurrence of `barrier` at exactly
    /// `site`, until the owning run releases it; otherwise returns at once.
    pub(in crate::server) fn reach(barrier: Barrier, site: &Site) {
        let mut entries = lock();
        let Some(index) = position(&entries, barrier, site)
            .filter(|&index| entries[index].status == Status::Armed)
        else {
            return;
        };
        entries[index].seen += 1;
        if entries[index].seen < entries[index].occurrence {
            return;
        }
        entries[index].status = Status::Arrived;
        log("ha_fault_barrier_arrived", &entries[index]);
        CHANGED.notify_all();
        loop {
            entries = CHANGED
                .wait(entries)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            match position(&entries, barrier, site) {
                None => return,
                Some(index) if entries[index].status == Status::Released => {
                    entries[index].status = Status::Resumed;
                    log("ha_fault_barrier_resumed", &entries[index]);
                    CHANGED.notify_all();
                    return;
                }
                Some(_) => {}
            }
        }
    }

    fn wait_for(
        mut entries: MutexGuard<'static, Vec<Entry>>,
        timeout: Duration,
        mut done: impl FnMut(&[Entry]) -> bool,
    ) -> (MutexGuard<'static, Vec<Entry>>, bool) {
        let deadline = Instant::now() + timeout;
        while !done(&entries) {
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                return (entries, false);
            };
            if left.is_zero() {
                return (entries, false);
            }
            entries = CHANGED
                .wait_timeout(entries, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        (entries, true)
    }

    /// Waits until the barrier `run` armed at `site` is reached.
    pub(in crate::server) fn wait_arrival(
        run: &str,
        barrier: Barrier,
        site: &Site,
        timeout: Duration,
    ) -> Result<(), String> {
        let (entries, arrived) = wait_for(lock(), timeout, |entries| {
            position(entries, barrier, site).is_some_and(|index| {
                entries[index].run == run && entries[index].status == Status::Arrived
            })
        });
        drop(entries);
        if arrived {
            Ok(())
        } else {
            Err("ha_fault_barrier_not_arrived: the armed barrier was not reached".into())
        }
    }

    /// Releases a reached barrier `run` owns and waits until the paused
    /// thread acknowledges by resuming.
    pub(in crate::server) fn release(
        run: &str,
        barrier: Barrier,
        site: &Site,
        timeout: Duration,
    ) -> Result<(), String> {
        let mut entries = lock();
        let Some(index) = position(&entries, barrier, site) else {
            return Err("ha_fault_barrier_not_armed: no barrier is armed for the site".into());
        };
        if entries[index].run != run {
            return Err("ha_fault_barrier_run_mismatch: another run armed this barrier".into());
        }
        if entries[index].status != Status::Arrived {
            return Err("ha_fault_barrier_not_arrived: the armed barrier was not reached".into());
        }
        entries[index].status = Status::Released;
        log("ha_fault_barrier_released", &entries[index]);
        CHANGED.notify_all();
        let (mut entries, resumed) = wait_for(entries, timeout, |entries| {
            position(entries, barrier, site)
                .is_none_or(|index| entries[index].status == Status::Resumed)
        });
        if let Some(index) = position(&entries, barrier, site) {
            entries.remove(index);
            CHANGED.notify_all();
        }
        if resumed {
            Ok(())
        } else {
            Err("ha_fault_barrier_unacknowledged: the paused thread did not resume".into())
        }
    }

    /// Removes a barrier `run` armed; a paused thread resumes. True when one
    /// was removed.
    pub(in crate::server) fn disarm(run: &str, barrier: Barrier, site: &Site) -> bool {
        let mut entries = lock();
        match position(&entries, barrier, site) {
            Some(index) if entries[index].run == run => {
                log("ha_fault_barrier_disarmed", &entries[index]);
                entries.remove(index);
                CHANGED.notify_all();
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(10);

    fn site(attempt: &str) -> Site {
        Site {
            tenant: "tenant-1".into(),
            attempt: attempt.into(),
            epoch: 7,
            request: Some("r-1".into()),
        }
    }

    #[test]
    fn an_unarmed_or_differently_armed_barrier_does_not_pause() {
        let attempt = "barrier-unarmed";
        reach(Barrier::BeforeHeadCas, &site(attempt));
        arm("run-a", Barrier::BeforeHeadCas, site(attempt), 1).unwrap();
        // A different barrier, tenant, attempt, epoch or request passes
        // straight through.
        reach(Barrier::AfterUploadBeforeResponse, &site(attempt));
        reach(Barrier::BeforeHeadCas, &site("barrier-other"));
        for other in [
            Site {
                tenant: "tenant-2".into(),
                ..site(attempt)
            },
            Site {
                epoch: 8,
                ..site(attempt)
            },
            Site {
                request: None,
                ..site(attempt)
            },
        ] {
            reach(Barrier::BeforeHeadCas, &other);
        }
        let error = wait_arrival(
            "run-a",
            Barrier::BeforeHeadCas,
            &site(attempt),
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(
            error.starts_with("ha_fault_barrier_not_arrived:"),
            "{error}"
        );
        assert!(!disarm("run-other", Barrier::BeforeHeadCas, &site(attempt)));
        assert!(disarm("run-a", Barrier::BeforeHeadCas, &site(attempt)));
    }

    #[test]
    fn an_exactly_armed_barrier_pauses_until_its_run_releases_it() {
        let attempt = "barrier-exact";
        let barrier = Barrier::AfterClaimBeforeFirstHead;
        assert!(arm("bad run", barrier, site(attempt), 1).is_err());
        assert!(arm("run-b", barrier, site(attempt), 0).is_err());
        arm("run-b", barrier, site(attempt), 1).unwrap();
        let error = arm("run-b", barrier, site(attempt), 1).unwrap_err();
        assert!(error.starts_with("ha_fault_barrier_conflict:"), "{error}");
        let error = release("run-b", barrier, &site(attempt), WAIT).unwrap_err();
        assert!(
            error.starts_with("ha_fault_barrier_not_arrived:"),
            "{error}"
        );
        let resumed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                reach(barrier, &site(attempt));
                resumed.store(true, Ordering::SeqCst);
            });
            wait_arrival("run-b", barrier, &site(attempt), WAIT).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            assert!(!resumed.load(Ordering::SeqCst));
            let error = release("run-other", barrier, &site(attempt), WAIT).unwrap_err();
            assert!(
                error.starts_with("ha_fault_barrier_run_mismatch:"),
                "{error}"
            );
            release("run-b", barrier, &site(attempt), WAIT).unwrap();
        });
        assert!(resumed.into_inner());
        // The arming was for one arrival; the site is free again.
        reach(barrier, &site(attempt));
        assert!(!disarm("run-b", barrier, &site(attempt)));
    }

    #[test]
    fn only_the_armed_occurrence_pauses() {
        let attempt = "barrier-occurrence";
        let barrier = Barrier::DuringRestoreReplay;
        arm("run-c", barrier, site(attempt), 3).unwrap();
        // The first two arrivals pass on this thread without pausing.
        reach(barrier, &site(attempt));
        reach(barrier, &site(attempt));
        let error = wait_arrival("run-c", barrier, &site(attempt), Duration::ZERO).unwrap_err();
        assert!(
            error.starts_with("ha_fault_barrier_not_arrived:"),
            "{error}"
        );
        let resumed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                reach(barrier, &site(attempt));
                resumed.store(true, Ordering::SeqCst);
            });
            wait_arrival("run-c", barrier, &site(attempt), WAIT).unwrap();
            assert!(!resumed.load(Ordering::SeqCst));
            release("run-c", barrier, &site(attempt), WAIT).unwrap();
        });
        assert!(resumed.into_inner());
    }

    #[test]
    fn reach_with_matches_the_built_site_like_reach() {
        let attempt = "barrier-lazy";
        let barrier = Barrier::BeforeLocalFlush;
        reach_with(barrier, || site(attempt));
        arm("run-d", barrier, site(attempt), 1).unwrap();
        reach_with(barrier, || site("barrier-lazy-other"));
        let resumed = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                reach_with(barrier, || site(attempt));
                resumed.store(true, Ordering::SeqCst);
            });
            wait_arrival("run-d", barrier, &site(attempt), WAIT).unwrap();
            assert!(!resumed.load(Ordering::SeqCst));
            release("run-d", barrier, &site(attempt), WAIT).unwrap();
        });
        assert!(resumed.into_inner());
    }
}
