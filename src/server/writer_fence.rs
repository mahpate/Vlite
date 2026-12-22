//! Latched authority gates and request receipts shared by serving and shutdown.
#![cfg_attr(not(test), allow(dead_code))]

use std::{
    cell::Cell,
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::json;
use tokio::sync::watch;

use super::{
    ApiError,
    authority::{AuthorityError, AuthorityStore, Claim, Observed},
    gateway, log_stderr,
};

/// DD-009 S3: the disposable-writer data latch and unarchived budget.
#[path = "archive_admission.rs"]
pub(super) mod admission;
#[path = "writer_admission.rs"]
pub(super) mod admission_record;
/// DD-009 S2 -> S3 handoff: one startup attempt's identity.
#[path = "writer_attempt.rs"]
pub(super) mod attempt;
/// DD-009 D-S8-1: the barrier site of the archive work on a thread.
#[cfg(any(test, feature = "ha-fault-barriers"))]
#[path = "archive_barrier.rs"]
pub(super) mod barrier_site;
/// DD-009 CR-S4-1b: the first-head receipt a disposable writer publishes
/// before its data latch opens.
#[path = "writer_first_head.rs"]
pub(super) mod first_head;
/// DD-009 S3 (c): the engine commit meter against a real database.
#[cfg(test)]
#[path = "archive_meter_tests.rs"]
mod meter_tests;

const SAMPLE_LIMIT: usize = 256;

/// DD-009 decision 12a: the one route a disposable writer admits on
/// ownership alone (`backup_policy::routes`), matched exactly with POST.
const ARCHIVE_TRIGGER_ROUTE: &str = "/v1/admin/cloud-backup/run";

/// DD-009 decision 12c: the archive status view (policy, run status and
/// last error; no tenant data), which a disposable writer admits without
/// its data latch or budget, matched exactly with GET.
const ARCHIVE_STATUS_ROUTE: &str = "/v1/admin/cloud-backup";

tokio::task_local! {
    static REQUEST: Request;
}

struct Request {
    receipt: Cell<bool>,
    diagnostic: bool,
}

pub(super) async fn track_request<F: std::future::Future>(
    diagnostic: bool,
    future: F,
) -> (F::Output, bool) {
    REQUEST
        .scope(
            Request {
                receipt: Cell::new(false),
                diagnostic,
            },
            async {
                let output = future.await;
                let receipt = REQUEST.with(|request| request.receipt.get());
                (output, receipt)
            },
        )
        .await
}

pub(super) fn record_receipt() {
    let _ = REQUEST.try_with(|request| request.receipt.set(true));
}

pub(super) fn diagnostic_read() -> bool {
    REQUEST
        .try_with(|request| request.diagnostic)
        .unwrap_or(false)
}

pub(super) fn diagnostic(path: &str) -> bool {
    matches!(
        path,
        "/ready" | "/health" | "/metrics" | "/v1/admin/serve-status"
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Disabled,
    Starting,
    Claiming,
    Recovering,
    Serving,
    AuthorityUnavailable,
    Fenced,
    Draining,
    Stopped,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct TransitionError {
    pub from: State,
    pub to: State,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Measurements {
    pub count: u64,
    pub p50: Duration,
    pub p95: Duration,
    pub max: Duration,
}

struct Gate {
    state: State,
    planned: bool,
    uncertain: bool,
    archive_pending: bool,
    authority_stop: bool,
    observed_epoch: Option<u64>,
    reason: Option<&'static str>,
    // A check begun before a concurrent failure cannot clear that failure.
    generation: u64,
    count: u64,
    samples: VecDeque<Duration>,
    max: Duration,
    /// DD-009 S3: the data latch, archived position and commit ledger of a
    /// disposable writer; `None` for every other writer.
    admission: Option<admission::Admission>,
}

struct Inner {
    store: AuthorityStore,
    claim: Claim,
    gate: Mutex<Gate>,
    stop: watch::Sender<bool>,
    /// DD-009 S3: fixed for the attempt; `Some` exactly when disposable.
    budget: Option<admission::Budget>,
    /// Set by a maintenance claim: this writer publishes a new full archive
    /// baseline at once, whatever the runtime directory published before.
    fresh_base: std::sync::atomic::AtomicBool,
}

#[derive(Clone)]
pub(crate) struct WriterFence {
    // Disabled gates do not allocate, lock, consult a clock, or access a store.
    inner: Option<Arc<Inner>>,
    target: Option<Arc<super::cloud_backup::Target>>,
}

impl WriterFence {
    pub fn disabled() -> Self {
        Self {
            inner: None,
            target: None,
        }
    }

    pub(super) fn new(store: AuthorityStore, claim: Claim) -> Self {
        Self::build(store, claim, None)
    }

    fn build(store: AuthorityStore, claim: Claim, admission: Option<admission::Admission>) -> Self {
        let (stop, _) = watch::channel(false);
        Self {
            inner: Some(Arc::new(Inner {
                store,
                claim,
                stop,
                budget: admission.as_ref().map(admission::Admission::budget),
                fresh_base: std::sync::atomic::AtomicBool::new(false),
                gate: Mutex::new(Gate {
                    state: State::Starting,
                    planned: false,
                    uncertain: false,
                    archive_pending: false,
                    authority_stop: false,
                    observed_epoch: None,
                    reason: None,
                    generation: 0,
                    count: 0,
                    samples: VecDeque::with_capacity(SAMPLE_LIMIT),
                    max: Duration::ZERO,
                    admission,
                }),
            })),
            target: None,
        }
    }

    pub(super) fn with_target(mut self, target: super::cloud_backup::Target) -> Self {
        self.target = Some(Arc::new(target));
        self
    }

    pub(super) fn authority(&self) -> Option<(&AuthorityStore, &Claim)> {
        self.inner
            .as_ref()
            .map(|inner| (&inner.store, &inner.claim))
    }

    pub(super) fn authority_target(&self) -> Option<&super::cloud_backup::Target> {
        self.target.as_deref()
    }

    /// A DD-009 disposable writer's fence: the claim authorizes archive work
    /// at once, but its data latch stays closed until this attempt's first
    /// baseline is confirmed (`confirm_snapshot`). Refuses an identity that
    /// does not name `claim`, or a malformed claim linkage, which the
    /// first-head receipt binds (CR-S4-1b).
    pub(super) fn disposable(
        store: AuthorityStore,
        claim: Claim,
        identity: attempt::AttemptIdentity,
        linkage: attempt::ClaimLinkage,
        budget: admission::Budget,
    ) -> Result<Self, String> {
        identity.check(&claim)?;
        linkage.check()?;
        let target = identity.target.clone();
        let admission = admission::Admission::new(identity, linkage, budget);
        Ok(Self::build(store, claim, Some(admission)).with_target(target))
    }

    pub(super) fn is_disposable(&self) -> bool {
        self.budget().is_some()
    }

    /// Marks this writer as started from offline maintenance (see
    /// [`Self::needs_fresh_base`]).
    pub(super) fn require_fresh_base(&self) {
        if let Some(inner) = &self.inner {
            inner
                .fresh_base
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Whether the startup archive base must be published even when this
    /// runtime directory already published one: the file was rewritten
    /// offline, so readers roll over to a new baseline at this epoch.
    pub(super) fn needs_fresh_base(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.fresh_base.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// A disposable writer's startup attempt; `None` for any other fence.
    pub(super) fn attempt(&self) -> Option<attempt::AttemptIdentity> {
        self.with_admission(|_, admission| admission.identity().clone())
    }

    pub(super) fn claim_receipt_sha256(&self) -> Option<String> {
        self.with_admission(|_, admission| admission.claim_receipt_sha256().to_owned())
    }

    /// The disposable writer's unarchived budget, fixed for the attempt.
    pub(super) fn budget(&self) -> Option<admission::Budget> {
        self.inner.as_ref().and_then(|inner| inner.budget)
    }

    pub(super) fn first_write_budget(&self) -> Option<admission::Budget> {
        self.with_admission(|_, admission| {
            (!admission.baseline_confirmed()).then(|| admission.budget())
        })
        .flatten()
    }

    /// Archive work (snapshot, checkpoint, head CAS) needs ownership only:
    /// never the data latch, the archived position or the budget, which
    /// only archive work can restore.
    pub(super) fn archive_authorized(&self) -> Result<(), ApiError> {
        self.verify(false)
            .map_err(|()| AuthorityError::Unavailable.into())
    }

    pub(super) fn planned(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.gate.lock().unwrap().planned)
    }

    pub(super) fn hold_planned(&self) {
        if let Some(inner) = &self.inner {
            inner.gate.lock().unwrap().planned = true;
        }
    }

    fn with_admission<T>(
        &self,
        apply: impl FnOnce(&Inner, &mut admission::Admission) -> T,
    ) -> Option<T> {
        let inner = self.inner.as_ref()?;
        let mut gate = inner.gate.lock().unwrap();
        gate.admission
            .as_mut()
            .map(|admission| apply(inner, admission))
    }

    /// Starts the commit ledger at the opened database's sequence C0, once.
    pub(super) fn begin_ledger(&self, sequence: u64) -> Result<(), String> {
        self.with_admission(|_, admission| admission.begin_ledger(sequence))
            .unwrap_or_else(|| Err(admission::NOT_DISPOSABLE.into()))
    }

    /// Begins this attempt's ledger at the opened database's sequence and
    /// installs the engine meter that reserves every later frame against
    /// it. Once, at startup, before the handle serves (CR-S3-1 step 3).
    pub(super) fn install_meter(&self, database: &mut crate::Database) -> Result<(), String> {
        if !self.is_disposable() {
            return Err(admission::NOT_DISPOSABLE.into());
        }
        self.begin_ledger(database.sequence)?;
        database
            .install_commit_meter(Box::new(Meter(self.clone())))
            .map_err(|error| format!("internal_error: {error}"))
    }

    /// Cuts the ledger for a snapshot of the database whose sequence was
    /// read under the same lock as the snapshot capture.
    pub(super) fn cut_snapshot(&self, sequence: u64) -> Result<admission::CutToken, ApiError> {
        self.with_admission(|inner, admission| {
            let cut = admission.cut_snapshot(sequence);
            if cut.is_err() {
                inner.archive_event("writer_archive_position_unknown", admission);
            }
            cut.map_err(ApiError::from)
        })
        .unwrap_or_else(|| Err(super::internal(admission::NOT_DISPOSABLE)))
    }

    /// Confirms this attempt's published baseline for `cut` as the archived
    /// position, opening the data latch the first time (CR-S4-1b I-6):
    /// 1. Check: the receipt must be exactly this attempt's head for this
    ///    cut. Nothing opens or advances, and a gate that no longer serves
    ///    publishes nothing.
    /// 2. Publish: before the first baseline opens the latch, its first-head
    ///    receipt is written create-only and read back exactly, with the
    ///    gate released across the I/O. A failed, unresolved or conflicting
    ///    write keeps the latch closed.
    /// 3. Open: ownership is revalidated, and a fence, drain or uncertain
    ///    commit since the check began opens nothing.
    pub(super) fn confirm_snapshot(
        &self,
        cut: &admission::CutToken,
        receipt: &admission::SnapshotReceipt,
    ) -> Result<(), ApiError> {
        let Some(inner) = self.inner.as_ref().filter(|inner| inner.budget.is_some()) else {
            return Err(super::internal(admission::NOT_DISPOSABLE));
        };
        let pending = {
            let mut gate = inner.gate.lock().unwrap();
            if !matches!(gate.state, State::Serving | State::AuthorityUnavailable) || gate.uncertain
            {
                return Err(AuthorityError::Unavailable.into());
            }
            let Some(admission) = gate.admission.as_mut() else {
                return Err(super::internal(admission::NOT_DISPOSABLE));
            };
            let checked = admission.check_snapshot(cut, receipt);
            if checked.is_err() {
                inner.archive_event("writer_archive_receipt_refused", admission);
            }
            checked.map_err(admission::position_unknown)?
        };
        if let Some(bytes) = pending {
            let name = first_head::first_head_name(inner.store.prefix(), inner.claim.epoch);
            let published = first_head::publish(&*inner.store.objects(), &name, &bytes);
            self.with_admission(|inner, admission| {
                admission.first_head_published(&bytes, published);
                match published {
                    Ok(()) => inner.archive_event("writer_first_head_published", admission),
                    Err(why) => inner.archive_event_because(
                        "writer_first_head_unpublished",
                        admission,
                        why.reason(),
                    ),
                }
            });
            published.map_err(|why| admission::position_unknown(why.reason()))?;
        }
        let outcome = self.verify_then(false, |gate, observed| {
            let Some(admission) = gate.admission.as_mut() else {
                return Err("not_disposable");
            };
            let known = admission.position_known();
            let confirmed = admission.confirm_snapshot(cut, receipt);
            match confirmed {
                Ok(true) => {
                    inner.archive_event("writer_archive_baseline_confirmed", admission);
                    if let Err(reason) = admission.build_admission_record(receipt, observed) {
                        inner.archive_event_because(
                            "writer_admission_unrecordable",
                            admission,
                            reason,
                        );
                    }
                }
                // DD-009 S3 (e): a later baseline makes an unknown position
                // known again.
                Ok(false) if !known => {
                    inner.archive_event("writer_archive_position_recovered", admission);
                }
                Ok(false) => {}
                Err(_) => inner.archive_event("writer_archive_receipt_refused", admission),
            }
            confirmed
        });
        match outcome {
            Err(()) => Err(AuthorityError::Unavailable.into()),
            Ok(Err(reason)) => Err(admission::position_unknown(reason)),
            Ok(Ok(_)) => {
                self.retry_admission_record(Instant::now(), false);
                Ok(())
            }
        }
    }

    /// Marks the archived position unknown: new writes are refused until a
    /// snapshot cut after this mark is confirmed. A no-op for other writers.
    pub(super) fn mark_archive_unknown(&self, reason: &'static str) {
        self.with_admission(|inner, admission| {
            if admission.mark_unknown(reason) {
                inner.archive_event("writer_archive_position_unknown", admission);
            }
        });
    }

    /// DD-009 S3 (e): an archive publication observed `current` in place of
    /// the head it expected; a head that left the archived position makes it
    /// unknown (`Admission::head_moved`). A no-op for other writers.
    pub(super) fn archive_head_moved(&self, current: &Observed) {
        self.with_admission(|inner, admission| {
            if admission.head_moved(current) {
                inner.archive_event("writer_archive_position_unknown", admission);
            }
        });
    }

    /// A disposable writer without a known archived position (before its
    /// first baseline, or after an unknown mark) archives only by a new
    /// snapshot, never a checkpoint. False for every other writer.
    pub(super) fn needs_snapshot(&self) -> bool {
        self.with_admission(|_, admission| !admission.position_known())
            .unwrap_or(false)
    }

    /// DD-009 D-S8-1: the barrier site of a disposable writer whose first
    /// baseline is not confirmed yet. `None` once it is, and for every other
    /// writer, which reaches no first-head barrier.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(super) fn first_head_site(&self) -> Option<super::writer_authority::barrier::Site> {
        self.with_admission(|_, admission| admission.first_head_site())
            .flatten()
    }

    /// DD-009 D-S8-1: a disposable writer's barrier site, which its archive
    /// publications enter (`barrier_site::enter`); `None` for every other
    /// writer, which reaches no S3 barrier.
    #[cfg(any(test, feature = "ha-fault-barriers"))]
    pub(super) fn barrier_site(&self) -> Option<super::writer_authority::barrier::Site> {
        self.with_admission(|_, admission| admission.barrier_site())
    }

    /// Cuts the ledger for a checkpoint `segment` exported from the
    /// database whose sequence was read under the same lock as the export.
    pub(super) fn cut_checkpoint(
        &self,
        sequence: u64,
        segment: &crate::LogSegment,
    ) -> Result<admission::CutToken, ApiError> {
        self.with_admission(|inner, admission| {
            let known = admission.position_known();
            let cut = admission.cut_checkpoint(sequence, segment);
            if known && !admission.position_known() {
                inner.archive_event("writer_archive_position_unknown", admission);
            }
            cut.map_err(ApiError::from)
        })
        .unwrap_or_else(|| Err(super::internal(admission::NOT_DISPOSABLE)))
    }

    /// Confirms this attempt's appended checkpoint for `cut`, advancing the
    /// archived position to exactly the cut. Revalidates ownership and
    /// checks the receipt against the authority head that check read; a
    /// fence, drain or uncertain commit since the check began, or any
    /// receipt that is not exactly this cut's checkpoint at the head, is
    /// refused.
    pub(super) fn confirm_checkpoint(
        &self,
        cut: &admission::CutToken,
        receipt: &admission::CheckpointReceipt,
    ) -> Result<(), ApiError> {
        let Some(inner) = self.inner.as_ref().filter(|inner| inner.budget.is_some()) else {
            return Err(super::internal(admission::NOT_DISPOSABLE));
        };
        let outcome = self.verify_then(false, |gate, observed| {
            let Some(admission) = gate.admission.as_mut() else {
                return Err("not_disposable");
            };
            let confirmed = admission.confirm_checkpoint(cut, receipt, observed);
            if confirmed.is_err() {
                inner.archive_event("writer_archive_receipt_refused", admission);
            }
            confirmed
        });
        match outcome {
            Err(()) => Err(AuthorityError::Unavailable.into()),
            Ok(Err(reason)) => Err(admission::position_unknown(reason)),
            Ok(Ok(())) => {
                self.retry_admission_record(Instant::now(), false);
                Ok(())
            }
        }
    }

    pub(super) fn retry_admission_record(&self, now: Instant, paced: bool) {
        let Some(inner) = &self.inner else {
            return;
        };
        let bytes = {
            let mut gate = inner.gate.lock().unwrap();
            if gate.state != State::Serving || gate.uncertain {
                return;
            }
            gate.admission
                .as_mut()
                .and_then(|admission| admission.admission_record.pending(now, paced))
        };
        let Some(bytes) = bytes else {
            return;
        };
        let name = admission_record::admission_name(inner.store.prefix(), inner.claim.epoch);
        let result = admission_record::publish(&*inner.store.objects(), &name, &bytes);
        self.with_admission(|inner, admission| {
            if !admission.admission_record.settle(&bytes, result) {
                return;
            }
            match result {
                Ok(()) => inner.archive_event("writer_admission_published", admission),
                Err(first_head::Unpublished::Conflict) => {
                    inner.archive_event("writer_admission_conflict", admission);
                }
                Err(why) => inner.archive_event_because(
                    "writer_admission_unpublished",
                    admission,
                    match why {
                        first_head::Unpublished::Failed => "failed",
                        first_head::Unpublished::Unresolved => "unresolved",
                        first_head::Unpublished::Conflict => unreachable!(),
                    },
                ),
            }
        });
    }

    pub(super) fn state(&self) -> State {
        self.inner
            .as_ref()
            .map_or(State::Disabled, |inner| inner.gate.lock().unwrap().state)
    }

    pub fn epoch(&self) -> Option<u64> {
        self.inner.as_ref().map(|inner| inner.claim.epoch)
    }

    pub(super) fn admit_read(&self) -> Result<(), ApiError> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        let gate = inner.gate.lock().unwrap();
        if gate.archive_pending
            || matches!(gate.state, State::Fenced | State::Draining | State::Stopped)
        {
            return Err(AuthorityError::Unavailable.into());
        }
        match &gate.admission {
            // Never an incomplete installation served as an empty tenant.
            Some(admission) => admission.admit_reads().map_err(ApiError::from),
            None => Ok(()),
        }
    }

    pub(super) fn admit(
        &self,
        method: &axum::http::Method,
        route: &str,
        path: &str,
    ) -> Result<(), ApiError> {
        if !super::read_request(method, route, path) {
            if self.is_disposable()
                && method == axum::http::Method::POST
                && route == ARCHIVE_TRIGGER_ROUTE
            {
                self.admit_archive_trigger()
            } else {
                self.admit_mutation()
            }
        } else if diagnostic(path) {
            Ok(())
        } else if self.is_disposable()
            && method == axum::http::Method::GET
            && route == ARCHIVE_STATUS_ROUTE
        {
            self.admit_archive_status()
        } else {
            self.admit_read()
        }
    }

    /// DD-009 decision 12c: a disposable writer's archive status view skips
    /// the data latch and the budget only, so an operator can see why
    /// archiving is stuck before the first baseline. The read path's state
    /// refusals stay.
    fn admit_archive_status(&self) -> Result<(), ApiError> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        let state = inner.gate.lock().unwrap().state;
        if matches!(state, State::Fenced | State::Draining | State::Stopped) {
            return Err(AuthorityError::Unavailable.into());
        }
        Ok(())
    }

    /// DD-009 decision 12a: a disposable writer's archive trigger needs
    /// ownership only (state Serving, as `admit_mutation` admits any write
    /// of a plain writer), never the data latch or the budget, which only
    /// archive work restores. Admitting it confirms and advances nothing:
    /// only a confirmed cut does (`confirm_snapshot`).
    fn admit_archive_trigger(&self) -> Result<(), ApiError> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        if inner.gate.lock().unwrap().state != State::Serving {
            return Err(AuthorityError::Unavailable.into());
        }
        Ok(())
    }

    /// The acknowledgement guard: the owner still serves and, for a
    /// disposable writer, its first baseline is confirmed. Never budget
    /// headroom or the archived position, so a write that legitimately
    /// committed keeps its success.
    pub fn ready(&self) -> bool {
        let Some(inner) = &self.inner else {
            return true;
        };
        let gate = inner.gate.lock().unwrap();
        gate.state == State::Serving
            && gate
                .admission
                .as_ref()
                .is_none_or(admission::Admission::baseline_confirmed)
    }

    /// New writes (and `/ready`): a disposable writer also needs a known
    /// archived position with budget left for at least one more frame.
    pub(super) fn admit_mutation(&self) -> Result<(), ApiError> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        let gate = inner.gate.lock().unwrap();
        if gate.state != State::Serving || gate.planned || gate.archive_pending {
            return Err(AuthorityError::Unavailable.into());
        }
        match &gate.admission {
            Some(admission) => admission.admit_data().map_err(ApiError::from),
            None => Ok(()),
        }
    }

    pub fn stop_signal(&self) -> Option<watch::Receiver<bool>> {
        self.inner.as_ref().map(|inner| inner.stop.subscribe())
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.inner
            .as_ref()
            .and_then(|inner| inner.gate.lock().unwrap().authority_stop.then_some(1))
    }

    /// Startup transitions are explicit; outage recovery requires a fresh check.
    pub(super) fn transition(&self, to: State) -> Result<(), TransitionError> {
        let Some(inner) = &self.inner else {
            return Err(TransitionError {
                from: State::Disabled,
                to,
            });
        };
        let mut gate = inner.gate.lock().unwrap();
        let from = gate.state;
        if from == State::AuthorityUnavailable && to == State::Serving && !gate.uncertain {
            drop(gate);
            return self
                .verify_before_commit()
                .map_err(|_| TransitionError { from, to });
        }
        let allowed =
            matches!(
                (from, to),
                (State::Starting, State::Claiming | State::Recovering)
                    | (State::Claiming, State::Recovering | State::Serving)
                    | (State::Recovering, State::Serving)
                    | (State::Serving, State::AuthorityUnavailable)
                    | (
                        State::Starting
                            | State::Recovering
                            | State::Serving
                            | State::AuthorityUnavailable,
                        State::Fenced
                    )
                    | (State::Fenced, State::Draining)
                    | (State::Draining, State::Stopped)
            ) || (from == State::AuthorityUnavailable && to == State::Draining && gate.uncertain);
        if !allowed {
            return Err(TransitionError { from, to });
        }
        if to == State::Fenced {
            inner.fence(&mut gate, None, "authority_lost");
        } else {
            gate.state = to;
            gate.generation = gate.generation.wrapping_add(1);
            if to == State::Stopped {
                inner.event("writer_stopped", &gate);
            }
        }
        Ok(())
    }

    pub(super) fn begin_drain(&self) -> Result<(), TransitionError> {
        if self.inner.is_none() {
            return Ok(());
        }
        self.transition(State::Draining)
    }

    pub(super) fn stopped(&self) -> Result<(), TransitionError> {
        if self.inner.is_none() {
            return Ok(());
        }
        self.transition(State::Stopped)
    }

    /// Called by the deadline owner; this library does not own timers.
    pub(super) fn drain_timeout(&self) -> Result<(), TransitionError> {
        let Some(inner) = &self.inner else {
            return Ok(());
        };
        let mut gate = inner.gate.lock().unwrap();
        if gate.state != State::Draining {
            return Err(TransitionError {
                from: gate.state,
                to: State::Stopped,
            });
        }
        inner.event("writer_drain_timeout", &gate);
        gate.state = State::Stopped;
        gate.generation = gate.generation.wrapping_add(1);
        inner.event("writer_stopped", &gate);
        Ok(())
    }

    pub(super) fn verify_before_commit(&self) -> Result<(), ApiError> {
        if self.inner.is_none()
            || self.verify_then(false, |_, observed| observed.record.planned.is_none()) == Ok(true)
        {
            return Ok(());
        }
        Err(AuthorityError::Unavailable.into())
    }

    pub(super) fn verify_before_ack(&self) -> Result<(), ApiError> {
        self.verify(true).map_err(|()| gateway::ambiguous_write())
    }

    /// Set under the database owner lock. Only the final authority read
    /// matching the verified archive can expose the new frames to readers.
    pub(super) fn archive_pending(&self) {
        let inner = self.inner.as_ref().expect("archive requires authority");
        inner.gate.lock().unwrap().archive_pending = true;
    }

    pub(super) fn confirm_archive(&self, head: &super::authority::HeadRef) -> Result<(), ApiError> {
        if self.verify_then(true, |gate, observed| {
            if observed.record.head.as_ref() != Some(head)
                || gate
                    .admission
                    .as_ref()
                    .is_some_and(|admission| !admission.fully_archived(head.sequence))
            {
                return false;
            }
            gate.archive_pending = false;
            true
        }) == Ok(true)
        {
            Ok(())
        } else {
            Err(gateway::ambiguous_write())
        }
    }

    pub(super) fn archive_failed(&self) -> ApiError {
        let inner = self.inner.as_ref().expect("archive requires authority");
        inner.unavailable(&mut inner.gate.lock().unwrap(), true);
        gateway::ambiguous_write()
    }

    fn verify(&self, after_commit: bool) -> Result<(), ()> {
        if self.inner.is_none() {
            return Ok(());
        }
        self.verify_then(after_commit, |_, _| ())
    }

    /// Verifies ownership and, only when the check is still current (no
    /// failure, fence or drain since it began), applies `apply` in the same
    /// critical section that accepts the check, with the authority record
    /// the check read.
    fn verify_then<T>(
        &self,
        after_commit: bool,
        apply: impl FnOnce(&mut Gate, &Observed) -> T,
    ) -> Result<T, ()> {
        let Some(inner) = &self.inner else {
            return Err(());
        };
        let generation = {
            let mut gate = inner.gate.lock().unwrap();
            if !matches!(gate.state, State::Serving | State::AuthorityUnavailable) || gate.uncertain
            {
                return Err(());
            }
            gate.count += 1;
            gate.generation
        };
        let start = Instant::now();
        let result = inner.store.verify_writer(&inner.claim);
        let elapsed = start.elapsed();
        let mut gate = inner.gate.lock().unwrap();
        if gate.samples.len() == SAMPLE_LIMIT {
            gate.samples.pop_front();
        }
        gate.samples.push_back(elapsed);
        gate.max = gate.max.max(elapsed);
        match result {
            Ok(observed) => {
                if gate.generation == generation
                    && !gate.uncertain
                    && matches!(gate.state, State::Serving | State::AuthorityUnavailable)
                {
                    gate.state = State::Serving;
                    gate.planned = observed.record.planned.is_some();
                    return Ok(apply(&mut gate, &observed));
                }
                if after_commit {
                    inner.unavailable(&mut gate, true);
                }
            }
            Err(AuthorityError::Unavailable) => {
                inner.unavailable(&mut gate, after_commit);
            }
            Err(error) => {
                let (epoch, reason) = match error {
                    AuthorityError::Fenced { observed_epoch } => (
                        Some(observed_epoch),
                        if observed_epoch < inner.claim.epoch {
                            "authority_regressed"
                        } else {
                            "writer_changed"
                        },
                    ),
                    AuthorityError::Missing => (None, "authority_missing"),
                    AuthorityError::Invalid => (None, "authority_invalid"),
                    _ => (None, "authority_lost"),
                };
                inner.fence(&mut gate, epoch, reason);
            }
        }
        Err(())
    }

    /// Percentiles cover the latest bounded sample; max/count cover all checks.
    pub(super) fn measurements(&self) -> Measurements {
        let Some(inner) = &self.inner else {
            return Measurements::default();
        };
        let gate = inner.gate.lock().unwrap();
        let mut samples: Vec<_> = gate.samples.iter().copied().collect();
        samples.sort_unstable();
        let percentile = |percent: usize| {
            samples
                .get((samples.len() * percent).div_ceil(100).saturating_sub(1))
                .copied()
                .unwrap_or_default()
        };
        Measurements {
            count: gate.count,
            p50: percentile(50),
            p95: percentile(95),
            max: gate.max,
        }
    }
}

impl Inner {
    fn unavailable(&self, gate: &mut Gate, after_commit: bool) {
        if matches!(gate.state, State::Serving | State::AuthorityUnavailable) {
            gate.state = State::AuthorityUnavailable;
            gate.generation = gate.generation.wrapping_add(1);
            if after_commit {
                gate.uncertain = true;
                gate.authority_stop = true;
                gate.reason = Some("uncertain_commit");
                self.stop.send_replace(true);
            }
        }
    }

    fn fence(&self, gate: &mut Gate, epoch: Option<u64>, reason: &'static str) {
        if matches!(gate.state, State::Fenced | State::Draining | State::Stopped) {
            return;
        }
        gate.state = State::Fenced;
        gate.authority_stop = true;
        gate.observed_epoch = epoch;
        gate.reason = Some(reason);
        gate.generation = gate.generation.wrapping_add(1);
        self.stop.send_replace(true);
        self.event("writer_fenced", gate);
    }

    /// DD-009 S3 transitions of the data latch and archived position.
    fn archive_event(&self, event: &'static str, admission: &admission::Admission) {
        let mut fields = admission.log_fields();
        fields["event"] = json!(event);
        log_stderr("warn", "writer_fence", fields.to_string());
    }

    /// An S3 event with the reason it happened.
    fn archive_event_because(
        &self,
        event: &'static str,
        admission: &admission::Admission,
        reason: &'static str,
    ) {
        let mut fields = admission.log_fields();
        fields["event"] = json!(event);
        fields["reason"] = json!(reason);
        log_stderr("warn", "writer_fence", fields.to_string());
    }

    fn event(&self, event: &'static str, gate: &Gate) {
        let writer_prefix: String = self
            .claim
            .writer_id
            .chars()
            .filter(char::is_ascii_hexdigit)
            .take(8)
            .collect();
        log_stderr(
            "error",
            "writer_fence",
            json!({
                "event": event,
                "local_epoch": self.claim.epoch,
                "observed_epoch": gate.observed_epoch,
                "writer_prefix": writer_prefix,
                "reason": gate.reason,
            })
            .to_string(),
        );
    }
}

/// DD-009 S3: the engine side of a disposable writer's admission. The
/// database consults it under its owner lock, so the gate mutex is always
/// taken after that lock, never the reverse, and never held across an
/// append, a sync or an authority read.
struct Meter(WriterFence);

impl crate::CommitMeter for Meter {
    /// Reserves the frame only while the writer serves and its archived
    /// position is known with budget left for exactly this frame.
    fn admit(&self, sequence: u64, bytes: u64) -> Result<(), crate::CommitRefusal> {
        let Some(inner) = &self.0.inner else {
            return Err(crate::CommitRefusal::WriterClosed);
        };
        let mut gate = inner.gate.lock().unwrap();
        if gate.state != State::Serving {
            return Err(crate::CommitRefusal::WriterClosed);
        }
        let Some(admission) = gate.admission.as_mut() else {
            return Err(crate::CommitRefusal::ArchivePositionUnknown);
        };
        let known = admission.position_known();
        let reserved = admission.reserve(sequence, bytes);
        if known && !admission.position_known() {
            inner.archive_event("writer_archive_position_unknown", admission);
        }
        // DD-009 decision 22(d), S2d: a request's reserved frame, before its
        // append, with the gate released.
        #[cfg(any(test, feature = "ha-fault-barriers"))]
        if reserved.is_ok() {
            drop(gate);
            super::writer_authority::request_site::reach_entered(
                super::writer_authority::barrier::Barrier::BeforeLocalFlush,
            );
        }
        reserved
    }

    /// An admitted frame may or may not be durable: its reservation stays
    /// and the archived position becomes unknown.
    fn indeterminate(&self) {
        self.0.mark_archive_unknown("append_indeterminate");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::authority::Record;
    use crate::server::cloud_backup::fake::{Fault, Memory, Op};
    use axum::http::StatusCode;

    const KEY: &str = "test/authority.json";

    fn setup() -> (Arc<Memory>, WriterFence) {
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let prepared = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let (claim, _) = store.claim(&prepared, 1).unwrap();
        let fence = WriterFence::new(store, claim);
        fence.transition(State::Recovering).unwrap();
        fence.transition(State::Serving).unwrap();
        (memory, fence)
    }

    fn change(memory: &Memory, update: impl FnOnce(&mut Record)) {
        let mut record: Record = serde_json::from_slice(&memory.raw(KEY).unwrap()).unwrap();
        update(&mut record);
        memory.set_raw(KEY, &serde_json::to_vec(&record).unwrap());
    }

    fn unavailable(memory: &Memory) {
        memory.fault(Op::Get, KEY, Fault::Refuse, 0, 1);
    }

    #[track_caller]
    fn error<T: std::fmt::Debug>(result: Result<T, ApiError>, status: StatusCode, code: &str) {
        let error = result.unwrap_err();
        assert_eq!(error.status, status);
        assert_eq!(error.code, code);
    }

    #[test]
    fn writer_fence_disabled_is_free() {
        let fence = WriterFence::disabled();
        for _ in 0..3 {
            fence.admit_mutation().unwrap();
            fence.verify_before_commit().unwrap();
            fence.verify_before_ack().unwrap();
            fence.begin_drain().unwrap();
            fence.stopped().unwrap();
            assert!(fence.ready());
        }
        assert_eq!(fence.state(), State::Disabled);
        assert_eq!(fence.measurements().count, 0);
        assert_eq!(fence.exit_code(), None);
        assert!(fence.stop_signal().is_none());
    }

    #[test]
    fn writer_fenced_after_local_commit_is_ambiguous() {
        let (memory, fence) = setup();
        fence.verify_before_commit().unwrap();
        let committed = true;
        change(&memory, |record| record.epoch += 1);
        error(
            fence.verify_before_ack(),
            StatusCode::BAD_GATEWAY,
            "write_outcome_unknown",
        );
        assert!(committed);
        assert_eq!(fence.state(), State::Fenced);
    }

    #[test]
    fn writer_fenced_latch_stops_queue_and_readiness() {
        let (memory, fence) = setup();
        let mut stop = fence.stop_signal().unwrap();
        change(&memory, |record| record.epoch += 1);
        assert!(fence.verify_before_ack().is_err());
        assert!(stop.has_changed().unwrap());
        assert!(*stop.borrow_and_update());
        for next in [State::Fenced, State::Draining, State::Stopped] {
            assert_eq!(fence.state(), next);
            error(
                fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
            );
            assert!(!fence.ready());
            assert!(fence.transition(State::Serving).is_err());
            assert!(fence.verify_before_ack().is_err());
            match next {
                State::Fenced => fence.begin_drain().unwrap(),
                State::Draining => fence.stopped().unwrap(),
                _ => {}
            }
        }
    }

    #[test]
    fn writer_fenced_on_different_writer_id() {
        let (memory, fence) = setup();
        change(&memory, |record| record.writer_id = Some("f".repeat(32)));
        assert!(fence.verify_before_commit().is_err());
        assert_eq!(fence.state(), State::Fenced);
    }

    #[test]
    fn writer_fence_regression_or_missing_is_terminal() {
        for mode in 0..3 {
            let (memory, fence) = setup();
            match mode {
                0 => {
                    // A valid older authority, not merely an invalid epoch zero.
                    let mut claim = fence.inner.as_ref().unwrap().claim.clone();
                    claim.epoch = 2;
                    let store = AuthorityStore::new(memory.clone(), "test/".into());
                    let newer = WriterFence::new(store, claim);
                    newer.transition(State::Recovering).unwrap();
                    newer.transition(State::Serving).unwrap();
                    assert!(newer.verify_before_commit().is_err());
                    assert_eq!(newer.state(), State::Fenced);
                    continue;
                }
                1 => memory.remove(KEY),
                _ => memory.set_raw(KEY, b"not json"),
            }
            assert!(fence.verify_before_commit().is_err());
            assert_eq!(fence.state(), State::Fenced);
            assert!(*fence.stop_signal().unwrap().borrow());
        }
    }

    #[test]
    fn writer_fence_transient_unavailable_recovers_without_uncertain_commit() {
        let (memory, fence) = setup();
        unavailable(&memory);
        assert!(fence.verify_before_commit().is_err());
        assert_eq!(fence.state(), State::AuthorityUnavailable);
        assert!(!fence.ready());
        assert!(!*fence.stop_signal().unwrap().borrow());
        fence.verify_before_commit().unwrap();
        assert!(fence.ready());
        assert_eq!(fence.exit_code(), None);
    }

    #[test]
    fn writer_fence_uncertain_commit_cannot_resume() {
        let (memory, fence) = setup();
        fence.verify_before_commit().unwrap();
        unavailable(&memory);
        error(
            fence.verify_before_ack(),
            StatusCode::BAD_GATEWAY,
            "write_outcome_unknown",
        );
        assert_eq!(fence.state(), State::AuthorityUnavailable);
        assert!(*fence.stop_signal().unwrap().borrow());
        assert!(fence.verify_before_commit().is_err());
        assert!(fence.verify_before_ack().is_err());
        assert!(fence.transition(State::Serving).is_err());
        fence.begin_drain().unwrap();
        fence.drain_timeout().unwrap();
        assert_eq!(fence.state(), State::Stopped);
        assert_eq!(fence.exit_code(), Some(1));
    }

    #[test]
    fn writer_fence_precommit_failure_is_503_without_mutation() {
        let (memory, fence) = setup();
        unavailable(&memory);
        let mut mutations = 0;
        let result = fence.verify_before_commit().map(|()| mutations += 1);
        error(
            result,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
        assert_eq!(mutations, 0);
        assert!(fence.admit_mutation().is_err());
    }

    #[test]
    fn writer_fence_exit_code_is_one_when_fenced() {
        let (memory, fence) = setup();
        assert_eq!(fence.exit_code(), None);
        change(&memory, |record| record.epoch += 1);
        assert!(fence.verify_before_ack().is_err());
        assert_eq!(fence.exit_code(), Some(1));
        fence.begin_drain().unwrap();
        fence.stopped().unwrap();
        assert_eq!(fence.exit_code(), Some(1));
    }

    #[test]
    fn writer_fence_counts_gets_and_latency() {
        let (memory, fence) = setup();
        for _ in 0..SAMPLE_LIMIT + 5 {
            fence.verify_before_commit().unwrap();
        }
        unavailable(&memory);
        assert!(fence.verify_before_commit().is_err());
        fence.verify_before_ack().unwrap();
        let measurements = fence.measurements();
        assert_eq!(measurements.count, (SAMPLE_LIMIT + 7) as u64);
        assert!(measurements.p50 <= measurements.p95);
        assert!(measurements.p95 <= measurements.max);
        let inner = fence.inner.as_ref().unwrap().gate.lock().unwrap();
        assert_eq!(inner.samples.len(), SAMPLE_LIMIT);
    }

    #[test]
    fn writer_fence_refuses_illegal_transitions() {
        let (_, fence) = setup();
        for state in [
            State::Disabled,
            State::Starting,
            State::Claiming,
            State::Recovering,
            State::Serving,
            State::Draining,
            State::Stopped,
        ] {
            assert!(fence.transition(state).is_err());
            assert_eq!(fence.state(), State::Serving);
        }
    }

    #[test]
    fn writer_fence_recovery_transition_requires_fresh_authority() {
        let (memory, fence) = setup();
        unavailable(&memory);
        assert!(fence.verify_before_commit().is_err());
        unavailable(&memory);
        assert!(fence.transition(State::Serving).is_err());
        assert_eq!(fence.state(), State::AuthorityUnavailable);
        fence.transition(State::Serving).unwrap();
        assert!(fence.ready());
        assert_eq!(fence.measurements().count, 3);
    }

    #[test]
    fn writer_fence_older_success_cannot_clear_concurrent_outage() {
        let (memory, fence) = setup();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let paused = barrier.clone();
        memory.hook(Op::Get, KEY, move || {
            paused.wait();
            paused.wait();
        });
        let worker = fence.clone();
        let thread = std::thread::spawn(move || worker.verify_before_commit());
        barrier.wait();
        unavailable(&memory);
        assert!(fence.verify_before_commit().is_err());
        barrier.wait();
        assert!(thread.join().unwrap().is_err());
        assert_eq!(fence.state(), State::AuthorityUnavailable);
        assert!(!fence.ready());
        fence.verify_before_commit().unwrap();
        assert!(fence.ready());
    }

    #[test]
    fn writer_fence_paused_verification_cannot_resurrect_latched_fence() {
        let (memory, fence) = setup();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let paused = barrier.clone();
        memory.hook(Op::Get, KEY, move || {
            paused.wait();
            paused.wait();
        });
        let worker = fence.clone();
        let thread = std::thread::spawn(move || worker.verify_before_ack());
        barrier.wait();
        change(&memory, |record| record.epoch += 1);
        assert!(fence.verify_before_commit().is_err());
        // Even a later restored matching record cannot undo the local latch.
        change(&memory, |record| record.epoch -= 1);
        barrier.wait();
        assert!(thread.join().unwrap().is_err());
        assert_eq!(fence.state(), State::Fenced);
        assert!(!fence.ready());
    }

    // ------------------------------------------------ DD-009 S3 data latch

    use super::admission::tests::{attempt_identity, claim_linkage, disposable_fence, receipt};
    use super::admission::{Budget, CutToken, SnapshotReceipt};

    const BUDGET: Budget = Budget {
        commits: 2,
        bytes: 1 << 20,
    };

    struct Disposable {
        memory: Arc<Memory>,
        store: AuthorityStore,
        claim: Claim,
        fence: WriterFence,
    }

    fn disposable_with(budget: Budget, nonce: u8) -> Disposable {
        let memory = Arc::new(Memory::default());
        let (store, claim, fence) = disposable_fence(&memory, budget, nonce);
        Disposable {
            memory,
            store,
            claim,
            fence,
        }
    }

    fn disposable() -> Disposable {
        disposable_with(BUDGET, 9)
    }

    fn baseline(d: &Disposable, cut: &CutToken, set: u64) -> SnapshotReceipt {
        receipt(&d.store, &d.claim, cut.sequence(), set)
    }

    /// DD-009 S3 (b), design 4.1: a successful claim authorizes archive work
    /// but serves no data, and a successful ownership recheck never opens
    /// the latch. A plain fence is unchanged.
    #[test]
    fn disposable_claim_authorizes_archive_but_not_data() {
        let d = disposable();
        for _ in 0..2 {
            d.fence.archive_authorized().unwrap();
            error(
                d.fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
            error(
                d.fence.admit_read(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
            assert!(!d.fence.ready());
            d.fence.verify_before_commit().unwrap();
            assert_eq!(d.fence.state(), State::Serving);
        }
        assert!(d.fence.is_disposable());
        assert_eq!(d.fence.budget(), Some(BUDGET));
        // Never an attempt identity that does not name the fence's claim.
        let mut later = d.claim.clone();
        later.epoch += 1;
        let store = AuthorityStore::new(d.memory.clone(), "test/".into());
        let identity = attempt_identity(&later, 9);
        assert!(
            WriterFence::disposable(store, d.claim.clone(), identity, claim_linkage(), BUDGET)
                .is_err()
        );
        let (_, legacy) = setup();
        assert!(!legacy.is_disposable());
        assert_eq!(legacy.budget(), None);
        legacy.archive_authorized().unwrap();
        legacy.admit_mutation().unwrap();
        legacy.admit_read().unwrap();
        assert!(legacy.ready());
    }

    /// DD-009 S3 (b): this attempt's confirmed baseline opens data. An
    /// unknown position then refuses new writes but neither reads nor the
    /// acknowledgement guard (`ready`); a recheck does not clear it, and
    /// only a cut taken after the unknown mark can. Either cap at zero
    /// admits no unarchived frame.
    #[test]
    fn disposable_baseline_opens_data_and_unknown_position_refuses_writes() {
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        assert_eq!(cut.sequence(), 4);
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 1))
            .unwrap();
        d.fence.admit_mutation().unwrap();
        d.fence.admit_read().unwrap();
        assert!(d.fence.ready());
        let stale = d.fence.cut_snapshot(4).unwrap();
        d.fence.mark_archive_unknown("head_unresolved");
        for _ in 0..2 {
            error(
                d.fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_position_unknown",
            );
            d.fence.admit_read().unwrap();
            assert!(d.fence.ready());
            d.fence.verify_before_commit().unwrap();
        }
        let late = baseline(&d, &stale, 2);
        error(
            d.fence.confirm_snapshot(&stale, &late),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        error(
            d.fence.admit_mutation(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        // A database that committed outside the ledger cannot be cut.
        error(
            d.fence.cut_snapshot(5),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        let fresh = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&fresh, &baseline(&d, &fresh, 3))
            .unwrap();
        d.fence.admit_mutation().unwrap();
        assert!(d.fence.begin_ledger(4).is_err());
        for (budget, admitted) in [
            (
                Budget {
                    commits: 0,
                    bytes: 0,
                },
                false,
            ),
            (
                Budget {
                    commits: 0,
                    bytes: 9,
                },
                false,
            ),
            (
                Budget {
                    commits: 9,
                    bytes: 0,
                },
                false,
            ),
            (
                Budget {
                    commits: 1,
                    bytes: 1,
                },
                true,
            ),
        ] {
            let d = disposable_with(budget, 9);
            d.fence.begin_ledger(4).unwrap();
            let cut = d.fence.cut_snapshot(4).unwrap();
            d.fence
                .confirm_snapshot(&cut, &baseline(&d, &cut, 1))
                .unwrap();
            if admitted {
                d.fence.admit_mutation().unwrap();
            } else {
                error(
                    d.fence.admit_mutation(),
                    StatusCode::SERVICE_UNAVAILABLE,
                    "writer_unarchived_budget_exceeded",
                );
            }
            assert!(d.fence.ready(), "{budget:?}");
        }
    }

    /// DD-009 S3 (b): only this attempt's exact baseline head for this cut
    /// opens the latch. Any other receipt, or a cut another attempt minted,
    /// is refused and leaves the latch closed.
    #[test]
    fn disposable_latch_opens_only_for_this_attempts_exact_receipt() {
        type Change = fn(&mut SnapshotReceipt);
        let changes: [(&str, Change); 11] = [
            ("record epoch", |r| r.observed.record.epoch += 1),
            ("record writer", |r| {
                r.observed.record.writer_id = Some("f".repeat(32));
            }),
            ("installation", |r| {
                r.observed.record.installation_id = "other".into();
            }),
            ("scope", |r| r.observed.record.scope_id = "other".into()),
            ("lineage", |r| {
                r.observed.record.lineage = "fedcba9876543210".into();
            }),
            ("head epoch", |r| {
                r.observed.record.head.as_mut().unwrap().epoch += 1;
            }),
            ("checkpoint head", |r| {
                r.observed.record.head.as_mut().unwrap().index_sha256 = Some("b".repeat(64));
            }),
            ("set", |r| r.set_id = "other".into()),
            ("database object", |r| r.database_sha256 = "c".repeat(64)),
            ("head sequence", |r| {
                r.observed.record.head.as_mut().unwrap().sequence += 1;
            }),
            ("no head", |r| r.observed.record.head = None),
        ];
        // Cuts minted by other attempts, differing only in the nonce, the
        // writer or E, never confirm this attempt's receipt. Every attempt
        // here is fresh (no unknown mark yet), so only the identity check
        // can refuse them, not the stale-cut check.
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let foreign: Vec<CutToken> = [
            (d.claim.epoch, d.claim.writer_id.clone(), 8),
            (d.claim.epoch, "f".repeat(32), 9),
            (d.claim.epoch + 1, d.claim.writer_id.clone(), 9),
        ]
        .into_iter()
        .map(|(epoch, writer_id, nonce)| {
            let claim = Claim {
                writer_id,
                epoch,
                revision: d.claim.revision.clone(),
            };
            let identity = attempt_identity(&claim, nonce);
            let store = AuthorityStore::new(d.memory.clone(), "test/".into());
            let fence =
                WriterFence::disposable(store, claim, identity, claim_linkage(), BUDGET).unwrap();
            fence.transition(State::Recovering).unwrap();
            fence.transition(State::Serving).unwrap();
            fence.begin_ledger(4).unwrap();
            fence.cut_snapshot(4).unwrap()
        })
        .collect();
        let cut = d.fence.cut_snapshot(4).unwrap();
        let ours = baseline(&d, &cut, 20);
        for (index, other) in foreign.iter().enumerate() {
            let confirmed = d.fence.confirm_snapshot(other, &ours);
            assert!(!d.fence.ready(), "{index}");
            assert!(confirmed.is_err(), "{index}");
        }
        d.fence.confirm_snapshot(&cut, &ours).unwrap();
        assert!(d.fence.ready());
        d.fence.admit_mutation().unwrap();
        // Altered receipts for this attempt's own cuts.
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        for (set, (why, change)) in (1..).zip(changes) {
            let cut = d.fence.cut_snapshot(4).unwrap();
            let mut receipt = baseline(&d, &cut, set);
            change(&mut receipt);
            let confirmed = d.fence.confirm_snapshot(&cut, &receipt);
            error(
                d.fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
            assert!(!d.fence.ready(), "{why}");
            assert!(confirmed.is_err(), "{why}");
        }
        let cut = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 22))
            .unwrap();
        assert!(d.fence.ready());
    }

    /// DD-009 S3 (b), design 4.2: a fence, drain or uncertain commit closes
    /// the latch for good. Neither a successful recheck nor a late receipt,
    /// even one whose ownership check began before the fence, reopens it.
    #[test]
    fn disposable_recheck_or_late_receipt_never_reopens_terminal_gate() {
        for terminal in ["fenced", "uncertain", "draining", "paused"] {
            let d = disposable();
            d.fence.begin_ledger(4).unwrap();
            let cut = d.fence.cut_snapshot(4).unwrap();
            let receipt = baseline(&d, &cut, 1);
            let confirmed = match terminal {
                "fenced" => {
                    change(&d.memory, |record| record.epoch += 1);
                    assert!(d.fence.verify_before_commit().is_err());
                    change(&d.memory, |record| record.epoch -= 1);
                    d.fence.confirm_snapshot(&cut, &receipt)
                }
                "uncertain" => {
                    unavailable(&d.memory);
                    assert!(d.fence.verify_before_ack().is_err());
                    d.fence.confirm_snapshot(&cut, &receipt)
                }
                "draining" => {
                    d.fence.transition(State::Fenced).unwrap();
                    d.fence.begin_drain().unwrap();
                    d.fence.confirm_snapshot(&cut, &receipt)
                }
                _ => {
                    let (arrived, arrival) = std::sync::mpsc::channel();
                    let (resume, resumed) = std::sync::mpsc::channel::<()>();
                    d.memory.hook(Op::Get, KEY, move || {
                        arrived.send(()).unwrap();
                        resumed.recv().unwrap();
                    });
                    let worker = d.fence.clone();
                    let (late_cut, late) = (cut.clone(), receipt.clone());
                    let thread =
                        std::thread::spawn(move || worker.confirm_snapshot(&late_cut, &late));
                    arrival
                        .recv_timeout(Duration::from_secs(30))
                        .expect("a confirmation checks ownership");
                    change(&d.memory, |record| record.epoch += 1);
                    assert!(d.fence.verify_before_commit().is_err());
                    change(&d.memory, |record| record.epoch -= 1);
                    resume.send(()).unwrap();
                    thread.join().unwrap()
                }
            };
            assert!(!d.fence.ready(), "{terminal}");
            assert!(d.fence.admit_mutation().is_err(), "{terminal}");
            assert!(d.fence.verify_before_commit().is_err(), "{terminal}");
            // CR-S4-1b: a gate that stopped serving before the confirmation
            // began publishes no first-head receipt. A late receipt whose
            // confirmation began before the fence may have published one;
            // its latch stays closed all the same.
            if terminal != "paused" {
                let name = first_head::first_head_name("test/", d.claim.epoch);
                assert_eq!(d.memory.raw(&name), None, "{terminal}");
            }
            let again = d.fence.confirm_snapshot(&cut, &receipt);
            assert!(!d.fence.ready(), "{terminal}");
            assert!(
                confirmed.is_err(),
                "{terminal}: the late receipt was refused"
            );
            assert!(again.is_err(), "{terminal}: a later receipt was refused");
        }
    }

    /// DD-009 S3 (b), coordinator decision 9 condition 3: ownership is
    /// rechecked while the latch waits for the first head, because the
    /// fence already serves ownership. A transfer to E+1 before that head
    /// fences the writer through the real recheck loop, and the latch never
    /// opens, not even for the head this attempt published before the
    /// transfer.
    #[tokio::test]
    async fn disposable_recheck_fences_a_transfer_before_the_first_head() {
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        let receipt = baseline(&d, &cut, 1);
        let (_stop, stopped) = watch::channel(false);
        let recheck = tokio::spawn(super::super::writer_authority::recheck_for_measurement(
            d.fence.clone(),
            Duration::from_millis(5),
            stopped,
        ));
        tokio::time::timeout(Duration::from_secs(30), async {
            while d.fence.measurements().count < 2 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("ownership is rechecked while the latch is closed");
        assert!(!d.fence.ready());
        let current = d.store.read().unwrap();
        d.store
            .prepare_transfer(&current, current.record.epoch, &current.record.revision)
            .unwrap();
        tokio::time::timeout(Duration::from_secs(30), recheck)
            .await
            .expect("the recheck fences the writer and stops")
            .unwrap()
            .unwrap();
        assert_eq!(d.fence.state(), State::Fenced);
        let late = d.fence.confirm_snapshot(&cut, &receipt);
        assert!(!d.fence.ready());
        error(
            d.fence.admit_mutation(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
        error(
            d.fence.admit_read(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
        error(
            late,
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
    }

    /// DD-009 S3 (b2), coordinator decision 12a: a disposable writer admits
    /// exactly `POST /v1/admin/cloud-backup/run` on ownership alone (state
    /// Serving, as `admit_mutation` admits any write of a plain writer):
    /// before its first baseline, with an unknown position and with its
    /// budget exhausted. Admitting it confirms nothing. Another method, a
    /// route it prefixes and the archive control routes beside it still
    /// need the latch and the budget, and no state but Serving admits it.
    #[test]
    fn disposable_archive_trigger_needs_ownership_only() {
        use axum::http::Method;
        const RUN: &str = "/v1/admin/cloud-backup/run";
        const SET: &str = "/v1/admin/cloud-backup/sets/{id}";
        let trigger = |fence: &WriterFence| fence.admit(&Method::POST, RUN, RUN);
        let others: Vec<(Method, String)> = vec![
            (Method::PUT, RUN.into()),
            (Method::DELETE, RUN.into()),
            (Method::PATCH, RUN.into()),
            (Method::POST, format!("{RUN}/now")),
            (Method::POST, format!("{RUN}s")),
            (Method::POST, "/v1/admin/cloud-backup/collect".into()),
            (Method::PUT, "/v1/admin/cloud-backup".into()),
            (Method::POST, format!("{SET}/drill")),
            (Method::POST, format!("{SET}/restore")),
            (Method::POST, format!("{SET}/pins")),
            (Method::DELETE, format!("{SET}/pins/{{pin}}")),
            (Method::POST, "/v1/admin/restores".into()),
            (Method::PUT, "/v1/vectors/{id}".into()),
        ];
        let refused = |fence: &WriterFence, code: &str| {
            for (method, route) in &others {
                let error = fence.admit(method, route, route).unwrap_err();
                assert_eq!(
                    (error.status, error.code),
                    (StatusCode::SERVICE_UNAVAILABLE, code),
                    "{method} {route}"
                );
            }
        };
        let d = disposable_with(
            Budget {
                commits: 0,
                bytes: 0,
            },
            9,
        );
        for _ in 0..2 {
            trigger(&d.fence).unwrap();
            refused(&d.fence, "writer_archive_not_ready");
            error(
                d.fence.admit(&Method::GET, RUN, RUN),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
            assert!(!d.fence.ready());
        }
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 1))
            .unwrap();
        trigger(&d.fence).unwrap();
        refused(&d.fence, "writer_unarchived_budget_exceeded");
        d.fence.mark_archive_unknown("head_unresolved");
        trigger(&d.fence).unwrap();
        refused(&d.fence, "writer_archive_position_unknown");
        // Ownership, not the latch: an outage refuses it until a fresh check
        // succeeds, and a fence, its drain and the stop refuse it for good.
        unavailable(&d.memory);
        assert!(d.fence.verify_before_commit().is_err());
        assert_eq!(d.fence.state(), State::AuthorityUnavailable);
        error(
            trigger(&d.fence),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
        d.fence.verify_before_commit().unwrap();
        trigger(&d.fence).unwrap();
        change(&d.memory, |record| record.epoch += 1);
        assert!(d.fence.verify_before_commit().is_err());
        for next in [None, Some(State::Draining), Some(State::Stopped)] {
            if let Some(next) = next {
                d.fence.transition(next).unwrap();
            }
            error(
                trigger(&d.fence),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
            );
        }
        // Nor before the claim serves.
        let memory = Arc::new(Memory::default());
        let store = AuthorityStore::new(memory.clone(), "test/".into());
        let prepared = store
            .create("installation", "scope", "0123456789abcdef")
            .unwrap();
        let (claim, _) = store.claim(&prepared, 1).unwrap();
        let identity = attempt_identity(&claim, 9);
        let starting =
            WriterFence::disposable(store, claim, identity, claim_linkage(), BUDGET).unwrap();
        for next in [None, Some(State::Recovering)] {
            if let Some(next) = next {
                starting.transition(next).unwrap();
            }
            error(
                trigger(&starting),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
            );
        }
        // A plain writer admits it exactly as every other write.
        let (memory, legacy) = setup();
        trigger(&legacy).unwrap();
        for (method, route) in &others {
            legacy.admit(method, route, route).unwrap();
        }
        change(&memory, |record| record.epoch += 1);
        assert!(legacy.verify_before_commit().is_err());
        error(
            trigger(&legacy),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
    }

    /// DD-009 S3 (c), coordinator decision 12c: a disposable writer admits
    /// `GET /v1/admin/cloud-backup`, the archive status view (policy, run
    /// status and last error; no tenant data), before its first baseline,
    /// with an unknown position and with its budget exhausted, so an
    /// operator sees why archiving is stuck. It skips the data latch and the
    /// budget only: the read path's state refusals stay, and HEAD, a route
    /// it prefixes, the set listing, restores and data still need the
    /// latch. A plain writer reads it as any other route.
    #[test]
    fn disposable_archive_status_view_needs_no_baseline() {
        use axum::http::Method;
        const STATUS: &str = "/v1/admin/cloud-backup";
        let view = |fence: &WriterFence| fence.admit(&Method::GET, STATUS, STATUS);
        let reads: Vec<(Method, String)> = vec![
            (Method::HEAD, STATUS.into()),
            (Method::GET, format!("{STATUS}/sets")),
            (Method::GET, format!("{STATUS}s")),
            (Method::GET, "/v1/vectors/{id}".into()),
            (Method::GET, "/v1/database".into()),
        ];
        let writes: Vec<(Method, String)> = vec![
            (Method::PUT, STATUS.into()),
            (Method::POST, format!("{STATUS}/sets/{{id}}/restore")),
            (Method::POST, "/v1/admin/restores".into()),
        ];
        let refused = |fence: &WriterFence, routes: &[(Method, String)], code: &str| {
            for (method, route) in routes {
                let error = fence.admit(method, route, route).unwrap_err();
                assert_eq!(
                    (error.status, error.code),
                    (StatusCode::SERVICE_UNAVAILABLE, code),
                    "{method} {route}"
                );
            }
        };
        let d = disposable_with(
            Budget {
                commits: 0,
                bytes: 0,
            },
            9,
        );
        for _ in 0..2 {
            view(&d.fence).unwrap();
            refused(&d.fence, &reads, "writer_archive_not_ready");
            refused(&d.fence, &writes, "writer_archive_not_ready");
            assert!(!d.fence.ready());
        }
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 1))
            .unwrap();
        view(&d.fence).unwrap();
        for (method, route) in &reads {
            d.fence.admit(method, route, route).unwrap();
        }
        refused(&d.fence, &writes, "writer_unarchived_budget_exceeded");
        d.fence.mark_archive_unknown("head_unresolved");
        view(&d.fence).unwrap();
        refused(&d.fence, &writes, "writer_archive_position_unknown");
        // An outage refuses no read; a fence, its drain and the stop refuse
        // the view as every read.
        unavailable(&d.memory);
        assert!(d.fence.verify_before_commit().is_err());
        assert_eq!(d.fence.state(), State::AuthorityUnavailable);
        view(&d.fence).unwrap();
        d.fence.verify_before_commit().unwrap();
        change(&d.memory, |record| record.epoch += 1);
        assert!(d.fence.verify_before_commit().is_err());
        for next in [None, Some(State::Draining), Some(State::Stopped)] {
            if let Some(next) = next {
                d.fence.transition(next).unwrap();
            }
            error(
                view(&d.fence),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_authority_unavailable",
            );
        }
        let (memory, legacy) = setup();
        view(&legacy).unwrap();
        for (method, route) in reads.iter().chain(&writes) {
            legacy.admit(method, route, route).unwrap();
        }
        change(&memory, |record| record.epoch += 1);
        assert!(legacy.verify_before_commit().is_err());
        error(
            view(&legacy),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_authority_unavailable",
        );
    }

    /// DD-009 S3 (c), fail closed: the meter reserves only the frame right
    /// after its ledger. A replayed or skipped sequence (a frame committed
    /// outside the meter) and a byte total beyond `u64` make the position
    /// unknown and are refused, as is every later frame until a cut taken
    /// after the mark is confirmed.
    #[test]
    fn disposable_meter_refuses_a_frame_the_ledger_did_not_expect() {
        use crate::{CommitMeter, CommitRefusal};
        let d = disposable_with(
            Budget {
                commits: 10,
                bytes: u64::MAX,
            },
            9,
        );
        let meter = Meter(d.fence.clone());
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 1))
            .unwrap();
        for (set, sequence) in [(2, 4), (3, 6), (4, u64::MAX)] {
            let unknown = Err(CommitRefusal::ArchivePositionUnknown);
            assert_eq!(meter.admit(sequence, 1), unknown, "{sequence}");
            error(
                d.fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_position_unknown",
            );
            assert_eq!(meter.admit(5, 1), unknown, "{sequence}");
            let cut = d.fence.cut_snapshot(4).unwrap();
            d.fence
                .confirm_snapshot(&cut, &baseline(&d, &cut, set))
                .unwrap();
        }
        meter.admit(5, u64::MAX).unwrap();
        assert_eq!(
            meter.admit(6, 1),
            Err(CommitRefusal::ArchivePositionUnknown)
        );
        error(
            d.fence.admit_mutation(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        assert_eq!(d.fence.cut_snapshot(5).unwrap().bytes(), u64::MAX);
    }

    /// DD-009 S3 (d), design 3.3: a checkpoint cut must continue exactly
    /// the archived position, cover the whole unarchived tail and carry
    /// exactly the frame bytes the meter reserved since; anything else
    /// makes the position unknown. Its receipt advances the position to
    /// exactly the cut, and only while the authority head is that
    /// checkpoint; any other receipt is refused and makes the position
    /// unknown. A snapshot cut, or one older than an unknown mark,
    /// confirms no checkpoint.
    #[test]
    fn disposable_checkpoint_advances_only_to_its_exact_cut() {
        use super::super::authority::HeadRef;
        use super::super::cloud_backup::{archive::Checkpoint, new_set_id};
        use super::admission::CheckpointReceipt;
        use crate::{CommitMeter, CommitRefusal, LogSegment};
        // A confirmed baseline at 4, then frames 5 and 6 of 100 and 50 bytes.
        let fresh = || {
            let d = disposable_with(
                Budget {
                    commits: 3,
                    bytes: u64::MAX,
                },
                9,
            );
            let meter = Meter(d.fence.clone());
            d.fence.begin_ledger(4).unwrap();
            let cut = d.fence.cut_snapshot(4).unwrap();
            let receipt = baseline(&d, &cut, 1);
            d.fence.confirm_snapshot(&cut, &receipt).unwrap();
            meter.admit(5, 100).unwrap();
            meter.admit(6, 50).unwrap();
            (d, meter, receipt.set_id)
        };
        let segment = |base: u64, last: u64, head: u64, frames: usize| LogSegment {
            lineage: 1,
            header: Vec::new(),
            base_sequence: base,
            last_sequence: last,
            head_sequence: head,
            frames: vec![0; frames],
        };
        let unknown = |d: &Disposable| {
            error(
                d.fence.admit_mutation(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_position_unknown",
            );
        };
        for (why, database, cut) in [
            ("archive_diverged", 6, segment(5, 6, 6, 50)),
            ("ledger_diverged", 6, segment(4, 6, 6, 149)),
            ("ledger_diverged", 6, segment(4, 6, 6, 151)),
            ("segment_truncated", 6, segment(4, 5, 6, 100)),
            ("ledger_diverged", 7, segment(4, 7, 7, 150)),
        ] {
            let (d, _, _) = fresh();
            let refused = d.fence.cut_checkpoint(database, &cut);
            assert!(refused.is_err(), "{why}");
            unknown(&d);
            let reason = d
                .fence
                .with_admission(|_, admission| admission.log_fields()["unknown_reason"].clone());
            assert_eq!(reason, Some(json!(why)));
        }
        let checkpoint = |sequence: u64, base: u64| Checkpoint {
            sequence,
            base_sequence: base,
            segment_sha256: "d".repeat(64),
            segment_bytes: 1,
            bundle_sha256: "e".repeat(64),
            bundle_bytes: 1,
            chain_sha256: "f".repeat(64),
            captured_unix_ms: 1,
        };
        // What the checkpoint's head CAS leaves at the authority.
        let advance = |d: &Disposable, set_id: &str, change: &dyn Fn(&mut HeadRef)| {
            let mut head = HeadRef {
                epoch: d.claim.epoch,
                set_id: set_id.into(),
                manifest_sha256: "a".repeat(64),
                index_sha256: Some("b".repeat(64)),
                sequence: 6,
                chain_sha256: "f".repeat(64),
            };
            change(&mut head);
            let current = d.store.read().unwrap();
            d.store.advance_head(&d.claim, &current, head).unwrap();
        };
        type Change = fn(&mut CheckpointReceipt);
        let receipts: [(&str, Change); 4] = [
            ("receipt set", |r| {
                r.set_id = new_set_id(1_700_000_000_999).unwrap()
            }),
            ("receipt chain", |r| {
                r.checkpoint.chain_sha256 = "0".repeat(64)
            }),
            ("receipt sequence", |r| r.checkpoint.sequence = 5),
            ("receipt base", |r| r.checkpoint.base_sequence = 5),
        ];
        type HeadChange = fn(&mut HeadRef);
        let heads: [(&str, HeadChange); 4] = [
            ("head set", |h| {
                h.set_id = new_set_id(1_700_000_000_999).unwrap()
            }),
            ("head chain", |h| h.chain_sha256 = "0".repeat(64)),
            ("head sequence", |h| h.sequence = 7),
            ("snapshot head", |h| h.index_sha256 = None),
        ];
        let cases =
            receipts
                .into_iter()
                .map(|(why, change)| (why, change, (|_: &mut HeadRef| {}) as HeadChange))
                .chain(heads.into_iter().map(|(why, change)| {
                    (why, (|_: &mut CheckpointReceipt| {}) as Change, change)
                }));
        for (why, receipt_change, head_change) in cases {
            let (d, _, set_id) = fresh();
            let cut = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
            let mut receipt = CheckpointReceipt {
                set_id: set_id.clone(),
                checkpoint: checkpoint(6, 4),
            };
            receipt_change(&mut receipt);
            advance(&d, &set_id, &head_change);
            assert!(d.fence.confirm_checkpoint(&cut, &receipt).is_err(), "{why}");
            unknown(&d);
        }
        // The authority record must still be this attempt's.
        type RecordChange = fn(&mut Record);
        let records: [(&str, RecordChange); 3] = [
            ("installation", |r| r.installation_id = "other".into()),
            ("scope", |r| r.scope_id = "other".into()),
            ("lineage", |r| r.lineage = "fedcba9876543210".into()),
        ];
        for (why, change_record) in records {
            let (d, _, set_id) = fresh();
            let cut = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
            advance(&d, &set_id, &|_: &mut HeadRef| {});
            change(&d.memory, change_record);
            let receipt = CheckpointReceipt {
                set_id,
                checkpoint: checkpoint(6, 4),
            };
            assert!(d.fence.confirm_checkpoint(&cut, &receipt).is_err(), "{why}");
            unknown(&d);
        }
        // A cut whose base the position has left since (a newer baseline)
        // confirms nothing, and the new position stays known.
        let (d, _, set_id) = fresh();
        let cut = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
        let snapshot = d.fence.cut_snapshot(6).unwrap();
        d.fence
            .confirm_snapshot(&snapshot, &baseline(&d, &snapshot, 2))
            .unwrap();
        let receipt = CheckpointReceipt {
            set_id,
            checkpoint: checkpoint(6, 4),
        };
        assert!(d.fence.confirm_checkpoint(&cut, &receipt).is_err());
        d.fence.admit_mutation().unwrap();
        // A snapshot cut is not a checkpoint cut, and a cut older than an
        // unknown mark stays stale after a new baseline.
        let (d, _, set_id) = fresh();
        let receipt = CheckpointReceipt {
            set_id: set_id.clone(),
            checkpoint: checkpoint(6, 4),
        };
        advance(&d, &set_id, &|_: &mut HeadRef| {});
        let snapshot = d.fence.cut_snapshot(6).unwrap();
        assert!(d.fence.confirm_checkpoint(&snapshot, &receipt).is_err());
        let stale = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
        d.fence.mark_archive_unknown("test_unknown");
        assert!(d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).is_err());
        let cut = d.fence.cut_snapshot(6).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 2))
            .unwrap();
        assert!(d.fence.confirm_checkpoint(&stale, &receipt).is_err());
        d.fence.admit_mutation().unwrap();
        // A checkpoint cut another attempt minted for the same tail, under
        // the same claim, never confirms this attempt's checkpoint; only the
        // identity check can refuse it, and the position stays known. One
        // claim never has two attempts, so they cannot both publish a first
        // head (CR-S4-1b): the artificial second attempt publishes its own
        // under a cleared name, and this attempt's receipt is put back.
        let (d, _, set_id) = fresh();
        let name = first_head::first_head_name("test/", d.claim.epoch);
        let ours = d
            .memory
            .raw(&name)
            .expect("the first head published its receipt");
        d.memory.remove(&name);
        let other = {
            let fence = WriterFence::disposable(
                AuthorityStore::new(d.memory.clone(), "test/".into()),
                d.claim.clone(),
                attempt_identity(&d.claim, 8),
                claim_linkage(),
                Budget {
                    commits: 3,
                    bytes: u64::MAX,
                },
            )
            .unwrap();
            fence.transition(State::Recovering).unwrap();
            fence.transition(State::Serving).unwrap();
            fence.begin_ledger(4).unwrap();
            let cut = fence.cut_snapshot(4).unwrap();
            fence
                .confirm_snapshot(&cut, &baseline(&d, &cut, 30))
                .unwrap();
            let meter = Meter(fence.clone());
            meter.admit(5, 100).unwrap();
            meter.admit(6, 50).unwrap();
            fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap()
        };
        d.memory.set_raw(&name, &ours);
        advance(&d, &set_id, &|_: &mut HeadRef| {});
        let receipt = CheckpointReceipt {
            set_id,
            checkpoint: checkpoint(6, 4),
        };
        assert!(d.fence.confirm_checkpoint(&other, &receipt).is_err());
        d.fence.admit_mutation().unwrap();
        let cut = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
        d.fence.confirm_checkpoint(&cut, &receipt).unwrap();
        // The exact receipt moves the position to the cut, never further: a
        // frame reserved after the cut stays charged.
        let (d, meter, set_id) = fresh();
        let cut = d.fence.cut_checkpoint(6, &segment(4, 6, 6, 150)).unwrap();
        assert_eq!((cut.sequence(), cut.bytes()), (6, 150));
        meter.admit(7, 10).unwrap();
        advance(&d, &set_id, &|_: &mut HeadRef| {});
        d.fence
            .confirm_checkpoint(
                &cut,
                &CheckpointReceipt {
                    set_id,
                    checkpoint: checkpoint(6, 4),
                },
            )
            .unwrap();
        meter.admit(8, 1).unwrap();
        meter.admit(9, 1).unwrap();
        assert_eq!(
            meter.admit(10, 1),
            Err(CommitRefusal::UnarchivedBudgetExceeded)
        );
    }

    // ------------------------------------------ DD-009 CR-S4-1b first head

    /// The first-head receipt CR-S4-1b expects from attempt `[nonce; 16]`
    /// of `d`'s claim for its first accepted baseline `receipt`.
    fn first_head_of(
        d: &Disposable,
        nonce: u8,
        receipt: &SnapshotReceipt,
    ) -> first_head::FirstHead {
        let linkage = claim_linkage();
        first_head::FirstHead {
            schema: first_head::SCHEMA.into(),
            epoch: d.claim.epoch,
            writer_id: d.claim.writer_id.clone(),
            attempt_nonce: format!("{nonce:02x}").repeat(16),
            claim_receipt_sha256: linkage.claim_receipt_sha256,
            head: receipt.observed.record.head.clone().unwrap(),
            head_revision: receipt.observed.record.revision.clone(),
            head_etag: receipt.observed.etag.clone(),
            memory_binding_generation: linkage.memory_binding_generation,
        }
    }

    #[track_caller]
    fn refused_because<T: std::fmt::Debug>(result: Result<T, ApiError>, reason: &str) {
        let error = result.unwrap_err();
        assert_eq!(
            (error.status, error.code),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_position_unknown"
            )
        );
        assert!(error.message.contains(reason), "{}", error.message);
    }

    /// DD-009 CR-S4-1b (I-5, I-6): the first baseline writes this attempt's
    /// first-head receipt, create-only and read back exactly, while the
    /// latch is still closed, and only then opens it. The receipt is exactly
    /// the claim's facts and the head CAS's observation. The opening then
    /// writes this attempt's admission record beside it
    /// (`writer_admission.rs`). A later baseline writes neither again.
    #[test]
    fn disposable_first_head_is_published_before_the_latch_opens() {
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let name = first_head::first_head_name("test/", d.claim.epoch);
        let cut = d.fence.cut_snapshot(4).unwrap();
        let first = baseline(&d, &cut, 1);
        let seen = Arc::new(Mutex::new(None));
        {
            let (fence, seen) = (d.fence.clone(), seen.clone());
            d.memory.hook(Op::Put, "first-head.json", move || {
                let read = fence.admit_read().map_err(|error| error.code);
                *seen.lock().unwrap() = Some((fence.ready(), read));
            });
        }
        d.fence.confirm_snapshot(&cut, &first).unwrap();
        assert_eq!(
            seen.lock().unwrap().take(),
            Some((false, Err("writer_archive_not_ready"))),
            "the receipt is written while the latch is closed"
        );
        assert!(d.fence.ready());
        d.fence.admit_read().unwrap();
        let bytes = d
            .memory
            .raw(&name)
            .expect("the first head wrote its receipt");
        let expected = first_head_of(&d, 9, &first);
        assert_eq!(first_head::decode_first_head(&bytes), Ok(expected.clone()));
        assert_eq!(bytes, expected.encode().unwrap());
        let admission = admission_record::admission_name("test/", d.claim.epoch);
        let opened = d
            .memory
            .raw(&admission)
            .expect("the opening wrote its admission record");
        let later = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&later, &baseline(&d, &later, 2))
            .unwrap();
        assert_eq!(d.memory.raw(&name), Some(bytes));
        assert_eq!(d.memory.raw(&admission), Some(opened));
        let attempts = d.memory.names();
        let attempts: Vec<_> = attempts
            .iter()
            .filter(|name| name.contains("writer-attempts/"))
            .collect();
        assert_eq!(attempts, [&admission, &name]);
    }

    /// DD-009 CR-S4-1b (I-6): a refused or unresolved receipt write keeps the
    /// latch closed and answers why. The first accepted baseline fixed the
    /// receipt's bytes, so the retry, confirming a later baseline, writes
    /// exactly those. A write that landed but answered unknown is confirmed
    /// by its readback.
    #[test]
    fn disposable_failed_first_head_keeps_the_latch_closed_and_retries_the_same_bytes() {
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let name = first_head::first_head_name("test/", d.claim.epoch);
        let mut first = None;
        for (set, fault, reason) in [
            (1, Fault::Refuse, "first_head_unpublished"),
            (2, Fault::Before, "first_head_unresolved"),
        ] {
            let cut = d.fence.cut_snapshot(4).unwrap();
            let receipt = baseline(&d, &cut, set);
            first.get_or_insert_with(|| receipt.clone());
            d.memory.fault(Op::Put, "first-head.json", fault, 0, 1);
            refused_because(d.fence.confirm_snapshot(&cut, &receipt), reason);
            assert!(!d.fence.ready(), "{reason}");
            error(
                d.fence.admit_read(),
                StatusCode::SERVICE_UNAVAILABLE,
                "writer_archive_not_ready",
            );
            assert_eq!(d.memory.raw(&name), None, "{reason}");
        }
        let cut = d.fence.cut_snapshot(4).unwrap();
        d.fence
            .confirm_snapshot(&cut, &baseline(&d, &cut, 3))
            .unwrap();
        assert!(d.fence.ready());
        let expected = first_head_of(&d, 9, &first.unwrap()).encode().unwrap();
        assert_eq!(d.memory.raw(&name), Some(expected));

        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let cut = d.fence.cut_snapshot(4).unwrap();
        let landed = baseline(&d, &cut, 1);
        d.memory
            .fault(Op::Put, "first-head.json", Fault::After, 0, 1);
        d.fence.confirm_snapshot(&cut, &landed).unwrap();
        assert!(d.fence.ready());
        assert_eq!(
            d.memory
                .raw(&first_head::first_head_name("test/", d.claim.epoch)),
            Some(first_head_of(&d, 9, &landed).encode().unwrap())
        );
    }

    /// DD-009 CR-S4-1b (I-6): another attempt's receipt at this epoch's name
    /// is never confirmed as this attempt's. The latch stays closed for
    /// good: the position is unknown, no later cut is taken (so nothing more
    /// is uploaded), a recheck opens nothing, and the other receipt is left
    /// untouched.
    #[test]
    fn disposable_foreign_first_head_never_opens_the_latch() {
        let d = disposable();
        d.fence.begin_ledger(4).unwrap();
        let name = first_head::first_head_name("test/", d.claim.epoch);
        let cut = d.fence.cut_snapshot(4).unwrap();
        let ours = baseline(&d, &cut, 1);
        let foreign = first_head_of(&d, 8, &ours).encode().unwrap();
        d.memory.set_raw(&name, &foreign);
        refused_because(d.fence.confirm_snapshot(&cut, &ours), "first_head_conflict");
        assert!(!d.fence.ready());
        error(
            d.fence.admit_read(),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_not_ready",
        );
        error(
            d.fence.cut_snapshot(4),
            StatusCode::SERVICE_UNAVAILABLE,
            "writer_archive_position_unknown",
        );
        assert!(d.fence.confirm_snapshot(&cut, &ours).is_err());
        d.fence.verify_before_commit().unwrap();
        assert!(!d.fence.ready());
        assert_eq!(d.memory.raw(&name), Some(foreign));
    }

    /// DD-009 CR-S4-1b (I-7): no frame precedes a claim's first baseline, so
    /// the first cut is at C0, the restored base, and the first-head
    /// receipt names a head at the claim's frozen base. A successor claim
    /// after a transfer whose ledger begins at the base's sequence writes
    /// exactly that receipt. One whose first head is not at the base writes
    /// none and stays closed.
    #[test]
    fn disposable_first_head_is_the_first_cut_at_the_claims_base() {
        use crate::{CommitMeter, CommitRefusal};
        for (c0, at_base) in [(10, true), (9, false)] {
            let memory = Arc::new(Memory::default());
            let store = AuthorityStore::new(memory.clone(), "test/".into());
            let created = store
                .create("installation", "scope", "0123456789abcdef")
                .unwrap();
            // The predecessor's head at 10 becomes the frozen base of E 2.
            let (predecessor, _) = store.claim(&created, 1).unwrap();
            receipt(&store, &predecessor, 10, 1);
            let current = store.read().unwrap();
            let prepared = store
                .prepare_transfer(&current, current.record.epoch, &current.record.revision)
                .unwrap();
            let base = prepared.record.base.clone().unwrap();
            assert_eq!((base.epoch, base.sequence), (1, 10));
            let (claim, _) = store.claim(&prepared, 2).unwrap();
            // 41, not the real 0 (decision 27): the receipt copies the
            // generation it is handed.
            let linkage = attempt::ClaimLinkage {
                memory_binding_generation: 41,
                ..claim_linkage()
            };
            let fence = WriterFence::disposable(
                AuthorityStore::new(memory.clone(), "test/".into()),
                claim.clone(),
                attempt_identity(&claim, 9),
                linkage,
                BUDGET,
            )
            .unwrap();
            fence.transition(State::Recovering).unwrap();
            fence.transition(State::Serving).unwrap();
            fence.begin_ledger(c0).unwrap();
            assert_eq!(
                Meter(fence.clone()).admit(c0 + 1, 100),
                Err(CommitRefusal::ArchiveNotReady)
            );
            let cut = fence.cut_snapshot(c0).unwrap();
            assert_eq!(cut.sequence(), c0);
            let head = receipt(&store, &claim, c0, 2);
            let name = first_head::first_head_name("test/", claim.epoch);
            assert_eq!(
                name,
                "test/writer-attempts/v1/e-00000000000000000002/first-head.json"
            );
            let confirmed = fence.confirm_snapshot(&cut, &head);
            if at_base {
                confirmed.unwrap();
                assert!(fence.ready());
                let written = first_head::decode_first_head(&memory.raw(&name).unwrap()).unwrap();
                assert_eq!((written.epoch, written.head.sequence), (2, base.sequence));
                assert_eq!(Some(written.head), head.observed.record.head);
                assert_eq!(written.memory_binding_generation, 41);
            } else {
                refused_because(confirmed, "first_head_not_at_base");
                assert!(!fence.ready());
                assert_eq!(memory.raw(&name), None);
            }
        }
    }
}
