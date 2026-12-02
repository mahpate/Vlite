//! DD-009 coordinator decision 22(d): the request-scoped fault-barrier site
//! of one REST request to a disposable writer, in test and
//! `ha-fault-barriers` builds only.
//!
//! The site is the attempt's (tenant, nonce, E) with the request's own
//! generated id (`<pid>-<counter>`, the `x-request-id` it answers with), so
//! a harness arms the next counter. The request middleware scopes it over
//! the request's task; the blocking commit section enters it on its thread
//! around the engine operation, where the commit meter reaches
//! `before-local-flush` for each frame it reserved. A legacy writer has no
//! site, and work outside a request (scheduler, archive and background
//! mutators) enters none, so it reaches nothing.

use std::cell::RefCell;
use std::future::Future;

use super::barrier::{self, Barrier, Site};

tokio::task_local! {
    static REQUEST: Site;
}

thread_local! {
    static ENTERED: RefCell<Option<Site>> = const { RefCell::new(None) };
}

/// Runs `future` with `site`, when there is one, as its request's site.
pub(in crate::server) async fn scope<F: Future>(site: Option<Site>, future: F) -> F::Output {
    match site {
        Some(site) => REQUEST.scope(site, future).await,
        None => future.await,
    }
}

/// This task's request site, if it has one.
pub(in crate::server) fn current() -> Option<Site> {
    REQUEST.try_with(Clone::clone).ok()
}

/// Reaches `barrier` at `site` from async code. The pause runs on the
/// blocking pool, never on a runtime worker.
pub(in crate::server) async fn reach(barrier: Barrier, site: Option<Site>) {
    if let Some(site) = site {
        let _ = tokio::task::spawn_blocking(move || barrier::reach(barrier, &site)).await;
    }
}

/// Restores the enclosing entered site when dropped, also on unwinding.
pub(in crate::server) struct Entered(Option<Site>);

impl Drop for Entered {
    fn drop(&mut self) {
        let previous = self.0.take();
        ENTERED.with(|site| *site.borrow_mut() = previous);
    }
}

/// Makes `site` this thread's request site until the guard drops.
#[must_use]
pub(in crate::server) fn enter(site: Option<Site>) -> Entered {
    Entered(ENTERED.with(|current| current.replace(site)))
}

/// A request's commit section, on its blocking thread with the owner lock
/// held, after the pre-commit verification: reaches
/// `after-commit-check-before-local-mutation` at `site`, then enters it so
/// the commit meter reaches `before-local-flush` for each frame it reserves.
#[must_use]
pub(in crate::server) fn commit_section(site: Option<Site>) -> Entered {
    if let Some(site) = &site {
        barrier::reach(Barrier::AfterCommitCheckBeforeLocalMutation, site);
    }
    enter(site)
}

/// Reaches `barrier` at this thread's entered request site, if any.
pub(in crate::server) fn reach_entered(barrier: Barrier) {
    if let Some(site) = ENTERED.with(|site| site.borrow().clone()) {
        barrier::reach(barrier, &site);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use super::*;
    use crate::server::cloud_backup::fake::Memory;
    use crate::server::writer_fence::{
        WriterFence,
        admission::{
            Budget,
            tests::{disposable_fence, receipt},
        },
    };
    use crate::{CommitRefusal, CreateOptions, Database, commit_refusal};

    const WAIT: Duration = Duration::from_secs(10);

    /// A serving disposable writer of `nonce` with `budget` and an open
    /// latch, its meter installed on a two-commit database, and this
    /// attempt's request site for `request`.
    fn metered(budget: Budget, nonce: u8, request: &str) -> (Database, WriterFence, Site) {
        let memory = Arc::new(Memory::default());
        let (store, claim, fence) = disposable_fence(&memory, budget, nonce);
        let mut db = Database::create_in_memory(1, CreateOptions::default()).unwrap();
        db.put(100, &[1.0], b"restored").unwrap();
        db.put(101, &[2.0], b"restored").unwrap();
        fence.install_meter(&mut db).unwrap();
        let cut = fence.cut_snapshot(db.sequence).unwrap();
        fence
            .confirm_snapshot(&cut, &receipt(&store, &claim, cut.sequence(), 1))
            .unwrap();
        let site = Site {
            request: Some(request.into()),
            ..fence.barrier_site().unwrap()
        };
        (db, fence, site)
    }

    fn put(db: &mut Database, id: u64) -> crate::Result<()> {
        db.put(id, &[id as f32], &[7; 64])
    }

    /// Runs `work` on a thread that entered `site` (none: as background
    /// work); the receiver gets the database back with the outcome.
    fn on_thread(
        mut db: Database,
        site: Option<Site>,
        work: impl FnOnce(&mut Database) -> crate::Result<()> + Send + 'static,
    ) -> mpsc::Receiver<(Database, crate::Result<()>)> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _entered = enter(site);
            let outcome = work(&mut db);
            let _ = tx.send((db, outcome));
        });
        rx
    }

    /// Waits for `done`, which must come without a pause at `before-local-
    /// flush`; a paused thread is resumed before the failure is reported.
    #[track_caller]
    fn unpaused<T>(done: &mpsc::Receiver<T>, run: &str, site: &Site) -> T {
        match done.recv_timeout(WAIT) {
            Ok(value) => value,
            Err(error) => {
                let paused =
                    barrier::wait_arrival(run, Barrier::BeforeLocalFlush, site, Duration::ZERO)
                        .is_ok();
                barrier::disarm(run, Barrier::BeforeLocalFlush, site);
                panic!("before-local-flush paused: {paused} ({error})");
            }
        }
    }

    /// Decision 22(d) `before-local-flush`: a request's mutation reaches it
    /// once per frame its meter reserved, before that frame is appended. The
    /// second of two frames pauses with the first appended and itself not.
    #[test]
    fn a_request_mutation_reaches_before_local_flush_once_per_reserved_frame() {
        const RUN: &str = "s2d-flush-frames";
        let budget = Budget {
            commits: 5,
            bytes: 1 << 20,
        };
        let (db, _fence, site) = metered(budget, 0xfb, "4242-7");
        let c0 = db.sequence;
        barrier::arm(RUN, Barrier::BeforeLocalFlush, site.clone(), 2).unwrap();
        let done = on_thread(db, Some(site.clone()), |db| {
            put(db, 1)?;
            put(db, 2)
        });
        if let Err(error) = barrier::wait_arrival(RUN, Barrier::BeforeLocalFlush, &site, WAIT) {
            barrier::disarm(RUN, Barrier::BeforeLocalFlush, &site);
            panic!("the second reserved frame did not reach the barrier: {error}");
        }
        barrier::release(RUN, Barrier::BeforeLocalFlush, &site, WAIT).unwrap();
        let (db, outcome) = done.recv_timeout(WAIT).unwrap();
        outcome.unwrap();
        assert_eq!(db.sequence, c0 + 2);
    }

    /// A frame the meter refuses is never flushed, so it reaches nothing;
    /// nor does a mutation outside any request (scheduler or background
    /// work), whatever is armed at a request site.
    #[test]
    fn refused_frames_and_background_mutations_reach_no_flush_barrier() {
        const RUN: &str = "s2d-flush-none";
        let budget = Budget {
            commits: 2,
            bytes: 1 << 20,
        };
        let (db, _fence, site) = metered(budget, 0xfc, "4242-8");
        let c0 = db.sequence;
        barrier::arm(RUN, Barrier::BeforeLocalFlush, site.clone(), 1).unwrap();
        let (db, outcome) = unpaused(&on_thread(db, None, |db| put(db, 1)), RUN, &site);
        outcome.unwrap();
        // Still armed: the request's admitted frame, the budget's last,
        // reaches it.
        let admitted = on_thread(db, Some(site.clone()), |db| put(db, 2));
        if let Err(error) = barrier::wait_arrival(RUN, Barrier::BeforeLocalFlush, &site, WAIT) {
            barrier::disarm(RUN, Barrier::BeforeLocalFlush, &site);
            panic!("the request frame did not reach the barrier: {error}");
        }
        barrier::release(RUN, Barrier::BeforeLocalFlush, &site, WAIT).unwrap();
        let (db, outcome) = admitted.recv_timeout(WAIT).unwrap();
        outcome.unwrap();
        let next = Site {
            request: Some("4242-9".into()),
            ..site
        };
        barrier::arm(RUN, Barrier::BeforeLocalFlush, next.clone(), 1).unwrap();
        let (db, outcome) = unpaused(
            &on_thread(db, Some(next.clone()), |db| put(db, 3)),
            RUN,
            &next,
        );
        let error = outcome.unwrap_err();
        assert_eq!(
            commit_refusal(&error),
            Some(CommitRefusal::UnarchivedBudgetExceeded),
            "{error:?}"
        );
        assert_eq!(db.sequence, c0 + 2);
        assert!(
            barrier::disarm(RUN, Barrier::BeforeLocalFlush, &next),
            "the refused frame reached nothing"
        );
    }

    /// The request site is scoped to one request's task and entered for one
    /// thread section; both end with their scope or guard, also nested.
    #[tokio::test]
    async fn a_request_site_ends_with_its_scope_and_its_guard() {
        let site = |request: &str| Site {
            tenant: "scope".into(),
            attempt: "fd".repeat(16),
            epoch: 2,
            request: Some(request.into()),
        };
        assert_eq!(current(), None);
        let inside = scope(Some(site("1-1")), async { current() }).await;
        assert_eq!(inside, Some(site("1-1")));
        assert_eq!(scope(None, async { current() }).await, None);
        assert_eq!(current(), None);
        let outer = enter(Some(site("1-2")));
        drop(enter(Some(site("1-3"))));
        assert_eq!(
            ENTERED.with(|entered| entered.borrow().clone()),
            Some(site("1-2"))
        );
        drop(outer);
        assert_eq!(ENTERED.with(|entered| entered.borrow().clone()), None);
    }
}
