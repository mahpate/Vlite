//! DD-009 D-S8-1: the fault-barrier site of the archive work on this thread.
//!
//! The backup runtime enters a disposable writer's site around one set
//! protocol call (`Sets::publish_ha`, `Sets::append_checkpoint_ha`), which
//! reaches its frozen barriers (`after-upload-before-response` and
//! `before-head-cas`, coordinator decision 22(d)) at that site. No signature
//! changes, and a caller that enters no site (every legacy writer, cloud
//! recovery and reader apply) reaches nothing. Compiled only for the crate's
//! tests and the off-by-default `ha-fault-barriers` feature.

use std::cell::RefCell;

use super::super::writer_authority::barrier::{self, Barrier, Site};

thread_local! {
    static SITE: RefCell<Option<Site>> = const { RefCell::new(None) };
}

/// Restores the enclosing site when dropped, also on unwinding.
pub(in crate::server) struct Entered(Option<Site>);

impl Drop for Entered {
    fn drop(&mut self) {
        let previous = self.0.take();
        SITE.with(|site| *site.borrow_mut() = previous);
    }
}

/// Makes `site` this thread's archive barrier site until the guard drops.
#[must_use]
pub(in crate::server) fn enter(site: Option<Site>) -> Entered {
    Entered(SITE.with(|current| current.replace(site)))
}

/// Reaches `barrier` at this thread's archive barrier site, if it has one.
pub(in crate::server) fn reach(barrier: Barrier) {
    if let Some(site) = SITE.with(|site| site.borrow().clone()) {
        barrier::reach(barrier, &site);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(10);

    fn site(attempt: &str) -> Site {
        Site {
            tenant: "runtime".into(),
            attempt: attempt.into(),
            epoch: 1,
            request: None,
        }
    }

    /// A guard restores the enclosing site, so a blocking-pool thread that
    /// ran one disposable publication carries no site into its next job.
    #[test]
    fn an_entered_site_ends_with_its_guard() {
        const RUN: &str = "s3-archive-site";
        let (outer, inner) = (site("archive-site-outer"), site("archive-site-inner"));
        for site in [&outer, &inner] {
            barrier::arm(RUN, Barrier::BeforeHeadCas, site.clone(), 1).unwrap();
        }
        let thread = std::thread::spawn({
            let (outer, inner) = (outer.clone(), inner.clone());
            move || {
                let guard = enter(Some(outer));
                drop(enter(Some(inner)));
                reach(Barrier::BeforeHeadCas);
                drop(guard);
                reach(Barrier::BeforeHeadCas);
            }
        });
        if barrier::wait_arrival(RUN, Barrier::BeforeHeadCas, &outer, WAIT).is_err() {
            barrier::disarm(RUN, Barrier::BeforeHeadCas, &inner);
            barrier::disarm(RUN, Barrier::BeforeHeadCas, &outer);
            thread.join().unwrap();
            panic!("the nested guard did not restore the enclosing site");
        }
        barrier::release(RUN, Barrier::BeforeHeadCas, &outer, WAIT).unwrap();
        thread.join().unwrap();
        assert!(barrier::disarm(RUN, Barrier::BeforeHeadCas, &inner));
    }
}
